use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::contact::ContactMap;
use crate::parallel;
use crate::refraction::{Refraction, refractive_output};
use crate::render::{compute_coc, linearize_depth, reflector_strength};
use crate::scene::{
    AlphaMode, Blending, Dof, Fog, Material, StencilFunc, StencilOp, Texture, TextureFilter, TextureWrap,
};
use crate::shade::{Lighting, Surface};
use crate::surface_maps::SurfaceMap;
use crate::world::{Attributes, Part, Unit, World, clip_code, clip_positions, outside, units};

pub(crate) const TILE: u32 = 32;

#[derive(Clone, Copy, Debug)]
pub(crate) struct WVertex {
    pub world: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub uv1: Vec2,
    pub color: Vec4,
}

pub(crate) struct ReflectorTarget {
    pub(crate) color: Vec3,
    pub(crate) reflectivity: f32,
    pub(crate) fresnel: f32,
    pub(crate) roughness: f32,
    pub(crate) snapshot: Refraction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Overlay {
    Reflector(usize),
    Contact(usize),
}

#[derive(Clone, Copy)]
struct Clipped {
    clip: Vec4,
    vertex: WVertex,
}

impl Clipped {
    fn lerp(self, other: Self, t: f32) -> Self {
        let (a, b) = (self.vertex, other.vertex);
        Self {
            clip: self.clip.lerp(other.clip, t),
            vertex: WVertex {
                world: a.world.lerp(b.world, t),
                normal: a.normal.lerp(b.normal, t),
                uv: a.uv.lerp(b.uv, t),
                uv1: a.uv1.lerp(b.uv1, t),
                color: a.color.lerp(b.color, t),
            },
        }
    }
}

pub(crate) struct ScreenTri {
    rank: u64,
    pixels: [Vec2; 3],
    depth: [f32; 3],
    inv_w: [f32; 3],
    corners: [u32; 3],
    inv_area: f32,
    part: u32,
    bounds: [u16; 4],
    render_order: i32,
    back: bool,
}

impl WVertex {
    pub(crate) fn attributes(self) -> Attributes {
        Attributes { normal: self.normal, uv: self.uv, uv1: self.uv1, color: self.color }
    }

    fn uv_of(&self, map: &Texture) -> Vec2 {
        if map.uv_set == 0 { self.uv } else { self.uv1 }
    }
}

impl ScreenTri {
    fn barycentric(&self, point: Vec2) -> [f32; 3] {
        let [p0, p1, p2] = self.pixels;
        let w0 = cross2(p2 - p1, point - p1) * self.inv_area;
        let w1 = cross2(p0 - p2, point - p2) * self.inv_area;
        [w0, w1, 1.0 - w0 - w1]
    }

    fn heights(&self) -> [f32; 3] {
        let [p0, p1, p2] = self.pixels;
        let area = cross2(p1 - p0, p2 - p0).abs();
        [area / (p2 - p1).length(), area / (p0 - p2).length(), area / (p1 - p0).length()]
    }

    fn edges(&self) -> [Edge; 3] {
        let [p0, p1, p2] = self.pixels;
        let clockwise = self.inv_area > 0.0;
        [Edge::new(p1, p2, clockwise), Edge::new(p2, p0, clockwise), Edge::new(p0, p1, clockwise)]
    }

    fn is_transparent(&self) -> bool {
        self.rank >= FIRST_TRANSPARENT_RANK
    }
}

const FIRST_TRANSPARENT_RANK: u64 = 1 << 62;

pub(crate) fn ordered_bits(value: f32) -> u32 {
    let bits = value.to_bits();
    if bits >> 31 == 0 { bits | (1 << 31) } else { !bits }
}

fn rank(transparent: bool, refractive: bool, overlay: Option<Overlay>, distance: f32) -> u64 {
    let ascending = ordered_bits(distance);
    if transparent {
        FIRST_TRANSPARENT_RANK | (u64::from(!refractive) << 32) | u64::from(!ascending)
    } else {
        let layer = match overlay {
            None => 0,
            Some(Overlay::Reflector(index)) => 1 + index as u64,
            Some(Overlay::Contact(index)) => (1 << 28) + index as u64,
        };
        (layer << 32) | u64::from(ascending)
    }
}

#[derive(Clone, Copy)]
struct Edge {
    origin: Vec2,
    step: Vec2,
    closed: bool,
}

impl Edge {
    fn new(from: Vec2, to: Vec2, clockwise: bool) -> Self {
        let (origin, end, forward) =
            if (from.x, from.y) < (to.x, to.y) { (from, to, clockwise) } else { (to, from, !clockwise) };
        let step = if forward { end - origin } else { origin - end };
        Self { origin, step, closed: step.y < 0.0 || (step.y == 0.0 && step.x > 0.0) }
    }
}

fn cross2(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn clip_polygon(polygon: &[Clipped], out: &mut [Clipped; 6], inside: impl Fn(Vec4) -> f32) -> usize {
    let mut count = 0;
    let len = polygon.len();
    for index in 0..len {
        let a = polygon[index];
        let b = polygon[(index + 1) % len];
        let (da, db) = (inside(a.clip), inside(b.clip));
        if da >= 0.0 {
            out[count] = a;
            count += 1;
        }
        if (da >= 0.0) != (db >= 0.0) {
            out[count] = a.lerp(b, da / (da - db));
            count += 1;
        }
    }
    count
}

#[derive(Clone, Copy)]
pub(crate) struct View {
    pub view_projection: Mat4,
    pub eye: Vec3,
    pub size: (u32, u32),
    pub mirrored: bool,
}

#[derive(Default)]
struct Batch {
    triangles: Vec<ScreenTri>,
    clipped: Vec<WVertex>,
    tile_starts: Vec<u32>,
    tiled: Vec<u32>,
    transparent: bool,
    refractive: bool,
}

pub(crate) struct Screen<'a> {
    world: &'a World,
    batches: Vec<Batch>,
    tiles: usize,
    up: Vec3,
    parallel_view: Option<Vec3>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pass {
    All,
    Opaque,
    Transparent,
}

impl<'a> Screen<'a> {
    pub(crate) fn project(
        world: &'a World,
        materials: &[Material],
        view: View,
        threads: usize,
        keep: impl Fn(&Part) -> bool,
    ) -> Self {
        let visible = world
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| keep(part) && !outside(part.bounds, &view.view_projection))
            .map(|(index, part)| (index, part.corners.clone()));
        let units = units(visible);
        let clips =
            if units.is_empty() { Vec::new() } else { clip_positions(&world.positions, view.view_projection, threads) };
        let batches =
            parallel::map(units.len(), threads, |index| Batch::project(world, materials, view, &clips, &units[index]));
        let up = view.view_projection.row(1).truncate().normalize_or(Vec3::Y);
        let parallel_view = (view.view_projection.row(3).truncate() == Vec3::ZERO)
            .then(|| (-view.view_projection.row(2).truncate()).normalize_or(Vec3::Z));
        let tiles = (view.size.0.div_ceil(TILE) * view.size.1.div_ceil(TILE)) as usize;
        Self { world, batches, tiles, up, parallel_view }
    }

    pub(crate) fn tiles(&self) -> usize {
        self.tiles
    }

    pub(crate) fn is_layered(&self) -> bool {
        self.batches.iter().any(|batch| batch.transparent)
    }

    pub(crate) fn is_refractive(&self) -> bool {
        self.batches.iter().any(|batch| batch.refractive)
    }

    pub(crate) fn gather(&self, tile: usize, pass: Pass, out: &mut Vec<(i32, u64, u32, u32)>) {
        out.clear();
        for (index, batch) in self.batches.iter().enumerate() {
            if pass == Pass::Transparent && !batch.transparent {
                continue;
            }
            let span = batch.tile_starts[tile] as usize..batch.tile_starts[tile + 1] as usize;
            out.extend(batch.tiled[span].iter().filter_map(|&triangle| {
                let tri = &batch.triangles[triangle as usize];
                let drawn = pass == Pass::All || tri.is_transparent() == (pass == Pass::Transparent);
                drawn.then_some((tri.render_order, tri.rank, index as u32, triangle))
            }));
        }
        out.sort_unstable();
    }

    fn vertices(&self, batch: usize, tri: &ScreenTri) -> [WVertex; 3] {
        let shared = self.world.positions.len();
        tri.corners.map(|index| match (index as usize).checked_sub(shared) {
            None => self.world.vertex(index),
            Some(clipped) => self.batches[batch].clipped[clipped],
        })
    }
}

impl Batch {
    fn project(world: &World, materials: &[Material], view: View, clips: &[Vec4], unit: &Unit) -> Self {
        let mut out = Self {
            triangles: Vec::with_capacity(unit.iter().map(|(_, corners)| corners.len()).sum()),
            ..Self::default()
        };
        for (index, corners) in unit {
            let part = &world.parts[*index];
            let material = &materials[part.material as usize];
            for triangle in corners.clone() {
                let face = &world.corners[triangle];
                let clip = face.map(|index| clips[index as usize]);
                let codes = clip.map(clip_code);
                if codes[0] & codes[1] & codes[2] != 0 {
                    continue;
                }
                let distance = || part.sort_key.unwrap_or_else(|| world.distance_squared(part, triangle, view.eye));
                if (codes[0] | codes[1] | codes[2]) & 0b11_0000 == 0 {
                    out.add(world, part, *index, material, view, *face, clip, distance);
                    continue;
                }
                let start = Clipped { clip: clip[0], vertex: world.vertex(face[0]) };
                let mut front = [start; 6];
                front[1] = Clipped { clip: clip[1], vertex: world.vertex(face[1]) };
                front[2] = Clipped { clip: clip[2], vertex: world.vertex(face[2]) };
                let mut back = [start; 6];
                let len = clip_polygon(&front[..3], &mut back, |clip| clip.z);
                if len < 3 {
                    continue;
                }
                let len = clip_polygon(&back[..len], &mut front, |clip| clip.w - clip.z);
                if len < 3 {
                    continue;
                }
                let first = (world.positions.len() + out.clipped.len()) as u32;
                out.clipped.extend(front[..len].iter().map(|corner| corner.vertex));
                for second in 1..len - 1 {
                    let picked = [0, second, second + 1];
                    let clip = picked.map(|index| front[index].clip);
                    let face = picked.map(|index| first + index as u32);
                    out.add(world, part, *index, material, view, face, clip, distance);
                }
            }
        }
        out.bin(view.size);
        out
    }

    fn add(
        &mut self,
        world: &World,
        part: &Part,
        part_index: usize,
        material: &Material,
        view: View,
        corners: [u32; 3],
        clip: [Vec4; 3],
        distance: impl Fn() -> f32,
    ) {
        let (width, height) = (view.size.0 as f32, view.size.1 as f32);
        let inv_w = clip.map(|clip| 1.0 / clip.w);
        let pixels = [0, 1, 2].map(|k| {
            Vec2::new((clip[k].x * inv_w[k] * 0.5 + 0.5) * width, (0.5 - clip[k].y * inv_w[k] * 0.5) * height)
        });
        let area = cross2(pixels[1] - pixels[0], pixels[2] - pixels[0]);
        let back = if view.mirrored { area < 0.0 } else { area > 0.0 };
        if area.abs() < 1e-9 || (back && !material.double_sided) {
            return;
        }
        let low = pixels[0].min(pixels[1]).min(pixels[2]).floor().max(Vec2::ZERO);
        let high = pixels[0].max(pixels[1]).max(pixels[2]).ceil().min(Vec2::new(width, height));
        if high.x <= low.x || high.y <= low.y {
            return;
        }
        let alpha = |index: u32| match (index as usize).checked_sub(world.positions.len()) {
            None => world.attributes[index as usize].color.w,
            Some(clipped) => self.clipped[clipped].color.w,
        };
        let transparent = material.is_transparent()
            || (part.translucent
                && material.alpha_mode == AlphaMode::Auto
                && corners.iter().any(|&index| alpha(index) < 1.0));
        let refractive = material.transmission > 0.0;
        self.transparent |= transparent;
        self.refractive |= transparent && refractive;
        self.triangles.push(ScreenTri {
            rank: rank(transparent, refractive, part.overlay, distance()),
            pixels,
            depth: [0, 1, 2].map(|k| clip[k].z * inv_w[k]),
            inv_w,
            corners,
            inv_area: 1.0 / area,
            part: part_index as u32,
            bounds: [low.x as u16, low.y as u16, high.x as u16, high.y as u16],
            render_order: material.render_order(),
            back,
        });
    }

    fn bin(&mut self, size: (u32, u32)) {
        let tiles_x = size.0.div_ceil(TILE) as usize;
        let tile = TILE as usize;
        let covered = |tri: &ScreenTri| {
            let [min_x, min_y, max_x, max_y] = tri.bounds.map(usize::from);
            (min_y / tile..=(max_y - 1) / tile)
                .flat_map(move |ty| (min_x / tile..=(max_x - 1) / tile).map(move |tx| ty * tiles_x + tx))
        };
        let mut starts = vec![0u32; tiles_x * size.1.div_ceil(TILE) as usize + 1];
        for tri in &self.triangles {
            covered(tri).for_each(|tile| starts[tile + 1] += 1);
        }
        for tile in 1..starts.len() {
            starts[tile] += starts[tile - 1];
        }
        let mut cursor = starts.clone();
        self.tiled = vec![0; starts.last().map_or(0, |&total| total as usize)];
        for (index, tri) in self.triangles.iter().enumerate() {
            for tile in covered(tri) {
                self.tiled[cursor[tile] as usize] = index as u32;
                cursor[tile] += 1;
            }
        }
        self.tile_starts = starts;
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TileSamples {
    pub(crate) depth: Vec<f32>,
    pub(crate) color: Vec<[f32; 4]>,
}

#[derive(Clone, Copy)]
pub(crate) struct DepthRange {
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) ortho: bool,
}

impl DepthRange {
    fn distance(&self, depth: f32) -> f32 {
        linearize_depth(depth, self.near, self.far, self.ortho)
    }

    fn soft_fade(&self, behind: f32, depth: f32, soft: f32) -> f32 {
        let t = ((self.distance(behind) - self.distance(depth)) / soft).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FocusLens {
    pub(crate) dof: Dof,
    pub(crate) range: DepthRange,
}

impl FocusLens {
    pub(crate) fn distance(&self, depth: f32) -> f32 {
        self.range.distance(depth)
    }

    pub(crate) fn blur(&self, distance: f32, most: f32) -> f32 {
        compute_coc(distance, self.dof, most)
    }

    fn cover(&self, below: [f32; 4], depth: f32, alpha: f32) -> [f32; 4] {
        let distance = self.distance(depth);
        let top = Vec4::new(self.blur(distance, 1.0) * alpha, alpha / distance, 1.0, alpha);
        (top + Vec4::from_array(below) * (1.0 - alpha)).to_array()
    }
}

pub(crate) struct Drawing<'a> {
    pub screen: &'a Screen<'a>,
    pub pass: Pass,
    pub materials: &'a [Material],
    pub lighting: &'a Lighting,
    pub eye: Vec3,
    pub samples: u32,
    pub fog: Option<Fog>,
    pub refraction: Option<&'a Refraction>,
    pub reflect_clip: Option<Vec4>,
    pub clip_planes: &'a [Vec4],
    pub reflectors: &'a [ReflectorTarget],
    pub contacts: &'a [ContactMap],
    pub focus: Option<FocusLens>,
    pub soft_range: Option<DepthRange>,
}

fn stencil_passes(func: StencilFunc, ref_value: u8, mask: u8, buf: u8) -> bool {
    let lhs = ref_value & mask;
    let rhs = buf & mask;
    match func {
        StencilFunc::Never => false,
        StencilFunc::Less => lhs < rhs,
        StencilFunc::Equal => lhs == rhs,
        StencilFunc::LessEqual => lhs <= rhs,
        StencilFunc::Greater => lhs > rhs,
        StencilFunc::NotEqual => lhs != rhs,
        StencilFunc::GreaterEqual => lhs >= rhs,
        StencilFunc::Always => true,
    }
}

fn apply_stencil_op(op: StencilOp, ref_value: u8, buf: u8, write_mask: u8) -> u8 {
    let next = match op {
        StencilOp::Keep => buf,
        StencilOp::Zero => 0,
        StencilOp::Replace => ref_value,
        StencilOp::IncrementClamp => buf.saturating_add(1),
        StencilOp::DecrementClamp => buf.saturating_sub(1),
        StencilOp::Invert => !buf,
        StencilOp::IncrementWrap => buf.wrapping_add(1),
        StencilOp::DecrementWrap => buf.wrapping_sub(1),
    };
    (buf & !write_mask) | (next & write_mask)
}

pub(crate) fn draw_tile(
    drawing: &Drawing,
    tile: Tile,
    list: &[(i32, u64, u32, u32)],
    depth: &mut [f32],
    color: &mut [[f32; 4]],
    focus: &mut [[f32; 4]],
    resume: Option<&TileSamples>,
) {
    let samples = drawing.samples;
    let cells = if samples == 4 { 2 } else { 1 };
    let per_cell = samples / cells;
    let stride = (tile.width * samples) as usize;
    let count = stride * (tile.height * samples) as usize;
    match resume {
        Some(saved) => {
            depth[..count].clone_from_slice(&saved.depth);
            color[..count].clone_from_slice(&saved.color);
        }
        None => {
            depth[..count].fill(f32::INFINITY);
            color[..count].fill([0.0; 4]);
        }
    }
    if drawing.focus.is_some() {
        focus[..count].fill([0.0; 4]);
    }
    let first_x = tile.x * samples;
    let first_y = tile.y * samples;
    let lanes = if per_cell == 2 { 0b1111 } else { 1 };
    let slot_steps = [0, 1, stride, stride + 1];
    let scale = 1.0 / samples as f32;
    let lane_x = Vec4::new(0.5, 1.5, 0.5, 1.5);
    let lane_y = Vec4::new(0.5, 0.5, 1.5, 1.5);
    let mut occlusion = Occlusion::new(stride, samples, resume.is_some());
    let mut stencil_buf: Option<Vec<u8>> = None;
    let mut opaque_depth: Option<Vec<f32>> = None;
    let depth = &mut depth[..count];
    for &(_, _, batch, index) in list {
        let screen = drawing.screen;
        let tri = &screen.batches[batch as usize].triangles[index as usize];
        let part = &screen.world.parts[tri.part as usize];
        let material = &drawing.materials[part.material as usize];
        let heights = material.wireframe.then(|| tri.heights());
        let writes_depth = material
            .depth_write()
            .unwrap_or_else(|| !tri.is_transparent() && !matches!(part.overlay, Some(Overlay::Contact(_))));
        let writes_color = material.color_write();
        let stencil = material.stencil();
        if stencil.is_some() && stencil_buf.is_none() {
            stencil_buf = Some(vec![0u8; count]);
        }
        let additive = material.blending == Blending::Additive;
        let multiply = material.blending == Blending::Multiply;
        let lens = drawing.focus.filter(|_| tri.is_transparent() && !additive && !multiply && writes_color);
        let soft = material.soft();
        let soft_range = drawing.soft_range.filter(|_| soft > 0.0 && material.depth_test);
        if drawing.soft_range.is_some() && opaque_depth.is_none() && writes_depth && tri.is_transparent() {
            opaque_depth = Some(depth.to_vec());
        }
        let mut vertices = None;
        let [p0, p1, p2] = tri.pixels;
        let edges = tri.edges();
        let (side0, side1) = (p2 - p1, p0 - p2);
        let [min_x, min_y, max_x, max_y] = tri.bounds.map(u32::from);
        let (x0, x1) = (min_x.max(tile.x), max_x.min(tile.x + tile.width));
        let (y0, y1) = (min_y.max(tile.y), max_y.min(tile.y + tile.height));
        let area = [x0 - tile.x, y0 - tile.y, x1 - tile.x, y1 - tile.y];
        let poly_bias = if material.polygon_offset() {
            let dz1 = tri.depth[1] - tri.depth[0];
            let dz2 = tri.depth[2] - tri.depth[0];
            let dz_dx = (dz1 * (p2.y - p0.y) - dz2 * (p1.y - p0.y)) * tri.inv_area;
            let dz_dy = (dz2 * (p1.x - p0.x) - dz1 * (p2.x - p0.x)) * tri.inv_area;
            let max_slope = dz_dx.abs().max(dz_dy.abs());
            material.polygon_offset_factor() * max_slope + material.polygon_offset_units() * f32::EPSILON
        } else {
            0.0
        };
        let nearest = tri.depth[0].min(tri.depth[1]).min(tri.depth[2]) + poly_bias.min(0.0) - DEPTH_SLACK;
        if material.depth_test && stencil.is_none() && occlusion.hides(area, nearest, depth) {
            continue;
        }
        let mut written = 0;
        for cy in y0 * cells..y1 * cells {
            let first_row = cy * per_cell;
            let ys = (Vec4::splat(first_row as f32) + lane_y) * scale;
            let rows = edges.map(|edge| (ys - edge.origin.y) * edge.step.x);
            let (row0, row1) = ((ys - p1.y) * side0.x, (ys - p2.y) * side1.x);
            for cx in x0 * cells..x1 * cells {
                let first_column = cx * per_cell;
                let xs = (Vec4::splat(first_column as f32) + lane_x) * scale;
                let inside = |edge: usize| {
                    let Edge { origin, step, closed } = edges[edge];
                    let side = rows[edge] - (xs - origin.x) * step.y;
                    if closed { side.cmpge(Vec4::ZERO) } else { side.cmpgt(Vec4::ZERO) }
                };
                let mut covered = lanes & (inside(0) & inside(1) & inside(2)).bitmask();
                if covered == 0 {
                    continue;
                }
                let w0 = (row0 - (xs - p1.x) * side0.y) * tri.inv_area;
                let w1 = (row1 - (xs - p2.x) * side1.y) * tri.inv_area;
                let w2 = Vec4::ONE - w0 - w1;
                if let Some([h0, h1, h2]) = heights {
                    let inner = (w0 * h0).cmpge(Vec4::ONE) & (w1 * h1).cmpge(Vec4::ONE) & (w2 * h2).cmpge(Vec4::ONE);
                    covered &= !inner.bitmask();
                }
                let z = (w0 * tri.depth[0] + w1 * tri.depth[1] + w2 * tri.depth[2] + Vec4::splat(poly_bias)).to_array();
                let base = (first_row - first_y) as usize * stride + (first_column - first_x) as usize;
                let mut centre = Vec2::ZERO;
                for lane in 0..4 {
                    if covered & (1 << lane) == 0 {
                        continue;
                    }
                    let slot = base + slot_steps[lane];
                    if let Some(st) = stencil
                        && let Some(buf) = stencil_buf.as_mut()
                        && !stencil_passes(st.func, st.ref_value as u8, st.read_mask as u8, buf[slot])
                    {
                        buf[slot] = apply_stencil_op(st.fail_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
                        covered &= !(1 << lane);
                        continue;
                    }
                    if material.depth_test && z[lane] >= depth[slot] {
                        if let Some(st) = stencil
                            && let Some(buf) = stencil_buf.as_mut()
                        {
                            buf[slot] =
                                apply_stencil_op(st.z_fail_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
                        }
                        covered &= !(1 << lane);
                        continue;
                    }
                    centre += Vec2::new(xs[lane], ys[lane]);
                }
                if covered == 0 {
                    continue;
                }
                let weights = if samples == 1 {
                    [w0.x, w1.x, w2.x]
                } else if covered == 0b1111 {
                    [(w0.x + w0.w) * 0.5, (w1.x + w1.w) * 0.5, (w2.x + w2.w) * 0.5]
                } else {
                    tri.barycentric(centre / covered.count_ones() as f32)
                };
                let vertices = vertices.get_or_insert_with(|| screen.vertices(batch as usize, tri));
                let px = first_column / per_cell;
                let py = first_row / per_cell;
                let Some(shaded) = shade_pixel(drawing, tri, vertices, part, material, weights, (px, py)) else {
                    continue;
                };
                for lane in 0..4 {
                    if covered & (1 << lane) == 0 {
                        continue;
                    }
                    let slot = base + slot_steps[lane];
                    if let Some(st) = stencil
                        && let Some(buf) = stencil_buf.as_mut()
                    {
                        buf[slot] = apply_stencil_op(st.pass_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
                    }
                    if writes_color {
                        let Shaded { color: [red, green, blue, alpha], cover } = match soft_range {
                            None => shaded,
                            Some(range) => {
                                let behind = opaque_depth.as_deref().unwrap_or(depth)[slot];
                                shaded.faded(range.soft_fade(behind, z[lane], soft))
                            }
                        };
                        let behind = 1.0 - alpha;
                        let below = color[slot];
                        color[slot] = if additive {
                            [red + below[0], green + below[1], blue + below[2], alpha + below[3] * behind]
                        } else if multiply {
                            [
                                below[0] * (red + behind),
                                below[1] * (green + behind),
                                below[2] * (blue + behind),
                                alpha + below[3] * behind,
                            ]
                        } else {
                            [
                                red + below[0] * behind,
                                green + below[1] * behind,
                                blue + below[2] * behind,
                                alpha + below[3] * behind,
                            ]
                        };
                        if let Some(lens) = lens {
                            focus[slot] = lens.cover(focus[slot], z[lane], cover);
                        }
                    }
                    if writes_depth {
                        depth[slot] = z[lane];
                        if let Some(opaque) = opaque_depth.as_mut().filter(|_| !tri.is_transparent()) {
                            opaque[slot] = z[lane];
                        }
                        written += 1;
                    }
                }
            }
        }
        if written > 0 {
            occlusion.wrote(area, written);
        }
    }
}

const BLOCK: u32 = 8;
const BLOCKS: usize = (TILE / BLOCK) as usize;
const DEPTH_SLACK: f32 = 1e-5;

struct Occlusion {
    farthest: [f32; BLOCKS * BLOCKS],
    written: [usize; BLOCKS * BLOCKS],
    stride: usize,
    block: usize,
}

impl Occlusion {
    fn new(stride: usize, samples: u32, resumed: bool) -> Self {
        let block = (BLOCK * samples) as usize;
        let written = if resumed { block * block } else { 0 };
        Self { farthest: [f32::INFINITY; BLOCKS * BLOCKS], written: [written; BLOCKS * BLOCKS], stride, block }
    }

    fn blocks([x0, y0, x1, y1]: [u32; 4]) -> impl Iterator<Item = (usize, usize)> {
        let [x0, y0, x1, y1] = [x0 / BLOCK, y0 / BLOCK, (x1 - 1) / BLOCK, (y1 - 1) / BLOCK].map(|at| at as usize);
        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (x, y)))
    }

    fn hides(&mut self, area: [u32; 4], nearest: f32, depth: &[f32]) -> bool {
        Self::blocks(area).all(|(x, y)| {
            let slot = y * BLOCKS + x;
            if self.written[slot] >= self.block * self.block {
                self.written[slot] = 0;
                let columns = x * self.block..((x + 1) * self.block).min(self.stride);
                let rows = depth.chunks_exact(self.stride).skip(y * self.block).take(self.block);
                self.farthest[slot] =
                    rows.flat_map(|row| &row[columns.clone()]).fold(f32::MIN, |farthest, &at| farthest.max(at));
            }
            nearest >= self.farthest[slot]
        })
    }

    fn wrote(&mut self, area: [u32; 4], samples: usize) {
        Self::blocks(area).for_each(|(x, y)| self.written[y * BLOCKS + x] += samples);
    }
}

#[derive(Clone, Copy)]
struct Shaded {
    color: [f32; 4],
    cover: f32,
}

impl Shaded {
    fn faded(self, fade: f32) -> Self {
        Self { color: self.color.map(|channel| channel * fade), cover: self.cover * fade }
    }
}

impl From<[f32; 4]> for Shaded {
    fn from(color: [f32; 4]) -> Self {
        Self { color, cover: color[3] }
    }
}

fn shade_pixel(
    drawing: &Drawing,
    tri: &ScreenTri,
    vertices: &[WVertex; 3],
    part: &Part,
    material: &Material,
    weights: [f32; 3],
    pixel: (u32, u32),
) -> Option<Shaded> {
    let overlay = part.overlay;
    let perspective = [0, 1, 2].map(|k| weights[k] * tri.inv_w[k]);
    let total: f32 = perspective.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let lambda = perspective.map(|value| value / total);
    let mut world = Vec3::ZERO;
    let mut normal = Vec3::ZERO;
    let mut uv = Vec2::ZERO;
    let mut uv1 = Vec2::ZERO;
    let mut vertex_color = Vec4::ZERO;
    for (vertex, weight) in vertices.iter().zip(lambda) {
        world += vertex.world * weight;
        normal += vertex.normal * weight;
        uv += vertex.uv * weight;
        uv1 += vertex.uv1 * weight;
        vertex_color += vertex.color * weight;
    }
    if let Some(plane) = material.clip_plane
        && plane.truncate().dot(world) + plane.w < 0.0
    {
        return None;
    }
    if material.clip_planes().iter().any(|plane| plane.truncate().dot(world) + plane.w < 0.0) {
        return None;
    }
    if drawing.clip_planes.iter().any(|plane| plane.truncate().dot(world) + plane.w < 0.0) {
        return None;
    }
    if let Some(plane) = drawing.reflect_clip
        && plane.truncate().dot(world) + plane.w < 0.0
    {
        return None;
    }
    if let Some(Overlay::Contact(index)) = overlay {
        let map = &drawing.contacts[index];
        let alpha = map.darkness(uv) * map.contact.opacity;
        let mut rgb = map.contact.color;
        if let Some(fog) = drawing.fog {
            rgb = rgb.lerp(fog.color(), fog.amount_at(drawing.eye, world));
        }
        return (alpha > 0.0).then_some((rgb * alpha).extend(alpha).to_array().into());
    }
    if let Some(Overlay::Reflector(index)) = overlay {
        let target = &drawing.reflectors[index];
        let normal = normal.try_normalize().unwrap_or(Vec3::Y);
        let view = (drawing.eye - world).normalize_or(Vec3::Z);
        let strength = reflector_strength(target.reflectivity, target.fresnel, normal.dot(view).clamp(0.0, 1.0));
        if strength <= 0.0 {
            return None;
        }
        let uv = target.snapshot.project_uv(world);
        let sample = target.snapshot.sample(uv, target.roughness * target.snapshot.max_level());
        let alpha = sample.w * strength;
        if alpha <= 0.0 {
            return None;
        }
        let rgb = sample.truncate() * target.color * strength;
        return Some([rgb.x, rgb.y, rgb.z, alpha].into());
    }
    let mut albedo = material.color.truncate() * vertex_color.truncate();
    let mut alpha = material.color.w * vertex_color.w;
    if material.point_disc {
        let d = (uv - Vec2::splat(0.5)).length();
        let t = ((0.5 - d) / (0.5 - 0.32)).clamp(0.0, 1.0);
        alpha *= t * t * (3.0 - 2.0 * t);
    }
    let projected = material.triplanar.map(|size| {
        let space = &part.object_space;
        Projected::new(space.point_from_world.transform_point3(world) / size, space.normal_from_world * normal)
    });
    let sample_projectable = |texture: &Texture, uv: Vec2| match &projected {
        Some(projected) => projected.sample(texture),
        None => sample_texture(texture, uv),
    };
    if let Some(texture) = &material.texture {
        let texel = sample_projectable(texture, uv);
        albedo *= texel.truncate();
        alpha *= texel.w;
    }
    if let Some(alpha_map) = material.alpha_map() {
        let alpha_uv = if alpha_map.uv_set == 0 { uv } else { uv1 };
        alpha *= sample_texture(alpha_map, alpha_uv).y;
    }
    alpha = match material.alpha_mode {
        AlphaMode::Auto | AlphaMode::Blend => alpha,
        AlphaMode::Opaque => 1.0,
        AlphaMode::Mask { cutoff } => {
            if alpha < cutoff {
                return None;
            }
            1.0
        }
    };
    if alpha <= 0.0 {
        return None;
    }
    if let Some(data) = material.data() {
        let facing = normal.try_normalize().unwrap_or(Vec3::Y);
        let facing = if tri.back && material.double_sided { -facing } else { facing };
        return Some(data.color(world, facing).extend(1.0).to_array().into());
    }
    if let Some(matcap) = &material.matcap {
        let mut normal = normal.try_normalize().unwrap_or(Vec3::Y);
        if tri.back && material.double_sided {
            normal = -normal;
        }
        if let Some(normal_map) = material.normal_map.as_ref().filter(|_| !material.wireframe) {
            let uvs = vertices.map(|vertex| vertex.uv_of(normal_map));
            let sample = sample_texture(normal_map, if normal_map.uv_set == 0 { uv } else { uv1 });
            normal = perturb_normal(vertices, uvs, normal, sample.truncate(), material.normal_scale);
        }
        let view = drawing.screen.parallel_view.unwrap_or_else(|| (drawing.eye - world).normalize_or(Vec3::Z));
        let ball = matcap_uv(drawing.screen.up, view, normal);
        let mut shaded = albedo * sample_texture(matcap, ball).truncate();
        if let Some(fog) = drawing.fog {
            shaded = shaded.lerp(fog.color(), fog.amount_at(drawing.eye, world));
        }
        return Some((shaded * alpha).extend(alpha).to_array().into());
    }
    if material.unlit && material.shadow_catcher.is_none() {
        let premultiplied = albedo * alpha;
        return Some([premultiplied.x, premultiplied.y, premultiplied.z, alpha].into());
    }
    let mut normal = normal.try_normalize().unwrap_or(Vec3::Y);
    if tri.back && material.double_sided {
        normal = -normal;
    }
    if let Some(opacity) = material.shadow_catcher {
        let darkness = opacity * (1.0 - drawing.lighting.shadow_mask(world, normal, material.light_mask()));
        return (darkness > 0.0).then_some([0.0, 0.0, 0.0, darkness].into());
    }
    let mut transmitted = None;
    let mut transmission = material.transmission;
    let mut shaded = if material.wireframe {
        albedo
    } else {
        let sample_map = |map: &Texture| sample_texture(map, if map.uv_set == 0 { uv } else { uv1 });
        let smooth_normal = normal;
        if let Some(normal_map) = &material.normal_map {
            let uvs = vertices.map(|vertex| vertex.uv_of(normal_map));
            normal = perturb_normal(vertices, uvs, normal, sample_map(normal_map).truncate(), material.normal_scale);
        }
        let texel = |map: SurfaceMap| material.surface_map(map).map(|texture| sample_map(texture));
        let scaled = |value: f32, map: SurfaceMap, channel: usize| texel(map).map_or(value, |t| value * t[channel]);
        let coat_normal = match material.surface_map(SurfaceMap::ClearcoatNormal) {
            Some(map) => {
                let uvs = vertices.map(|vertex| vertex.uv_of(map));
                let sample = sample_map(map).truncate();
                perturb_normal(vertices, uvs, smooth_normal, sample, material.clearcoat_normal_scale)
            }
            None if material.smooth_clearcoat => smooth_normal,
            None => normal,
        };
        let mut anisotropy = material.anisotropy;
        let mut anisotropy_direction = Vec2::X;
        let mut tangents = None;
        if anisotropy > 0.0 {
            anisotropy_direction = Vec2::from_angle(material.anisotropy_rotation);
            let map = material.surface_map(SurfaceMap::Anisotropy);
            if let Some(sample) = map.map(|map| sample_map(map)) {
                anisotropy *= sample.z;
                let turn = (sample.truncate().truncate() * 2.0 - Vec2::ONE).normalize_or(Vec2::X);
                anisotropy_direction = anisotropy_direction.rotate(turn);
            }
            if map.is_some() || material.uv_anisotropy {
                let uvs = vertices.map(|vertex| map.map_or(vertex.uv, |map| vertex.uv_of(map)));
                tangents = uv_tangents(vertices, uvs, normal);
            }
        }
        transmission = scaled(transmission, SurfaceMap::Transmission, 0);
        let thickness = scaled(material.thickness, SurfaceMap::Thickness, 1);
        let iridescence_thickness =
            texel(SurfaceMap::IridescenceThickness).map_or(material.iridescence_thickness, |texel| {
                let min = material.iridescence_thickness_min;
                min + (material.iridescence_thickness - min) * texel.y
            });
        let specular = scaled(material.specular, SurfaceMap::Specular, 3);
        let specular_color = texel(SurfaceMap::SpecularColor)
            .map_or(material.specular_color, |texel| material.specular_color * texel.truncate());
        let mut metalness = material.metalness;
        let mut roughness = material.roughness;
        if let Some(roughness_map) = &material.roughness_map {
            let uv = if roughness_map.uv_set == 0 { uv } else { uv1 };
            let sample = sample_projectable(roughness_map, uv);
            roughness *= sample.y;
            if material.metalness_from_roughness {
                metalness *= sample.z;
            }
        }
        let mut emissive = material.emissive;
        if let Some(emissive_map) = &material.emissive_map {
            emissive *= sample_map(emissive_map).truncate();
        }
        emissive += albedo * material.emissive_from_color;
        let strength = material.ao_strength;
        let ao = material.ao_map.as_ref().map_or(1.0, |ao_map| sample_map(ao_map).x * strength + (1.0 - strength));
        let light_map =
            material.light_map().map_or(Vec3::ZERO, |map| sample_map(map).truncate() * material.light_map_intensity());
        if material.transmission > 0.0 {
            let refraction: &Refraction =
                drawing.refraction.expect("transmissive triangles only draw in the pass that has an opaque snapshot");
            transmitted = Some(refraction.transmitted(material, world, normal, drawing.eye, roughness, thickness));
        }
        let surface = Surface {
            position: world,
            normal,
            albedo,
            f0: (specular_color * material.f0()).min(Vec3::ONE) * specular,
            specular,
            metalness,
            roughness,
            clearcoat: scaled(material.clearcoat, SurfaceMap::Clearcoat, 0),
            clearcoat_roughness: scaled(material.clearcoat_roughness, SurfaceMap::ClearcoatRoughness, 1),
            coat_normal,
            sheen: material.sheen,
            sheen_color: texel(SurfaceMap::SheenColor)
                .map_or(material.sheen_color, |texel| material.sheen_color * texel.truncate()),
            sheen_roughness: scaled(material.sheen_roughness, SurfaceMap::SheenRoughness, 3),
            toon_steps: material.toon_steps,
            gradient_map: material.gradient_map().map(|t| &**t),
            light_map,
            anisotropy,
            anisotropy_direction,
            tangents,
            iridescence: scaled(material.iridescence, SurfaceMap::Iridescence, 0),
            iridescence_ior: material.iridescence_ior,
            iridescence_thickness,
            emissive,
            ao,
            receive_shadow: material.receive_shadow,
            transmission,
            subsurface: material.subsurface,
            subsurface_color: material.subsurface_color,
            thickness,
            light_mask: material.light_mask(),
        };
        drawing.lighting.shade(&surface, drawing.eye)
    };
    if let Some(behind) = transmitted {
        let mut straight = shaded + transmission * behind.truncate() * albedo;
        if let Some(fog) = drawing.fog {
            straight = straight.lerp(fog.color(), fog.amount_at(drawing.eye, world));
        }
        return Some(Shaded { color: refractive_output(straight, transmission, behind.w, alpha), cover: alpha });
    }
    if let Some(fog) = drawing.fog {
        shaded = shaded.lerp(fog.color(), fog.amount_at(drawing.eye, world));
    }
    if material.dithering() {
        let ign = (52.982_918 * (0.067_110_56 * pixel.0 as f32 + 0.005_837_15 * pixel.1 as f32).fract()).fract();
        shaded = (shaded + Vec3::splat((ign - 0.5) / 255.0)).max(Vec3::ZERO);
    }
    let premultiplied = shaded * alpha;
    Some([premultiplied.x, premultiplied.y, premultiplied.z, alpha].into())
}

struct Projected {
    uvs: [Vec2; 3],
    weights: Vec3,
}

impl Projected {
    fn new(point: Vec3, normal: Vec3) -> Self {
        let normal = normal.try_normalize().unwrap_or(Vec3::Y);
        let side = Vec3::new(1.0_f32.copysign(normal.x), 1.0_f32.copysign(normal.y), 1.0_f32.copysign(normal.z));
        let uvs = [
            Vec2::new(-point.z * side.x, -point.y),
            Vec2::new(point.x, point.z * side.y),
            Vec2::new(point.x * side.z, -point.y),
        ]
        .map(|uv| uv + 0.5);
        let sharp = (normal * normal) * (normal * normal);
        Self { uvs, weights: sharp / sharp.element_sum() }
    }

    fn sample(&self, texture: &Texture) -> Vec4 {
        sample_texture(texture, self.uvs[0]) * self.weights.x
            + sample_texture(texture, self.uvs[1]) * self.weights.y
            + sample_texture(texture, self.uvs[2]) * self.weights.z
    }
}

fn matcap_uv(up: Vec3, view: Vec3, normal: Vec3) -> Vec2 {
    let right = up.cross(view).normalize_or(Vec3::X);
    Vec2::new(0.5, 0.5) + Vec2::new(right.dot(normal), -view.cross(right).dot(normal)) * 0.495
}

pub(crate) fn perturb_normal(
    vertices: &[WVertex; 3],
    uvs: [Vec2; 3],
    normal: Vec3,
    map_sample: Vec3,
    scale: f32,
) -> Vec3 {
    let Some((t, b)) = uv_tangents(vertices, uvs, normal) else { return normal };
    let ts = (map_sample * 2.0 - Vec3::ONE) * Vec3::new(scale, scale, 1.0);
    (t * ts.x + b * ts.y + normal * ts.z).try_normalize().unwrap_or(normal)
}

fn uv_tangents(vertices: &[WVertex; 3], uvs: [Vec2; 3], normal: Vec3) -> Option<(Vec3, Vec3)> {
    let dp1 = vertices[1].world - vertices[0].world;
    let dp2 = vertices[2].world - vertices[0].world;
    let duv1 = uvs[1] - uvs[0];
    let duv2 = uvs[2] - uvs[0];
    let det = duv1.x * duv2.y - duv1.y * duv2.x;
    if det.abs() < 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    let raw_t = (dp1 * duv2.y - dp2 * duv1.y) * inv_det;
    let raw_b = (dp2 * duv1.x - dp1 * duv2.x) * inv_det;
    let t = (raw_t - normal * normal.dot(raw_t)).try_normalize().unwrap_or(Vec3::X);
    // why: a normal map's green points up its image, and v grows down it
    let sign = if normal.cross(t).dot(raw_b) > 0.0 { -1.0 } else { 1.0 };
    Some((t, normal.cross(t) * sign))
}

fn wrap_nearest(coord: f32, size: u32, mode: TextureWrap) -> usize {
    let u = match mode {
        TextureWrap::Repeat => {
            let frac = coord - coord.floor();
            if frac >= 1.0 { 0.0 } else { frac }
        }
        TextureWrap::ClampToEdge => coord.clamp(0.0, 1.0),
        TextureWrap::MirroredRepeat => {
            let period = coord.rem_euclid(2.0);
            if period <= 1.0 { period } else { 2.0 - period }
        }
    };
    ((u * size as f32).floor() as usize).min(size as usize - 1)
}

pub(crate) fn wrap_linear(coord: f32, size: u32, mode: TextureWrap) -> (usize, usize, f32) {
    let size_i = size as i64;
    let size_f = size as f32;
    match mode {
        TextureWrap::Repeat => {
            let frac = coord - coord.floor();
            let u = if frac >= 1.0 { 0.0 } else { frac };
            let pos = u * size_f - 0.5;
            let base = pos.floor();
            let i0 = base as i64;
            let (i0w, i1w) = if size.is_power_of_two() {
                let mask = size as usize - 1;
                ((i0 as isize as usize) & mask, ((i0 + 1) as isize as usize) & mask)
            } else {
                let i0w = if i0 < 0 {
                    size_i - 1
                } else if i0 >= size_i {
                    0
                } else {
                    i0
                };
                let i1w = if i0 + 1 < 0 {
                    size_i - 1
                } else if i0 + 1 >= size_i {
                    0
                } else {
                    i0 + 1
                };
                (i0w as usize, i1w as usize)
            };
            (i0w, i1w, pos - base)
        }
        TextureWrap::ClampToEdge => {
            let pos = coord.clamp(0.0, 1.0) * size_f - 0.5;
            let base = pos.floor();
            let i0 = base as i64;
            let max_i = size_i - 1;
            (i0.clamp(0, max_i) as usize, (i0 + 1).clamp(0, max_i) as usize, pos - base)
        }
        TextureWrap::MirroredRepeat => {
            let mirror = |index: i64| {
                let period = size_i * 2;
                let wrapped = index.rem_euclid(period);
                if wrapped < size_i { wrapped as usize } else { (period - 1 - wrapped) as usize }
            };
            let pos = coord.rem_euclid(2.0) * size_f - 0.5;
            let base = pos.floor();
            let i0 = base as i64;
            (mirror(i0), mirror(i0 + 1), pos - base)
        }
    }
}

fn transform_uv(texture: &Texture, uv: Vec2) -> (f32, f32) {
    let raw_v = if uv.y.is_finite() { uv.y } else { 0.0 };
    let v_coord = if texture.flip_y { 1.0 - raw_v } else { raw_v };
    let u = if uv.x.is_finite() { uv.x * texture.repeat.x } else { 0.0 };
    let v = v_coord * texture.repeat.y;
    if texture.rotation == 0.0 && texture.offset == Vec2::ZERO {
        return (u, v);
    }
    let (s, c) = texture.rotation.sin_cos();
    (u * c - v * s + texture.offset.x, u * s + v * c + texture.offset.y)
}

pub(crate) fn sample_texture(texture: &Texture, uv: Vec2) -> Vec4 {
    let (u, v) = transform_uv(texture, uv);
    let width = texture.width as usize;
    let texels = texture.texels();
    match texture.filter {
        TextureFilter::Nearest => {
            let x = wrap_nearest(u, texture.width, texture.wrap_u);
            let y = wrap_nearest(v, texture.height, texture.wrap_v);
            texels[y * width + x]
        }
        TextureFilter::Linear => {
            let (x0, x1, fx) = wrap_linear(u, texture.width, texture.wrap_u);
            let (y0, y1, fy) = wrap_linear(v, texture.height, texture.wrap_v);
            let texel = |tx: usize, ty: usize| texels[ty * width + tx];
            let top = texel(x0, y0).lerp(texel(x1, y0), fx);
            let bottom = texel(x0, y1).lerp(texel(x1, y1), fx);
            top.lerp(bottom, fy)
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;

    #[test]
    fn sampler_wrap_and_filter_modes_sample_expected_texels() {
        let base = Texture::from_srgb_rgba8(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).expect("texture");

        let clamped =
            base.clone().with_sampler(TextureWrap::ClampToEdge, TextureWrap::ClampToEdge, TextureFilter::Linear);
        let at_right = sample_texture(&clamped, Vec2::new(1.0, 0.5));
        assert!(at_right.z > 0.9 && at_right.x < 0.01, "clamp at u=1 hits blue edge: {at_right:?}");
        let over_left = sample_texture(&clamped, Vec2::new(-0.5, 0.5));
        assert!(over_left.x > 0.9 && over_left.z < 0.01, "clamp below 0 hits red edge: {over_left:?}");

        let nearest = base.clone().with_sampler(TextureWrap::Repeat, TextureWrap::Repeat, TextureFilter::Nearest);
        let center_blend = sample_texture(&nearest, Vec2::new(0.49, 0.5));
        assert!(center_blend.x > 0.99 && center_blend.z < 0.01, "nearest does not interpolate: {center_blend:?}");

        let mirrored = base.with_sampler(TextureWrap::MirroredRepeat, TextureWrap::ClampToEdge, TextureFilter::Nearest);
        let reflected = sample_texture(&mirrored, Vec2::new(1.25, 0.5));
        assert!(reflected.z > 0.99 && reflected.x < 0.01, "mirrored tile past 1.0 stays blue first: {reflected:?}");
    }

    #[test]
    fn sampler_applies_repeat_rotation_and_offset_and_preserves_default_identity() {
        let quad = Texture::from_srgb_rgba8(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255])
            .expect("texture")
            .with_sampler(TextureWrap::Repeat, TextureWrap::Repeat, TextureFilter::Nearest);

        let shifted = quad.clone().with_offset(Vec2::new(0.5, 0.0));
        let shifted_sample = sample_texture(&shifted, Vec2::new(0.25, 0.25));
        assert!(shifted_sample.y > 0.99 && shifted_sample.x < 0.01, "offset shifts to green: {shifted_sample:?}");

        let rotated = quad.clone().with_rotation(std::f32::consts::FRAC_PI_2);
        let rot_sample = sample_texture(&rotated, Vec2::new(0.25, 0.25));
        assert!(
            rot_sample.y > 0.99 && rot_sample.x < 0.01,
            "90deg CCW UV rotation hits (-0.25, 0.25) = green: {rot_sample:?}"
        );
        let rot_sample_tr = sample_texture(&rotated, Vec2::new(0.75, 0.75));
        assert!(
            rot_sample_tr.z > 0.99 && rot_sample_tr.x < 0.01,
            "90deg CCW UV rotation hits (-0.75, 0.75) = blue: {rot_sample_tr:?}"
        );

        let combined = quad
            .clone()
            .with_repeat(Vec2::new(2.0, 2.0))
            .with_rotation(std::f32::consts::FRAC_PI_2)
            .with_offset(Vec2::new(0.75, 0.5));
        let comb_sample = sample_texture(&combined, Vec2::new(0.125, 0.0));
        assert!(
            comb_sample.x > 0.99 && comb_sample.y > 0.99 && comb_sample.z < 0.01,
            "scale->rotate->translate hits (0.75, 0.75) = yellow: {comb_sample:?}"
        );
        let default_sample = sample_texture(&quad, Vec2::new(0.37, 0.61));
        let zero_xform = quad.with_offset(Vec2::ZERO).with_rotation(0.0);
        assert_eq!(sample_texture(&zero_xform, Vec2::new(0.37, 0.61)), default_sample);
    }

    #[test]
    fn screen_tri_size_stays_compact() {
        assert!(std::mem::size_of::<ScreenTri>() <= 96);
    }
}
