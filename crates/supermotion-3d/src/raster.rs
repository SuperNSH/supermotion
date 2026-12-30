use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::contact::ContactMap;
use crate::data::SideSurface;
use crate::parallel;
use crate::refraction::{Refraction, refractive_output};
use crate::render::{compute_coc, linearize_depth, reflector_strength};
use crate::scene::{
    AlphaMode, Blending, Dof, Fog, Material, StencilFunc, StencilOp, StencilState, Texture, TextureFilter, TextureWrap,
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
    distance: f32,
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

fn side_rank(surface: &SideSurface, distance: f32) -> u64 {
    let ascending = ordered_bits(distance);
    let transparent = surface.material.is_transparent();
    let nearness = if transparent { !ascending } else { ascending };
    (u64::from(transparent) << 63) | (u64::from(nearness) << 31) | u64::from(surface.order)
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
            // why: two triangles walk their shared edge in opposite directions, and must cut it at the same point.
            out[count] = if da >= 0.0 { a.lerp(b, da / (da - db)) } else { b.lerp(a, db / (db - da)) };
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

    pub(crate) fn gather_sides(
        &self,
        tile: usize,
        surfaces: &[Option<SideSurface>],
        out: &mut Vec<(i32, u64, u32, u32)>,
    ) {
        out.clear();
        for (index, batch) in self.batches.iter().enumerate() {
            let span = batch.tile_starts[tile] as usize..batch.tile_starts[tile + 1] as usize;
            out.extend(batch.tiled[span].iter().filter_map(|&triangle| {
                let tri = &batch.triangles[triangle as usize];
                let surface = surfaces[self.world.parts[tri.part as usize].material as usize].as_ref()?;
                Some((0, side_rank(surface, tri.distance), index as u32, triangle))
            }));
        }
        out.sort_unstable();
    }

    fn unit_vertices(&self, batch: usize, tri: &ScreenTri) -> [WVertex; 3] {
        let shared = self.world.positions.len();
        let mut vertices = self.vertices(batch, tri);
        for (vertex, &corner) in vertices.iter_mut().zip(&tri.corners) {
            if (corner as usize) < shared {
                vertex.normal = vertex.normal.normalize_or(Vec3::Y);
            }
        }
        vertices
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
                let distance = || world.distance_squared(part, triangle, view.eye);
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
        let distance = distance();
        self.triangles.push(ScreenTri {
            rank: rank(transparent, refractive, part.overlay, part.sort_key.unwrap_or(distance)),
            pixels,
            depth: [0, 1, 2].map(|k| clip[k].z * inv_w[k]),
            inv_w,
            corners,
            inv_area: 1.0 / area,
            part: part_index as u32,
            distance,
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

#[derive(Clone, Copy, Default)]
pub(crate) struct SideSample {
    pub(crate) world: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) id: u8,
    pub(crate) covered: bool,
}

#[derive(Default)]
pub(crate) struct TileBuffers {
    pub(crate) depth: Vec<f32>,
    pub(crate) color: Vec<[f32; 4]>,
    pub(crate) focus: Vec<[f32; 4]>,
    pub(crate) stencil: Vec<u8>,
    pub(crate) opaque_depth: Vec<f32>,
    pub(crate) sides: Vec<SideSample>,
}

#[derive(Clone, Copy)]
pub(crate) struct DepthRange {
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) ortho: bool,
}

impl DepthRange {
    pub(crate) fn distance(&self, depth: f32) -> f32 {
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
    pub sides: Option<&'a [Option<SideSurface>]>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimdBackend {
    #[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Sse41,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    Neon,
}

impl SimdBackend {
    fn detect() -> Self {
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            Self::Neon
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                Self::Avx2
            } else if std::arch::is_x86_feature_detected!("sse4.1") {
                Self::Sse41
            } else {
                Self::Scalar
            }
        }
        #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
        {
            Self::Scalar
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlendKind {
    Normal,
    Additive,
    Multiply,
}

struct TriSetup {
    e_ox: [f32; 3],
    e_oy: [f32; 3],
    e_sx: [f32; 3],
    e_sy: [f32; 3],
    e_closed: [bool; 3],
    p1: Vec2,
    p2: Vec2,
    side0: Vec2,
    side1: Vec2,
    inv_area: f32,
    depth: [f32; 3],
    poly_bias: f32,
    heights: Option<[f32; 3]>,
}

impl TriSetup {
    fn new(tri: &ScreenTri, poly_bias: f32, wireframe: bool) -> Self {
        let [_, p1, p2] = tri.pixels;
        let edges = tri.edges();
        Self {
            e_ox: edges.map(|e| e.origin.x),
            e_oy: edges.map(|e| e.origin.y),
            e_sx: edges.map(|e| e.step.x),
            e_sy: edges.map(|e| e.step.y),
            e_closed: edges.map(|e| e.closed),
            p1,
            p2,
            side0: p2 - p1,
            side1: tri.pixels[0] - p2,
            inv_area: tri.inv_area,
            depth: tri.depth,
            poly_bias,
            heights: wireframe.then(|| tri.heights()),
        }
    }
}

#[derive(Clone, Copy)]
struct RawTangents {
    raw_t: Vec3,
    raw_b: Vec3,
}

struct TriContext<'a> {
    drawing: &'a Drawing<'a>,
    tri: &'a ScreenTri,
    part: &'a Part,
    material: &'a Material,
    batch: usize,
    vertices: Option<[WVertex; 3]>,
    normal_tangents: Option<Option<RawTangents>>,
    coat_tangents: Option<Option<RawTangents>>,
    any_clip: bool,
    writes_depth: bool,
    writes_color: bool,
    depth_test: bool,
    blend: BlendKind,
    stencil: Option<StencilState>,
    lens: Option<FocusLens>,
    soft: f32,
    soft_range: Option<DepthRange>,
    is_transparent: bool,
    side: Option<&'a SideSurface>,
    sample: SideSample,
}

impl<'a> TriContext<'a> {
    fn shade(&mut self, weights: [f32; 3], pixel: (u32, u32)) -> Option<Shaded> {
        let vertices = *self.vertices.get_or_insert_with(|| {
            let screen = self.drawing.screen;
            if self.side.is_some_and(|side| side.loose_normals) {
                screen.unit_vertices(self.batch, self.tri)
            } else {
                screen.vertices(self.batch, self.tri)
            }
        });
        shade_pixel(self, &vertices, weights, pixel)
    }

    fn normal_basis(&mut self, vertices: &[WVertex; 3], map: &Texture) -> Option<RawTangents> {
        *self.normal_tangents.get_or_insert_with(|| {
            let uvs = vertices.map(|vertex| vertex.uv_of(map));
            raw_tangents(vertices, uvs)
        })
    }

    fn coat_basis(&mut self, vertices: &[WVertex; 3], map: &Texture) -> Option<RawTangents> {
        *self.coat_tangents.get_or_insert_with(|| {
            let uvs = vertices.map(|vertex| vertex.uv_of(map));
            raw_tangents(vertices, uvs)
        })
    }
}

struct TileWrite<'a> {
    depth: &'a mut [f32],
    color: &'a mut [[f32; 4]],
    focus: &'a mut [[f32; 4]],
    stencil: Option<&'a mut [u8]>,
    opaque_depth: Option<&'a mut [f32]>,
    sides: Option<&'a mut [SideSample]>,
    stride: usize,
    first_x: u32,
    first_y: u32,
}

#[inline(always)]
fn stencil_and_depth_lane(ctx: &TriContext, write: &mut TileWrite, slot: usize, z_val: f32) -> bool {
    if let Some(st) = ctx.stencil
        && let Some(buf) = write.stencil.as_deref_mut()
        && !stencil_passes(st.func, st.ref_value as u8, st.read_mask as u8, buf[slot])
    {
        buf[slot] = apply_stencil_op(st.fail_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
        return false;
    }
    if ctx.depth_test && z_val >= write.depth[slot] {
        if let Some(st) = ctx.stencil
            && let Some(buf) = write.stencil.as_deref_mut()
        {
            buf[slot] = apply_stencil_op(st.z_fail_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
        }
        return false;
    }
    true
}

#[inline(always)]
fn apply_stencil_pass(ctx: &TriContext, write: &mut TileWrite, slot: usize) {
    if let Some(st) = ctx.stencil
        && let Some(buf) = write.stencil.as_deref_mut()
    {
        buf[slot] = apply_stencil_op(st.pass_op, st.ref_value as u8, buf[slot], st.write_mask as u8);
    }
}

#[inline(always)]
fn apply_soft(ctx: &TriContext, write: &TileWrite, slot: usize, z_val: f32, shaded: Shaded) -> Shaded {
    match ctx.soft_range {
        None => shaded,
        Some(range) => {
            let behind = write.opaque_depth.as_deref().unwrap_or(write.depth)[slot];
            shaded.faded(range.soft_fade(behind, z_val, ctx.soft))
        }
    }
}

#[inline(always)]
fn write_depth_lane(ctx: &TriContext, write: &mut TileWrite, slot: usize, z_val: f32) -> usize {
    if let Some(sides) = write.sides.as_deref_mut() {
        sides[slot] = ctx.sample;
    }
    if ctx.writes_depth {
        write.depth[slot] = z_val;
        if let Some(opaque) = write.opaque_depth.as_deref_mut().filter(|_| !ctx.is_transparent) {
            opaque[slot] = z_val;
        }
        1
    } else {
        0
    }
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn blend_rgba_scalar(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
    let [red, green, blue, alpha] = src;
    let behind = 1.0 - alpha;
    match blend {
        BlendKind::Normal => {
            if behind == 0.0 {
                src
            } else {
                [
                    red + below[0] * behind,
                    green + below[1] * behind,
                    blue + below[2] * behind,
                    alpha + below[3] * behind,
                ]
            }
        }
        BlendKind::Additive => [red + below[0], green + below[1], blue + below[2], alpha + below[3] * behind],
        BlendKind::Multiply => [
            below[0] * (red + behind),
            below[1] * (green + behind),
            below[2] * (blue + behind),
            alpha + below[3] * behind,
        ],
    }
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn max_depth_scalar(slice: &[f32]) -> f32 {
    slice.iter().fold(f32::MIN, |farthest, &at| farthest.max(at))
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn raster_tri_1x_scalar(ctx: &mut TriContext, setup: &TriSetup, bounds: [u32; 4], write: &mut TileWrite) -> usize {
    let [x0, y0, x1, y1] = bounds;
    let mut written = 0usize;
    let early_z = ctx.depth_test && ctx.stencil.is_none();
    for py in y0..y1 {
        let y = py as f32 + 0.5;
        let row_e = [0, 1, 2].map(|e| (y - setup.e_oy[e]) * setup.e_sx[e]);
        let row_w0 = (y - setup.p1.y) * setup.side0.x;
        let row_w1 = (y - setup.p2.y) * setup.side1.x;
        let row_base = (py - write.first_y) as usize * write.stride;
        for px in x0..x1 {
            let x = px as f32 + 0.5;
            let mut inside = true;
            for e in 0..3 {
                let side = row_e[e] - (x - setup.e_ox[e]) * setup.e_sy[e];
                let outside = if setup.e_closed[e] { side < 0.0 } else { side <= 0.0 };
                if outside {
                    inside = false;
                    break;
                }
            }
            if !inside {
                continue;
            }
            let w0 = (row_w0 - (x - setup.p1.x) * setup.side0.y) * setup.inv_area;
            let w1 = (row_w1 - (x - setup.p2.x) * setup.side1.y) * setup.inv_area;
            let w2 = 1.0 - w0 - w1;
            if let Some([h0, h1, h2]) = setup.heights
                && w0 * h0 >= 1.0
                && w1 * h1 >= 1.0
                && w2 * h2 >= 1.0
            {
                continue;
            }
            let z_val = w0 * setup.depth[0] + w1 * setup.depth[1] + w2 * setup.depth[2] + setup.poly_bias;
            let slot = row_base + (px - write.first_x) as usize;
            if early_z {
                if z_val >= write.depth[slot] {
                    continue;
                }
            } else if !stencil_and_depth_lane(ctx, write, slot, z_val) {
                continue;
            }
            let Some(shaded) = ctx.shade([w0, w1, w2], (px, py)) else {
                continue;
            };
            apply_stencil_pass(ctx, write, slot);
            if ctx.writes_color {
                let faded = apply_soft(ctx, write, slot, z_val, shaded);
                write.color[slot] = blend_rgba_scalar(faded.color, write.color[slot], ctx.blend);
                if let Some(lens) = ctx.lens {
                    write.focus[slot] = lens.cover(write.focus[slot], z_val, faded.cover);
                }
            }
            written += write_depth_lane(ctx, write, slot, z_val);
        }
    }
    written
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn raster_tri_msaa_scalar(
    ctx: &mut TriContext,
    setup: &TriSetup,
    bounds: [u32; 4],
    samples: u32,
    write: &mut TileWrite,
) -> usize {
    let [x0, y0, x1, y1] = bounds;
    let cells = samples / 2;
    let scale = 1.0 / samples as f32;
    let lane_x = [0.5f32, 1.5, 0.5, 1.5];
    let lane_y = [0.5f32, 0.5, 1.5, 1.5];
    let slot_steps = [0, 1, write.stride, write.stride + 1];
    let early_z = ctx.depth_test && ctx.stencil.is_none();
    let mut written = 0usize;
    for cy in y0 * cells..y1 * cells {
        let first_row = cy * 2;
        let ys = [0, 1, 2, 3].map(|l| (first_row as f32 + lane_y[l]) * scale);
        let rows_e = [0, 1, 2].map(|e| [0, 1, 2, 3].map(|l| (ys[l] - setup.e_oy[e]) * setup.e_sx[e]));
        let row0 = [0, 1, 2, 3].map(|l| (ys[l] - setup.p1.y) * setup.side0.x);
        let row1 = [0, 1, 2, 3].map(|l| (ys[l] - setup.p2.y) * setup.side1.x);
        let row_base = (first_row - write.first_y) as usize * write.stride;
        let py = first_row / 2;
        for cx in x0 * cells..x1 * cells {
            let first_column = cx * 2;
            let xs = [0, 1, 2, 3].map(|l| (first_column as f32 + lane_x[l]) * scale);
            let mut covered = 0u32;
            for l in 0..4 {
                let mut inside = true;
                for e in 0..3 {
                    let side = rows_e[e][l] - (xs[l] - setup.e_ox[e]) * setup.e_sy[e];
                    let outside = if setup.e_closed[e] { side < 0.0 } else { side <= 0.0 };
                    if outside {
                        inside = false;
                        break;
                    }
                }
                if inside {
                    covered |= 1 << l;
                }
            }
            if covered == 0 {
                continue;
            }
            let w0 = [0, 1, 2, 3].map(|l| (row0[l] - (xs[l] - setup.p1.x) * setup.side0.y) * setup.inv_area);
            let w1 = [0, 1, 2, 3].map(|l| (row1[l] - (xs[l] - setup.p2.x) * setup.side1.y) * setup.inv_area);
            let w2 = [0, 1, 2, 3].map(|l| 1.0 - w0[l] - w1[l]);
            if let Some([h0, h1, h2]) = setup.heights {
                for l in 0..4 {
                    if w0[l] * h0 >= 1.0 && w1[l] * h1 >= 1.0 && w2[l] * h2 >= 1.0 {
                        covered &= !(1 << l);
                    }
                }
                if covered == 0 {
                    continue;
                }
            }
            let z = [0, 1, 2, 3]
                .map(|l| w0[l] * setup.depth[0] + w1[l] * setup.depth[1] + w2[l] * setup.depth[2] + setup.poly_bias);
            let base = row_base + (first_column - write.first_x) as usize;
            if early_z {
                for l in 0..4 {
                    if covered & (1 << l) != 0 && z[l] >= write.depth[base + slot_steps[l]] {
                        covered &= !(1 << l);
                    }
                }
            } else {
                for l in 0..4 {
                    if covered & (1 << l) != 0 && !stencil_and_depth_lane(ctx, write, base + slot_steps[l], z[l]) {
                        covered &= !(1 << l);
                    }
                }
            }
            if covered == 0 {
                continue;
            }
            let weights = if covered == 0b1111 {
                [(w0[0] + w0[3]) * 0.5, (w1[0] + w1[3]) * 0.5, (w2[0] + w2[3]) * 0.5]
            } else {
                let mut centre = Vec2::ZERO;
                let mut bits = covered;
                while bits != 0 {
                    let l = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    centre += Vec2::new(xs[l], ys[l]);
                }
                ctx.tri.barycentric(centre / covered.count_ones() as f32)
            };
            let Some(shaded) = ctx.shade(weights, (first_column / 2, py)) else {
                continue;
            };
            let mut bits = covered;
            while bits != 0 {
                let l = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let slot = base + slot_steps[l];
                apply_stencil_pass(ctx, write, slot);
                if ctx.writes_color {
                    let faded = apply_soft(ctx, write, slot, z[l], shaded);
                    write.color[slot] = blend_rgba_scalar(faded.color, write.color[slot], ctx.blend);
                    if let Some(lens) = ctx.lens {
                        write.focus[slot] = lens.cover(write.focus[slot], z[l], faded.cover);
                    }
                }
                written += write_depth_lane(ctx, write, slot, z[l]);
            }
        }
    }
    written
}

#[cfg(target_arch = "x86_64")]
mod simd_x86 {
    use std::arch::x86_64::*;

    use glam::Vec2;

    use super::{
        BlendKind, TileWrite, TriContext, TriSetup, apply_soft, apply_stencil_pass, stencil_and_depth_lane,
        write_depth_lane,
    };

    #[target_feature(enable = "sse4.1")]
    #[inline]
    fn blend_rgba_sse41(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        let behind = 1.0 - src[3];
        if blend == BlendKind::Normal && behind == 0.0 {
            return src;
        }
        // SAFETY: `src` and `below` each hold 4 contiguous f32 values.
        let (s, b) = unsafe { (_mm_loadu_ps(src.as_ptr()), _mm_loadu_ps(below.as_ptr())) };
        let out = match blend {
            BlendKind::Normal => _mm_add_ps(s, _mm_mul_ps(b, _mm_set1_ps(behind))),
            BlendKind::Additive => _mm_add_ps(s, _mm_mul_ps(b, _mm_setr_ps(1.0, 1.0, 1.0, behind))),
            BlendKind::Multiply => {
                let behind_v = _mm_set1_ps(behind);
                let rgb = _mm_mul_ps(b, _mm_add_ps(s, behind_v));
                let alpha = _mm_add_ps(s, _mm_mul_ps(b, behind_v));
                _mm_blend_ps::<0b1000>(rgb, alpha)
            }
        };
        let mut result = [0.0f32; 4];
        // SAFETY: `result` holds 4 contiguous f32 values.
        unsafe { _mm_storeu_ps(result.as_mut_ptr(), out) };
        result
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn blend_rgba_avx2(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        let behind = 1.0 - src[3];
        if blend == BlendKind::Normal && behind == 0.0 {
            return src;
        }
        // SAFETY: `src` and `below` each hold 4 contiguous f32 values.
        let (s, b) = unsafe { (_mm_loadu_ps(src.as_ptr()), _mm_loadu_ps(below.as_ptr())) };
        let out = match blend {
            BlendKind::Normal => _mm_add_ps(s, _mm_mul_ps(b, _mm_set1_ps(behind))),
            BlendKind::Additive => _mm_add_ps(s, _mm_mul_ps(b, _mm_setr_ps(1.0, 1.0, 1.0, behind))),
            BlendKind::Multiply => {
                let behind_v = _mm_set1_ps(behind);
                let rgb = _mm_mul_ps(b, _mm_add_ps(s, behind_v));
                let alpha = _mm_add_ps(s, _mm_mul_ps(b, behind_v));
                _mm_blend_ps::<0b1000>(rgb, alpha)
            }
        };
        let mut result = [0.0f32; 4];
        // SAFETY: `result` holds 4 contiguous f32 values.
        unsafe { _mm_storeu_ps(result.as_mut_ptr(), out) };
        result
    }

    #[cfg(test)]
    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn blend_rgba_sse41_entry(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        blend_rgba_sse41(src, below, blend)
    }

    #[cfg(test)]
    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn blend_rgba_avx2_entry(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        blend_rgba_avx2(src, below, blend)
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn max_depth_sse41(slice: &[f32]) -> f32 {
        let (chunks, rem) = slice.as_chunks::<4>();
        let mut acc = _mm_set1_ps(f32::MIN);
        for chunk in chunks {
            // SAFETY: `chunk` is a `&[f32; 4]`.
            acc = _mm_max_ps(acc, unsafe { _mm_loadu_ps(chunk.as_ptr()) });
        }
        let mut lanes = [0.0f32; 4];
        // SAFETY: `lanes` holds 4 contiguous f32 values.
        unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), acc) };
        let mut farthest = lanes[0].max(lanes[1]).max(lanes[2].max(lanes[3]));
        for &at in rem {
            farthest = farthest.max(at);
        }
        farthest
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn max_depth_avx2(slice: &[f32]) -> f32 {
        let (chunks, rem) = slice.as_chunks::<8>();
        let mut acc = _mm256_set1_ps(f32::MIN);
        for chunk in chunks {
            // SAFETY: `chunk` is a `&[f32; 8]`.
            acc = _mm256_max_ps(acc, unsafe { _mm256_loadu_ps(chunk.as_ptr()) });
        }
        let lo = _mm256_castps256_ps128(acc);
        let hi = _mm256_extractf128_ps::<1>(acc);
        let max4 = _mm_max_ps(lo, hi);
        let mut lanes = [0.0f32; 4];
        // SAFETY: `lanes` holds 4 contiguous f32 values.
        unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), max4) };
        let mut farthest = lanes[0].max(lanes[1]).max(lanes[2].max(lanes[3]));
        for &at in rem {
            farthest = farthest.max(at);
        }
        farthest
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn raster_tri_1x_sse41(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        write: &mut TileWrite,
    ) -> usize {
        let [x0, y0, x1, y1] = bounds;
        let zero = _mm_setzero_ps();
        let one = _mm_set1_ps(1.0);
        let lane_off = _mm_setr_ps(0.5, 1.5, 2.5, 3.5);
        let ox = [_mm_set1_ps(setup.e_ox[0]), _mm_set1_ps(setup.e_ox[1]), _mm_set1_ps(setup.e_ox[2])];
        let sy = [_mm_set1_ps(setup.e_sy[0]), _mm_set1_ps(setup.e_sy[1]), _mm_set1_ps(setup.e_sy[2])];
        let p1x = _mm_set1_ps(setup.p1.x);
        let p2x = _mm_set1_ps(setup.p2.x);
        let s0y = _mm_set1_ps(setup.side0.y);
        let s1y = _mm_set1_ps(setup.side1.y);
        let inv_area = _mm_set1_ps(setup.inv_area);
        let d0 = _mm_set1_ps(setup.depth[0]);
        let d1 = _mm_set1_ps(setup.depth[1]);
        let d2 = _mm_set1_ps(setup.depth[2]);
        let poly_bias = _mm_set1_ps(setup.poly_bias);
        let heights = setup.heights.map(|[h0, h1, h2]| [_mm_set1_ps(h0), _mm_set1_ps(h1), _mm_set1_ps(h2)]);
        let early_z = ctx.depth_test && ctx.stencil.is_none();
        let mut written = 0usize;
        for py in y0..y1 {
            let y = py as f32 + 0.5;
            let row_e = [
                _mm_set1_ps((y - setup.e_oy[0]) * setup.e_sx[0]),
                _mm_set1_ps((y - setup.e_oy[1]) * setup.e_sx[1]),
                _mm_set1_ps((y - setup.e_oy[2]) * setup.e_sx[2]),
            ];
            let row_w0 = _mm_set1_ps((y - setup.p1.y) * setup.side0.x);
            let row_w1 = _mm_set1_ps((y - setup.p2.y) * setup.side1.x);
            let row_base = (py - write.first_y) as usize * write.stride;
            let mut px = x0;
            while px < x1 {
                let rem = (x1 - px).min(4);
                let valid = (1u32 << rem) - 1;
                let xs = _mm_add_ps(_mm_set1_ps(px as f32), lane_off);
                let e0 = _mm_sub_ps(row_e[0], _mm_mul_ps(_mm_sub_ps(xs, ox[0]), sy[0]));
                let e1 = _mm_sub_ps(row_e[1], _mm_mul_ps(_mm_sub_ps(xs, ox[1]), sy[1]));
                let e2 = _mm_sub_ps(row_e[2], _mm_mul_ps(_mm_sub_ps(xs, ox[2]), sy[2]));
                let m0 = if setup.e_closed[0] { _mm_cmpge_ps(e0, zero) } else { _mm_cmpgt_ps(e0, zero) };
                let m1 = if setup.e_closed[1] { _mm_cmpge_ps(e1, zero) } else { _mm_cmpgt_ps(e1, zero) };
                let m2 = if setup.e_closed[2] { _mm_cmpge_ps(e2, zero) } else { _mm_cmpgt_ps(e2, zero) };
                let mut covered = valid & (_mm_movemask_ps(_mm_and_ps(_mm_and_ps(m0, m1), m2)) as u32);
                if covered == 0 {
                    px += 4;
                    continue;
                }
                let w0 = _mm_mul_ps(_mm_sub_ps(row_w0, _mm_mul_ps(_mm_sub_ps(xs, p1x), s0y)), inv_area);
                let w1 = _mm_mul_ps(_mm_sub_ps(row_w1, _mm_mul_ps(_mm_sub_ps(xs, p2x), s1y)), inv_area);
                let w2 = _mm_sub_ps(_mm_sub_ps(one, w0), w1);
                if let Some([h0, h1, h2]) = heights {
                    let inner = _mm_and_ps(
                        _mm_and_ps(_mm_cmpge_ps(_mm_mul_ps(w0, h0), one), _mm_cmpge_ps(_mm_mul_ps(w1, h1), one)),
                        _mm_cmpge_ps(_mm_mul_ps(w2, h2), one),
                    );
                    covered &= !(_mm_movemask_ps(inner) as u32);
                    if covered == 0 {
                        px += 4;
                        continue;
                    }
                }
                let z = _mm_add_ps(
                    _mm_add_ps(_mm_add_ps(_mm_mul_ps(w0, d0), _mm_mul_ps(w1, d1)), _mm_mul_ps(w2, d2)),
                    poly_bias,
                );
                let col_base = row_base + (px - write.first_x) as usize;
                if early_z {
                    let cur = if rem == 4 {
                        // SAFETY: `rem == 4` and `px + 4 <= x1 <= tile.x + tile.width` keeps 4 floats in `write.depth`.
                        unsafe { _mm_loadu_ps(write.depth.as_ptr().add(col_base)) }
                    } else {
                        let mut tail = [f32::NEG_INFINITY; 4];
                        tail[..rem as usize].copy_from_slice(&write.depth[col_base..col_base + rem as usize]);
                        // SAFETY: `tail` holds 4 contiguous f32 values.
                        unsafe { _mm_loadu_ps(tail.as_ptr()) }
                    };
                    covered &= _mm_movemask_ps(_mm_cmplt_ps(z, cur)) as u32;
                    if covered == 0 {
                        px += 4;
                        continue;
                    }
                }
                let (mut w0_a, mut w1_a, mut w2_a, mut z_a) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                // SAFETY: each destination array holds 4 contiguous f32 values.
                unsafe {
                    _mm_storeu_ps(w0_a.as_mut_ptr(), w0);
                    _mm_storeu_ps(w1_a.as_mut_ptr(), w1);
                    _mm_storeu_ps(w2_a.as_mut_ptr(), w2);
                    _mm_storeu_ps(z_a.as_mut_ptr(), z);
                }
                let mut bits = covered;
                while bits != 0 {
                    let lane = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = col_base + lane;
                    if !early_z && !stencil_and_depth_lane(ctx, write, slot, z_a[lane]) {
                        continue;
                    }
                    let Some(shaded) = ctx.shade([w0_a[lane], w1_a[lane], w2_a[lane]], (px + lane as u32, py)) else {
                        continue;
                    };
                    apply_stencil_pass(ctx, write, slot);
                    if ctx.writes_color {
                        let faded = apply_soft(ctx, write, slot, z_a[lane], shaded);
                        write.color[slot] = blend_rgba_sse41(faded.color, write.color[slot], ctx.blend);
                        if let Some(lens) = ctx.lens {
                            write.focus[slot] = lens.cover(write.focus[slot], z_a[lane], faded.cover);
                        }
                    }
                    written += write_depth_lane(ctx, write, slot, z_a[lane]);
                }
                px += 4;
            }
        }
        written
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn raster_tri_1x_avx2(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        write: &mut TileWrite,
    ) -> usize {
        let [x0, y0, x1, y1] = bounds;
        let zero = _mm256_setzero_ps();
        let one = _mm256_set1_ps(1.0);
        let lane_off = _mm256_setr_ps(0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5);
        let ox = [_mm256_set1_ps(setup.e_ox[0]), _mm256_set1_ps(setup.e_ox[1]), _mm256_set1_ps(setup.e_ox[2])];
        let sy = [_mm256_set1_ps(setup.e_sy[0]), _mm256_set1_ps(setup.e_sy[1]), _mm256_set1_ps(setup.e_sy[2])];
        let p1x = _mm256_set1_ps(setup.p1.x);
        let p2x = _mm256_set1_ps(setup.p2.x);
        let s0y = _mm256_set1_ps(setup.side0.y);
        let s1y = _mm256_set1_ps(setup.side1.y);
        let inv_area = _mm256_set1_ps(setup.inv_area);
        let d0 = _mm256_set1_ps(setup.depth[0]);
        let d1 = _mm256_set1_ps(setup.depth[1]);
        let d2 = _mm256_set1_ps(setup.depth[2]);
        let poly_bias = _mm256_set1_ps(setup.poly_bias);
        let heights = setup.heights.map(|[h0, h1, h2]| [_mm256_set1_ps(h0), _mm256_set1_ps(h1), _mm256_set1_ps(h2)]);
        let early_z = ctx.depth_test && ctx.stencil.is_none();
        let mut written = 0usize;
        for py in y0..y1 {
            let y = py as f32 + 0.5;
            let row_e = [
                _mm256_set1_ps((y - setup.e_oy[0]) * setup.e_sx[0]),
                _mm256_set1_ps((y - setup.e_oy[1]) * setup.e_sx[1]),
                _mm256_set1_ps((y - setup.e_oy[2]) * setup.e_sx[2]),
            ];
            let row_w0 = _mm256_set1_ps((y - setup.p1.y) * setup.side0.x);
            let row_w1 = _mm256_set1_ps((y - setup.p2.y) * setup.side1.x);
            let row_base = (py - write.first_y) as usize * write.stride;
            let mut px = x0;
            while px < x1 {
                let rem = (x1 - px).min(8);
                let valid = (1u32 << rem) - 1;
                let xs = _mm256_add_ps(_mm256_set1_ps(px as f32), lane_off);
                let e0 = _mm256_sub_ps(row_e[0], _mm256_mul_ps(_mm256_sub_ps(xs, ox[0]), sy[0]));
                let e1 = _mm256_sub_ps(row_e[1], _mm256_mul_ps(_mm256_sub_ps(xs, ox[1]), sy[1]));
                let e2 = _mm256_sub_ps(row_e[2], _mm256_mul_ps(_mm256_sub_ps(xs, ox[2]), sy[2]));
                let m0 = if setup.e_closed[0] {
                    _mm256_cmp_ps::<_CMP_GE_OQ>(e0, zero)
                } else {
                    _mm256_cmp_ps::<_CMP_GT_OQ>(e0, zero)
                };
                let m1 = if setup.e_closed[1] {
                    _mm256_cmp_ps::<_CMP_GE_OQ>(e1, zero)
                } else {
                    _mm256_cmp_ps::<_CMP_GT_OQ>(e1, zero)
                };
                let m2 = if setup.e_closed[2] {
                    _mm256_cmp_ps::<_CMP_GE_OQ>(e2, zero)
                } else {
                    _mm256_cmp_ps::<_CMP_GT_OQ>(e2, zero)
                };
                let mut covered = valid & (_mm256_movemask_ps(_mm256_and_ps(_mm256_and_ps(m0, m1), m2)) as u32);
                if covered == 0 {
                    px += 8;
                    continue;
                }
                let w0 = _mm256_mul_ps(_mm256_sub_ps(row_w0, _mm256_mul_ps(_mm256_sub_ps(xs, p1x), s0y)), inv_area);
                let w1 = _mm256_mul_ps(_mm256_sub_ps(row_w1, _mm256_mul_ps(_mm256_sub_ps(xs, p2x), s1y)), inv_area);
                let w2 = _mm256_sub_ps(_mm256_sub_ps(one, w0), w1);
                if let Some([h0, h1, h2]) = heights {
                    let inner = _mm256_and_ps(
                        _mm256_and_ps(
                            _mm256_cmp_ps::<_CMP_GE_OQ>(_mm256_mul_ps(w0, h0), one),
                            _mm256_cmp_ps::<_CMP_GE_OQ>(_mm256_mul_ps(w1, h1), one),
                        ),
                        _mm256_cmp_ps::<_CMP_GE_OQ>(_mm256_mul_ps(w2, h2), one),
                    );
                    covered &= !(_mm256_movemask_ps(inner) as u32);
                    if covered == 0 {
                        px += 8;
                        continue;
                    }
                }
                let z = _mm256_add_ps(
                    _mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(w0, d0), _mm256_mul_ps(w1, d1)), _mm256_mul_ps(w2, d2)),
                    poly_bias,
                );
                let col_base = row_base + (px - write.first_x) as usize;
                if early_z {
                    let cur = if rem == 8 {
                        // SAFETY: `rem == 8` and `px + 8 <= x1 <= tile.x + tile.width` keeps 8 floats in `write.depth`.
                        unsafe { _mm256_loadu_ps(write.depth.as_ptr().add(col_base)) }
                    } else {
                        let mut tail = [f32::NEG_INFINITY; 8];
                        tail[..rem as usize].copy_from_slice(&write.depth[col_base..col_base + rem as usize]);
                        // SAFETY: `tail` holds 8 contiguous f32 values.
                        unsafe { _mm256_loadu_ps(tail.as_ptr()) }
                    };
                    covered &= _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_LT_OQ>(z, cur)) as u32;
                    if covered == 0 {
                        px += 8;
                        continue;
                    }
                }
                let (mut w0_a, mut w1_a, mut w2_a, mut z_a) = ([0.0f32; 8], [0.0f32; 8], [0.0f32; 8], [0.0f32; 8]);
                // SAFETY: each destination array holds 8 contiguous f32 values.
                unsafe {
                    _mm256_storeu_ps(w0_a.as_mut_ptr(), w0);
                    _mm256_storeu_ps(w1_a.as_mut_ptr(), w1);
                    _mm256_storeu_ps(w2_a.as_mut_ptr(), w2);
                    _mm256_storeu_ps(z_a.as_mut_ptr(), z);
                }
                let mut bits = covered;
                while bits != 0 {
                    let lane = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = col_base + lane;
                    if !early_z && !stencil_and_depth_lane(ctx, write, slot, z_a[lane]) {
                        continue;
                    }
                    let Some(shaded) = ctx.shade([w0_a[lane], w1_a[lane], w2_a[lane]], (px + lane as u32, py)) else {
                        continue;
                    };
                    apply_stencil_pass(ctx, write, slot);
                    if ctx.writes_color {
                        let faded = apply_soft(ctx, write, slot, z_a[lane], shaded);
                        write.color[slot] = blend_rgba_avx2(faded.color, write.color[slot], ctx.blend);
                        if let Some(lens) = ctx.lens {
                            write.focus[slot] = lens.cover(write.focus[slot], z_a[lane], faded.cover);
                        }
                    }
                    written += write_depth_lane(ctx, write, slot, z_a[lane]);
                }
                px += 8;
            }
        }
        written
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn raster_tri_msaa_sse41(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        samples: u32,
        write: &mut TileWrite,
    ) -> usize {
        raster_tri_msaa_128(ctx, setup, bounds, samples, write)
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn raster_tri_msaa_avx2(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        samples: u32,
        write: &mut TileWrite,
    ) -> usize {
        raster_tri_msaa_128(ctx, setup, bounds, samples, write)
    }

    #[target_feature(enable = "sse4.1")]
    #[inline]
    fn raster_tri_msaa_128(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        samples: u32,
        write: &mut TileWrite,
    ) -> usize {
        let [x0, y0, x1, y1] = bounds;
        let cells = samples / 2;
        let scale_v = _mm_set1_ps(1.0 / samples as f32);
        let lane_x = _mm_setr_ps(0.5, 1.5, 0.5, 1.5);
        let lane_y = _mm_setr_ps(0.5, 0.5, 1.5, 1.5);
        let zero = _mm_setzero_ps();
        let one = _mm_set1_ps(1.0);
        let ox = [_mm_set1_ps(setup.e_ox[0]), _mm_set1_ps(setup.e_ox[1]), _mm_set1_ps(setup.e_ox[2])];
        let oy = [_mm_set1_ps(setup.e_oy[0]), _mm_set1_ps(setup.e_oy[1]), _mm_set1_ps(setup.e_oy[2])];
        let sx = [_mm_set1_ps(setup.e_sx[0]), _mm_set1_ps(setup.e_sx[1]), _mm_set1_ps(setup.e_sx[2])];
        let sy = [_mm_set1_ps(setup.e_sy[0]), _mm_set1_ps(setup.e_sy[1]), _mm_set1_ps(setup.e_sy[2])];
        let p1x = _mm_set1_ps(setup.p1.x);
        let p1y = _mm_set1_ps(setup.p1.y);
        let p2x = _mm_set1_ps(setup.p2.x);
        let p2y = _mm_set1_ps(setup.p2.y);
        let s0x = _mm_set1_ps(setup.side0.x);
        let s0y = _mm_set1_ps(setup.side0.y);
        let s1x = _mm_set1_ps(setup.side1.x);
        let s1y = _mm_set1_ps(setup.side1.y);
        let inv_area = _mm_set1_ps(setup.inv_area);
        let d0 = _mm_set1_ps(setup.depth[0]);
        let d1 = _mm_set1_ps(setup.depth[1]);
        let d2 = _mm_set1_ps(setup.depth[2]);
        let poly_bias = _mm_set1_ps(setup.poly_bias);
        let heights = setup.heights.map(|[h0, h1, h2]| [_mm_set1_ps(h0), _mm_set1_ps(h1), _mm_set1_ps(h2)]);
        let slot_steps = [0, 1, write.stride, write.stride + 1];
        let early_z = ctx.depth_test && ctx.stencil.is_none();
        let mut written = 0usize;
        for cy in y0 * cells..y1 * cells {
            let first_row = cy * 2;
            let ys = _mm_mul_ps(_mm_add_ps(_mm_set1_ps(first_row as f32), lane_y), scale_v);
            let rows_e = [
                _mm_mul_ps(_mm_sub_ps(ys, oy[0]), sx[0]),
                _mm_mul_ps(_mm_sub_ps(ys, oy[1]), sx[1]),
                _mm_mul_ps(_mm_sub_ps(ys, oy[2]), sx[2]),
            ];
            let row0 = _mm_mul_ps(_mm_sub_ps(ys, p1y), s0x);
            let row1 = _mm_mul_ps(_mm_sub_ps(ys, p2y), s1x);
            let mut ys_a = [0.0f32; 4];
            // SAFETY: `ys_a` holds 4 contiguous f32 values.
            unsafe { _mm_storeu_ps(ys_a.as_mut_ptr(), ys) };
            let row_base = (first_row - write.first_y) as usize * write.stride;
            let py = first_row / 2;
            for cx in x0 * cells..x1 * cells {
                let first_column = cx * 2;
                let xs = _mm_mul_ps(_mm_add_ps(_mm_set1_ps(first_column as f32), lane_x), scale_v);
                let e0 = _mm_sub_ps(rows_e[0], _mm_mul_ps(_mm_sub_ps(xs, ox[0]), sy[0]));
                let e1 = _mm_sub_ps(rows_e[1], _mm_mul_ps(_mm_sub_ps(xs, ox[1]), sy[1]));
                let e2 = _mm_sub_ps(rows_e[2], _mm_mul_ps(_mm_sub_ps(xs, ox[2]), sy[2]));
                let m0 = if setup.e_closed[0] { _mm_cmpge_ps(e0, zero) } else { _mm_cmpgt_ps(e0, zero) };
                let m1 = if setup.e_closed[1] { _mm_cmpge_ps(e1, zero) } else { _mm_cmpgt_ps(e1, zero) };
                let m2 = if setup.e_closed[2] { _mm_cmpge_ps(e2, zero) } else { _mm_cmpgt_ps(e2, zero) };
                let mut covered = _mm_movemask_ps(_mm_and_ps(_mm_and_ps(m0, m1), m2)) as u32;
                if covered == 0 {
                    continue;
                }
                let w0 = _mm_mul_ps(_mm_sub_ps(row0, _mm_mul_ps(_mm_sub_ps(xs, p1x), s0y)), inv_area);
                let w1 = _mm_mul_ps(_mm_sub_ps(row1, _mm_mul_ps(_mm_sub_ps(xs, p2x), s1y)), inv_area);
                let w2 = _mm_sub_ps(_mm_sub_ps(one, w0), w1);
                if let Some([h0, h1, h2]) = heights {
                    let inner = _mm_and_ps(
                        _mm_and_ps(_mm_cmpge_ps(_mm_mul_ps(w0, h0), one), _mm_cmpge_ps(_mm_mul_ps(w1, h1), one)),
                        _mm_cmpge_ps(_mm_mul_ps(w2, h2), one),
                    );
                    covered &= !(_mm_movemask_ps(inner) as u32);
                    if covered == 0 {
                        continue;
                    }
                }
                let z = _mm_add_ps(
                    _mm_add_ps(_mm_add_ps(_mm_mul_ps(w0, d0), _mm_mul_ps(w1, d1)), _mm_mul_ps(w2, d2)),
                    poly_bias,
                );
                let base = row_base + (first_column - write.first_x) as usize;
                let mut z_a = [0.0f32; 4];
                if early_z {
                    let cur = _mm_setr_ps(
                        write.depth[base],
                        write.depth[base + 1],
                        write.depth[base + write.stride],
                        write.depth[base + write.stride + 1],
                    );
                    covered &= _mm_movemask_ps(_mm_cmplt_ps(z, cur)) as u32;
                    if covered == 0 {
                        continue;
                    }
                    // SAFETY: `z_a` holds 4 contiguous f32 values.
                    unsafe { _mm_storeu_ps(z_a.as_mut_ptr(), z) };
                } else {
                    // SAFETY: `z_a` holds 4 contiguous f32 values.
                    unsafe { _mm_storeu_ps(z_a.as_mut_ptr(), z) };
                    for l in 0..4 {
                        if covered & (1 << l) != 0 && !stencil_and_depth_lane(ctx, write, base + slot_steps[l], z_a[l])
                        {
                            covered &= !(1 << l);
                        }
                    }
                    if covered == 0 {
                        continue;
                    }
                }
                let weights = if covered == 0b1111 {
                    let (mut w0_a, mut w1_a, mut w2_a) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                    // SAFETY: each destination array holds 4 contiguous f32 values.
                    unsafe {
                        _mm_storeu_ps(w0_a.as_mut_ptr(), w0);
                        _mm_storeu_ps(w1_a.as_mut_ptr(), w1);
                        _mm_storeu_ps(w2_a.as_mut_ptr(), w2);
                    }
                    [(w0_a[0] + w0_a[3]) * 0.5, (w1_a[0] + w1_a[3]) * 0.5, (w2_a[0] + w2_a[3]) * 0.5]
                } else {
                    let mut xs_a = [0.0f32; 4];
                    // SAFETY: `xs_a` holds 4 contiguous f32 values.
                    unsafe { _mm_storeu_ps(xs_a.as_mut_ptr(), xs) };
                    let mut centre = Vec2::ZERO;
                    let mut bits = covered;
                    while bits != 0 {
                        let l = bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        centre += Vec2::new(xs_a[l], ys_a[l]);
                    }
                    ctx.tri.barycentric(centre / covered.count_ones() as f32)
                };
                let Some(shaded) = ctx.shade(weights, (first_column / 2, py)) else {
                    continue;
                };
                let mut bits = covered;
                while bits != 0 {
                    let l = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = base + slot_steps[l];
                    apply_stencil_pass(ctx, write, slot);
                    if ctx.writes_color {
                        let faded = apply_soft(ctx, write, slot, z_a[l], shaded);
                        write.color[slot] = blend_rgba_sse41(faded.color, write.color[slot], ctx.blend);
                        if let Some(lens) = ctx.lens {
                            write.focus[slot] = lens.cover(write.focus[slot], z_a[l], faded.cover);
                        }
                    }
                    written += write_depth_lane(ctx, write, slot, z_a[l]);
                }
            }
        }
        written
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd_neon {
    use std::arch::aarch64::*;

    use glam::Vec2;

    use super::{
        BlendKind, TileWrite, TriContext, TriSetup, apply_soft, apply_stencil_pass, stencil_and_depth_lane,
        write_depth_lane,
    };

    #[target_feature(enable = "neon")]
    #[inline]
    fn mask4(mask: uint32x4_t, weights: uint32x4_t) -> u32 {
        vaddvq_u32(vandq_u32(mask, weights))
    }

    #[target_feature(enable = "neon")]
    #[inline]
    fn blend_rgba_neon(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        let behind = 1.0 - src[3];
        if blend == BlendKind::Normal && behind == 0.0 {
            return src;
        }
        // SAFETY: `src` and `below` each hold 4 contiguous f32 values.
        let (s, b) = unsafe { (vld1q_f32(src.as_ptr()), vld1q_f32(below.as_ptr())) };
        let out = match blend {
            BlendKind::Normal => vaddq_f32(s, vmulq_f32(b, vdupq_n_f32(behind))),
            BlendKind::Additive => {
                let scale = [1.0f32, 1.0, 1.0, behind];
                // SAFETY: `scale` holds 4 contiguous f32 values.
                let scale_v = unsafe { vld1q_f32(scale.as_ptr()) };
                vaddq_f32(s, vmulq_f32(b, scale_v))
            }
            BlendKind::Multiply => {
                let rgb = vmulq_f32(b, vaddq_f32(s, vdupq_n_f32(behind)));
                vsetq_lane_f32::<3>(src[3] + below[3] * behind, rgb)
            }
        };
        let mut result = [0.0f32; 4];
        // SAFETY: `result` holds 4 contiguous f32 values.
        unsafe { vst1q_f32(result.as_mut_ptr(), out) };
        result
    }

    #[cfg(test)]
    #[target_feature(enable = "neon")]
    pub(super) unsafe fn blend_rgba_neon_entry(src: [f32; 4], below: [f32; 4], blend: BlendKind) -> [f32; 4] {
        blend_rgba_neon(src, below, blend)
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn max_depth_neon(slice: &[f32]) -> f32 {
        let (chunks, rem) = slice.as_chunks::<4>();
        let mut acc = vdupq_n_f32(f32::MIN);
        for chunk in chunks {
            // SAFETY: `chunk` is a `&[f32; 4]`.
            acc = vmaxq_f32(acc, unsafe { vld1q_f32(chunk.as_ptr()) });
        }
        let mut farthest = vmaxvq_f32(acc);
        for &at in rem {
            farthest = farthest.max(at);
        }
        farthest
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn raster_tri_1x_neon(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        write: &mut TileWrite,
    ) -> usize {
        let [x0, y0, x1, y1] = bounds;
        let zero = vdupq_n_f32(0.0);
        let one = vdupq_n_f32(1.0);
        let lane_off_arr = [0.5f32, 1.5, 2.5, 3.5];
        let bit_weights_arr = [1u32, 2, 4, 8];
        // SAFETY: both stack arrays hold 4 contiguous elements.
        let (lane_off, bit_weights) =
            unsafe { (vld1q_f32(lane_off_arr.as_ptr()), vld1q_u32(bit_weights_arr.as_ptr())) };
        let ox = [vdupq_n_f32(setup.e_ox[0]), vdupq_n_f32(setup.e_ox[1]), vdupq_n_f32(setup.e_ox[2])];
        let sy = [vdupq_n_f32(setup.e_sy[0]), vdupq_n_f32(setup.e_sy[1]), vdupq_n_f32(setup.e_sy[2])];
        let p1x = vdupq_n_f32(setup.p1.x);
        let p2x = vdupq_n_f32(setup.p2.x);
        let s0y = vdupq_n_f32(setup.side0.y);
        let s1y = vdupq_n_f32(setup.side1.y);
        let inv_area = vdupq_n_f32(setup.inv_area);
        let d0 = vdupq_n_f32(setup.depth[0]);
        let d1 = vdupq_n_f32(setup.depth[1]);
        let d2 = vdupq_n_f32(setup.depth[2]);
        let poly_bias = vdupq_n_f32(setup.poly_bias);
        let heights = setup.heights.map(|[h0, h1, h2]| [vdupq_n_f32(h0), vdupq_n_f32(h1), vdupq_n_f32(h2)]);
        let early_z = ctx.depth_test && ctx.stencil.is_none();
        let mut written = 0usize;
        for py in y0..y1 {
            let y = py as f32 + 0.5;
            let row_e = [
                vdupq_n_f32((y - setup.e_oy[0]) * setup.e_sx[0]),
                vdupq_n_f32((y - setup.e_oy[1]) * setup.e_sx[1]),
                vdupq_n_f32((y - setup.e_oy[2]) * setup.e_sx[2]),
            ];
            let row_w0 = vdupq_n_f32((y - setup.p1.y) * setup.side0.x);
            let row_w1 = vdupq_n_f32((y - setup.p2.y) * setup.side1.x);
            let row_base = (py - write.first_y) as usize * write.stride;
            let mut px = x0;
            while px < x1 {
                let rem = (x1 - px).min(4);
                let valid = (1u32 << rem) - 1;
                let xs = vaddq_f32(vdupq_n_f32(px as f32), lane_off);
                let e0 = vsubq_f32(row_e[0], vmulq_f32(vsubq_f32(xs, ox[0]), sy[0]));
                let e1 = vsubq_f32(row_e[1], vmulq_f32(vsubq_f32(xs, ox[1]), sy[1]));
                let e2 = vsubq_f32(row_e[2], vmulq_f32(vsubq_f32(xs, ox[2]), sy[2]));
                let m0 = if setup.e_closed[0] { vcgeq_f32(e0, zero) } else { vcgtq_f32(e0, zero) };
                let m1 = if setup.e_closed[1] { vcgeq_f32(e1, zero) } else { vcgtq_f32(e1, zero) };
                let m2 = if setup.e_closed[2] { vcgeq_f32(e2, zero) } else { vcgtq_f32(e2, zero) };
                let mut covered = valid & mask4(vandq_u32(vandq_u32(m0, m1), m2), bit_weights);
                if covered == 0 {
                    px += 4;
                    continue;
                }
                let w0 = vmulq_f32(vsubq_f32(row_w0, vmulq_f32(vsubq_f32(xs, p1x), s0y)), inv_area);
                let w1 = vmulq_f32(vsubq_f32(row_w1, vmulq_f32(vsubq_f32(xs, p2x), s1y)), inv_area);
                let w2 = vsubq_f32(vsubq_f32(one, w0), w1);
                if let Some([h0, h1, h2]) = heights {
                    let inner = vandq_u32(
                        vandq_u32(vcgeq_f32(vmulq_f32(w0, h0), one), vcgeq_f32(vmulq_f32(w1, h1), one)),
                        vcgeq_f32(vmulq_f32(w2, h2), one),
                    );
                    covered &= !mask4(inner, bit_weights);
                    if covered == 0 {
                        px += 4;
                        continue;
                    }
                }
                let z =
                    vaddq_f32(vaddq_f32(vaddq_f32(vmulq_f32(w0, d0), vmulq_f32(w1, d1)), vmulq_f32(w2, d2)), poly_bias);
                let col_base = row_base + (px - write.first_x) as usize;
                if early_z {
                    let cur = if rem == 4 {
                        // SAFETY: `rem == 4` and `px + 4 <= x1 <= tile.x + tile.width` keeps 4 floats in `write.depth`.
                        unsafe { vld1q_f32(write.depth.as_ptr().add(col_base)) }
                    } else {
                        let mut tail = [f32::NEG_INFINITY; 4];
                        tail[..rem as usize].copy_from_slice(&write.depth[col_base..col_base + rem as usize]);
                        // SAFETY: `tail` holds 4 contiguous f32 values.
                        unsafe { vld1q_f32(tail.as_ptr()) }
                    };
                    covered &= mask4(vcltq_f32(z, cur), bit_weights);
                    if covered == 0 {
                        px += 4;
                        continue;
                    }
                }
                let (mut w0_a, mut w1_a, mut w2_a, mut z_a) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                // SAFETY: each destination array holds 4 contiguous f32 values.
                unsafe {
                    vst1q_f32(w0_a.as_mut_ptr(), w0);
                    vst1q_f32(w1_a.as_mut_ptr(), w1);
                    vst1q_f32(w2_a.as_mut_ptr(), w2);
                    vst1q_f32(z_a.as_mut_ptr(), z);
                }
                let mut bits = covered;
                while bits != 0 {
                    let lane = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = col_base + lane;
                    if !early_z && !stencil_and_depth_lane(ctx, write, slot, z_a[lane]) {
                        continue;
                    }
                    let Some(shaded) = ctx.shade([w0_a[lane], w1_a[lane], w2_a[lane]], (px + lane as u32, py)) else {
                        continue;
                    };
                    apply_stencil_pass(ctx, write, slot);
                    if ctx.writes_color {
                        let faded = apply_soft(ctx, write, slot, z_a[lane], shaded);
                        write.color[slot] = blend_rgba_neon(faded.color, write.color[slot], ctx.blend);
                        if let Some(lens) = ctx.lens {
                            write.focus[slot] = lens.cover(write.focus[slot], z_a[lane], faded.cover);
                        }
                    }
                    written += write_depth_lane(ctx, write, slot, z_a[lane]);
                }
                px += 4;
            }
        }
        written
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn raster_tri_msaa_neon(
        ctx: &mut TriContext,
        setup: &TriSetup,
        bounds: [u32; 4],
        samples: u32,
        write: &mut TileWrite,
    ) -> usize {
        let [x0, y0, x1, y1] = bounds;
        let cells = samples / 2;
        let scale_v = vdupq_n_f32(1.0 / samples as f32);
        let lane_x_arr = [0.5f32, 1.5, 0.5, 1.5];
        let lane_y_arr = [0.5f32, 0.5, 1.5, 1.5];
        let bit_weights_arr = [1u32, 2, 4, 8];
        // SAFETY: all three stack arrays hold 4 contiguous elements.
        let (lane_x, lane_y, bit_weights) = unsafe {
            (vld1q_f32(lane_x_arr.as_ptr()), vld1q_f32(lane_y_arr.as_ptr()), vld1q_u32(bit_weights_arr.as_ptr()))
        };
        let zero = vdupq_n_f32(0.0);
        let one = vdupq_n_f32(1.0);
        let ox = [vdupq_n_f32(setup.e_ox[0]), vdupq_n_f32(setup.e_ox[1]), vdupq_n_f32(setup.e_ox[2])];
        let oy = [vdupq_n_f32(setup.e_oy[0]), vdupq_n_f32(setup.e_oy[1]), vdupq_n_f32(setup.e_oy[2])];
        let sx = [vdupq_n_f32(setup.e_sx[0]), vdupq_n_f32(setup.e_sx[1]), vdupq_n_f32(setup.e_sx[2])];
        let sy = [vdupq_n_f32(setup.e_sy[0]), vdupq_n_f32(setup.e_sy[1]), vdupq_n_f32(setup.e_sy[2])];
        let p1x = vdupq_n_f32(setup.p1.x);
        let p1y = vdupq_n_f32(setup.p1.y);
        let p2x = vdupq_n_f32(setup.p2.x);
        let p2y = vdupq_n_f32(setup.p2.y);
        let s0x = vdupq_n_f32(setup.side0.x);
        let s0y = vdupq_n_f32(setup.side0.y);
        let s1x = vdupq_n_f32(setup.side1.x);
        let s1y = vdupq_n_f32(setup.side1.y);
        let inv_area = vdupq_n_f32(setup.inv_area);
        let d0 = vdupq_n_f32(setup.depth[0]);
        let d1 = vdupq_n_f32(setup.depth[1]);
        let d2 = vdupq_n_f32(setup.depth[2]);
        let poly_bias = vdupq_n_f32(setup.poly_bias);
        let heights = setup.heights.map(|[h0, h1, h2]| [vdupq_n_f32(h0), vdupq_n_f32(h1), vdupq_n_f32(h2)]);
        let slot_steps = [0, 1, write.stride, write.stride + 1];
        let early_z = ctx.depth_test && ctx.stencil.is_none();
        let mut written = 0usize;
        for cy in y0 * cells..y1 * cells {
            let first_row = cy * 2;
            let ys = vmulq_f32(vaddq_f32(vdupq_n_f32(first_row as f32), lane_y), scale_v);
            let rows_e = [
                vmulq_f32(vsubq_f32(ys, oy[0]), sx[0]),
                vmulq_f32(vsubq_f32(ys, oy[1]), sx[1]),
                vmulq_f32(vsubq_f32(ys, oy[2]), sx[2]),
            ];
            let row0 = vmulq_f32(vsubq_f32(ys, p1y), s0x);
            let row1 = vmulq_f32(vsubq_f32(ys, p2y), s1x);
            let mut ys_a = [0.0f32; 4];
            // SAFETY: `ys_a` holds 4 contiguous f32 values.
            unsafe { vst1q_f32(ys_a.as_mut_ptr(), ys) };
            let row_base = (first_row - write.first_y) as usize * write.stride;
            let py = first_row / 2;
            for cx in x0 * cells..x1 * cells {
                let first_column = cx * 2;
                let xs = vmulq_f32(vaddq_f32(vdupq_n_f32(first_column as f32), lane_x), scale_v);
                let e0 = vsubq_f32(rows_e[0], vmulq_f32(vsubq_f32(xs, ox[0]), sy[0]));
                let e1 = vsubq_f32(rows_e[1], vmulq_f32(vsubq_f32(xs, ox[1]), sy[1]));
                let e2 = vsubq_f32(rows_e[2], vmulq_f32(vsubq_f32(xs, ox[2]), sy[2]));
                let m0 = if setup.e_closed[0] { vcgeq_f32(e0, zero) } else { vcgtq_f32(e0, zero) };
                let m1 = if setup.e_closed[1] { vcgeq_f32(e1, zero) } else { vcgtq_f32(e1, zero) };
                let m2 = if setup.e_closed[2] { vcgeq_f32(e2, zero) } else { vcgtq_f32(e2, zero) };
                let mut covered = mask4(vandq_u32(vandq_u32(m0, m1), m2), bit_weights);
                if covered == 0 {
                    continue;
                }
                let w0 = vmulq_f32(vsubq_f32(row0, vmulq_f32(vsubq_f32(xs, p1x), s0y)), inv_area);
                let w1 = vmulq_f32(vsubq_f32(row1, vmulq_f32(vsubq_f32(xs, p2x), s1y)), inv_area);
                let w2 = vsubq_f32(vsubq_f32(one, w0), w1);
                if let Some([h0, h1, h2]) = heights {
                    let inner = vandq_u32(
                        vandq_u32(vcgeq_f32(vmulq_f32(w0, h0), one), vcgeq_f32(vmulq_f32(w1, h1), one)),
                        vcgeq_f32(vmulq_f32(w2, h2), one),
                    );
                    covered &= !mask4(inner, bit_weights);
                    if covered == 0 {
                        continue;
                    }
                }
                let z =
                    vaddq_f32(vaddq_f32(vaddq_f32(vmulq_f32(w0, d0), vmulq_f32(w1, d1)), vmulq_f32(w2, d2)), poly_bias);
                let base = row_base + (first_column - write.first_x) as usize;
                let mut z_a = [0.0f32; 4];
                if early_z {
                    let cur_arr = [
                        write.depth[base],
                        write.depth[base + 1],
                        write.depth[base + write.stride],
                        write.depth[base + write.stride + 1],
                    ];
                    // SAFETY: `cur_arr` holds 4 contiguous f32 values.
                    let cur = unsafe { vld1q_f32(cur_arr.as_ptr()) };
                    covered &= mask4(vcltq_f32(z, cur), bit_weights);
                    if covered == 0 {
                        continue;
                    }
                    // SAFETY: `z_a` holds 4 contiguous f32 values.
                    unsafe { vst1q_f32(z_a.as_mut_ptr(), z) };
                } else {
                    // SAFETY: `z_a` holds 4 contiguous f32 values.
                    unsafe { vst1q_f32(z_a.as_mut_ptr(), z) };
                    for l in 0..4 {
                        if covered & (1 << l) != 0 && !stencil_and_depth_lane(ctx, write, base + slot_steps[l], z_a[l])
                        {
                            covered &= !(1 << l);
                        }
                    }
                    if covered == 0 {
                        continue;
                    }
                }
                let weights = if covered == 0b1111 {
                    let (mut w0_a, mut w1_a, mut w2_a) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                    // SAFETY: each destination array holds 4 contiguous f32 values.
                    unsafe {
                        vst1q_f32(w0_a.as_mut_ptr(), w0);
                        vst1q_f32(w1_a.as_mut_ptr(), w1);
                        vst1q_f32(w2_a.as_mut_ptr(), w2);
                    }
                    [(w0_a[0] + w0_a[3]) * 0.5, (w1_a[0] + w1_a[3]) * 0.5, (w2_a[0] + w2_a[3]) * 0.5]
                } else {
                    let mut xs_a = [0.0f32; 4];
                    // SAFETY: `xs_a` holds 4 contiguous f32 values.
                    unsafe { vst1q_f32(xs_a.as_mut_ptr(), xs) };
                    let mut centre = Vec2::ZERO;
                    let mut bits = covered;
                    while bits != 0 {
                        let l = bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        centre += Vec2::new(xs_a[l], ys_a[l]);
                    }
                    ctx.tri.barycentric(centre / covered.count_ones() as f32)
                };
                let Some(shaded) = ctx.shade(weights, (first_column / 2, py)) else {
                    continue;
                };
                let mut bits = covered;
                while bits != 0 {
                    let l = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = base + slot_steps[l];
                    apply_stencil_pass(ctx, write, slot);
                    if ctx.writes_color {
                        let faded = apply_soft(ctx, write, slot, z_a[l], shaded);
                        write.color[slot] = blend_rgba_neon(faded.color, write.color[slot], ctx.blend);
                        if let Some(lens) = ctx.lens {
                            write.focus[slot] = lens.cover(write.focus[slot], z_a[l], faded.cover);
                        }
                    }
                    written += write_depth_lane(ctx, write, slot, z_a[l]);
                }
            }
        }
        written
    }
}

fn max_depth_slice(slice: &[f32], backend: SimdBackend) -> f32 {
    match backend {
        #[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
        SimdBackend::Scalar => max_depth_scalar(slice),
        #[cfg(target_arch = "x86_64")]
        SimdBackend::Sse41 => {
            // SAFETY: `SimdBackend::Sse41` is only constructed when SSE4.1 is detected.
            unsafe { simd_x86::max_depth_sse41(slice) }
        }
        #[cfg(target_arch = "x86_64")]
        SimdBackend::Avx2 => {
            // SAFETY: `SimdBackend::Avx2` is only constructed when AVX2 is detected.
            unsafe { simd_x86::max_depth_avx2(slice) }
        }
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        SimdBackend::Neon => {
            // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
            unsafe { simd_neon::max_depth_neon(slice) }
        }
    }
}

pub(crate) fn draw_tile(
    drawing: &Drawing,
    tile: Tile,
    list: &[(i32, u64, u32, u32)],
    buffers: &mut TileBuffers,
    resume: Option<&TileSamples>,
) {
    draw_tile_with(drawing, tile, list, buffers, resume, SimdBackend::detect());
}

fn draw_tile_with(
    drawing: &Drawing,
    tile: Tile,
    list: &[(i32, u64, u32, u32)],
    buffers: &mut TileBuffers,
    resume: Option<&TileSamples>,
    backend: SimdBackend,
) {
    let samples = drawing.samples;
    let stride = (tile.width * samples) as usize;
    let count = stride * (tile.height * samples) as usize;
    let colored = if drawing.sides.is_some() { 0 } else { count };
    match resume {
        Some(saved) => {
            buffers.depth[..count].clone_from_slice(&saved.depth);
            buffers.color[..count].clone_from_slice(&saved.color);
        }
        None => {
            buffers.depth[..count].fill(f32::INFINITY);
            buffers.color[..colored].fill([0.0; 4]);
        }
    }
    if drawing.sides.is_some() {
        buffers.sides[..count].fill(SideSample::default());
    }
    if drawing.focus.is_some() {
        buffers.focus[..count].fill([0.0; 4]);
    }
    let first_x = tile.x * samples;
    let first_y = tile.y * samples;
    let mut occlusion = Occlusion::new(stride, samples, resume.is_some());
    let mut has_stencil = false;
    let mut has_opaque_depth = false;
    let global_clips = !drawing.clip_planes.is_empty() || drawing.reflect_clip.is_some();
    for &(_, _, batch, index) in list {
        let screen = drawing.screen;
        let tri = &screen.batches[batch as usize].triangles[index as usize];
        let [min_x, min_y, max_x, max_y] = tri.bounds.map(u32::from);
        let (x0, x1) = (min_x.max(tile.x), max_x.min(tile.x + tile.width));
        let (y0, y1) = (min_y.max(tile.y), max_y.min(tile.y + tile.height));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let part = &screen.world.parts[tri.part as usize];
        let side = drawing.sides.and_then(|sides| sides[part.material as usize].as_ref());
        let material = side.map_or(&drawing.materials[part.material as usize], |side| &side.material);
        let is_transparent = side.map_or(tri.is_transparent(), |side| side.material.is_transparent());
        let writes_depth =
            material.depth_write().unwrap_or(!is_transparent && !matches!(part.overlay, Some(Overlay::Contact(_))));
        let writes_color = side.is_none() && material.color_write();
        let stencil = material.stencil();
        if stencil.is_some() && !has_stencil {
            buffers.stencil.clear();
            buffers.stencil.resize(count, 0);
            has_stencil = true;
        }
        let blend = match material.blending {
            Blending::Normal => BlendKind::Normal,
            Blending::Additive => BlendKind::Additive,
            Blending::Multiply => BlendKind::Multiply,
        };
        let lens = drawing.focus.filter(|_| is_transparent && blend == BlendKind::Normal && writes_color);
        let soft = material.soft();
        let soft_range = drawing.soft_range.filter(|_| soft > 0.0 && material.depth_test);
        if drawing.soft_range.is_some() && !has_opaque_depth && writes_depth && is_transparent {
            buffers.opaque_depth.clear();
            buffers.opaque_depth.extend_from_slice(&buffers.depth[..count]);
            has_opaque_depth = true;
        }
        let poly_bias = if material.polygon_offset() {
            let [p0, p1, p2] = tri.pixels;
            let dz1 = tri.depth[1] - tri.depth[0];
            let dz2 = tri.depth[2] - tri.depth[0];
            let dz_dx = (dz1 * (p2.y - p0.y) - dz2 * (p1.y - p0.y)) * tri.inv_area;
            let dz_dy = (dz2 * (p1.x - p0.x) - dz1 * (p2.x - p0.x)) * tri.inv_area;
            let max_slope = dz_dx.abs().max(dz_dy.abs());
            material.polygon_offset_factor() * max_slope + material.polygon_offset_units() * f32::EPSILON
        } else {
            0.0
        };
        let area = [x0 - tile.x, y0 - tile.y, x1 - tile.x, y1 - tile.y];
        let visible_area = if material.depth_test && stencil.is_none() {
            let nearest = tri.depth[0].min(tri.depth[1]).min(tri.depth[2]) + poly_bias.min(0.0) - DEPTH_SLACK;
            let Some(visible) = occlusion.visible_bounds(area, nearest, &buffers.depth[..count], backend) else {
                continue;
            };
            visible
        } else {
            area
        };
        let bounds =
            [visible_area[0] + tile.x, visible_area[1] + tile.y, visible_area[2] + tile.x, visible_area[3] + tile.y];
        let setup = TriSetup::new(tri, poly_bias, material.wireframe);
        let any_clip = global_clips || material.clip_plane.is_some() || !material.clip_planes().is_empty();
        let mut ctx = TriContext {
            drawing,
            tri,
            part,
            material,
            batch: batch as usize,
            vertices: None,
            normal_tangents: None,
            coat_tangents: None,
            any_clip,
            writes_depth,
            writes_color,
            depth_test: material.depth_test,
            blend,
            stencil,
            lens,
            soft,
            soft_range,
            is_transparent,
            side,
            sample: SideSample::default(),
        };
        let mut write = TileWrite {
            depth: &mut buffers.depth[..count],
            color: &mut buffers.color[..colored],
            focus: if drawing.focus.is_some() { &mut buffers.focus[..count] } else { &mut [] },
            stencil: has_stencil.then(|| &mut buffers.stencil[..count]),
            opaque_depth: has_opaque_depth.then(|| &mut buffers.opaque_depth[..count]),
            sides: side.is_some().then(|| &mut buffers.sides[..count]),
            stride,
            first_x,
            first_y,
        };
        let written = if samples == 1 {
            match backend {
                #[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
                SimdBackend::Scalar => raster_tri_1x_scalar(&mut ctx, &setup, bounds, &mut write),
                #[cfg(target_arch = "x86_64")]
                SimdBackend::Sse41 => {
                    // SAFETY: `SimdBackend::Sse41` is only constructed when SSE4.1 is detected.
                    unsafe { simd_x86::raster_tri_1x_sse41(&mut ctx, &setup, bounds, &mut write) }
                }
                #[cfg(target_arch = "x86_64")]
                SimdBackend::Avx2 => {
                    // SAFETY: `SimdBackend::Avx2` is only constructed when AVX2 is detected.
                    unsafe { simd_x86::raster_tri_1x_avx2(&mut ctx, &setup, bounds, &mut write) }
                }
                #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
                SimdBackend::Neon => {
                    // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
                    unsafe { simd_neon::raster_tri_1x_neon(&mut ctx, &setup, bounds, &mut write) }
                }
            }
        } else {
            match backend {
                #[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
                SimdBackend::Scalar => raster_tri_msaa_scalar(&mut ctx, &setup, bounds, samples, &mut write),
                #[cfg(target_arch = "x86_64")]
                SimdBackend::Sse41 => {
                    // SAFETY: `SimdBackend::Sse41` is only constructed when SSE4.1 is detected.
                    unsafe { simd_x86::raster_tri_msaa_sse41(&mut ctx, &setup, bounds, samples, &mut write) }
                }
                #[cfg(target_arch = "x86_64")]
                SimdBackend::Avx2 => {
                    // SAFETY: `SimdBackend::Avx2` is only constructed when AVX2 is detected.
                    unsafe { simd_x86::raster_tri_msaa_avx2(&mut ctx, &setup, bounds, samples, &mut write) }
                }
                #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
                SimdBackend::Neon => {
                    // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
                    unsafe { simd_neon::raster_tri_msaa_neon(&mut ctx, &setup, bounds, samples, &mut write) }
                }
            }
        };
        if written > 0 {
            if material.depth_test {
                occlusion.wrote(visible_area, written);
            } else {
                occlusion.invalidate(visible_area);
            }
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

    fn visible_bounds(
        &mut self,
        area: [u32; 4],
        nearest: f32,
        depth: &[f32],
        backend: SimdBackend,
    ) -> Option<[u32; 4]> {
        let [x0, y0, x1, y1] = area;
        let [bx0, by0, bx1, by1] = [x0 / BLOCK, y0 / BLOCK, (x1 - 1) / BLOCK, (y1 - 1) / BLOCK].map(|at| at as usize);
        let mut min_bx = usize::MAX;
        let mut min_by = usize::MAX;
        let mut max_bx = 0usize;
        let mut max_by = 0usize;
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                let slot = by * BLOCKS + bx;
                if self.written[slot] >= self.block * self.block {
                    self.written[slot] = 0;
                    let col_start = bx * self.block;
                    let col_end = (col_start + self.block).min(self.stride);
                    let mut farthest = f32::MIN;
                    for row in depth.chunks_exact(self.stride).skip(by * self.block).take(self.block) {
                        farthest = farthest.max(max_depth_slice(&row[col_start..col_end], backend));
                    }
                    self.farthest[slot] = farthest;
                }
                if nearest < self.farthest[slot] {
                    min_bx = min_bx.min(bx);
                    min_by = min_by.min(by);
                    max_bx = max_bx.max(bx);
                    max_by = max_by.max(by);
                }
            }
        }
        if min_bx > max_bx {
            return None;
        }
        Some([
            x0.max((min_bx as u32) * BLOCK),
            y0.max((min_by as u32) * BLOCK),
            x1.min(((max_bx + 1) as u32) * BLOCK),
            y1.min(((max_by + 1) as u32) * BLOCK),
        ])
    }

    fn wrote(&mut self, area: [u32; 4], samples: usize) {
        Self::blocks(area).for_each(|(x, y)| self.written[y * BLOCKS + x] += samples);
    }

    fn invalidate(&mut self, area: [u32; 4]) {
        Self::blocks(area).for_each(|(x, y)| {
            let slot = y * BLOCKS + x;
            self.farthest[slot] = f32::INFINITY;
            self.written[slot] = 0;
        });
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

fn shade_pixel(ctx: &mut TriContext, vertices: &[WVertex; 3], weights: [f32; 3], pixel: (u32, u32)) -> Option<Shaded> {
    let drawing = ctx.drawing;
    let tri = ctx.tri;
    let part = ctx.part;
    let material = ctx.material;
    let overlay = part.overlay.filter(|_| ctx.side.is_none());
    let p0 = weights[0] * tri.inv_w[0];
    let p1 = weights[1] * tri.inv_w[1];
    let p2 = weights[2] * tri.inv_w[2];
    let total = p0 + p1 + p2;
    if total <= 0.0 {
        return None;
    }
    let inv_total = 1.0 / total;
    let (l0, l1, l2) = (p0 * inv_total, p1 * inv_total, p2 * inv_total);
    let [v0, v1, v2] = *vertices;
    let world = v0.world * l0 + v1.world * l1 + v2.world * l2;
    if ctx.any_clip {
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
    }
    let normal = v0.normal * l0 + v1.normal * l1 + v2.normal * l2;
    let uv = v0.uv * l0 + v1.uv * l1 + v2.uv * l2;
    let uv1 = v0.uv1 * l0 + v1.uv1 * l1 + v2.uv1 * l2;
    let vertex_color = v0.color * l0 + v1.color * l1 + v2.color * l2;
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
    let grads = TriGrads::new(tri, total, if drawing.samples == 4 { 0.5 } else { 1.0 });
    let duv0 = grads.vec2(v0.uv, v1.uv, v2.uv, uv);
    let duv1 = grads.vec2(v0.uv1, v1.uv1, v2.uv1, uv1);
    let (projected, dobj) = match material.triplanar {
        Some(size) => {
            let space = &part.object_space;
            let (dworld_dx, dworld_dy) = grads.vec3(v0.world, v1.world, v2.world, world);
            let inv_size = 1.0 / size;
            (
                Some(Projected::new(
                    space.point_from_world.transform_point3(world) * inv_size,
                    space.normal_from_world * normal,
                )),
                (
                    space.point_from_world.transform_vector3(dworld_dx) * inv_size,
                    space.point_from_world.transform_vector3(dworld_dy) * inv_size,
                ),
            )
        }
        None => (None, (Vec3::ZERO, Vec3::ZERO)),
    };
    let sample_projectable = |texture: &Texture, uv: Vec2, duv: (Vec2, Vec2)| match &projected {
        Some(projected) => projected.sample(texture, dobj),
        None => sample_texture_grad(texture, uv, duv.0, duv.1, false),
    };
    if let Some(texture) = &material.texture {
        let texel = sample_projectable(texture, uv, duv0);
        albedo *= texel.truncate();
        alpha *= texel.w;
    }
    if let Some(alpha_map) = material.alpha_map() {
        let (alpha_uv, alpha_duv) = if alpha_map.uv_set == 0 { (uv, duv0) } else { (uv1, duv1) };
        alpha *= sample_texture_grad(alpha_map, alpha_uv, alpha_duv.0, alpha_duv.1, false).y;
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
    let facing = || {
        let unit = normal.try_normalize().unwrap_or(Vec3::Y);
        if tri.back && material.double_sided { -unit } else { unit }
    };
    if let Some(side) = ctx.side {
        ctx.sample = SideSample { world, normal: facing(), id: side.id, covered: true };
        return Some([0.0; 4].into());
    }
    if let Some(data) = material.data() {
        return Some(data.color(world, facing()).extend(1.0).to_array().into());
    }
    if let Some(matcap) = &material.matcap {
        let mut normal = normal.try_normalize().unwrap_or(Vec3::Y);
        if tri.back && material.double_sided {
            normal = -normal;
        }
        if let Some(normal_map) = material.normal_map.as_ref().filter(|_| !material.wireframe) {
            let basis = ctx.normal_basis(vertices, normal_map);
            let (n_uv, n_duv) = if normal_map.uv_set == 0 { (uv, duv0) } else { (uv1, duv1) };
            let sample = sample_texture_grad(normal_map, n_uv, n_duv.0, n_duv.1, true);
            normal = apply_normal_map(basis, normal, sample.truncate(), material.normal_scale);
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
        let sample_map_kind = |map: &Texture, normal_map: bool| {
            let (map_uv, map_duv) = if map.uv_set == 0 { (uv, duv0) } else { (uv1, duv1) };
            sample_texture_grad(map, map_uv, map_duv.0, map_duv.1, normal_map)
        };
        let sample_map = |map: &Texture| sample_map_kind(map, false);
        let smooth_normal = normal;
        if let Some(normal_map) = &material.normal_map {
            let basis = ctx.normal_basis(vertices, normal_map);
            normal =
                apply_normal_map(basis, normal, sample_map_kind(normal_map, true).truncate(), material.normal_scale);
        }
        let texel = |map: SurfaceMap| material.surface_map(map).map(|texture| sample_map(texture));
        let scaled = |value: f32, map: SurfaceMap, channel: usize| texel(map).map_or(value, |t| value * t[channel]);
        let coat_normal = match material.surface_map(SurfaceMap::ClearcoatNormal) {
            Some(map) => {
                let basis = ctx.coat_basis(vertices, map);
                let sample = sample_map_kind(map, true).truncate();
                apply_normal_map(basis, smooth_normal, sample, material.clearcoat_normal_scale)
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
            let (r_uv, r_duv) = if roughness_map.uv_set == 0 { (uv, duv0) } else { (uv1, duv1) };
            let sample = sample_projectable(roughness_map, r_uv, r_duv);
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

struct TriGrads {
    dw_dx: [f32; 3],
    dw_dy: [f32; 3],
    ds_dx: f32,
    ds_dy: f32,
    inv_w: [f32; 3],
    inv_s: f32,
    valid: bool,
}

impl TriGrads {
    fn new(tri: &ScreenTri, total: f32, step: f32) -> Self {
        let [p0, p1, p2] = tri.pixels;
        let inv_area = tri.inv_area;
        if !inv_area.is_finite() || total.abs() <= 1e-12 {
            return Self {
                dw_dx: [0.0; 3],
                dw_dy: [0.0; 3],
                ds_dx: 0.0,
                ds_dy: 0.0,
                inv_w: tri.inv_w,
                inv_s: 0.0,
                valid: false,
            };
        }
        let inv_step = inv_area * step;
        let dw0_dx = -(p2.y - p1.y) * inv_step;
        let dw0_dy = (p2.x - p1.x) * inv_step;
        let dw1_dx = -(p0.y - p2.y) * inv_step;
        let dw1_dy = (p0.x - p2.x) * inv_step;
        let dw_dx = [dw0_dx, dw1_dx, -(dw0_dx + dw1_dx)];
        let dw_dy = [dw0_dy, dw1_dy, -(dw0_dy + dw1_dy)];
        let inv_w = tri.inv_w;
        let ds_dx = dw_dx[0] * inv_w[0] + dw_dx[1] * inv_w[1] + dw_dx[2] * inv_w[2];
        let ds_dy = dw_dy[0] * inv_w[0] + dw_dy[1] * inv_w[1] + dw_dy[2] * inv_w[2];
        Self { dw_dx, dw_dy, ds_dx, ds_dy, inv_w, inv_s: 1.0 / total, valid: true }
    }

    fn vec2(&self, a0: Vec2, a1: Vec2, a2: Vec2, value: Vec2) -> (Vec2, Vec2) {
        if !self.valid {
            return (Vec2::ZERO, Vec2::ZERO);
        }
        let dn_dx = a0 * (self.dw_dx[0] * self.inv_w[0])
            + a1 * (self.dw_dx[1] * self.inv_w[1])
            + a2 * (self.dw_dx[2] * self.inv_w[2]);
        let dn_dy = a0 * (self.dw_dy[0] * self.inv_w[0])
            + a1 * (self.dw_dy[1] * self.inv_w[1])
            + a2 * (self.dw_dy[2] * self.inv_w[2]);
        ((dn_dx - value * self.ds_dx) * self.inv_s, (dn_dy - value * self.ds_dy) * self.inv_s)
    }

    fn vec3(&self, a0: Vec3, a1: Vec3, a2: Vec3, value: Vec3) -> (Vec3, Vec3) {
        if !self.valid {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let dn_dx = a0 * (self.dw_dx[0] * self.inv_w[0])
            + a1 * (self.dw_dx[1] * self.inv_w[1])
            + a2 * (self.dw_dx[2] * self.inv_w[2]);
        let dn_dy = a0 * (self.dw_dy[0] * self.inv_w[0])
            + a1 * (self.dw_dy[1] * self.inv_w[1])
            + a2 * (self.dw_dy[2] * self.inv_w[2]);
        ((dn_dx - value * self.ds_dx) * self.inv_s, (dn_dy - value * self.ds_dy) * self.inv_s)
    }
}

struct Projected {
    uvs: [Vec2; 3],
    weights: Vec3,
    side: Vec3,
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
        Self { uvs, weights: sharp / sharp.element_sum(), side }
    }

    fn sample(&self, texture: &Texture, dobj: (Vec3, Vec3)) -> Vec4 {
        let side = self.side;
        let (dx, dy) = dobj;
        let x = sample_texture_grad(
            texture,
            self.uvs[0],
            Vec2::new(-dx.z * side.x, -dx.y),
            Vec2::new(-dy.z * side.x, -dy.y),
            false,
        );
        let y = sample_texture_grad(
            texture,
            self.uvs[1],
            Vec2::new(dx.x, dx.z * side.y),
            Vec2::new(dy.x, dy.z * side.y),
            false,
        );
        let z = sample_texture_grad(
            texture,
            self.uvs[2],
            Vec2::new(dx.x * side.z, -dx.y),
            Vec2::new(dy.x * side.z, -dy.y),
            false,
        );
        x * self.weights.x + y * self.weights.y + z * self.weights.z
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
    apply_normal_map(raw_tangents(vertices, uvs), normal, map_sample, scale)
}

fn apply_normal_map(raw: Option<RawTangents>, normal: Vec3, map_sample: Vec3, scale: f32) -> Vec3 {
    let Some(raw) = raw else { return normal };
    let (t, b) = orthonormal_tangents(raw, normal);
    let ts = (map_sample * 2.0 - Vec3::ONE) * Vec3::new(scale, scale, 1.0);
    (t * ts.x + b * ts.y + normal * ts.z).try_normalize().unwrap_or(normal)
}

fn raw_tangents(vertices: &[WVertex; 3], uvs: [Vec2; 3]) -> Option<RawTangents> {
    let dp1 = vertices[1].world - vertices[0].world;
    let dp2 = vertices[2].world - vertices[0].world;
    let duv1 = uvs[1] - uvs[0];
    let duv2 = uvs[2] - uvs[0];
    let det = duv1.x * duv2.y - duv1.y * duv2.x;
    if det.abs() < 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    Some(RawTangents { raw_t: (dp1 * duv2.y - dp2 * duv1.y) * inv_det, raw_b: (dp2 * duv1.x - dp1 * duv2.x) * inv_det })
}

fn orthonormal_tangents(raw: RawTangents, normal: Vec3) -> (Vec3, Vec3) {
    let t = (raw.raw_t - normal * normal.dot(raw.raw_t)).try_normalize().unwrap_or(Vec3::X);
    // why: a normal map's green points up its image, and v grows down it
    let sign = if normal.cross(t).dot(raw.raw_b) > 0.0 { -1.0 } else { 1.0 };
    (t, normal.cross(t) * sign)
}

fn uv_tangents(vertices: &[WVertex; 3], uvs: [Vec2; 3], normal: Vec3) -> Option<(Vec3, Vec3)> {
    raw_tangents(vertices, uvs).map(|raw| orthonormal_tangents(raw, normal))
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

fn transform_uv_grad(texture: &Texture, duv: Vec2) -> Vec2 {
    let du = if duv.x.is_finite() { duv.x * texture.repeat.x } else { 0.0 };
    let dv_raw = if duv.y.is_finite() { duv.y } else { 0.0 };
    let dv = if texture.flip_y { -dv_raw } else { dv_raw } * texture.repeat.y;
    if texture.rotation == 0.0 {
        return Vec2::new(du, dv);
    }
    let (s, c) = texture.rotation.sin_cos();
    Vec2::new(du * c - dv * s, du * s + dv * c)
}

fn sample_bilinear(texels: &[Vec4], size: (u32, u32), wrap: (TextureWrap, TextureWrap), uv: Vec2) -> Vec4 {
    let w = size.0 as usize;
    let (x0, x1, fx) = wrap_linear(uv.x, size.0, wrap.0);
    let (y0, y1, fy) = wrap_linear(uv.y, size.1, wrap.1);
    let texel = |tx: usize, ty: usize| texels[ty * w + tx];
    let top = texel(x0, y0).lerp(texel(x1, y0), fx);
    let bottom = texel(x0, y1).lerp(texel(x1, y1), fx);
    top.lerp(bottom, fy)
}

pub(crate) fn sample_texture(texture: &Texture, uv: Vec2) -> Vec4 {
    let (u, v) = transform_uv(texture, uv);
    let texels = texture.texels();
    match texture.filter {
        TextureFilter::Nearest => {
            let x = wrap_nearest(u, texture.width, texture.wrap_u);
            let y = wrap_nearest(v, texture.height, texture.wrap_v);
            texels[y * texture.width as usize + x]
        }
        TextureFilter::Linear => {
            sample_bilinear(texels, (texture.width, texture.height), (texture.wrap_u, texture.wrap_v), Vec2::new(u, v))
        }
    }
}

pub(crate) fn sample_texture_grad(texture: &Texture, uv: Vec2, duv_dx: Vec2, duv_dy: Vec2, normal_map: bool) -> Vec4 {
    if !texture.use_mipmaps() || texture.filter == TextureFilter::Nearest || (texture.width <= 1 && texture.height <= 1)
    {
        return sample_texture(texture, uv);
    }
    let d_dx = transform_uv_grad(texture, duv_dx);
    let d_dy = transform_uv_grad(texture, duv_dy);
    let size = Vec2::new(texture.width as f32, texture.height as f32);
    let len_x2 = (d_dx * size).length_squared();
    let len_y2 = (d_dy * size).length_squared();
    if !len_x2.is_finite() || !len_y2.is_finite() || (len_x2 <= 1e-12 && len_y2 <= 1e-12) {
        return sample_texture(texture, uv);
    }
    let (major_uv, major_px, minor_px) =
        if len_x2 >= len_y2 { (d_dx, len_x2.sqrt(), len_y2.sqrt()) } else { (d_dy, len_y2.sqrt(), len_x2.sqrt()) };
    let max_aniso = texture.effective_anisotropy().clamp(1, 16) as f32;
    let ratio = (major_px / minor_px.max(1.0)).clamp(1.0, max_aniso);
    let taps = (ratio.ceil() as usize).clamp(1, max_aniso as usize);
    let raw_lod =
        if taps == 1 { 0.5 * (major_px * major_px).log2() } else { (major_px / taps as f32).max(minor_px).log2() };
    let (bu, bv) = transform_uv(texture, uv);
    let base_uv = Vec2::new(bu, bv);
    let wrap = (texture.wrap_u, texture.wrap_v);
    if !raw_lod.is_finite() || raw_lod <= 0.0 {
        if taps == 1 || major_px <= 1.0 {
            return sample_texture(texture, uv);
        }
        let inv_taps = 1.0 / taps as f32;
        let span = (1.0 - 1.0 / major_px).clamp(0.0, 1.0);
        let texels0 = texture.texels();
        let mut sum = Vec4::ZERO;
        for i in 0..taps {
            let offset = (i as f32 / (taps - 1) as f32 - 0.5) * span;
            sum += sample_bilinear(texels0, (texture.width, texture.height), wrap, base_uv + major_uv * offset);
        }
        return sum * inv_taps;
    }
    let mips = texture.mip_chain(normal_map);
    let max_lod = (mips.len() - 1) as f32;
    let lod = raw_lod.clamp(0.0, max_lod);
    let lo = (lod.floor() as usize).min(mips.len() - 1);
    let hi = (lo + 1).min(mips.len() - 1);
    let frac = lod - lo as f32;
    let level_texels = |idx: usize| if idx == 0 { texture.texels() } else { mips[idx].texels(texture.linear) };
    let sample_trilinear = |s: Vec2| {
        let m0 = &mips[lo];
        let c0 = sample_bilinear(level_texels(lo), (m0.width, m0.height), wrap, s);
        if lo == hi || frac <= 1e-6 {
            return c0;
        }
        let m1 = &mips[hi];
        let c1 = sample_bilinear(level_texels(hi), (m1.width, m1.height), wrap, s);
        c0.lerp(c1, frac)
    };
    if taps == 1 {
        return sample_trilinear(base_uv);
    }
    let inv_taps = 1.0 / taps as f32;
    let mut sum = Vec4::ZERO;
    for i in 0..taps {
        let offset = (i as f32 + 0.5) * inv_taps - 0.5;
        sum += sample_trilinear(base_uv + major_uv * offset);
    }
    sum * inv_taps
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

    fn available_simd_backends() -> Vec<SimdBackend> {
        #[cfg(target_arch = "x86_64")]
        {
            let mut backends = Vec::new();
            if std::arch::is_x86_feature_detected!("sse4.1") {
                backends.push(SimdBackend::Sse41);
            }
            if std::arch::is_x86_feature_detected!("avx2") {
                backends.push(SimdBackend::Avx2);
            }
            backends
        }
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            vec![SimdBackend::Neon]
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "aarch64", target_feature = "neon"))))]
        {
            Vec::new()
        }
    }

    #[test]
    fn simd_max_depth_and_blend_match_scalar_bit_for_bit() {
        let values: Vec<f32> = (0..25).map(|i| ((i * 7 + 3) % 19) as f32 * 0.05).collect();
        for backend in available_simd_backends() {
            for len in 0..=values.len() {
                assert_eq!(
                    max_depth_slice(&values[..len], backend).to_bits(),
                    max_depth_scalar(&values[..len]).to_bits(),
                    "max_depth mismatch at len {len} on {backend:?}"
                );
            }
        }
        let samples = [
            ([0.8, 0.4, 0.2, 1.0], [0.1, 0.2, 0.3, 0.5]),
            ([0.3, 0.2, 0.1, 0.4], [0.5, 0.6, 0.7, 0.8]),
            ([0.0, 0.0, 0.0, 0.0], [0.2, 0.3, 0.4, 0.9]),
        ];
        for (src, below) in samples {
            for blend in [BlendKind::Normal, BlendKind::Additive, BlendKind::Multiply] {
                let want = blend_rgba_scalar(src, below, blend);
                #[cfg(target_arch = "x86_64")]
                {
                    if std::arch::is_x86_feature_detected!("sse4.1") {
                        // SAFETY: guarded by runtime SSE4.1 detection.
                        let got = unsafe { simd_x86::blend_rgba_sse41_entry(src, below, blend) };
                        assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits));
                    }
                    if std::arch::is_x86_feature_detected!("avx2") {
                        // SAFETY: guarded by runtime AVX2 detection.
                        let got = unsafe { simd_x86::blend_rgba_avx2_entry(src, below, blend) };
                        assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits));
                    }
                }
                #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
                {
                    // SAFETY: NEON is enabled on this target.
                    let got = unsafe { simd_neon::blend_rgba_neon_entry(src, below, blend) };
                    assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits));
                }
            }
        }
    }

    #[test]
    fn simd_draw_tile_matches_scalar_across_samples_blends_wireframe_stencil_and_soft() {
        let backends = available_simd_backends();
        if backends.is_empty() {
            return;
        }
        let quad = |z: f32, half: f32, color: Vec4| {
            let v = |x: f32, y: f32, u: f32, v: f32| WVertex {
                world: Vec3::new(x, y, z),
                normal: Vec3::Z,
                uv: Vec2::new(u, v),
                uv1: Vec2::ZERO,
                color,
            };
            let bl = v(-half, -half, 0.0, 1.0);
            let br = v(half, -half, 1.0, 1.0);
            let tr = v(half, half, 1.0, 0.0);
            let tl = v(-half, half, 0.0, 0.0);
            [[bl, br, tr], [bl, tr, tl]]
        };
        let mut world = World::default();
        let mut materials = Vec::new();

        let mut push_mat = |m: Material, tris: [[WVertex; 3]; 2]| {
            let idx = materials.len() as u32;
            materials.push(m);
            for tri in tris {
                world.add_triangle(tri, idx, None, None);
            }
        };
        let mut opaque_back = Material { color: Vec4::new(0.2, 0.5, 0.8, 1.0), unlit: true, ..Material::default() };
        opaque_back.set_stencil(Some(StencilState {
            func: StencilFunc::Always,
            ref_value: 1,
            pass_op: StencilOp::Replace,
            ..StencilState::default()
        }));
        push_mat(opaque_back, quad(-2.0, 1.2, Vec4::ONE));

        let opaque_front = Material { color: Vec4::new(0.9, 0.3, 0.2, 1.0), unlit: true, ..Material::default() };
        push_mat(opaque_front, quad(-1.0, 0.6, Vec4::ONE));

        let wire =
            Material { color: Vec4::new(1.0, 1.0, 0.0, 1.0), unlit: true, wireframe: true, ..Material::default() };
        push_mat(wire, quad(-0.8, 0.9, Vec4::ONE));

        let mut soft_alpha = Material {
            color: Vec4::new(0.3, 0.9, 0.4, 0.5),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..Material::default()
        };
        soft_alpha.set_soft(0.5);
        push_mat(soft_alpha, quad(-0.5, 0.8, Vec4::ONE));

        let additive = Material {
            color: Vec4::new(0.2, 0.1, 0.4, 0.6),
            unlit: true,
            blending: Blending::Additive,
            alpha_mode: AlphaMode::Blend,
            ..Material::default()
        };
        push_mat(additive, quad(-0.3, 0.7, Vec4::ONE));

        let multiply = Material {
            color: Vec4::new(0.6, 0.7, 0.8, 0.5),
            unlit: true,
            blending: Blending::Multiply,
            alpha_mode: AlphaMode::Blend,
            ..Material::default()
        };
        push_mat(multiply, quad(-0.2, 0.5, Vec4::ONE));

        let size = (29u32, 27u32);
        let view_mat = glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO, Vec3::Y);
        let proj = glam::camera::rh::proj::directx::perspective(45.0_f32.to_radians(), 29.0 / 27.0, 0.1, 100.0);
        let view = View { view_projection: proj * view_mat, eye: Vec3::new(0.0, 0.0, 3.0), size, mirrored: false };
        let screen = Screen::project(&world, &materials, view, 1, |_| true);
        let lighting = Lighting::new(&[], crate::scene::Environment::None, None, 1.0, 0.0, Vec::new(), Vec::new())
            .expect("lighting");
        let range = DepthRange { near: 0.1, far: 100.0, ortho: false };
        let lens = FocusLens { dof: Dof::default(), range };
        let tile = Tile { x: 0, y: 0, width: size.0, height: size.1 };
        let mut list = Vec::new();
        screen.gather(0, Pass::All, &mut list);
        assert!(!list.is_empty());

        for samples in [1u32, 2, 4] {
            let drawing = Drawing {
                screen: &screen,
                pass: Pass::All,
                materials: &materials,
                lighting: &lighting,
                eye: view.eye,
                samples,
                fog: None,
                refraction: None,
                reflect_clip: None,
                clip_planes: &[],
                reflectors: &[],
                contacts: &[],
                focus: Some(lens),
                soft_range: Some(range),
                sides: None,
            };
            let cells = (TILE as usize * samples as usize).pow(2);
            let make_bufs = || TileBuffers {
                depth: vec![0.0; cells],
                color: vec![[0.0; 4]; cells],
                focus: vec![[0.0; 4]; cells],
                stencil: Vec::new(),
                opaque_depth: Vec::new(),
                sides: Vec::new(),
            };
            let mut scalar_bufs = make_bufs();
            draw_tile_with(&drawing, tile, &list, &mut scalar_bufs, None, SimdBackend::Scalar);
            let count = (tile.width * samples) as usize * (tile.height * samples) as usize;
            for &backend in &backends {
                let mut simd_bufs = make_bufs();
                draw_tile_with(&drawing, tile, &list, &mut simd_bufs, None, backend);
                for i in 0..count {
                    assert_eq!(
                        simd_bufs.depth[i].to_bits(),
                        scalar_bufs.depth[i].to_bits(),
                        "depth mismatch samples={samples} backend={backend:?} slot={i}"
                    );
                    for c in 0..4 {
                        assert_eq!(
                            simd_bufs.color[i][c].to_bits(),
                            scalar_bufs.color[i][c].to_bits(),
                            "color mismatch samples={samples} backend={backend:?} slot={i} ch={c}"
                        );
                        assert_eq!(
                            simd_bufs.focus[i][c].to_bits(),
                            scalar_bufs.focus[i][c].to_bits(),
                            "focus mismatch samples={samples} backend={backend:?} slot={i} ch={c}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn clip_polygon_cuts_shared_near_edge_bit_identically_in_both_directions() {
        let vertex = |clip: Vec4, world: Vec3| Clipped {
            clip,
            vertex: WVertex { world, normal: Vec3::Y, uv: Vec2::ZERO, uv1: Vec2::ZERO, color: Vec4::ONE },
        };
        let c1 = vertex(Vec4::new(-2.0, -1.0, 3.0, 4.0), Vec3::new(-10.0, 0.0, -10.0));
        let c2 = vertex(Vec4::new(2.0, -1.0, 3.0, 4.0), Vec3::new(10.0, 0.0, -10.0));
        for step in 0..32u32 {
            let s = step as f32;
            let da = 0.1 + s * 0.037;
            let db = -(0.2 + s * 0.071);
            let a_clip = Vec4::new(1.3 + s * 0.19, -0.7 - s * 0.11, da, 1.1 + s * 0.05);
            let b_clip = Vec4::new(-2.7 - s * 0.23, 0.9 + s * 0.13, db, 0.3 + s * 0.04);
            let a = vertex(a_clip, Vec3::new(10.0, 0.0, -10.0));
            let b = vertex(b_clip, Vec3::new(-10.0, 0.0, 10.0));
            let mut out_ab = [a; 6];
            let len_ab = clip_polygon(&[a, b, c1], &mut out_ab, |clip| clip.z);
            let mut out_ba = [a; 6];
            let len_ba = clip_polygon(&[b, a, c2], &mut out_ba, |clip| clip.z);
            assert_eq!(len_ab, 4);
            assert_eq!(len_ba, 4);
            assert_eq!(
                out_ab[1].clip.to_array().map(f32::to_bits),
                out_ba[0].clip.to_array().map(f32::to_bits),
                "shared edge near-plane cut differed at step {step}"
            );
            assert_eq!(
                out_ab[1].vertex.world.to_array().map(f32::to_bits),
                out_ba[0].vertex.world.to_array().map(f32::to_bits),
                "shared edge world cut differed at step {step}"
            );
        }
    }

    #[test]
    fn cpu_floor_under_camera_has_no_bright_holes() {
        let plane = std::sync::Arc::new(crate::geometry::primitive("plane", &[20.0, 20.0]).expect("plane"));
        let floor_matrix = Mat4::from_cols(
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, -1.0, 0.0),
            Vec4::new(0.0, 1.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        );
        let (width, height) = (540u32, 960u32);
        for frame in [0u32, 4, 12] {
            let x = (f64::from(frame) * 0.13) as f32;
            let y = (1.6 + f64::from(frame) * 0.02) as f32;
            let scene = crate::scene::Scene {
                camera: crate::scene::Camera {
                    position: Vec3::new(x, y, 7.0),
                    target: Vec3::new(0.0, 0.8, 0.0),
                    fov_y_degrees: 42.0,
                    ..crate::scene::Camera::default()
                },
                background: Some(Vec4::ONE),
                environment: crate::scene::Environment::None,
                tone_mapping: crate::scene::ToneMapping::Linear,
                antialias: 4,
                objects: vec![crate::scene::Object::Mesh {
                    mesh: plane.clone(),
                    matrix: floor_matrix,
                    material: Material { color: Vec4::new(0.0, 0.0, 0.0, 1.0), unlit: true, ..Material::default() },
                }],
                ..crate::scene::Scene::default()
            };
            let image = crate::render::render(&scene, width, height, 4).expect("render floor");
            let (w, h) = (image.width as usize, image.height as usize);
            let luma = |x: usize, y: usize| {
                let base = (y * w + x) * 4;
                u16::from(image.rgba[base]) + u16::from(image.rgba[base + 1]) + u16::from(image.rgba[base + 2])
            };
            assert_eq!(luma(w / 2, 1), 255 * 3, "sky should be white at frame {frame}");
            assert_eq!(luma(w / 2, h - 2), 0, "floor should be black at frame {frame}");
            let mut holes = 0usize;
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let center = luma(x, y);
                    if center > luma(x - 1, y)
                        && center > luma(x + 1, y)
                        && center > luma(x, y - 1)
                        && center > luma(x, y + 1)
                    {
                        holes += 1;
                    }
                }
            }
            assert_eq!(holes, 0, "floor had {holes} bright hole pixels at frame {frame}");
        }
    }
}
