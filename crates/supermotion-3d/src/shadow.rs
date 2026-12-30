use std::ops::Range;

use glam::camera::rh::proj::directx::{orthographic, perspective};
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::parallel;
use crate::scene::{Light, LightKind, MAX_CLIP_PLANES, ShadowMapType, rect_area_basis};
use crate::world::{Unit, clip_code, clip_positions, outside, units};

pub(crate) const DEFAULT_SIZE: usize = 2048;
pub(crate) const LOCAL_SIZE: usize = 1024;
pub(crate) const MAX_LAYERS: usize = 24;
const MIN_SIZE: usize = 64;
const MAX_SIZE: usize = 4096;
const BIAS: f32 = 0.002;
const MIN_NEAR_FRACTION: f32 = 0.01;
const FAR_MARGIN: f32 = 1.05;
const MIN_FOV: f32 = 1.0_f32.to_radians();
const MAX_FOV: f32 = 178.0_f32.to_radians();
const MAX_AREA_FOV: f32 = 150.0_f32.to_radians();
const CUBE_FACES: [Vec3; 6] = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
const PCSS_MAX_RADIUS: f32 = 24.0;
const PCSS_MIN_RADIUS: f32 = 2.0;
const PCSS_RADIUS_FRACTION: f32 = 0.03125;
const MIN_DEPTH_MARGIN: f32 = 1e-5;
const PCSS_BLOCKER_TAPS: [(f32, f32); 16] = [
    (0.176_776_7, 0.0),
    (-0.225_772_2, 0.206_825_8),
    (0.034_558_1, -0.393_771_2),
    (0.284_571_2, 0.371_172_8),
    (-0.522_223_2, -0.092_373_9),
    (0.494_695_4, -0.314_684_7),
    (-0.165_465_9, 0.615_525),
    (-0.315_561_5, -0.607_594_4),
    (0.684_642_2, 0.250_030_2),
    (-0.712_256_1, 0.294_009),
    (0.343_354_5, -0.733_728_6),
    (0.253_730_2, 0.808_932),
    (-0.764_745_9, -0.443_185_9),
    (0.897_134, -0.197_232_4),
    (-0.547_506_9, 0.778_772_2),
    (-0.126_486_8, -0.976_089_7),
];
const PCSS_PCF_TAPS: [(f32, f32); 24] = [
    (0.144_337_6, 0.0),
    (-0.184_342_2, 0.168_872_6),
    (0.028_216_5, -0.321_512_8),
    (0.232_351_4, 0.303_061_3),
    (-0.426_393_4, -0.075_423_0),
    (0.403_917_1, -0.256_939),
    (-0.135_102_4, 0.502_574_1),
    (-0.257_654_9, -0.496_098_8),
    (0.559_008, 0.204_148_8),
    (-0.581_554_7, 0.240_057_3),
    (0.280_347_8, -0.599_086_9),
    (0.207_169_9, 0.660_490_2),
    (-0.624_412_4, -0.361_859_8),
    (0.732_506_8, -0.161_039_6),
    (-0.447_037_5, 0.635_864_9),
    (-0.103_276, -0.796_973_9),
    (0.634_013_5, 0.534_347_2),
    (-0.853_183_4, 0.035_281_8),
    (0.622_331_8, -0.619_303_2),
    (-0.041_636_4, 0.900_425_7),
    (-0.592_150_7, -0.709_594_4),
    (0.938_032_1, 0.126_210_9),
    (-0.794_792_7, 0.552_996),
    (0.217_183_1, -0.965_400_5),
];

pub(crate) fn pcss_max_radius(size: f32) -> f32 {
    (size * PCSS_RADIUS_FRACTION).clamp(PCSS_MIN_RADIUS, PCSS_MAX_RADIUS)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DepthBias {
    Orthographic,
    Perspective { offset: f32, scale: f32 },
}

impl DepthBias {
    fn perspective(near: f32, far: f32, radius: f32) -> Self {
        Self::Perspective { offset: far / (far - near), scale: BIAS * 4.0 * radius * (far - near) / (far * near) }
    }

    #[inline(always)]
    fn value(self, z: f32) -> f32 {
        match self {
            Self::Orthographic => BIAS,
            Self::Perspective { offset, scale } => scale * (offset - z) * (offset - z),
        }
    }
}

pub(crate) struct Plan {
    pub view_projections: Vec<Mat4>,
    pub size: usize,
    pub texel: f32,
    pub softness: f32,
    pub strength: f32,
    pub shadow_radius: f32,
    pub normal_bias: f32,
    pub blur_samples: u32,
    pub map_type: ShadowMapType,
    pub bias_override: Option<f32>,
    pub depth_bias: DepthBias,
    pub cube_center: Option<Vec3>,
    pub light_position: Option<Vec3>,
    pub averaged: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Directional,
    Spot { cone_degrees: f32 },
    Point,
    Area { samples: u32 },
}

fn shape(light: &Light) -> Option<Shape> {
    if !light.cast_shadow {
        return None;
    }
    match light.kind {
        LightKind::Directional => Some(Shape::Directional),
        LightKind::Spot { cone_degrees } => Some(Shape::Spot { cone_degrees }),
        LightKind::Point => Some(Shape::Point),
        LightKind::RectArea { .. } => {
            (light.shadow_samples > 0).then_some(Shape::Area { samples: light.shadow_samples })
        }
        LightKind::Ambient | LightKind::Hemisphere { .. } => None,
    }
}

pub(crate) fn casts(light: &Light) -> bool {
    shape(light).is_some()
}

pub(crate) fn plan(lights: &[Light], center: Vec3, radius: f32, shadow_map_type: ShadowMapType) -> Result<Vec<Plan>> {
    let mut plans = Vec::new();
    let mut layers = 0;
    for (index, light) in lights.iter().enumerate() {
        let Some(shape) = shape(light) else {
            continue;
        };
        let kind = match shape {
            Shape::Directional => "directional",
            Shape::Spot { .. } => "spot",
            Shape::Point => "point",
            Shape::Area { .. } => "rectArea",
        };
        layers += match shape {
            Shape::Point => CUBE_FACES.len(),
            Shape::Area { samples } => samples as usize,
            Shape::Directional | Shape::Spot { .. } => 1,
        };
        if layers > MAX_LAYERS {
            return Err(Error::new(format!(
                "Scene3D: the lights need more than {MAX_LAYERS} shadow maps and light {index} ({kind}) is one too many; a point light takes six (one per cube face), a directional or spot light one, a rectArea light its shadowSamples. Lower shadowSamples or set castShadow to false on some lights"
            )));
        }
        let (center, radius) =
            light.shadow_bounds.map_or((center, radius), |explicit| (light.target, explicit.max(1e-3)));
        let name = format!("Scene3D: light {index} ({kind}) casts a shadow but");
        let default_size = if shape == Shape::Directional { DEFAULT_SIZE } else { LOCAL_SIZE };
        let size = light.shadow_map_size.map_or(default_size, |size| size as usize).clamp(MIN_SIZE, MAX_SIZE);
        let (view_projections, texel, depth_bias, cube_center) = match shape {
            Shape::Directional => {
                let to_light = direction(light.position - light.target, &name)?;
                let eye = center + to_light * radius * 2.0;
                let view = look_at_mat4(eye, center, stable_up(to_light));
                let projection = orthographic(-radius, radius, -radius, radius, 0.0, radius * 4.0);
                (vec![projection * view], 2.0 * radius / size as f32, DepthBias::Orthographic, None)
            }
            Shape::Spot { cone_degrees } => {
                let axis = direction(light.target - light.position, &name)?;
                let fov = (2.0 * cone_degrees.to_radians()).clamp(MIN_FOV, MAX_FOV);
                let (near, far) = depth_range(light.position, center, radius);
                let view = look_at_mat4(light.position, light.position + axis, stable_up(axis));
                (
                    vec![perspective(fov, 1.0, near, far) * view],
                    2.0 * (0.5 * fov).tan() / size as f32,
                    DepthBias::perspective(near, far, radius),
                    None,
                )
            }
            Shape::Point => {
                if !light.position.is_finite() {
                    return Err(Error::new(format!("{name} its position is not finite")));
                }
                let (near, far) = depth_range(light.position, center, radius);
                let views = CUBE_FACES.iter().map(|axis| {
                    perspective(std::f32::consts::FRAC_PI_2, 1.0, near, far)
                        * look_at_mat4(light.position, light.position + *axis, stable_up(*axis))
                });
                (views.collect(), 2.0 / size as f32, DepthBias::perspective(near, far, radius), Some(light.position))
            }
            Shape::Area { samples } => {
                let (right, up, forward, half_width, half_height) = rect_area_basis(light)?;
                let spread = half_width.hypot(half_height);
                let nearest = light.position.distance(center) - spread;
                let fits = nearest > radius;
                let fov = if fits { 2.0 * (radius / nearest).asin() } else { MAX_AREA_FOV };
                let fov = fov.clamp(MIN_FOV, MAX_AREA_FOV);
                let (near, far) = depth_range(light.position, center, radius + spread);
                let views = (0..samples).map(|index| {
                    let [u, v] = area_sample(index, samples);
                    let eye = light.position + right * (u * half_width) + up * (v * half_height);
                    let axis = if fits { (center - eye).normalize_or(forward) } else { forward };
                    perspective(fov, 1.0, near, far) * look_at_mat4(eye, eye + axis, stable_up(axis))
                });
                (
                    views.collect(),
                    2.0 * (0.5 * fov).tan() / size as f32,
                    DepthBias::perspective(near, far, radius),
                    None,
                )
            }
        };
        let light_position = (shape != Shape::Directional).then_some(light.position);
        plans.push(Plan {
            view_projections,
            size,
            texel,
            softness: light.shadow_softness.max(0.0),
            strength: light.shadow_strength.clamp(0.0, 1.0),
            shadow_radius: if light.shadow_radius.is_finite() { light.shadow_radius.max(0.0) } else { 0.0 },
            normal_bias: if light.shadow_normal_bias.is_finite() { light.shadow_normal_bias } else { 0.0 },
            blur_samples: light.shadow_blur_samples,
            map_type: shadow_map_type,
            bias_override: light.shadow_bias,
            depth_bias,
            cube_center,
            light_position,
            averaged: matches!(shape, Shape::Area { .. }),
        });
    }
    Ok(plans)
}

fn area_sample(index: u32, samples: u32) -> [f32; 2] {
    let half_cell = 0.5 / samples as f32;
    let across = index as f32 / samples as f32 + half_cell;
    let down = index.reverse_bits() as f32 / 4_294_967_296.0 + half_cell;
    [across * 2.0 - 1.0, down * 2.0 - 1.0]
}

fn direction(delta: Vec3, name: &str) -> Result<Vec3> {
    if !delta.is_finite() {
        return Err(Error::new(format!("{name} its position or target is not finite")));
    }
    if delta.length_squared() == 0.0 {
        return Err(Error::new(format!(
            "{name} its position and target coincide; move one of them or set castShadow to false"
        )));
    }
    Ok(delta.normalize())
}

fn depth_range(position: Vec3, center: Vec3, radius: f32) -> (f32, f32) {
    let distance = position.distance(center);
    let far = (distance + radius) * FAR_MARGIN;
    ((distance - radius).max(far * MIN_NEAR_FRACTION), far)
}

pub(crate) fn stable_up(axis: Vec3) -> Vec3 {
    if axis.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y }
}

pub(crate) fn cube_face(direction: Vec3) -> usize {
    let (x, y, z) = (direction.x.abs(), direction.y.abs(), direction.z.abs());
    if x >= y && x >= z {
        usize::from(direction.x < 0.0)
    } else if y >= z {
        2 + usize::from(direction.y < 0.0)
    } else {
        4 + usize::from(direction.z < 0.0)
    }
}

pub(crate) struct ShadowLayer {
    view_projection: Mat4,
    depth: Vec<f32>,
    size: usize,
    bias_override: Option<f32>,
    min_depth: f32,
}

pub(crate) struct Casters<'a> {
    pub(crate) positions: &'a [Vec3],
    pub(crate) corners: &'a [[u32; 3]],
    pub(crate) parts: Vec<CasterPart>,
}

pub(crate) struct CasterPart {
    pub(crate) corners: Range<usize>,
    pub(crate) bounds: [Vec3; 2],
    pub(crate) clip_planes: Vec<Vec4>,
}

const CUTS: usize = MAX_CLIP_PLANES + 1;

type Cuts = [f32; CUTS];

const BAND_ROWS: usize = 32;

struct Batch {
    triangles: Vec<([Vec3; 3], [usize; 4])>,
    bands: Vec<Vec<u32>>,
    min_z: f32,
}

impl Batch {
    fn project(casters: &Casters, clips: &[Vec4], unit: &Unit, size: usize) -> Self {
        let mut raw = Vec::with_capacity(unit.iter().map(|(_, corners)| corners.len()).sum());
        let size_f = size as f32;
        for (part, corners) in unit {
            let clip_planes = &casters.parts[*part].clip_planes;
            if clip_planes.is_empty() {
                for face in &casters.corners[corners.clone()] {
                    let clip = face.map(|index| clips[index as usize]);
                    project_unclipped(clip, size_f, &mut raw);
                }
            } else {
                let active_cuts = clip_planes.len().min(CUTS);
                for face in &casters.corners[corners.clone()] {
                    let clip = face.map(|index| clips[index as usize]);
                    let codes = clip.map(clip_code);
                    if (codes[0] & codes[1] & codes[2]) != 0 {
                        continue;
                    }
                    let cuts = face.map(|index| {
                        let pos = casters.positions[index as usize];
                        let mut cuts = [0.0; CUTS];
                        for (cut, plane) in cuts[..active_cuts].iter_mut().zip(clip_planes) {
                            *cut = plane.truncate().dot(pos) + plane.w;
                        }
                        cuts
                    });
                    project_clipped(clip, cuts, active_cuts, codes, size_f, &mut raw);
                }
            }
        }
        let mut bands: Vec<Vec<u32>> = vec![Vec::new(); size.div_ceil(BAND_ROWS)];
        let mut triangles = Vec::with_capacity(raw.len());
        let mut min_z = f32::INFINITY;
        for triangle in raw {
            if let Some(bounds) = pixel_bounds(&triangle, size) {
                min_z = min_z.min(triangle[0].z.min(triangle[1].z).min(triangle[2].z));
                let index = triangles.len() as u32;
                let [_, min_y, _, max_y] = bounds;
                for band in &mut bands[min_y / BAND_ROWS..=(max_y - 1) / BAND_ROWS] {
                    band.push(index);
                }
                triangles.push((triangle, bounds));
            }
        }
        Self { triangles, bands, min_z }
    }
}

impl ShadowLayer {
    fn build(
        casters: &Casters,
        view_projection: Mat4,
        size: usize,
        bias_override: Option<f32>,
        threads: usize,
    ) -> Self {
        let mut depth = vec![f32::INFINITY; size * size];
        let visible = casters
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| !outside(part.bounds, &view_projection))
            .map(|(index, part)| (index, part.corners.clone()));
        let units = units(visible);
        let mut min_depth = f32::INFINITY;
        if !units.is_empty() {
            let clips = clip_positions(casters.positions, view_projection, threads);
            let batches =
                parallel::map(units.len(), threads, |index| Batch::project(casters, &clips, &units[index], size));
            let raw_min = batches.iter().fold(f32::INFINITY, |m, batch| m.min(batch.min_z));
            if raw_min.is_finite() {
                min_depth = raw_min - MIN_DEPTH_MARGIN;
            }
            let bands = depth.chunks_mut(BAND_ROWS * size).enumerate().collect();
            parallel::for_each(bands, threads, |(band, rows): (usize, &mut [f32])| {
                for batch in &batches {
                    for &triangle in &batch.bands[band] {
                        let (verts, bounds) = batch.triangles[triangle as usize];
                        rasterize(rows, size, band * BAND_ROWS, verts, bounds);
                    }
                }
            });
        }
        Self { view_projection, depth, size, bias_override, min_depth }
    }
}

pub(crate) fn depth_map(casters: &Casters, view_projection: Mat4, size: usize, threads: usize) -> Vec<f32> {
    ShadowLayer::build(casters, view_projection, size, None, threads).depth
}

#[inline(always)]
fn to_screen(corner: Vec4, size: f32) -> Vec3 {
    let inv_w = corner.w.recip();
    let x = corner.x * inv_w;
    let y = corner.y * inv_w;
    let z = corner.z * inv_w;
    Vec3::new((x * 0.5 + 0.5) * size, (0.5 - y * 0.5) * size, z)
}

fn clip_vec4(polygon: &[Vec4], out: &mut [Vec4; 6], inside: impl Fn(Vec4) -> f32) -> usize {
    let len = polygon.len();
    let mut count = 0;
    for index in 0..len {
        let a = polygon[index];
        let b = polygon[(index + 1) % len];
        let (da, db) = (inside(a), inside(b));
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

fn project_unclipped(corners: [Vec4; 3], size: f32, out: &mut Vec<[Vec3; 3]>) {
    let [code_a, code_b, code_c] = corners.map(clip_code);
    if (code_a & code_b & code_c) != 0 {
        return;
    }
    if ((code_a | code_b | code_c) & 0b11_0000) == 0 {
        out.push([to_screen(corners[0], size), to_screen(corners[1], size), to_screen(corners[2], size)]);
        return;
    }
    let mut polygon = [Vec4::ZERO; 6];
    let mut spare = [Vec4::ZERO; 6];
    polygon[0] = corners[0];
    polygon[1] = corners[1];
    polygon[2] = corners[2];
    let len = clip_vec4(&polygon[..3], &mut spare, |corner| corner.z);
    if len < 3 {
        return;
    }
    let len = clip_vec4(&spare[..len], &mut polygon, |corner| corner.w - corner.z);
    if len < 3 {
        return;
    }
    let first = to_screen(polygon[0], size);
    for index in 1..len - 1 {
        out.push([first, to_screen(polygon[index], size), to_screen(polygon[index + 1], size)]);
    }
}

fn project_clipped(
    corners: [Vec4; 3],
    cuts: [Cuts; 3],
    active_cuts: usize,
    [code_a, code_b, code_c]: [u8; 3],
    size: f32,
    out: &mut Vec<[Vec3; 3]>,
) {
    let hidden = |plane: usize| cuts.iter().all(|at| at[plane] < 0.0);
    if (0..active_cuts).any(hidden) {
        return;
    }
    let mut polygon = [(Vec4::ZERO, [0.0; CUTS]); CUTS + 5];
    let mut spare = polygon;
    for (slot, corner) in polygon.iter_mut().zip(corners.into_iter().zip(cuts)) {
        *slot = corner;
    }
    let mut len = 3;
    let mut needs_depth_clip = ((code_a | code_b | code_c) & 0b11_0000) != 0;
    for plane in 0..active_cuts {
        if polygon[..len].iter().any(|(_, at)| at[plane] < 0.0) {
            len = clip(&polygon[..len], &mut spare, |(_, at)| at[plane]);
            std::mem::swap(&mut polygon, &mut spare);
            needs_depth_clip = true;
            if len < 3 {
                return;
            }
        }
    }
    if needs_depth_clip {
        len = clip(&polygon[..len], &mut spare, |(corner, _)| corner.z);
        if len < 3 {
            return;
        }
        len = clip(&spare[..len], &mut polygon, |(corner, _)| corner.w - corner.z);
        if len < 3 {
            return;
        }
    }
    let first = to_screen(polygon[0].0, size);
    for index in 1..len - 1 {
        out.push([first, to_screen(polygon[index].0, size), to_screen(polygon[index + 1].0, size)]);
    }
}

fn clip(polygon: &[(Vec4, Cuts)], out: &mut [(Vec4, Cuts)], inside: impl Fn((Vec4, Cuts)) -> f32) -> usize {
    let len = polygon.len();
    let mut count = 0;
    for index in 0..len {
        let (a, b) = (polygon[index], polygon[(index + 1) % len]);
        let (da, db) = (inside(a), inside(b));
        if da >= 0.0 {
            out[count] = a;
            count += 1;
        }
        if (da >= 0.0) != (db >= 0.0) {
            // why: two triangles walk their shared edge in opposite directions, and must cut it at the same point.
            let (from, to, t) = if da >= 0.0 { (a, b, da / (da - db)) } else { (b, a, db / (db - da)) };
            let cuts = std::array::from_fn(|plane| from.1[plane] + (to.1[plane] - from.1[plane]) * t);
            out[count] = (from.0.lerp(to.0, t), cuts);
            count += 1;
        }
    }
    count
}

#[derive(Clone, Copy)]
struct FilterParams {
    size_f: f32,
    hi: f32,
    interior_hi: f32,
    max_texel: i32,
    normal_offset_scale: f32,
    effective_pcss: f32,
    pcss_max_radius: f32,
    pcss_min_radius: f32,
    pcss_min_search: f32,
    tap_count: usize,
    inv_tap_count: f32,
    blur_filter_radius: f32,
    effective_softness: f32,
    unit_softness: bool,
    inv_layers: f32,
}

impl FilterParams {
    fn from_plan(plan: &Plan, layer_count: usize) -> Self {
        let size_f = plan.size as f32;
        let softness_min1 = plan.softness.max(1.0);
        let effective_pcss = if plan.shadow_radius > 0.0 {
            plan.shadow_radius
        } else if matches!(plan.map_type, ShadowMapType::Vsm | ShadowMapType::Pcss) {
            0.04
        } else {
            0.0
        };
        let pcss_max_radius = pcss_max_radius(size_f);
        let pcss_min_radius = (0.5 * softness_min1).min(pcss_max_radius);
        let pcss_min_search = pcss_min_radius.max(1.5).min(pcss_max_radius);
        let tap_count = if plan.blur_samples > 0 {
            (plan.blur_samples as usize).clamp(1, PCSS_PCF_TAPS.len())
        } else {
            PCSS_PCF_TAPS.len()
        };
        let base_radius = if plan.map_type == ShadowMapType::PcfSoft { 2.0 } else { 1.25 };
        let effective_softness =
            if plan.map_type == ShadowMapType::PcfSoft { softness_min1 * 1.5 } else { plan.softness };
        Self {
            size_f,
            hi: size_f - 0.5,
            interior_hi: size_f - 1.5,
            max_texel: plan.size as i32 - 1,
            normal_offset_scale: 1.5 * softness_min1,
            effective_pcss,
            pcss_max_radius,
            pcss_min_radius,
            pcss_min_search,
            tap_count,
            inv_tap_count: 1.0 / tap_count as f32,
            blur_filter_radius: softness_min1 * base_radius,
            effective_softness,
            unit_softness: (effective_softness - 1.0).abs() < 1e-6,
            inv_layers: if layer_count > 0 { 1.0 / layer_count as f32 } else { 0.0 },
        }
    }
}

pub(crate) struct LightShadow {
    plan: Plan,
    params: FilterParams,
    layers: Vec<ShadowLayer>,
}

impl LightShadow {
    pub(crate) fn rasterize(plan: Plan, casters: &Casters, threads: usize) -> Self {
        let layers: Vec<ShadowLayer> = plan
            .view_projections
            .iter()
            .map(|vp| ShadowLayer::build(casters, *vp, plan.size, plan.bias_override, threads))
            .collect();
        let params = FilterParams::from_plan(&plan, layers.len());
        Self { plan, params, layers }
    }

    pub(crate) fn factor(&self, position: Vec3, normal: Vec3) -> f32 {
        if self.plan.strength <= 0.0 {
            return 1.0;
        }
        let origin = if self.plan.shadow_radius > 0.0 || self.plan.averaged {
            self.plan.light_position
        } else {
            self.plan.cube_center
        };
        let texel = origin.map_or(self.plan.texel, |origin| self.plan.texel * position.distance(origin));
        let offset = position + normal * (texel * self.params.normal_offset_scale + self.plan.normal_bias);
        if self.plan.averaged {
            let mut lit = 0.0;
            for layer in &self.layers {
                lit += self.layer_factor(layer, offset, texel);
            }
            return lit * self.params.inv_layers;
        }
        let face = self.plan.cube_center.map_or(0, |center| cube_face(offset - center));
        self.layer_factor(&self.layers[face], offset, texel)
    }

    fn layer_factor(&self, layer: &ShadowLayer, offset: Vec3, texel: f32) -> f32 {
        if layer.min_depth == f32::INFINITY {
            return 1.0;
        }
        let p = &self.params;
        let clip: Vec4 = layer.view_projection * offset.extend(1.0);
        let size = p.size_f;
        let (mut u, mut v, z) = match self.plan.depth_bias {
            DepthBias::Orthographic => ((clip.x * 0.5 + 0.5) * size, (0.5 - clip.y * 0.5) * size, clip.z),
            DepthBias::Perspective { .. } => {
                let inv_w = clip.w.recip();
                ((clip.x * inv_w * 0.5 + 0.5) * size, (0.5 - clip.y * inv_w * 0.5) * size, clip.z * inv_w)
            }
        };
        if self.plan.cube_center.is_some() {
            (u, v) = (u.clamp(0.0, size.next_down()), v.clamp(0.0, size.next_down()));
        }
        if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || !(0.0..=1.0).contains(&z) {
            return 1.0;
        }
        let bias = layer.bias_override.unwrap_or_else(|| self.plan.depth_bias.value(z));
        if layer.min_depth + bias >= z && layer.min_depth >= z - bias {
            return 1.0;
        }
        if p.effective_pcss > 0.0 {
            let z_compare = z - bias;
            let search_radius = match self.plan.depth_bias {
                DepthBias::Orthographic => (p.effective_pcss * 2.0 / texel).clamp(p.pcss_min_search, p.pcss_max_radius),
                DepthBias::Perspective { .. } => (p.effective_pcss / texel).clamp(p.pcss_min_search, p.pcss_max_radius),
            };
            let mut blocker_sum = 0.0;
            let mut blocker_count = 0u32;
            let search_interior = u >= search_radius
                && u + search_radius <= size - 1.0
                && v >= search_radius
                && v + search_radius <= size - 1.0;
            if search_interior {
                for &(ox, oy) in &PCSS_BLOCKER_TAPS {
                    let sx = (u + ox * search_radius) as usize;
                    let sy = (v + oy * search_radius) as usize;
                    let sample_z = layer.depth[sy * layer.size + sx];
                    if sample_z < z_compare {
                        blocker_sum += sample_z;
                        blocker_count += 1;
                    }
                }
            } else {
                let max_texel = p.max_texel;
                for &(ox, oy) in &PCSS_BLOCKER_TAPS {
                    let sx = ((u + ox * search_radius).floor() as i32).clamp(0, max_texel) as usize;
                    let sy = ((v + oy * search_radius).floor() as i32).clamp(0, max_texel) as usize;
                    let sample_z = layer.depth[sy * layer.size + sx];
                    if sample_z < z_compare {
                        blocker_sum += sample_z;
                        blocker_count += 1;
                    }
                }
            }
            let raw = if blocker_count == 0 {
                1.0
            } else {
                let avg_blocker = blocker_sum / blocker_count as f32;
                let penumbra_texels = match self.plan.depth_bias {
                    DepthBias::Orthographic => p.effective_pcss * (z_compare - avg_blocker).max(0.0) * 2.0 * size,
                    DepthBias::Perspective { offset: bias_offset, .. } => {
                        let gap_ratio = ((z_compare - avg_blocker) / (bias_offset - z_compare)).max(0.0);
                        (p.effective_pcss * gap_ratio) / texel
                    }
                };
                let filter_radius = penumbra_texels.clamp(p.pcss_min_radius, p.pcss_max_radius);
                sample_pcf_taps(layer, u, v, z, bias, filter_radius, p)
            };
            return 1.0 - self.plan.strength * (1.0 - raw);
        }
        if self.plan.map_type == ShadowMapType::Basic {
            let sx = (u.floor() as i32).clamp(0, p.max_texel) as usize;
            let sy = (v.floor() as i32).clamp(0, p.max_texel) as usize;
            let raw = if layer.depth[sy * layer.size + sx] + bias >= z { 1.0 } else { 0.0 };
            return 1.0 - self.plan.strength * (1.0 - raw);
        }
        if self.plan.blur_samples > 0 {
            let raw = sample_pcf_taps(layer, u, v, z, bias, p.blur_filter_radius, p);
            return 1.0 - self.plan.strength * (1.0 - raw);
        }
        let px = u - 0.5;
        let py = v - 0.5;
        let x0 = px.floor();
        let y0 = py.floor();
        let fx = px - x0;
        let fy = py - y0;
        let raw = if p.unit_softness {
            let x0 = x0 as i32;
            let y0 = y0 as i32;
            let wx = [1.0 - fx, 1.0, 1.0, fx];
            let wy = [1.0 - fy, 1.0, 1.0, fy];
            let max = p.max_texel;
            if x0 >= 1 && x0 + 2 <= max && y0 >= 1 && y0 + 2 <= max {
                pcf4x4_interior(&layer.depth, layer.size, (x0 - 1) as usize, (y0 - 1) as usize, wx, wy, z, bias)
            } else {
                let mut lit = 0.0;
                let inside = x0 >= 1 && x0 + 2 <= max;
                for (iy, &wy) in wy.iter().enumerate() {
                    let sy = (y0 + iy as i32 - 1).clamp(0, max) as usize;
                    let row = &layer.depth[sy * layer.size..(sy + 1) * layer.size];
                    let taps = if inside {
                        Vec4::from_slice(&row[x0 as usize - 1..])
                    } else {
                        Vec4::from_array([-1, 0, 1, 2].map(|step| row[(x0 + step).clamp(0, max) as usize]))
                    };
                    let open = (taps + bias).cmpge(Vec4::splat(z));
                    let shares = Vec4::select(open, Vec4::from_array(wx) * wy, Vec4::ZERO).to_array();
                    lit = shares.iter().fold(lit, |lit, share| lit + share);
                }
                lit / 9.0
            }
        } else {
            let w0x = 2.0 - fx;
            let w1x = 1.0 + fx;
            let w0y = 2.0 - fy;
            let w1y = 1.0 + fy;
            let hi = p.hi;
            let u0 = (u + (-1.0 - fx + 1.0 / w0x) * p.effective_softness).clamp(0.5, hi);
            let u1 = (u + (1.0 - fx + fx / w1x) * p.effective_softness).clamp(0.5, hi);
            let v0 = (v + (-1.0 - fy + 1.0 / w0y) * p.effective_softness).clamp(0.5, hi);
            let v1 = (v + (1.0 - fy + fy / w1y) * p.effective_softness).clamp(0.5, hi);
            let s00 = compare_bilinear(layer, u0, v0, z, bias);
            let s10 = compare_bilinear(layer, u1, v0, z, bias);
            let s01 = compare_bilinear(layer, u0, v1, z, bias);
            let s11 = compare_bilinear(layer, u1, v1, z, bias);
            ((w0x * s00 + w1x * s10) * w0y + (w0x * s01 + w1x * s11) * w1y) / 9.0
        };
        1.0 - self.plan.strength * (1.0 - raw)
    }
}

#[inline(always)]
fn sample_pcf_taps(
    layer: &ShadowLayer,
    u: f32,
    v: f32,
    z: f32,
    bias: f32,
    filter_radius: f32,
    p: &FilterParams,
) -> f32 {
    let taps = &PCSS_PCF_TAPS[..p.tap_count];
    let interior = u - filter_radius >= 0.5
        && u + filter_radius <= p.interior_hi
        && v - filter_radius >= 0.5
        && v + filter_radius <= p.interior_hi;
    let mut lit = 0.0;
    if interior {
        for &(ox, oy) in taps {
            lit += compare_bilinear_interior(layer, u + ox * filter_radius, v + oy * filter_radius, z, bias);
        }
    } else {
        let hi = p.hi;
        for &(ox, oy) in taps {
            let su = (u + ox * filter_radius).clamp(0.5, hi);
            let sv = (v + oy * filter_radius).clamp(0.5, hi);
            lit += compare_bilinear(layer, su, sv, z, bias);
        }
    }
    lit * p.inv_tap_count
}

#[inline(always)]
fn pcf4x4_interior(
    depth: &[f32],
    size: usize,
    x_start: usize,
    y_start: usize,
    wx: [f32; 4],
    wy: [f32; 4],
    z: f32,
    bias: f32,
) -> f32 {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
        unsafe { simd_neon::pcf4x4_interior(depth, size, x_start, y_start, wx, wy, z, bias) }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
            unsafe { simd_avx2::pcf4x4_interior(depth, size, x_start, y_start, wx, wy, z, bias) }
        } else if std::arch::is_x86_feature_detected!("sse4.1") {
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            unsafe { simd_sse41::pcf4x4_interior(depth, size, x_start, y_start, wx, wy, z, bias) }
        } else {
            pcf4x4_interior_scalar(depth, size, x_start, y_start, wx, wy, z, bias)
        }
    }
    #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
    pcf4x4_interior_scalar(depth, size, x_start, y_start, wx, wy, z, bias)
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
#[inline(always)]
fn pcf4x4_interior_scalar(
    depth: &[f32],
    size: usize,
    x_start: usize,
    y_start: usize,
    wx: [f32; 4],
    wy: [f32; 4],
    z: f32,
    bias: f32,
) -> f32 {
    let mut col_sum = Vec4::ZERO;
    let z_v = Vec4::splat(z);
    for (row_idx, &wy_val) in wy.iter().enumerate() {
        let base = (y_start + row_idx) * size + x_start;
        let taps = Vec4::from_slice(&depth[base..base + 4]);
        let open = (taps + bias).cmpge(z_v);
        col_sum += Vec4::select(open, Vec4::splat(wy_val), Vec4::ZERO);
    }
    (col_sum * Vec4::from_array(wx)).element_sum() / 9.0
}

#[inline(always)]
fn compare_bilinear_interior(layer: &ShadowLayer, u: f32, v: f32, z: f32, bias: f32) -> f32 {
    let px = u - 0.5;
    let py = v - 0.5;
    let x0 = px as usize;
    let y0 = py as usize;
    let fx = px - x0 as f32;
    let fy = py - y0 as f32;
    let row0 = y0 * layer.size + x0;
    let row1 = row0 + layer.size;
    let d00 = f32::from(u8::from(layer.depth[row0] + bias >= z));
    let d10 = f32::from(u8::from(layer.depth[row0 + 1] + bias >= z));
    let d01 = f32::from(u8::from(layer.depth[row1] + bias >= z));
    let d11 = f32::from(u8::from(layer.depth[row1 + 1] + bias >= z));
    let top = d00 + (d10 - d00) * fx;
    let bot = d01 + (d11 - d01) * fx;
    top + (bot - top) * fy
}

#[inline(always)]
fn compare_bilinear(layer: &ShadowLayer, u: f32, v: f32, z: f32, bias: f32) -> f32 {
    let max = layer.size as i32 - 1;
    let px = (u - 0.5).clamp(0.0, max as f32);
    let py = (v - 0.5).clamp(0.0, max as f32);
    let x0 = px as i32;
    let y0 = py as i32;
    let x1 = (x0 + 1).min(max);
    let y1 = (y0 + 1).min(max);
    let fx = px - x0 as f32;
    let fy = py - y0 as f32;
    let row0 = y0 as usize * layer.size;
    let row1 = y1 as usize * layer.size;
    let x0u = x0 as usize;
    let x1u = x1 as usize;
    let d00 = f32::from(u8::from(layer.depth[row0 + x0u] + bias >= z));
    let d10 = f32::from(u8::from(layer.depth[row0 + x1u] + bias >= z));
    let d01 = f32::from(u8::from(layer.depth[row1 + x0u] + bias >= z));
    let d11 = f32::from(u8::from(layer.depth[row1 + x1u] + bias >= z));
    let top = d00 + (d10 - d00) * fx;
    let bot = d01 + (d11 - d01) * fx;
    top + (bot - top) * fy
}

const SAMPLE_SLACK: f32 = 1.0 / 64.0;

fn pixel_bounds([a, b, c]: &[Vec3; 3], size: usize) -> Option<[usize; 4]> {
    if cross2(*b - *a, *c - *a).abs() < 1e-12 {
        return None;
    }
    let low = a.min(*b).min(*c) - 0.5 - SAMPLE_SLACK;
    let high = a.max(*b).max(*c) + 0.5 + SAMPLE_SLACK;
    let side = |value: f32| (value.max(0.0) as usize).min(size);
    let bounds = [side(low.x.ceil()), side(low.y.ceil()), side(high.x.floor()), side(high.y.floor())];
    (bounds[0] < bounds[2] && bounds[1] < bounds[3]).then_some(bounds)
}

fn rasterize(band: &mut [f32], size: usize, first_row: usize, triangle: [Vec3; 3], bounds: [usize; 4]) {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
        unsafe { simd_neon::rasterize(band, size, first_row, triangle, bounds) };
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: `is_x86_feature_detected!("avx2")` guarantees AVX2 support on this CPU.
            unsafe { simd_avx2::rasterize(band, size, first_row, triangle, bounds) };
        } else if std::arch::is_x86_feature_detected!("sse4.1") {
            // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
            unsafe { simd_sse41::rasterize(band, size, first_row, triangle, bounds) };
        } else {
            rasterize_scalar(band, size, first_row, triangle, bounds);
        }
    }
    #[cfg(not(any(all(target_arch = "aarch64", target_feature = "neon"), target_arch = "x86_64")))]
    rasterize_scalar(band, size, first_row, triangle, bounds);
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn rasterize_scalar(band: &mut [f32], size: usize, first_row: usize, triangle: [Vec3; 3], bounds: [usize; 4]) {
    let [min_x, min_y, max_x, max_y] = bounds;
    let min_y = min_y.max(first_row);
    let max_y = max_y.min(first_row + band.len() / size);
    let [a, b, c] = triangle;
    let scale = 1.0 / cross2(b - a, c - a);
    let (edge0, edge1) = (c - b, a - c);
    let lane_offsets = Vec4::new(0.0, 1.0, 2.0, 3.0);
    let az = Vec4::splat(a.z);
    let bz = Vec4::splat(b.z);
    let cz = Vec4::splat(c.z);
    let zero = Vec4::ZERO;
    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        let row0 = edge0.x * (py - b.y);
        let row1 = edge1.x * (py - c.y);
        let start = (y - first_row) * size;
        let cells = &mut band[start + min_x..start + max_x];
        let base_px = min_x as f32 + 0.5;
        let (chunks, rem) = cells.as_chunks_mut::<4>();
        let mut col = 0usize;
        for chunk in chunks {
            let pxs = Vec4::splat(base_px + col as f32) + lane_offsets;
            let w0 = (row0 - edge0.y * (pxs - b.x)) * scale;
            let w1 = (row1 - edge1.y * (pxs - c.x)) * scale;
            let w2 = Vec4::ONE - w0 - w1;
            let z = w0 * az + w1 * bz + w2 * cz;
            let cur = Vec4::from_slice(chunk);
            let mask = w0.cmpge(zero) & w1.cmpge(zero) & w2.cmpge(zero) & z.cmplt(cur);
            if mask.any() {
                Vec4::select(mask, z, cur).write_to_slice(chunk);
            }
            col += 4;
        }
        for (i, cell) in rem.iter_mut().enumerate() {
            let px = base_px + (col + i) as f32;
            let w0 = (row0 - edge0.y * (px - b.x)) * scale;
            let w1 = (row1 - edge1.y * (px - c.x)) * scale;
            let w2 = 1.0 - w0 - w1;
            let z = w0 * a.z + w1 * b.z + w2 * c.z;
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 && z < *cell {
                *cell = z;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod simd_sse41 {
    use std::arch::x86_64::*;

    use glam::Vec3;

    use super::cross2;

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn pcf4x4_interior(
        depth: &[f32],
        size: usize,
        x_start: usize,
        y_start: usize,
        wx: [f32; 4],
        wy: [f32; 4],
        z: f32,
        bias: f32,
    ) -> f32 {
        let z_v = _mm_set1_ps(z);
        let bias_v = _mm_set1_ps(bias);
        let mut col_sum = _mm_setzero_ps();
        for (row_idx, &wy_val) in wy.iter().enumerate() {
            let base = (y_start + row_idx) * size + x_start;
            // SAFETY: caller verified `y_start + 3 < size` and `x_start + 3 < size`.
            let taps = unsafe { _mm_loadu_ps(depth.as_ptr().add(base)) };
            let open = _mm_cmpge_ps(_mm_add_ps(taps, bias_v), z_v);
            col_sum = _mm_add_ps(col_sum, _mm_and_ps(open, _mm_set1_ps(wy_val)));
        }
        // SAFETY: `wx` has 4 contiguous `f32` elements.
        let wx_v = unsafe { _mm_loadu_ps(wx.as_ptr()) };
        let weighted = _mm_mul_ps(col_sum, wx_v);
        let mut lanes = [0.0f32; 4];
        // SAFETY: `lanes` has 4 contiguous `f32` elements.
        unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), weighted) };
        (lanes[0] + lanes[1] + lanes[2] + lanes[3]) / 9.0
    }

    #[target_feature(enable = "sse4.1")]
    pub(super) unsafe fn rasterize(
        band: &mut [f32],
        size: usize,
        first_row: usize,
        triangle: [Vec3; 3],
        bounds: [usize; 4],
    ) {
        let [min_x, min_y, max_x, max_y] = bounds;
        let min_y = min_y.max(first_row);
        let max_y = max_y.min(first_row + band.len() / size);
        let [a, b, c] = triangle;
        let scale = 1.0 / cross2(b - a, c - a);
        let (edge0, edge1) = (c - b, a - c);
        let lane_offsets = _mm_setr_ps(0.0, 1.0, 2.0, 3.0);
        let scale_v = _mm_set1_ps(scale);
        let e0y_v = _mm_set1_ps(edge0.y);
        let e1y_v = _mm_set1_ps(edge1.y);
        let bx_v = _mm_set1_ps(b.x);
        let cx_v = _mm_set1_ps(c.x);
        let az_v = _mm_set1_ps(a.z);
        let bz_v = _mm_set1_ps(b.z);
        let cz_v = _mm_set1_ps(c.z);
        let zero_v = _mm_setzero_ps();
        let one_v = _mm_set1_ps(1.0);
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let row0 = edge0.x * (py - b.y);
            let row1 = edge1.x * (py - c.y);
            let row0_v = _mm_set1_ps(row0);
            let row1_v = _mm_set1_ps(row1);
            let start = (y - first_row) * size;
            let cells = &mut band[start + min_x..start + max_x];
            let base_px = min_x as f32 + 0.5;
            let (chunks, rem) = cells.as_chunks_mut::<4>();
            let mut col = 0usize;
            for chunk in chunks {
                let pxs = _mm_add_ps(_mm_set1_ps(base_px + col as f32), lane_offsets);
                let w0 = _mm_mul_ps(_mm_sub_ps(row0_v, _mm_mul_ps(e0y_v, _mm_sub_ps(pxs, bx_v))), scale_v);
                let w1 = _mm_mul_ps(_mm_sub_ps(row1_v, _mm_mul_ps(e1y_v, _mm_sub_ps(pxs, cx_v))), scale_v);
                let w2 = _mm_sub_ps(_mm_sub_ps(one_v, w0), w1);
                let inside = _mm_and_ps(
                    _mm_and_ps(_mm_cmpge_ps(w0, zero_v), _mm_cmpge_ps(w1, zero_v)),
                    _mm_cmpge_ps(w2, zero_v),
                );
                if _mm_movemask_ps(inside) != 0 {
                    let z = _mm_add_ps(_mm_add_ps(_mm_mul_ps(w0, az_v), _mm_mul_ps(w1, bz_v)), _mm_mul_ps(w2, cz_v));
                    // SAFETY: `chunk` is `&mut [f32; 4]`.
                    let cur = unsafe { _mm_loadu_ps(chunk.as_ptr()) };
                    let mask = _mm_and_ps(inside, _mm_cmplt_ps(z, cur));
                    if _mm_movemask_ps(mask) != 0 {
                        let out = _mm_blendv_ps(cur, z, mask);
                        // SAFETY: `chunk` is `&mut [f32; 4]`.
                        unsafe { _mm_storeu_ps(chunk.as_mut_ptr(), out) };
                    }
                }
                col += 4;
            }
            for (i, cell) in rem.iter_mut().enumerate() {
                let px = base_px + (col + i) as f32;
                let w0 = (row0 - edge0.y * (px - b.x)) * scale;
                let w1 = (row1 - edge1.y * (px - c.x)) * scale;
                let w2 = 1.0 - w0 - w1;
                let z = w0 * a.z + w1 * b.z + w2 * c.z;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 && z < *cell {
                    *cell = z;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod simd_avx2 {
    use std::arch::x86_64::*;

    use glam::Vec3;

    use super::cross2;

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn pcf4x4_interior(
        depth: &[f32],
        size: usize,
        x_start: usize,
        y_start: usize,
        wx: [f32; 4],
        wy: [f32; 4],
        z: f32,
        bias: f32,
    ) -> f32 {
        let z_v = _mm_set1_ps(z);
        let bias_v = _mm_set1_ps(bias);
        let mut col_sum = _mm_setzero_ps();
        for (row_idx, &wy_val) in wy.iter().enumerate() {
            let base = (y_start + row_idx) * size + x_start;
            // SAFETY: caller verified `y_start + 3 < size` and `x_start + 3 < size`.
            let taps = unsafe { _mm_loadu_ps(depth.as_ptr().add(base)) };
            let open = _mm_cmpge_ps(_mm_add_ps(taps, bias_v), z_v);
            col_sum = _mm_add_ps(col_sum, _mm_and_ps(open, _mm_set1_ps(wy_val)));
        }
        // SAFETY: `wx` has 4 contiguous `f32` elements.
        let wx_v = unsafe { _mm_loadu_ps(wx.as_ptr()) };
        let weighted = _mm_mul_ps(col_sum, wx_v);
        let mut lanes = [0.0f32; 4];
        // SAFETY: `lanes` has 4 contiguous `f32` elements.
        unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), weighted) };
        (lanes[0] + lanes[1] + lanes[2] + lanes[3]) / 9.0
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn rasterize(
        band: &mut [f32],
        size: usize,
        first_row: usize,
        triangle: [Vec3; 3],
        bounds: [usize; 4],
    ) {
        let [min_x, min_y, max_x, max_y] = bounds;
        let min_y = min_y.max(first_row);
        let max_y = max_y.min(first_row + band.len() / size);
        let [a, b, c] = triangle;
        let scale = 1.0 / cross2(b - a, c - a);
        let (edge0, edge1) = (c - b, a - c);
        let lane_offsets = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
        let scale_v = _mm256_set1_ps(scale);
        let e0y_v = _mm256_set1_ps(edge0.y);
        let e1y_v = _mm256_set1_ps(edge1.y);
        let bx_v = _mm256_set1_ps(b.x);
        let cx_v = _mm256_set1_ps(c.x);
        let az_v = _mm256_set1_ps(a.z);
        let bz_v = _mm256_set1_ps(b.z);
        let cz_v = _mm256_set1_ps(c.z);
        let zero_v = _mm256_setzero_ps();
        let one_v = _mm256_set1_ps(1.0);
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let row0 = edge0.x * (py - b.y);
            let row1 = edge1.x * (py - c.y);
            let row0_v = _mm256_set1_ps(row0);
            let row1_v = _mm256_set1_ps(row1);
            let start = (y - first_row) * size;
            let cells = &mut band[start + min_x..start + max_x];
            let base_px = min_x as f32 + 0.5;
            let (chunks, rem) = cells.as_chunks_mut::<8>();
            let mut col = 0usize;
            for chunk in chunks {
                let pxs = _mm256_add_ps(_mm256_set1_ps(base_px + col as f32), lane_offsets);
                let w0 = _mm256_mul_ps(_mm256_sub_ps(row0_v, _mm256_mul_ps(e0y_v, _mm256_sub_ps(pxs, bx_v))), scale_v);
                let w1 = _mm256_mul_ps(_mm256_sub_ps(row1_v, _mm256_mul_ps(e1y_v, _mm256_sub_ps(pxs, cx_v))), scale_v);
                let w2 = _mm256_sub_ps(_mm256_sub_ps(one_v, w0), w1);
                let inside = _mm256_and_ps(
                    _mm256_and_ps(_mm256_cmp_ps::<_CMP_GE_OQ>(w0, zero_v), _mm256_cmp_ps::<_CMP_GE_OQ>(w1, zero_v)),
                    _mm256_cmp_ps::<_CMP_GE_OQ>(w2, zero_v),
                );
                if _mm256_movemask_ps(inside) != 0 {
                    let z = _mm256_add_ps(
                        _mm256_add_ps(_mm256_mul_ps(w0, az_v), _mm256_mul_ps(w1, bz_v)),
                        _mm256_mul_ps(w2, cz_v),
                    );
                    // SAFETY: `chunk` is `&mut [f32; 8]`.
                    let cur = unsafe { _mm256_loadu_ps(chunk.as_ptr()) };
                    let mask = _mm256_and_ps(inside, _mm256_cmp_ps::<_CMP_LT_OQ>(z, cur));
                    if _mm256_movemask_ps(mask) != 0 {
                        let out = _mm256_blendv_ps(cur, z, mask);
                        // SAFETY: `chunk` is `&mut [f32; 8]`.
                        unsafe { _mm256_storeu_ps(chunk.as_mut_ptr(), out) };
                    }
                }
                col += 8;
            }
            for (i, cell) in rem.iter_mut().enumerate() {
                let px = base_px + (col + i) as f32;
                let w0 = (row0 - edge0.y * (px - b.x)) * scale;
                let w1 = (row1 - edge1.y * (px - c.x)) * scale;
                let w2 = 1.0 - w0 - w1;
                let z = w0 * a.z + w1 * b.z + w2 * c.z;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 && z < *cell {
                    *cell = z;
                }
            }
        }
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd_neon {
    use std::arch::aarch64::*;

    use glam::Vec3;

    use super::cross2;

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn pcf4x4_interior(
        depth: &[f32],
        size: usize,
        x_start: usize,
        y_start: usize,
        wx: [f32; 4],
        wy: [f32; 4],
        z: f32,
        bias: f32,
    ) -> f32 {
        let z_v = vdupq_n_f32(z);
        let bias_v = vdupq_n_f32(bias);
        let zero_v = vdupq_n_f32(0.0);
        let mut col_sum = zero_v;
        for (row_idx, &wy_val) in wy.iter().enumerate() {
            let base = (y_start + row_idx) * size + x_start;
            // SAFETY: caller verified `y_start + 3 < size` and `x_start + 3 < size`.
            let taps = unsafe { vld1q_f32(depth.as_ptr().add(base)) };
            let open = vcgeq_f32(vaddq_f32(taps, bias_v), z_v);
            col_sum = vaddq_f32(col_sum, vbslq_f32(open, vdupq_n_f32(wy_val), zero_v));
        }
        // SAFETY: `wx` has 4 contiguous `f32` elements.
        let wx_v = unsafe { vld1q_f32(wx.as_ptr()) };
        vaddvq_f32(vmulq_f32(col_sum, wx_v)) / 9.0
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn rasterize(
        band: &mut [f32],
        size: usize,
        first_row: usize,
        triangle: [Vec3; 3],
        bounds: [usize; 4],
    ) {
        const OFFSETS: [f32; 4] = [0.0, 1.0, 2.0, 3.0];
        let [min_x, min_y, max_x, max_y] = bounds;
        let min_y = min_y.max(first_row);
        let max_y = max_y.min(first_row + band.len() / size);
        let [a, b, c] = triangle;
        let scale = 1.0 / cross2(b - a, c - a);
        let (edge0, edge1) = (c - b, a - c);
        // SAFETY: `OFFSETS` has 4 contiguous `f32` elements.
        let lane_offsets = unsafe { vld1q_f32(OFFSETS.as_ptr()) };
        let scale_v = vdupq_n_f32(scale);
        let e0y_v = vdupq_n_f32(edge0.y);
        let e1y_v = vdupq_n_f32(edge1.y);
        let bx_v = vdupq_n_f32(b.x);
        let cx_v = vdupq_n_f32(c.x);
        let az_v = vdupq_n_f32(a.z);
        let bz_v = vdupq_n_f32(b.z);
        let cz_v = vdupq_n_f32(c.z);
        let zero_v = vdupq_n_f32(0.0);
        let one_v = vdupq_n_f32(1.0);
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let row0 = edge0.x * (py - b.y);
            let row1 = edge1.x * (py - c.y);
            let row0_v = vdupq_n_f32(row0);
            let row1_v = vdupq_n_f32(row1);
            let start = (y - first_row) * size;
            let cells = &mut band[start + min_x..start + max_x];
            let base_px = min_x as f32 + 0.5;
            let (chunks, rem) = cells.as_chunks_mut::<4>();
            let mut col = 0usize;
            for chunk in chunks {
                let pxs = vaddq_f32(vdupq_n_f32(base_px + col as f32), lane_offsets);
                let w0 = vmulq_f32(vsubq_f32(row0_v, vmulq_f32(e0y_v, vsubq_f32(pxs, bx_v))), scale_v);
                let w1 = vmulq_f32(vsubq_f32(row1_v, vmulq_f32(e1y_v, vsubq_f32(pxs, cx_v))), scale_v);
                let w2 = vsubq_f32(vsubq_f32(one_v, w0), w1);
                let inside = vandq_u32(vandq_u32(vcgeq_f32(w0, zero_v), vcgeq_f32(w1, zero_v)), vcgeq_f32(w2, zero_v));
                if vmaxvq_u32(inside) != 0 {
                    let z = vaddq_f32(vaddq_f32(vmulq_f32(w0, az_v), vmulq_f32(w1, bz_v)), vmulq_f32(w2, cz_v));
                    // SAFETY: `chunk` is `&mut [f32; 4]`.
                    let cur = unsafe { vld1q_f32(chunk.as_ptr()) };
                    let mask = vandq_u32(inside, vcltq_f32(z, cur));
                    if vmaxvq_u32(mask) != 0 {
                        let out = vbslq_f32(mask, z, cur);
                        // SAFETY: `chunk` is `&mut [f32; 4]`.
                        unsafe { vst1q_f32(chunk.as_mut_ptr(), out) };
                    }
                }
                col += 4;
            }
            for (i, cell) in rem.iter_mut().enumerate() {
                let px = base_px + (col + i) as f32;
                let w0 = (row0 - edge0.y * (px - b.x)) * scale;
                let w1 = (row1 - edge1.y * (px - c.x)) * scale;
                let w2 = 1.0 - w0 - w1;
                let z = w0 * a.z + w1 * b.z + w2 * c.z;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 && z < *cell {
                    *cell = z;
                }
            }
        }
    }
}

fn cross2(a: Vec3, b: Vec3) -> f32 {
    a.x * b.y - a.y * b.x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::bounds_of;

    fn occluder() -> [[Vec3; 3]; 2] {
        [
            [Vec3::new(-1.0, 2.0, -1.0), Vec3::new(0.0, 2.0, -1.0), Vec3::new(0.0, 2.0, 1.0)],
            [Vec3::new(-1.0, 2.0, -1.0), Vec3::new(0.0, 2.0, 1.0), Vec3::new(-1.0, 2.0, 1.0)],
        ]
    }

    fn rasterized(plan: Plan, triangles: [[Vec3; 3]; 2]) -> LightShadow {
        let positions = triangles.as_flattened();
        let part = CasterPart { corners: 0..2, bounds: bounds_of(positions), clip_planes: Vec::new() };
        LightShadow::rasterize(plan, &Casters { positions, corners: &[[0, 1, 2], [3, 4, 5]], parts: vec![part] }, 1)
    }

    fn sun() -> Light {
        Light { position: Vec3::Y, ..Light::default() }
    }

    #[test]
    fn shadow_edge_interpolates_within_a_single_texel() {
        let plan = plan(&[sun()], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);
        let map = rasterized(plan, occluder());
        let size = DEFAULT_SIZE as f32;
        let texel_world = 8.0 / size;
        let mut samples = Vec::new();
        for step in 0..16 {
            let x = (step as f32 - 8.0) * texel_world * 0.25;
            samples.push(map.factor(Vec3::new(x, 0.0, 0.0), Vec3::Y));
        }
        let distinct_mid: usize = samples.iter().filter(|&&v| v > 0.01 && v < 0.99).count();
        let non_ninths = samples.iter().any(|&v| {
            let scaled = v * 9.0;
            (scaled - scaled.round()).abs() > 0.05
        });
        assert!(
            distinct_mid >= 6 && non_ninths,
            "shadow penumbra should interpolate sub-texel instead of snapping to k/9: {samples:?}"
        );
    }

    fn spot() -> Light {
        Light { kind: LightKind::Spot { cone_degrees: 20.0 }, position: Vec3::new(0.0, 4.0, 0.0), ..Light::default() }
    }

    fn point() -> Light {
        Light { kind: LightKind::Point, position: Vec3::new(0.0, 1.5, 0.0), ..Light::default() }
    }

    #[test]
    fn a_plan_maps_every_shadow_light_to_orthographic_or_perspective_layers() {
        let lights = [sun(), Light::default(), spot(), point(), Light { kind: LightKind::Ambient, ..Light::default() }];
        let plans = plan(&lights, Vec3::ZERO, 3.0, ShadowMapType::Pcf).expect("a plan");
        let shapes: Vec<(usize, usize)> = plans
            .iter()
            .map(|p| (p.view_projections.len(), usize::from(p.depth_bias != DepthBias::Orthographic)))
            .collect();
        assert_eq!(shapes, vec![(1, 0), (1, 0), (1, 1), (6, 1)]);
        assert_eq!(plans.iter().map(|p| p.size).collect::<Vec<_>>(), vec![2048, 2048, 1024, 1024]);
        assert!(plans[2].cube_center.is_none() && plans[3].cube_center == Some(Vec3::new(0.0, 1.5, 0.0)));
        assert!((plans[2].texel - 2.0 * (20.0_f32.to_radians()).tan() / 1024.0).abs() < 1e-9);
        assert!((plans[3].texel - 2.0 / 1024.0).abs() < 1e-9);
    }

    #[test]
    fn a_light_that_casts_no_shadow_is_skipped_and_ambient_lights_never_cast() {
        let lights = [Light { cast_shadow: false, ..sun() }, point()];
        let plans = plan(&lights, Vec3::ZERO, 3.0, ShadowMapType::Pcf).expect("a plan");
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].view_projections.len(), 6);
    }

    #[test]
    fn too_many_layers_fail_naming_the_light() {
        let lights: Vec<Light> = (0..5).map(|_| point()).collect();
        let error = plan(&lights, Vec3::ZERO, 3.0, ShadowMapType::Pcf)
            .err()
            .map(|error| error.message().to_owned())
            .unwrap_or_default();
        assert!(error.contains("24") && error.contains("light 4 (point)"), "{error}");
    }

    #[test]
    fn a_shadow_light_without_a_direction_or_with_a_bad_position_fails_naming_it() {
        let cases: [(&str, Light); 3] = [
            ("directional", Light { target: Vec3::new(3.0, 5.0, 4.0), ..Light::default() }),
            (
                "spot",
                Light {
                    kind: LightKind::Spot { cone_degrees: 20.0 },
                    target: Vec3::new(3.0, 5.0, 4.0),
                    ..Light::default()
                },
            ),
            ("point", Light { kind: LightKind::Point, position: Vec3::splat(f32::NAN), ..Light::default() }),
        ];
        for (kind, light) in cases {
            let error = plan(&[light], Vec3::ZERO, 3.0, ShadowMapType::Pcf)
                .err()
                .map(|error| error.message().to_owned())
                .unwrap_or_default();
            assert!(error.starts_with(&format!("Scene3D: light 0 ({kind}) casts a shadow but")), "{kind}: {error}");
        }
        let opt_out = Light { cast_shadow: false, target: Vec3::new(3.0, 5.0, 4.0), ..Light::default() };
        assert!(plan(&[opt_out], Vec3::ZERO, 3.0, ShadowMapType::Pcf).expect("no plan").is_empty());
    }

    #[test]
    fn cube_faces_split_directions_by_their_dominant_axis() {
        assert_eq!(cube_face(Vec3::new(2.0, -1.0, 0.5)), 0);
        assert_eq!(cube_face(Vec3::new(-2.0, 1.0, 0.5)), 1);
        assert_eq!(cube_face(Vec3::new(1.0, 2.0, -0.5)), 2);
        assert_eq!(cube_face(Vec3::new(-1.0, -2.0, 0.5)), 3);
        assert_eq!(cube_face(Vec3::new(1.0, -1.0, 2.0)), 4);
        assert_eq!(cube_face(Vec3::new(-1.0, -1.0, -2.0)), 5);
        assert_eq!(cube_face(Vec3::new(1.0, 1.0, -1.0)), 0, "ties resolve to the lower face");
    }

    fn occluder_at(y: f32) -> [[Vec3; 3]; 2] {
        occluder().map(|triangle| triangle.map(|point| point.with_y(y)))
    }

    fn penumbra_width(map: &LightShadow, span_world: f32) -> usize {
        let steps = 256;
        (0..steps)
            .filter(|&i| {
                let x = (i as f32 / (steps - 1) as f32 - 0.5) * span_world;
                let value = map.factor(Vec3::new(x, 0.0, 0.0), Vec3::Y);
                value > 0.05 && value < 0.95
            })
            .count()
    }

    #[test]
    fn pcss_cast_sharper_contact_shadow_than_elevated_shadow_and_zero_matches_baseline() {
        let base_plan = plan(&[sun()], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);
        let zero_light = Light { shadow_radius: 0.0, ..sun() };
        let zero_plan = plan(&[zero_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);
        let pcss_light = Light { shadow_radius: 0.12, ..sun() };
        let pcss_plan_near = plan(&[pcss_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);
        let pcss_plan_far = plan(&[pcss_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);

        let base_map = rasterized(base_plan, occluder_at(1.5));
        let zero_map = rasterized(zero_plan, occluder_at(1.5));
        let near_map = rasterized(pcss_plan_near, occluder_at(0.1));
        let far_map = rasterized(pcss_plan_far, occluder_at(2.0));

        for i in 0..64 {
            let x = (i as f32 - 32.0) * 0.005;
            assert_eq!(
                base_map.factor(Vec3::new(x, 0.0, 0.0), Vec3::Y).to_bits(),
                zero_map.factor(Vec3::new(x, 0.0, 0.0), Vec3::Y).to_bits(),
                "shadow_radius 0 matches omitted bit-identically"
            );
        }

        let near_width = penumbra_width(&near_map, 0.6);
        let far_width = penumbra_width(&far_map, 0.6);
        assert!(
            far_width > near_width * 2,
            "elevated occluder casts wider penumbra than contact occluder: near={near_width} far={far_width}"
        );
    }

    #[test]
    fn pcss_works_for_perspective_spot_and_point_lights() {
        let spot_light = Light { shadow_radius: 0.25, ..spot() };
        let spot_near = rasterized(
            plan(&[spot_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0),
            occluder_at(0.15),
        );
        let spot_far = rasterized(
            plan(&[spot_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0),
            occluder_at(2.0),
        );
        let spot_near_w = penumbra_width(&spot_near, 0.8);
        let spot_far_w = penumbra_width(&spot_far, 0.8);
        assert!(
            spot_far_w > spot_near_w * 2,
            "spot elevated penumbra wider than near: near={spot_near_w} far={spot_far_w}"
        );

        let point_light = Light { shadow_radius: 0.2, position: Vec3::new(0.0, 3.0, 0.0), ..point() };
        let point_near = rasterized(
            plan(&[point_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0),
            occluder_at(0.15),
        );
        let point_far = rasterized(
            plan(&[point_light], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0),
            occluder_at(1.6),
        );
        let point_near_w = penumbra_width(&point_near, 0.8);
        let point_far_w = penumbra_width(&point_far, 0.8);
        assert!(
            point_far_w > point_near_w * 2,
            "point elevated penumbra wider than near: near={point_near_w} far={point_far_w}"
        );
    }

    #[test]
    fn simd_shadow_rasterize_and_pcf_match_scalar() {
        let size = 64usize;
        let triangles = [
            [Vec3::new(3.2, 4.1, 0.35), Vec3::new(57.8, 12.4, 0.55), Vec3::new(22.5, 59.7, 0.45)],
            [Vec3::new(10.0, 8.0, 0.25), Vec3::new(45.0, 50.0, 0.65), Vec3::new(5.0, 48.0, 0.40)],
        ];
        let mut simd_buf = vec![f32::INFINITY; size * size];
        let mut scalar_buf = vec![f32::INFINITY; size * size];
        for tri in triangles {
            let bounds = pixel_bounds(&tri, size).expect("bounds");
            rasterize(&mut simd_buf, size, 0, tri, bounds);
            rasterize_scalar(&mut scalar_buf, size, 0, tri, bounds);
        }
        assert_eq!(
            simd_buf.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            scalar_buf.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        );
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("sse4.1") {
            let mut sse_buf = vec![f32::INFINITY; size * size];
            for tri in triangles {
                let bounds = pixel_bounds(&tri, size).expect("bounds");
                // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                unsafe { simd_sse41::rasterize(&mut sse_buf, size, 0, tri, bounds) };
            }
            assert_eq!(
                sse_buf.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                scalar_buf.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            );
        }
        for y in 1..size - 3 {
            for x in 1..size - 3 {
                let fx = ((x * 7 + y * 3) % 10) as f32 * 0.1;
                let fy = ((x * 5 + y * 11) % 10) as f32 * 0.1;
                let wx = [1.0 - fx, 1.0, 1.0, fx];
                let wy = [1.0 - fy, 1.0, 1.0, fy];
                let simd_val = pcf4x4_interior(&simd_buf, size, x, y, wx, wy, 0.48, BIAS);
                let scalar_val = pcf4x4_interior_scalar(&scalar_buf, size, x, y, wx, wy, 0.48, BIAS);
                assert!((simd_val - scalar_val).abs() < 1e-6, "pcf mismatch at ({x},{y}): {simd_val} vs {scalar_val}");
                #[cfg(target_arch = "x86_64")]
                if std::arch::is_x86_feature_detected!("sse4.1") {
                    // SAFETY: `is_x86_feature_detected!("sse4.1")` guarantees SSE4.1 support on this CPU.
                    let sse_val = unsafe { simd_sse41::pcf4x4_interior(&simd_buf, size, x, y, wx, wy, 0.48, BIAS) };
                    assert!(
                        (sse_val - scalar_val).abs() < 1e-6,
                        "sse4.1 pcf mismatch at ({x},{y}): {sse_val} vs {scalar_val}"
                    );
                }
            }
        }
    }

    #[test]
    fn multi_clip_planes_still_cut_shadow_geometry() {
        let plan = plan(&[sun()], Vec3::ZERO, 4.0, ShadowMapType::Pcf).expect("plan").remove(0);
        let triangles = occluder();
        let positions = triangles.as_flattened();
        let part = CasterPart {
            corners: 0..2,
            bounds: bounds_of(positions),
            clip_planes: vec![Vec4::new(1.0, 0.0, 0.0, 0.5), Vec4::new(0.0, 0.0, 1.0, 0.0)],
        };
        let map = LightShadow::rasterize(
            plan,
            &Casters { positions, corners: &[[0, 1, 2], [3, 4, 5]], parts: vec![part] },
            1,
        );
        assert!(map.factor(Vec3::new(-0.25, 0.0, 0.5), Vec3::Y) < 0.2, "kept quadrant casts shadow");
        assert!(map.factor(Vec3::new(-0.75, 0.0, 0.5), Vec3::Y) > 0.9, "x-clipped region stays lit");
        assert!(map.factor(Vec3::new(-0.25, 0.0, -0.5), Vec3::Y) > 0.9, "z-clipped region stays lit");
    }

    #[test]
    fn shadow_clippers_cut_shared_edge_bit_identically_in_both_directions() {
        let c1 = Vec4::new(-2.0, -1.0, 3.0, 4.0);
        let c2 = Vec4::new(2.0, -1.0, 3.0, 4.0);
        let c1_cuts = [2.0; CUTS];
        let c2_cuts = [2.0; CUTS];
        for step in 0..32u32 {
            let s = step as f32;
            let da = 0.1 + s * 0.037;
            let db = -(0.2 + s * 0.071);
            let a = Vec4::new(1.3 + s * 0.19, -0.7 - s * 0.11, da, 1.1 + s * 0.05);
            let b = Vec4::new(-2.7 - s * 0.23, 0.9 + s * 0.13, db, 0.3 + s * 0.04);

            let mut out_ab = [Vec4::ZERO; 6];
            let len_ab = clip_vec4(&[a, b, c1], &mut out_ab, |clip| clip.z);
            let mut out_ba = [Vec4::ZERO; 6];
            let len_ba = clip_vec4(&[b, a, c2], &mut out_ba, |clip| clip.z);
            assert_eq!(len_ab, 4);
            assert_eq!(len_ba, 4);
            assert_eq!(
                out_ab[1].to_array().map(f32::to_bits),
                out_ba[0].to_array().map(f32::to_bits),
                "clip_vec4 shared edge cut differed at step {step}"
            );

            let a_cuts = std::array::from_fn(|p| if p == 0 { da } else { 0.4 + s * 0.05 + p as f32 * 0.13 });
            let b_cuts = std::array::from_fn(|p| if p == 0 { db } else { -0.3 - s * 0.07 + p as f32 * 0.17 });
            let mut clip_ab = [(Vec4::ZERO, [0.0; CUTS]); CUTS + 5];
            let clen_ab = clip(&[(a, a_cuts), (b, b_cuts), (c1, c1_cuts)], &mut clip_ab, |(_, at)| at[0]);
            let mut clip_ba = [(Vec4::ZERO, [0.0; CUTS]); CUTS + 5];
            let clen_ba = clip(&[(b, b_cuts), (a, a_cuts), (c2, c2_cuts)], &mut clip_ba, |(_, at)| at[0]);
            assert_eq!(clen_ab, 4);
            assert_eq!(clen_ba, 4);
            assert_eq!(
                clip_ab[1].0.to_array().map(f32::to_bits),
                clip_ba[0].0.to_array().map(f32::to_bits),
                "clip shared edge position cut differed at step {step}"
            );
            assert_eq!(
                clip_ab[1].1.map(f32::to_bits),
                clip_ba[0].1.map(f32::to_bits),
                "clip shared edge plane cuts differed at step {step}"
            );
        }
    }
}
