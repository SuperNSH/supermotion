use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat3, Vec2, Vec3, Vec4};
use rustc_hash::FxHashMap;

use crate::error::{Error, Result};
use crate::scene::{Mesh, srgb_color};

pub const MIN_SDF_RESOLUTION: u32 = 8;
pub const MAX_SDF_RESOLUTION: u32 = 160;
pub const DEFAULT_SDF_RESOLUTION: u32 = 64;
const MAX_SDF_NODES: usize = 256;
const MAX_SDF_DEPTH: usize = 32;
const MAX_SVG_SEGMENTS: usize = 8192;
const GRID_2D_RES: usize = 128;
const GRID_2D_CACHE_LIMIT: usize = 128;
const BLOCK_SIZE: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TwistAxis {
    X,
    Y,
    Z,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SdfColorZone {
    pub position: Vec3,
    pub radius: f32,
    pub color: Vec3,
    pub sharpness: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SdfColor {
    Solid(Vec3),
    Linear { from: Vec3, to: Vec3, stops: Vec<(f32, Vec3)> },
    Radial { center: Vec3, radius: f32, stops: Vec<(f32, Vec3)> },
    Polar { center: Vec2, angle_offset: f32, stops: Vec<(f32, Vec3)> },
    Zones { base: Vec3, zones: Vec<SdfColorZone> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SdfNode {
    Sphere {
        radius: f32,
        color: Option<SdfColor>,
    },
    Box {
        size: Vec3,
        radius: f32,
        color: Option<SdfColor>,
    },
    Capsule {
        from: Vec3,
        to: Vec3,
        radius: f32,
        color: Option<SdfColor>,
    },
    Torus {
        major: f32,
        minor: f32,
        color: Option<SdfColor>,
    },
    Cylinder {
        radius: f32,
        height: f32,
        bevel: f32,
        color: Option<SdfColor>,
    },
    Ellipsoid {
        radii: Vec3,
        color: Option<SdfColor>,
    },
    ExtrudeSvg {
        path: String,
        depth: f32,
        bevel: f32,
        dome: f32,
        scale: f32,
        normalize: bool,
        color: Option<SdfColor>,
    },
    ExtrudePolygon {
        points: Vec<Vec2>,
        holes: Vec<Vec<Vec2>>,
        depth: f32,
        bevel: f32,
        dome: f32,
        color: Option<SdfColor>,
    },
    Transform {
        translate: Vec3,
        rotate: Vec3,
        scale: Vec3,
        child: Box<SdfNode>,
        color: Option<SdfColor>,
    },
    Twist {
        axis: TwistAxis,
        angle: f32,
        child: Box<SdfNode>,
        color: Option<SdfColor>,
    },
    Round {
        radius: f32,
        child: Box<SdfNode>,
        color: Option<SdfColor>,
    },
    Union {
        children: Vec<SdfNode>,
        smooth: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
    Subtract {
        base: Box<SdfNode>,
        cut: Box<SdfNode>,
        smooth: f32,
        color: Option<SdfColor>,
    },
    Intersect {
        a: Box<SdfNode>,
        b: Box<SdfNode>,
        smooth: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
    Morph {
        from: Box<SdfNode>,
        to: Box<SdfNode>,
        t: f32,
        bulge: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfOptions {
    pub resolution: u32,
    pub bounds: Option<[Vec3; 2]>,
}

impl Default for SdfOptions {
    fn default() -> Self {
        Self { resolution: DEFAULT_SDF_RESOLUTION, bounds: None }
    }
}

impl SdfColor {
    pub(crate) fn check(&self) -> Result<()> {
        let check_rgb = |c: Vec3| -> Result<()> {
            if !c.is_finite() || c.min_element() < 0.0 {
                return Err(Error::new("Sdf3D: color components must be finite and 0 or above"));
            }
            Ok(())
        };
        let check_stops = |stops: &[(f32, Vec3)]| -> Result<()> {
            if stops.is_empty() {
                return Err(Error::new("Sdf3D: gradient color requires at least one stop"));
            }
            for &(offset, color) in stops {
                if !offset.is_finite() {
                    return Err(Error::new(format!("Sdf3D: gradient stop offset must be finite, not {offset}")));
                }
                check_rgb(color)?;
            }
            Ok(())
        };
        match self {
            Self::Solid(c) => check_rgb(*c),
            Self::Linear { from, to, stops } => {
                if !from.is_finite() || !to.is_finite() {
                    return Err(Error::new("Sdf3D: linear color from and to must be finite"));
                }
                check_stops(stops)
            }
            Self::Radial { center, radius, stops } => {
                if !center.is_finite() {
                    return Err(Error::new("Sdf3D: radial color center must be finite"));
                }
                if !(radius.is_finite() && *radius > 0.0) {
                    return Err(Error::new(format!("Sdf3D: radial color radius must be above 0, not {radius}")));
                }
                check_stops(stops)
            }
            Self::Polar { center, angle_offset, stops } => {
                if !center.is_finite() || !angle_offset.is_finite() {
                    return Err(Error::new("Sdf3D: polar color center and angleOffset must be finite"));
                }
                check_stops(stops)
            }
            Self::Zones { base, zones } => {
                check_rgb(*base)?;
                for zone in zones {
                    if !zone.position.is_finite() {
                        return Err(Error::new("Sdf3D: color zone position must be finite"));
                    }
                    if !(zone.radius.is_finite() && zone.radius > 0.0) {
                        return Err(Error::new(format!(
                            "Sdf3D: color zone radius must be above 0, not {}",
                            zone.radius
                        )));
                    }
                    if !(zone.sharpness.is_finite() && zone.sharpness > 0.0) {
                        return Err(Error::new(format!(
                            "Sdf3D: color zone sharpness must be above 0, not {}",
                            zone.sharpness
                        )));
                    }
                    check_rgb(zone.color)?;
                }
                Ok(())
            }
        }
    }

    fn eval(&self, p: Vec3) -> Vec3 {
        match self {
            Self::Solid(c) => *c,
            Self::Linear { from, to, stops } => {
                let d = *to - *from;
                let denom = d.length_squared();
                let t = if denom > 1e-10 { ((p - *from).dot(d) / denom).clamp(0.0, 1.0) } else { 0.0 };
                sample_stops(stops, t)
            }
            Self::Radial { center, radius, stops } => {
                let t = ((p - *center).length() / *radius).clamp(0.0, 1.0);
                sample_stops(stops, t)
            }
            Self::Polar { center, angle_offset, stops } => {
                let v = p.truncate() - *center;
                let mut angle = v.y.atan2(v.x) + angle_offset.to_radians();
                angle = angle.rem_euclid(TAU);
                sample_stops(stops, angle / TAU)
            }
            Self::Zones { base, zones } => {
                let mut col = *base;
                for zone in zones {
                    let dist = (p - zone.position).length() / zone.radius;
                    let w = (-dist.powf(zone.sharpness)).exp().clamp(0.0, 1.0);
                    col = col.lerp(zone.color, w);
                }
                col
            }
        }
    }

    fn hash_into(&self, hasher: &mut blake3::Hasher) {
        let f = |h: &mut blake3::Hasher, v: f32| {
            h.update(&v.to_bits().to_le_bytes());
        };
        let v3 = |h: &mut blake3::Hasher, v: Vec3| {
            f(h, v.x);
            f(h, v.y);
            f(h, v.z);
        };
        match self {
            Self::Solid(c) => {
                hasher.update(&[0]);
                v3(hasher, *c);
            }
            Self::Linear { from, to, stops } => {
                hasher.update(&[1]);
                v3(hasher, *from);
                v3(hasher, *to);
                hasher.update(&(stops.len() as u32).to_le_bytes());
                for &(t, c) in stops {
                    f(hasher, t);
                    v3(hasher, c);
                }
            }
            Self::Radial { center, radius, stops } => {
                hasher.update(&[2]);
                v3(hasher, *center);
                f(hasher, *radius);
                hasher.update(&(stops.len() as u32).to_le_bytes());
                for &(t, c) in stops {
                    f(hasher, t);
                    v3(hasher, c);
                }
            }
            Self::Polar { center, angle_offset, stops } => {
                hasher.update(&[3]);
                f(hasher, center.x);
                f(hasher, center.y);
                f(hasher, *angle_offset);
                hasher.update(&(stops.len() as u32).to_le_bytes());
                for &(t, c) in stops {
                    f(hasher, t);
                    v3(hasher, c);
                }
            }
            Self::Zones { base, zones } => {
                hasher.update(&[4]);
                v3(hasher, *base);
                hasher.update(&(zones.len() as u32).to_le_bytes());
                for z in zones {
                    v3(hasher, z.position);
                    f(hasher, z.radius);
                    v3(hasher, z.color);
                    f(hasher, z.sharpness);
                }
            }
        }
    }
}

fn sample_stops(stops: &[(f32, Vec3)], t: f32) -> Vec3 {
    if stops.len() == 1 || t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let span = (t1 - t0).max(1e-6);
            return c0.lerp(c1, ((t - t0) / span).clamp(0.0, 1.0));
        }
    }
    stops[stops.len() - 1].1
}

impl SdfNode {
    pub fn digest(&self, options: SdfOptions) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&options.resolution.to_le_bytes());
        match options.bounds {
            None => {
                hasher.update(&[0]);
            }
            Some([lo, hi]) => {
                hasher.update(&[1]);
                for v in [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z] {
                    hasher.update(&v.to_bits().to_le_bytes());
                }
            }
        }
        self.hash_into(&mut hasher);
        *hasher.finalize().as_bytes()
    }

    fn hash_into(&self, hasher: &mut blake3::Hasher) {
        let f = |h: &mut blake3::Hasher, v: f32| {
            h.update(&v.to_bits().to_le_bytes());
        };
        let v2 = |h: &mut blake3::Hasher, v: Vec2| {
            f(h, v.x);
            f(h, v.y);
        };
        let v3 = |h: &mut blake3::Hasher, v: Vec3| {
            f(h, v.x);
            f(h, v.y);
            f(h, v.z);
        };
        let opt_c = |h: &mut blake3::Hasher, c: &Option<SdfColor>| match c {
            None => {
                h.update(&[0]);
            }
            Some(col) => {
                h.update(&[1]);
                col.hash_into(h);
            }
        };
        match self {
            Self::Sphere { radius, color } => {
                hasher.update(&[1]);
                f(hasher, *radius);
                opt_c(hasher, color);
            }
            Self::Box { size, radius, color } => {
                hasher.update(&[2]);
                v3(hasher, *size);
                f(hasher, *radius);
                opt_c(hasher, color);
            }
            Self::Capsule { from, to, radius, color } => {
                hasher.update(&[3]);
                v3(hasher, *from);
                v3(hasher, *to);
                f(hasher, *radius);
                opt_c(hasher, color);
            }
            Self::Torus { major, minor, color } => {
                hasher.update(&[4]);
                f(hasher, *major);
                f(hasher, *minor);
                opt_c(hasher, color);
            }
            Self::Cylinder { radius, height, bevel, color } => {
                hasher.update(&[5]);
                f(hasher, *radius);
                f(hasher, *height);
                f(hasher, *bevel);
                opt_c(hasher, color);
            }
            Self::Ellipsoid { radii, color } => {
                hasher.update(&[6]);
                v3(hasher, *radii);
                opt_c(hasher, color);
            }
            Self::ExtrudeSvg { path, depth, bevel, dome, scale, normalize, color } => {
                hasher.update(&[7]);
                hasher.update(&(path.len() as u32).to_le_bytes());
                hasher.update(path.as_bytes());
                f(hasher, *depth);
                f(hasher, *bevel);
                f(hasher, *dome);
                f(hasher, *scale);
                hasher.update(&[u8::from(*normalize)]);
                opt_c(hasher, color);
            }
            Self::ExtrudePolygon { points, holes, depth, bevel, dome, color } => {
                hasher.update(&[8]);
                hasher.update(&(points.len() as u32).to_le_bytes());
                for &p in points {
                    v2(hasher, p);
                }
                hasher.update(&(holes.len() as u32).to_le_bytes());
                for hole in holes {
                    hasher.update(&(hole.len() as u32).to_le_bytes());
                    for &p in hole {
                        v2(hasher, p);
                    }
                }
                f(hasher, *depth);
                f(hasher, *bevel);
                f(hasher, *dome);
                opt_c(hasher, color);
            }
            Self::Transform { translate, rotate, scale, child, color } => {
                hasher.update(&[9]);
                v3(hasher, *translate);
                v3(hasher, *rotate);
                v3(hasher, *scale);
                child.hash_into(hasher);
                opt_c(hasher, color);
            }
            Self::Twist { axis, angle, child, color } => {
                hasher.update(&[10, *axis as u8]);
                f(hasher, *angle);
                child.hash_into(hasher);
                opt_c(hasher, color);
            }
            Self::Round { radius, child, color } => {
                hasher.update(&[11]);
                f(hasher, *radius);
                child.hash_into(hasher);
                opt_c(hasher, color);
            }
            Self::Union { children, smooth, color_blend, color } => {
                hasher.update(&[12]);
                hasher.update(&(children.len() as u32).to_le_bytes());
                for child in children {
                    child.hash_into(hasher);
                }
                f(hasher, *smooth);
                f(hasher, *color_blend);
                opt_c(hasher, color);
            }
            Self::Subtract { base, cut, smooth, color } => {
                hasher.update(&[13]);
                base.hash_into(hasher);
                cut.hash_into(hasher);
                f(hasher, *smooth);
                opt_c(hasher, color);
            }
            Self::Intersect { a, b, smooth, color_blend, color } => {
                hasher.update(&[14]);
                a.hash_into(hasher);
                b.hash_into(hasher);
                f(hasher, *smooth);
                f(hasher, *color_blend);
                opt_c(hasher, color);
            }
            Self::Morph { from, to, t, bulge, color_blend, color } => {
                hasher.update(&[15]);
                from.hash_into(hasher);
                to.hash_into(hasher);
                f(hasher, *t);
                f(hasher, *bulge);
                f(hasher, *color_blend);
                opt_c(hasher, color);
            }
        }
    }
}

struct Grid2D {
    min: Vec2,
    size: Vec2,
    inv_step: Vec2,
    values: Vec<f32>,
    shape_min: Vec2,
    shape_max: Vec2,
    max_interior: f32,
}

impl Grid2D {
    fn from_contours(contours: &[Vec<Vec2>]) -> Result<Arc<Self>> {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&(contours.len() as u32).to_le_bytes());
        for loop_pts in contours {
            hasher.update(&(loop_pts.len() as u32).to_le_bytes());
            for &p in loop_pts {
                hasher.update(&p.x.to_bits().to_le_bytes());
                hasher.update(&p.y.to_bits().to_le_bytes());
            }
        }
        let key = *hasher.finalize().as_bytes();

        static CACHE: OnceLock<Mutex<Grid2DCache>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(Grid2DCache::default()));
        if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(hit);
        }

        let built = Arc::new(Self::build(contours)?);
        cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, built.clone());
        Ok(built)
    }

    fn build(contours: &[Vec<Vec2>]) -> Result<Self> {
        let mut loops: Vec<Vec<Vec2>> = Vec::new();
        let mut shape_min = Vec2::splat(f32::INFINITY);
        let mut shape_max = Vec2::splat(f32::NEG_INFINITY);
        let mut total_segs = 0usize;
        for contour in contours {
            if contour.iter().any(|p| !p.is_finite()) {
                return Err(Error::new("Sdf3D: contour contains a non-finite point"));
            }
            let mut pts: Vec<Vec2> = Vec::with_capacity(contour.len());
            for &p in contour {
                if pts.last().is_none_or(|prev| prev.distance_squared(p) > 1e-10) {
                    pts.push(p);
                }
            }
            while pts.len() > 1 && pts[0].distance_squared(*pts.last().unwrap()) <= 1e-10 {
                pts.pop();
            }
            if pts.len() >= 3 {
                for &p in &pts {
                    shape_min = shape_min.min(p);
                    shape_max = shape_max.max(p);
                }
                total_segs += pts.len();
                if total_segs > MAX_SVG_SEGMENTS {
                    return Err(Error::new(format!("Sdf3D: 2D contour exceeds limit of {MAX_SVG_SEGMENTS} segments")));
                }
                loops.push(pts);
            }
        }
        if loops.is_empty() {
            return Err(Error::new("Sdf3D: extruded shape requires at least one closed contour with 3 or more points"));
        }

        let extent = (shape_max - shape_min).max(Vec2::splat(1e-3));
        let pad = extent.max_element() * 0.28 + 0.12;
        let min = shape_min - Vec2::splat(pad);
        let max = shape_max + Vec2::splat(pad);
        let size = max - min;
        let res = GRID_2D_RES;
        let step = size / (res - 1) as f32;
        let inv_step = Vec2::ONE / step;

        let mut segs: Vec<(Vec2, Vec2, Vec2, Vec2, f32)> = Vec::with_capacity(total_segs);
        for poly in &loops {
            let n = poly.len();
            for i in 0..n {
                let a = poly[i];
                let b = poly[(i + 1) % n];
                let ba = b - a;
                let len2 = ba.length_squared();
                if len2 > 1e-12 {
                    segs.push((a, b, a.min(b), a.max(b), 1.0 / len2));
                }
            }
        }

        let mut values = vec![0.0f32; res * res];
        let mut max_interior = 0.0f32;
        for gy in 0..res {
            let y = min.y + gy as f32 * step.y;
            for gx in 0..res {
                let x = min.x + gx as f32 * step.x;
                let p = Vec2::new(x, y);
                let mut best_d2 = f32::INFINITY;
                for &(a, b, smin, smax, inv_len2) in &segs {
                    let dx = (smin.x - x).max(x - smax.x).max(0.0);
                    let dy = (smin.y - y).max(y - smax.y).max(0.0);
                    if dx * dx + dy * dy >= best_d2 {
                        continue;
                    }
                    let pa = p - a;
                    let ba = b - a;
                    let h = (pa.dot(ba) * inv_len2).clamp(0.0, 1.0);
                    let d2 = (pa - ba * h).length_squared();
                    if d2 < best_d2 {
                        best_d2 = d2;
                    }
                }
                let mut inside = false;
                for poly in &loops {
                    let mut prev = poly[poly.len() - 1];
                    for &curr in poly {
                        if (curr.y > y) != (prev.y > y)
                            && x < (prev.x - curr.x) * (y - curr.y) / (prev.y - curr.y) + curr.x
                        {
                            inside = !inside;
                        }
                        prev = curr;
                    }
                }
                let dist = best_d2.sqrt();
                let sd = if inside { -dist } else { dist };
                if inside && dist > max_interior {
                    max_interior = dist;
                }
                values[gy * res + gx] = sd;
            }
        }

        Ok(Self { min, size, inv_step, values, shape_min, shape_max, max_interior: max_interior.max(1e-4) })
    }

    fn sample(&self, p: Vec2) -> f32 {
        let max = self.min + self.size;
        let clamped = p.clamp(self.min, max);
        let extra = (p - clamped).length();
        let uv = (clamped - self.min) * self.inv_step;
        let max_i = (GRID_2D_RES - 1) as f32;
        let fx = uv.x.clamp(0.0, max_i);
        let fy = uv.y.clamp(0.0, max_i);
        let x0 = (fx.floor() as usize).min(GRID_2D_RES - 2);
        let y0 = (fy.floor() as usize).min(GRID_2D_RES - 2);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let row0 = y0 * GRID_2D_RES;
        let row1 = row0 + GRID_2D_RES;
        let v00 = self.values[row0 + x0];
        let v10 = self.values[row0 + x0 + 1];
        let v01 = self.values[row1 + x0];
        let v11 = self.values[row1 + x0 + 1];
        let v0 = v00 + (v10 - v00) * tx;
        let v1 = v01 + (v11 - v01) * tx;
        let d = v0 + (v1 - v0) * ty;
        if extra > 0.0 { d.max(0.0) + extra } else { d }
    }
}

#[derive(Default)]
struct Grid2DCache {
    entries: FxHashMap<[u8; 32], (Arc<Grid2D>, u64)>,
    clock: u64,
}

impl Grid2DCache {
    fn get(&mut self, key: &[u8; 32]) -> Option<Arc<Grid2D>> {
        self.clock += 1;
        let (grid, used) = self.entries.get_mut(key)?;
        *used = self.clock;
        Some(grid.clone())
    }

    fn insert(&mut self, key: [u8; 32], grid: Arc<Grid2D>) {
        self.clock += 1;
        if self.entries.len() >= GRID_2D_CACHE_LIMIT
            && let Some(oldest) = self.entries.iter().min_by_key(|(_, (_, u))| *u).map(|(k, _)| *k)
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(key, (grid, self.clock));
    }
}

fn parse_svg_path(d: &str, scale: f32, normalize: bool) -> Result<Vec<Vec<Vec2>>> {
    let bytes = d.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let skip = |idx: &mut usize| {
        while *idx < len && (bytes[*idx].is_ascii_whitespace() || bytes[*idx] == b',') {
            *idx += 1;
        }
    };
    let read_num = |idx: &mut usize| -> Result<f32> {
        skip(idx);
        let start = *idx;
        if *idx < len && (bytes[*idx] == b'+' || bytes[*idx] == b'-') {
            *idx += 1;
        }
        let mut has_digit = false;
        while *idx < len && bytes[*idx].is_ascii_digit() {
            *idx += 1;
            has_digit = true;
        }
        if *idx < len && bytes[*idx] == b'.' {
            *idx += 1;
            while *idx < len && bytes[*idx].is_ascii_digit() {
                *idx += 1;
                has_digit = true;
            }
        }
        if !has_digit {
            return Err(Error::new(format!("Sdf3D: expected number in SVG path at byte {start}")));
        }
        if *idx < len && (bytes[*idx] == b'e' || bytes[*idx] == b'E') {
            let exp_start = *idx;
            *idx += 1;
            if *idx < len && (bytes[*idx] == b'+' || bytes[*idx] == b'-') {
                *idx += 1;
            }
            let mut exp_digits = false;
            while *idx < len && bytes[*idx].is_ascii_digit() {
                *idx += 1;
                exp_digits = true;
            }
            if !exp_digits {
                *idx = exp_start;
            }
        }
        let s = std::str::from_utf8(&bytes[start..*idx]).map_err(|_| Error::new("Sdf3D: invalid UTF-8 in SVG path"))?;
        let val: f32 = s.parse().map_err(|_| Error::new(format!("Sdf3D: invalid number \"{s}\" in SVG path")))?;
        if !val.is_finite() {
            return Err(Error::new("Sdf3D: non-finite number in SVG path"));
        }
        Ok(val)
    };
    let read_flag = |idx: &mut usize| -> Result<bool> {
        skip(idx);
        if *idx < len && (bytes[*idx] == b'0' || bytes[*idx] == b'1') {
            let v = bytes[*idx] == b'1';
            *idx += 1;
            Ok(v)
        } else {
            Err(Error::new(format!("Sdf3D: expected arc flag 0 or 1 in SVG path at byte {}", *idx)))
        }
    };
    let has_number = |idx: usize| -> bool {
        let mut j = idx;
        while j < len && (bytes[j].is_ascii_whitespace() || bytes[j] == b',') {
            j += 1;
        }
        j < len && (bytes[j].is_ascii_digit() || matches!(bytes[j], b'+' | b'-' | b'.'))
    };

    let mut contours: Vec<Vec<Vec2>> = Vec::new();
    let mut cur_loop: Vec<Vec2> = Vec::new();
    let mut cur = Vec2::ZERO;
    let mut start = Vec2::ZERO;
    let mut last_ctrl: Option<Vec2> = None;
    let mut last_cmd = b'\0';
    let mut cmd = b'\0';

    while {
        skip(&mut i);
        i < len
    } {
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == b'\0' {
            return Err(Error::new(format!("Sdf3D: SVG path must start with a command, got '{}'", bytes[i] as char)));
        }

        let rel = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let base = if rel { cur } else { Vec2::ZERO };

        match upper {
            b'M' => {
                if cur_loop.len() >= 3 {
                    contours.push(std::mem::take(&mut cur_loop));
                } else {
                    cur_loop.clear();
                }
                let x = read_num(&mut i)?;
                let y = read_num(&mut i)?;
                cur = base + Vec2::new(x, y);
                start = cur;
                cur_loop.push(cur);
                last_ctrl = None;
                last_cmd = upper;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let x = read_num(&mut i)?;
                let y = read_num(&mut i)?;
                cur = base + Vec2::new(x, y);
                cur_loop.push(cur);
                last_ctrl = None;
                last_cmd = upper;
            }
            b'H' => {
                let x = read_num(&mut i)?;
                cur.x = if rel { cur.x + x } else { x };
                cur_loop.push(cur);
                last_ctrl = None;
                last_cmd = upper;
            }
            b'V' => {
                let y = read_num(&mut i)?;
                cur.y = if rel { cur.y + y } else { y };
                cur_loop.push(cur);
                last_ctrl = None;
                last_cmd = upper;
            }
            b'C' => {
                let c1 = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                let c2 = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                let end = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                flatten_cubic(cur, c1, c2, end, &mut cur_loop);
                cur = end;
                last_ctrl = Some(c2);
                last_cmd = upper;
            }
            b'S' => {
                let c1 =
                    if matches!(last_cmd, b'C' | b'S') { last_ctrl.map_or(cur, |prev| cur * 2.0 - prev) } else { cur };
                let c2 = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                let end = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                flatten_cubic(cur, c1, c2, end, &mut cur_loop);
                cur = end;
                last_ctrl = Some(c2);
                last_cmd = upper;
            }
            b'Q' => {
                let c1 = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                let end = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                flatten_quad(cur, c1, end, &mut cur_loop);
                cur = end;
                last_ctrl = Some(c1);
                last_cmd = upper;
            }
            b'T' => {
                let c1 =
                    if matches!(last_cmd, b'Q' | b'T') { last_ctrl.map_or(cur, |prev| cur * 2.0 - prev) } else { cur };
                let end = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                flatten_quad(cur, c1, end, &mut cur_loop);
                cur = end;
                last_ctrl = Some(c1);
                last_cmd = upper;
            }
            b'A' => {
                let rx = read_num(&mut i)?.abs();
                let ry = read_num(&mut i)?.abs();
                let rot = read_num(&mut i)?;
                let large = read_flag(&mut i)?;
                let sweep = read_flag(&mut i)?;
                let end = base + Vec2::new(read_num(&mut i)?, read_num(&mut i)?);
                flatten_arc(cur, end, rx, ry, rot, large, sweep, &mut cur_loop);
                cur = end;
                last_ctrl = None;
                last_cmd = upper;
            }
            b'Z' => {
                cur = start;
                if cur_loop.len() >= 3 {
                    contours.push(std::mem::take(&mut cur_loop));
                } else {
                    cur_loop.clear();
                }
                last_ctrl = None;
                last_cmd = upper;
                if !has_number(i) {
                    cmd = b'\0';
                }
            }
            other => {
                return Err(Error::new(format!("Sdf3D: unsupported SVG path command '{}'", other as char)));
            }
        }
    }
    if cur_loop.len() >= 3 {
        contours.push(cur_loop);
    }
    if contours.is_empty() {
        return Err(Error::new("Sdf3D: SVG path produced no closed contours"));
    }

    if normalize {
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = Vec2::splat(f32::NEG_INFINITY);
        for c in &contours {
            for &p in c {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        let center = (lo + hi) * 0.5;
        let max_dim = (hi - lo).max_element().max(1e-5);
        let factor = (2.0 * scale) / max_dim;
        for c in &mut contours {
            for p in c {
                let q = (*p - center) * factor;
                *p = Vec2::new(q.x, -q.y);
            }
        }
    } else {
        for c in &mut contours {
            for p in c {
                *p = Vec2::new(p.x * scale, -p.y * scale);
            }
        }
    }
    Ok(contours)
}

fn flatten_cubic(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, out: &mut Vec<Vec2>) {
    const STEPS: usize = 16;
    for s in 1..=STEPS {
        let t = s as f32 / STEPS as f32;
        let u = 1.0 - t;
        let p = p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t);
        out.push(p);
    }
}

fn flatten_quad(p0: Vec2, p1: Vec2, p2: Vec2, out: &mut Vec<Vec2>) {
    const STEPS: usize = 12;
    for s in 1..=STEPS {
        let t = s as f32 / STEPS as f32;
        let u = 1.0 - t;
        let p = p0 * (u * u) + p1 * (2.0 * u * t) + p2 * (t * t);
        out.push(p);
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    p0: Vec2,
    p1: Vec2,
    mut rx: f32,
    mut ry: f32,
    x_rot_deg: f32,
    large: bool,
    sweep: bool,
    out: &mut Vec<Vec2>,
) {
    if p0.distance_squared(p1) < 1e-10 {
        return;
    }
    if rx < 1e-6 || ry < 1e-6 {
        out.push(p1);
        return;
    }
    let phi = x_rot_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let mid = (p0 - p1) * 0.5;
    let x1p = cos_phi * mid.x + sin_phi * mid.y;
    let y1p = -sin_phi * mid.x + cos_phi * mid.y;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-12);
    let sign = if large == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);
    let center = (p0 + p1) * 0.5 + Vec2::new(cos_phi * cxp - sin_phi * cyp, sin_phi * cxp + cos_phi * cyp);

    let angle_between = |u: Vec2, v: Vec2| -> f32 {
        let dot = u.dot(v);
        let det = u.x * v.y - u.y * v.x;
        det.atan2(dot)
    };
    let u = Vec2::new((x1p - cxp) / rx, (y1p - cyp) / ry);
    let v = Vec2::new((-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let theta1 = angle_between(Vec2::X, u);
    let mut dtheta = angle_between(u, v);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }

    let steps = ((dtheta.abs() / (PI / 12.0)).ceil() as usize).clamp(4, 48);
    for s in 1..=steps {
        let theta = theta1 + dtheta * (s as f32 / steps as f32);
        let (st, ct) = theta.sin_cos();
        let ex = rx * ct;
        let ey = ry * st;
        out.push(center + Vec2::new(cos_phi * ex - sin_phi * ey, sin_phi * ex + cos_phi * ey));
    }
}

#[derive(Clone)]
enum CompiledNode {
    Sphere {
        radius: f32,
        color: Option<SdfColor>,
    },
    Box {
        half: Vec3,
        radius: f32,
        color: Option<SdfColor>,
    },
    Capsule {
        from: Vec3,
        to: Vec3,
        radius: f32,
        color: Option<SdfColor>,
    },
    Torus {
        major: f32,
        minor: f32,
        color: Option<SdfColor>,
    },
    Cylinder {
        radius: f32,
        half_height: f32,
        bevel: f32,
        color: Option<SdfColor>,
    },
    Ellipsoid {
        inv_r: Vec3,
        inv_r2: Vec3,
        color: Option<SdfColor>,
    },
    Extrude {
        grid: Arc<Grid2D>,
        half_depth: f32,
        bevel: f32,
        dome: f32,
        color: Option<SdfColor>,
    },
    Transform {
        translate: Vec3,
        inv_rot: Mat3,
        inv_scale: Vec3,
        min_scale: f32,
        child: Box<CompiledNode>,
        color: Option<SdfColor>,
    },
    Twist {
        axis: TwistAxis,
        angle: f32,
        child: Box<CompiledNode>,
        color: Option<SdfColor>,
    },
    Round {
        radius: f32,
        child: Box<CompiledNode>,
        color: Option<SdfColor>,
    },
    Union {
        children: Vec<CompiledNode>,
        smooth: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
    Subtract {
        base: Box<CompiledNode>,
        cut: Box<CompiledNode>,
        smooth: f32,
        color: Option<SdfColor>,
    },
    Intersect {
        a: Box<CompiledNode>,
        b: Box<CompiledNode>,
        smooth: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
    Morph {
        from: Box<CompiledNode>,
        to: Box<CompiledNode>,
        t: f32,
        bulge: f32,
        orb_radius: f32,
        color_blend: f32,
        color: Option<SdfColor>,
    },
}

fn euler_yxz(deg: Vec3) -> Mat3 {
    let rx = deg.x.to_radians();
    let ry = deg.y.to_radians();
    let rz = deg.z.to_radians();
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    Mat3::from_cols(
        Vec3::new(cy * cz + sy * sx * sz, cx * sz, -sy * cz + cy * sx * sz),
        Vec3::new(-cy * sz + sy * sx * cz, cx * cz, sy * sz + cy * sx * cz),
        Vec3::new(sy * cx, -sx, cy * cx),
    )
}

fn compile_node(node: &SdfNode, depth: usize, count: &mut usize, lip: &mut f32) -> Result<(CompiledNode, Vec3, Vec3)> {
    *count += 1;
    if *count > MAX_SDF_NODES {
        return Err(Error::new(format!("Sdf3D: tree exceeds limit of {MAX_SDF_NODES} nodes")));
    }
    if depth > MAX_SDF_DEPTH {
        return Err(Error::new(format!("Sdf3D: tree exceeds nesting depth of {MAX_SDF_DEPTH}")));
    }
    let check_pos = |name: &str, v: f32| -> Result<f32> {
        if !(v.is_finite() && v > 0.0) {
            return Err(Error::new(format!("Sdf3D: {name} must be a finite number above 0, not {v}")));
        }
        Ok(v)
    };
    let check_non_neg = |name: &str, v: f32| -> Result<f32> {
        if !(v.is_finite() && v >= 0.0) {
            return Err(Error::new(format!("Sdf3D: {name} must be a finite number 0 or above, not {v}")));
        }
        Ok(v)
    };
    let check_color = |c: &Option<SdfColor>| -> Result<Option<SdfColor>> {
        if let Some(col) = c {
            col.check()?;
        }
        Ok(c.clone())
    };

    match node {
        SdfNode::Sphere { radius, color } => {
            let r = check_pos("sphere radius", *radius)?;
            Ok((CompiledNode::Sphere { radius: r, color: check_color(color)? }, Vec3::splat(-r), Vec3::splat(r)))
        }
        SdfNode::Box { size, radius, color } => {
            if !size.is_finite() || size.min_element() <= 0.0 {
                return Err(Error::new("Sdf3D: box size components must be finite and above 0"));
            }
            let r = check_non_neg("box radius", *radius)?;
            let half = *size * 0.5;
            Ok((CompiledNode::Box { half, radius: r.min(half.min_element()), color: check_color(color)? }, -half, half))
        }
        SdfNode::Capsule { from, to, radius, color } => {
            if !from.is_finite() || !to.is_finite() {
                return Err(Error::new("Sdf3D: capsule endpoints must be finite"));
            }
            let r = check_pos("capsule radius", *radius)?;
            let lo = from.min(*to) - Vec3::splat(r);
            let hi = from.max(*to) + Vec3::splat(r);
            Ok((CompiledNode::Capsule { from: *from, to: *to, radius: r, color: check_color(color)? }, lo, hi))
        }
        SdfNode::Torus { major, minor, color } => {
            let maj = check_pos("torus major radius", *major)?;
            let min = check_pos("torus minor radius", *minor)?;
            let r = maj + min;
            let lo = Vec3::new(-r, -r, -min);
            let hi = Vec3::new(r, r, min);
            Ok((CompiledNode::Torus { major: maj, minor: min, color: check_color(color)? }, lo, hi))
        }
        SdfNode::Cylinder { radius, height, bevel, color } => {
            let r = check_pos("cylinder radius", *radius)?;
            let h = check_pos("cylinder height", *height)?;
            let b = check_non_neg("cylinder bevel", *bevel)?.min(r.min(h * 0.5));
            let hh = h * 0.5;
            Ok((
                CompiledNode::Cylinder { radius: r, half_height: hh, bevel: b, color: check_color(color)? },
                Vec3::new(-r, -hh, -r),
                Vec3::new(r, hh, r),
            ))
        }
        SdfNode::Ellipsoid { radii, color } => {
            if !radii.is_finite() || radii.min_element() <= 0.0 {
                return Err(Error::new("Sdf3D: ellipsoid radii must be finite and above 0"));
            }
            let ratio = radii.max_element() / radii.min_element();
            *lip = lip.max(ratio.min(3.0));
            let inv_r = Vec3::ONE / *radii;
            let inv_r2 = inv_r * inv_r;
            Ok((CompiledNode::Ellipsoid { inv_r, inv_r2, color: check_color(color)? }, -*radii, *radii))
        }
        SdfNode::ExtrudeSvg { path, depth, bevel, dome, scale, normalize, color } => {
            let d = check_pos("extrudeSvg depth", *depth)?;
            let b = check_non_neg("extrudeSvg bevel", *bevel)?;
            let dm = check_non_neg("extrudeSvg dome", *dome)?;
            let sc = check_pos("extrudeSvg scale", *scale)?;
            let contours = parse_svg_path(path, sc, *normalize)?;
            let grid = Grid2D::from_contours(&contours)?;
            let half_z = d * 0.5 + dm;
            if dm > 0.0 {
                *lip = lip.max(1.35);
            }
            let lo = grid.shape_min.extend(-half_z);
            let hi = grid.shape_max.extend(half_z);
            Ok((
                CompiledNode::Extrude { grid, half_depth: d * 0.5, bevel: b, dome: dm, color: check_color(color)? },
                lo,
                hi,
            ))
        }
        SdfNode::ExtrudePolygon { points, holes, depth, bevel, dome, color } => {
            let d = check_pos("extrudePolygon depth", *depth)?;
            let b = check_non_neg("extrudePolygon bevel", *bevel)?;
            let dm = check_non_neg("extrudePolygon dome", *dome)?;
            let mut contours = vec![points.clone()];
            contours.extend(holes.iter().cloned());
            let grid = Grid2D::from_contours(&contours)?;
            let half_z = d * 0.5 + dm;
            if dm > 0.0 {
                *lip = lip.max(1.35);
            }
            let lo = grid.shape_min.extend(-half_z);
            let hi = grid.shape_max.extend(half_z);
            Ok((
                CompiledNode::Extrude { grid, half_depth: d * 0.5, bevel: b, dome: dm, color: check_color(color)? },
                lo,
                hi,
            ))
        }
        SdfNode::Transform { translate, rotate, scale, child, color } => {
            if !translate.is_finite() || !rotate.is_finite() || !scale.is_finite() {
                return Err(Error::new("Sdf3D: transform translate, rotate and scale must be finite"));
            }
            if scale.abs().min_element() < 1e-4 {
                return Err(Error::new("Sdf3D: transform scale must be non-zero on every axis"));
            }
            let (compiled, clo, chi) = compile_node(child, depth + 1, count, lip)?;
            let rot = euler_yxz(*rotate);
            let inv_rot = rot.transpose();
            let abs_scale = scale.abs();
            let ratio = abs_scale.max_element() / abs_scale.min_element();
            *lip = lip.max(ratio.min(3.0));
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for ix in 0..2 {
                for iy in 0..2 {
                    for iz in 0..2 {
                        let corner = Vec3::new(
                            if ix == 0 { clo.x } else { chi.x },
                            if iy == 0 { clo.y } else { chi.y },
                            if iz == 0 { clo.z } else { chi.z },
                        );
                        let world = *translate + rot * (corner * *scale);
                        lo = lo.min(world);
                        hi = hi.max(world);
                    }
                }
            }
            Ok((
                CompiledNode::Transform {
                    translate: *translate,
                    inv_rot,
                    inv_scale: Vec3::ONE / *scale,
                    min_scale: abs_scale.min_element(),
                    child: Box::new(compiled),
                    color: check_color(color)?,
                },
                lo,
                hi,
            ))
        }
        SdfNode::Twist { axis, angle, child, color } => {
            if !angle.is_finite() {
                return Err(Error::new(format!("Sdf3D: twist angle must be finite, not {angle}")));
            }
            let (compiled, clo, chi) = compile_node(child, depth + 1, count, lip)?;
            *lip = lip.max(1.0 + angle.abs() * 0.65);
            let r = clo.abs().max(chi.abs());
            let (lo, hi) = match axis {
                TwistAxis::X => {
                    let rad = r.y.hypot(r.z);
                    (Vec3::new(clo.x, -rad, -rad), Vec3::new(chi.x, rad, rad))
                }
                TwistAxis::Y => {
                    let rad = r.x.hypot(r.z);
                    (Vec3::new(-rad, clo.y, -rad), Vec3::new(rad, chi.y, rad))
                }
                TwistAxis::Z => {
                    let rad = r.x.hypot(r.y);
                    (Vec3::new(-rad, -rad, clo.z), Vec3::new(rad, rad, chi.z))
                }
            };
            Ok((
                CompiledNode::Twist {
                    axis: *axis,
                    angle: *angle,
                    child: Box::new(compiled),
                    color: check_color(color)?,
                },
                lo,
                hi,
            ))
        }
        SdfNode::Round { radius, child, color } => {
            let r = check_non_neg("round radius", *radius)?;
            let (compiled, clo, chi) = compile_node(child, depth + 1, count, lip)?;
            Ok((
                CompiledNode::Round { radius: r, child: Box::new(compiled), color: check_color(color)? },
                clo - Vec3::splat(r),
                chi + Vec3::splat(r),
            ))
        }
        SdfNode::Union { children, smooth, color_blend, color } => {
            if children.is_empty() {
                return Err(Error::new("Sdf3D: union requires at least one child"));
            }
            let sm = check_non_neg("union smooth", *smooth)?;
            let cb = check_non_neg("union colorBlend", *color_blend)?;
            let mut list = Vec::with_capacity(children.len());
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for child in children {
                let (c, clo, chi) = compile_node(child, depth + 1, count, lip)?;
                lo = lo.min(clo);
                hi = hi.max(chi);
                list.push(c);
            }
            let pad = Vec3::splat(sm * 0.5);
            Ok((
                CompiledNode::Union { children: list, smooth: sm, color_blend: cb, color: check_color(color)? },
                lo - pad,
                hi + pad,
            ))
        }
        SdfNode::Subtract { base, cut, smooth, color } => {
            let sm = check_non_neg("subtract smooth", *smooth)?;
            let (cb, blo, bhi) = compile_node(base, depth + 1, count, lip)?;
            let (cc, _, _) = compile_node(cut, depth + 1, count, lip)?;
            Ok((
                CompiledNode::Subtract {
                    base: Box::new(cb),
                    cut: Box::new(cc),
                    smooth: sm,
                    color: check_color(color)?,
                },
                blo,
                bhi,
            ))
        }
        SdfNode::Intersect { a, b, smooth, color_blend, color } => {
            let sm = check_non_neg("intersect smooth", *smooth)?;
            let cb = check_non_neg("intersect colorBlend", *color_blend)?;
            let (ca, alo, ahi) = compile_node(a, depth + 1, count, lip)?;
            let (cb_node, blo, bhi) = compile_node(b, depth + 1, count, lip)?;
            Ok((
                CompiledNode::Intersect {
                    a: Box::new(ca),
                    b: Box::new(cb_node),
                    smooth: sm,
                    color_blend: cb,
                    color: check_color(color)?,
                },
                alo.min(blo),
                ahi.max(bhi),
            ))
        }
        SdfNode::Morph { from, to, t, bulge, color_blend, color } => {
            if !t.is_finite() {
                return Err(Error::new(format!("Sdf3D: morph t must be finite, not {t}")));
            }
            let b = check_non_neg("morph bulge", *bulge)?;
            let cb = check_non_neg("morph colorBlend", *color_blend)?;
            let (cf, flo, fhi) = compile_node(from, depth + 1, count, lip)?;
            let (ct, tlo, thi) = compile_node(to, depth + 1, count, lip)?;
            let clamped_t = t.clamp(0.0, 1.0);
            let ext_from = (fhi - flo).max_element() * 0.5;
            let ext_to = (thi - tlo).max_element() * 0.5;
            let orb_radius = ((ext_from + ext_to) * 0.41).max(0.28);
            let mut lo = flo.min(tlo);
            let mut hi = fhi.max(thi);
            if b > 0.0 {
                *lip = lip.max(1.25);
                let orb = Vec3::splat(orb_radius + 0.12);
                lo = lo.min(-orb);
                hi = hi.max(orb);
            }
            Ok((
                CompiledNode::Morph {
                    from: Box::new(cf),
                    to: Box::new(ct),
                    t: clamped_t,
                    bulge: b,
                    orb_radius,
                    color_blend: cb,
                    color: check_color(color)?,
                },
                lo,
                hi,
            ))
        }
    }
}

#[derive(Clone, Copy)]
struct F32x4([f32; 4]);

impl F32x4 {
    const ZERO: Self = Self([0.0; 4]);
    const ONE: Self = Self([1.0; 4]);

    #[inline]
    fn splat(v: f32) -> Self {
        Self([v; 4])
    }

    #[inline]
    fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self([f(self.0[0]), f(self.0[1]), f(self.0[2]), f(self.0[3])])
    }

    #[inline]
    fn zip_map(self, rhs: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self([f(self.0[0], rhs.0[0]), f(self.0[1], rhs.0[1]), f(self.0[2], rhs.0[2]), f(self.0[3], rhs.0[3])])
    }

    #[inline]
    fn abs(self) -> Self {
        self.map(f32::abs)
    }

    #[inline]
    fn sqrt(self) -> Self {
        self.map(f32::sqrt)
    }

    #[inline]
    fn sin(self) -> Self {
        self.map(f32::sin)
    }

    #[inline]
    fn cos(self) -> Self {
        self.map(f32::cos)
    }

    #[inline]
    fn sin_cos(self) -> (Self, Self) {
        let (s0, c0) = self.0[0].sin_cos();
        let (s1, c1) = self.0[1].sin_cos();
        let (s2, c2) = self.0[2].sin_cos();
        let (s3, c3) = self.0[3].sin_cos();
        (Self([s0, s1, s2, s3]), Self([c0, c1, c2, c3]))
    }

    #[inline]
    fn min(self, rhs: Self) -> Self {
        self.zip_map(rhs, f32::min)
    }

    #[inline]
    fn max(self, rhs: Self) -> Self {
        self.zip_map(rhs, f32::max)
    }

    #[inline]
    fn clamp(self, lo: f32, hi: f32) -> Self {
        self.map(|v| v.clamp(lo, hi))
    }

    #[inline]
    fn select_lt(self, threshold: f32, if_lt: Self, if_ge: Self) -> Self {
        Self([
            if self.0[0] < threshold { if_lt.0[0] } else { if_ge.0[0] },
            if self.0[1] < threshold { if_lt.0[1] } else { if_ge.0[1] },
            if self.0[2] < threshold { if_lt.0[2] } else { if_ge.0[2] },
            if self.0[3] < threshold { if_lt.0[3] } else { if_ge.0[3] },
        ])
    }
}

impl Add for F32x4 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        self.zip_map(rhs, |a, b| a + b)
    }
}

impl Sub for F32x4 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        self.zip_map(rhs, |a, b| a - b)
    }
}

impl Mul for F32x4 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        self.zip_map(rhs, |a, b| a * b)
    }
}

impl Div for F32x4 {
    type Output = Self;
    #[inline]
    fn div(self, rhs: Self) -> Self {
        self.zip_map(rhs, |a, b| a / b)
    }
}

impl Neg for F32x4 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        self.map(|a| -a)
    }
}

#[derive(Clone, Copy)]
struct Vec3x4 {
    x: F32x4,
    y: F32x4,
    z: F32x4,
}

impl Vec3x4 {
    const ZERO: Self = Self { x: F32x4::ZERO, y: F32x4::ZERO, z: F32x4::ZERO };

    #[inline]
    fn new(x: F32x4, y: F32x4, z: F32x4) -> Self {
        Self { x, y, z }
    }

    #[inline]
    fn splat(v: Vec3) -> Self {
        Self { x: F32x4::splat(v.x), y: F32x4::splat(v.y), z: F32x4::splat(v.z) }
    }

    #[inline]
    fn from_points(pts: [Vec3; 4]) -> Self {
        Self {
            x: F32x4([pts[0].x, pts[1].x, pts[2].x, pts[3].x]),
            y: F32x4([pts[0].y, pts[1].y, pts[2].y, pts[3].y]),
            z: F32x4([pts[0].z, pts[1].z, pts[2].z, pts[3].z]),
        }
    }

    #[inline]
    fn abs(self) -> Self {
        Self { x: self.x.abs(), y: self.y.abs(), z: self.z.abs() }
    }

    #[inline]
    fn max(self, rhs: Self) -> Self {
        Self { x: self.x.max(rhs.x), y: self.y.max(rhs.y), z: self.z.max(rhs.z) }
    }

    #[inline]
    fn dot(self, rhs: Self) -> F32x4 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    #[inline]
    fn length(self) -> F32x4 {
        self.dot(self).sqrt()
    }

    #[inline]
    fn scale(self, s: F32x4) -> Self {
        Self { x: self.x * s, y: self.y * s, z: self.z * s }
    }
}

impl Sub for Vec3x4 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self { x: self.x - rhs.x, y: self.y - rhs.y, z: self.z - rhs.z }
    }
}

impl Mul for Vec3x4 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self { x: self.x * rhs.x, y: self.y * rhs.y, z: self.z * rhs.z }
    }
}

#[inline]
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-5 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b * (1.0 - h) + a * h - k * h * (1.0 - h)
}

#[inline]
fn smin4(a: F32x4, b: F32x4, k: f32) -> F32x4 {
    if k <= 1e-5 {
        return a.min(b);
    }
    let kv = F32x4::splat(k);
    let half = F32x4::splat(0.5);
    let h = (half + half * (b - a) / kv).clamp(0.0, 1.0);
    let one_minus_h = F32x4::ONE - h;
    b * one_minus_h + a * h - kv * h * one_minus_h
}

#[inline]
fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

#[inline]
fn smax4(a: F32x4, b: F32x4, k: f32) -> F32x4 {
    -smin4(-a, -b, k)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn twist_point(p: Vec3, axis: TwistAxis, angle: f32) -> Vec3 {
    match axis {
        TwistAxis::X => {
            let (s, c) = (angle * p.x).sin_cos();
            Vec3::new(p.x, c * p.y - s * p.z, s * p.y + c * p.z)
        }
        TwistAxis::Y => {
            let (s, c) = (angle * p.y).sin_cos();
            Vec3::new(c * p.x + s * p.z, p.y, -s * p.x + c * p.z)
        }
        TwistAxis::Z => {
            let (s, c) = (angle * p.z).sin_cos();
            Vec3::new(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
        }
    }
}

#[inline]
fn twist_point4(p: Vec3x4, axis: TwistAxis, angle: f32) -> Vec3x4 {
    let av = F32x4::splat(angle);
    match axis {
        TwistAxis::X => {
            let (s, c) = (av * p.x).sin_cos();
            Vec3x4::new(p.x, c * p.y - s * p.z, s * p.y + c * p.z)
        }
        TwistAxis::Y => {
            let (s, c) = (av * p.y).sin_cos();
            Vec3x4::new(c * p.x + s * p.z, p.y, -s * p.x + c * p.z)
        }
        TwistAxis::Z => {
            let (s, c) = (av * p.z).sin_cos();
            Vec3x4::new(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
        }
    }
}

impl CompiledNode {
    fn eval_d(&self, p: Vec3) -> f32 {
        match self {
            Self::Sphere { radius, .. } => p.length() - *radius,
            Self::Box { half, radius, .. } => {
                let q = p.abs() - (*half - Vec3::splat(*radius));
                q.max(Vec3::ZERO).length() + q.x.max(q.y.max(q.z)).min(0.0) - *radius
            }
            Self::Capsule { from, to, radius, .. } => {
                let pa = p - *from;
                let ba = *to - *from;
                let denom = ba.length_squared();
                let h = if denom > 1e-10 { (pa.dot(ba) / denom).clamp(0.0, 1.0) } else { 0.0 };
                (pa - ba * h).length() - *radius
            }
            Self::Torus { major, minor, .. } => {
                let q = Vec2::new((p.x * p.x + p.y * p.y).sqrt() - *major, p.z);
                q.length() - *minor
            }
            Self::Cylinder { radius, half_height, bevel, .. } => {
                let r = *radius - *bevel;
                let hh = *half_height - *bevel;
                let d = Vec2::new((p.x * p.x + p.z * p.z).sqrt() - r, p.y.abs() - hh);
                d.x.max(d.y).min(0.0) + d.max(Vec2::ZERO).length() - *bevel
            }
            Self::Ellipsoid { inv_r, inv_r2, .. } => {
                let k0 = (p * *inv_r).length();
                if k0 < 1e-6 {
                    return -1.0 / inv_r.max_element();
                }
                let k1 = (p * *inv_r2).length();
                k0 * (k0 - 1.0) / k1.max(1e-6)
            }
            Self::Extrude { grid, half_depth, bevel, dome, .. } => {
                let d2 = grid.sample(p.truncate());
                let pillow = if *dome > 0.0 {
                    let u = (-d2 / grid.max_interior).clamp(0.0, 1.0);
                    *dome * (1.0 - (1.0 - u) * (1.0 - u))
                } else {
                    0.0
                };
                let h = *half_depth + pillow;
                let r = bevel.min((h - 0.002).max(0.001));
                let dr = d2 + r;
                let wy = p.z.abs() - (h - r).max(0.001);
                let raw = dr.max(wy).min(0.0) + Vec2::new(dr.max(0.0), wy.max(0.0)).length() - r;
                if *dome > 0.0 { raw * 0.88 } else { raw }
            }
            Self::Transform { translate, inv_rot, inv_scale, min_scale, child, .. } => {
                let q = (*inv_rot * (p - *translate)) * *inv_scale;
                child.eval_d(q) * *min_scale
            }
            Self::Twist { axis, angle, child, .. } => child.eval_d(twist_point(p, *axis, *angle)),
            Self::Round { radius, child, .. } => child.eval_d(p) - *radius,
            Self::Union { children, smooth, .. } => {
                let mut d = children[0].eval_d(p);
                for child in &children[1..] {
                    d = smin(d, child.eval_d(p), *smooth);
                }
                d
            }
            Self::Subtract { base, cut, smooth, .. } => smax(base.eval_d(p), -cut.eval_d(p), *smooth),
            Self::Intersect { a, b, smooth, .. } => smax(a.eval_d(p), b.eval_d(p), *smooth),
            Self::Morph { from, to, t, bulge, orb_radius, .. } => {
                if *t <= 1e-5 {
                    return from.eval_d(p);
                }
                if *t >= 1.0 - 1e-5 {
                    return to.eval_d(p);
                }
                if *bulge <= 1e-5 {
                    let da = from.eval_d(p);
                    let db = to.eval_d(p);
                    return da + (db - da) * *t;
                }
                let bell = (PI * *t).sin().max(0.0);
                let b_clamped = bulge.min(1.5);
                let pa = twist_point(p, TwistAxis::Y, bell * 0.48 * b_clamped);
                let pb = twist_point(p, TwistAxis::Y, -bell * 0.48 * b_clamped);
                let da = from.eval_d(pa);
                let db = to.eval_d(pb);
                let shape_t = smoothstep(0.06, 0.94, *t);
                let d_direct = da + (db - da) * shape_t;
                let ripple = 0.032 * bell * (p.x * 3.6 + *t * TAU).sin() * (p.y * 3.6 - *t * 4.5).cos();
                let d_orb = p.length() - (*orb_radius + ripple);
                let orb_w = (bell * bell) * (bulge * 0.62).clamp(0.0, 0.88);
                let d_mix = d_direct + (d_orb - d_direct) * orb_w;
                let d_soft = smin(d_direct, d_orb, 0.18 * b_clamped);
                d_mix + (d_soft - d_mix) * (0.28 * bell * b_clamped.min(1.0))
            }
        }
    }

    fn eval_color(&self, p: Vec3) -> (f32, Vec3) {
        let own_color = |c: &Option<SdfColor>| c.as_ref().map(|col| col.eval(p));
        match self {
            Self::Sphere { color, .. }
            | Self::Box { color, .. }
            | Self::Capsule { color, .. }
            | Self::Torus { color, .. }
            | Self::Cylinder { color, .. }
            | Self::Ellipsoid { color, .. }
            | Self::Extrude { color, .. } => (self.eval_d(p), own_color(color).unwrap_or(Vec3::ONE)),
            Self::Transform { translate, inv_rot, inv_scale, min_scale, child, color } => {
                let q = (*inv_rot * (p - *translate)) * *inv_scale;
                let (d, child_c) = child.eval_color(q);
                (d * *min_scale, own_color(color).unwrap_or(child_c))
            }
            Self::Twist { axis, angle, child, color } => {
                let q = twist_point(p, *axis, *angle);
                let (d, child_c) = child.eval_color(q);
                (d, own_color(color).unwrap_or(child_c))
            }
            Self::Round { radius, child, color } => {
                let (d, child_c) = child.eval_color(p);
                (d - *radius, own_color(color).unwrap_or(child_c))
            }
            Self::Union { children, smooth, color_blend, color } => {
                if let Some(override_c) = own_color(color) {
                    return (self.eval_d(p), override_c);
                }
                let mut d_comb = f32::INFINITY;
                let mut d_min = f32::INFINITY;
                let mut best_c = Vec3::ONE;
                let mut samples: [(f32, Vec3); 16] = [(0.0, Vec3::ONE); 16];
                let mut overflow: Vec<(f32, Vec3)> = Vec::new();
                let n = children.len();
                for (idx, child) in children.iter().enumerate() {
                    let (dc, cc) = child.eval_color(p);
                    d_comb = if idx == 0 { dc } else { smin(d_comb, dc, *smooth) };
                    if dc < d_min {
                        d_min = dc;
                        best_c = cc;
                    }
                    if n <= 16 {
                        samples[idx] = (dc, cc);
                    } else {
                        overflow.push((dc, cc));
                    }
                }
                if *color_blend <= 1e-5 {
                    return (d_comb, best_c);
                }
                let inv_cb = 1.0 / *color_blend;
                let mut sum_w = 0.0f32;
                let mut sum_c = Vec3::ZERO;
                let slice: &[(f32, Vec3)] = if n <= 16 { &samples[..n] } else { &overflow };
                for &(dc, cc) in slice {
                    let w = (-(dc - d_min).max(0.0) * inv_cb).exp();
                    sum_w += w;
                    sum_c += cc * w;
                }
                (d_comb, if sum_w > 1e-8 { sum_c / sum_w } else { best_c })
            }
            Self::Subtract { base, cut, smooth, color } => {
                let (db, cb) = base.eval_color(p);
                let dc = cut.eval_d(p);
                (smax(db, -dc, *smooth), own_color(color).unwrap_or(cb))
            }
            Self::Intersect { a, b, smooth, color_blend, color } => {
                let (da, ca) = a.eval_color(p);
                let (db, cb) = b.eval_color(p);
                let d = smax(da, db, *smooth);
                if let Some(override_c) = own_color(color) {
                    return (d, override_c);
                }
                let c = if *color_blend <= 1e-5 {
                    if da >= db { ca } else { cb }
                } else {
                    let w = smoothstep(-*color_blend, *color_blend, db - da);
                    ca.lerp(cb, w)
                };
                (d, c)
            }
            Self::Morph { from, to, t, bulge, color_blend, color, .. } => {
                let d = self.eval_d(p);
                if let Some(override_c) = own_color(color) {
                    return (d, override_c);
                }
                if *t <= 1e-5 {
                    return (d, from.eval_color(p).1);
                }
                if *t >= 1.0 - 1e-5 {
                    return (d, to.eval_color(p).1);
                }
                let bell = (PI * *t).sin().max(0.0);
                let b_clamped = bulge.min(1.5);
                let pa = if *bulge > 1e-5 { twist_point(p, TwistAxis::Y, bell * 0.48 * b_clamped) } else { p };
                let pb = if *bulge > 1e-5 { twist_point(p, TwistAxis::Y, -bell * 0.48 * b_clamped) } else { p };
                let ca = from.eval_color(pa).1;
                let cb = to.eval_color(pb).1;
                let wave = (p.x * 0.42 - p.y * 0.34 + p.z * 0.28) * bell * 0.38;
                let sharpness = color_blend.max(0.06);
                let mix_t = smoothstep(0.5 - sharpness, 0.5 + sharpness, *t + wave);
                (d, ca.lerp(cb, mix_t))
            }
        }
    }

    #[inline]
    fn eval_d4(&self, pts: [Vec3; 4]) -> [f32; 4] {
        self.eval_d4_lanes(Vec3x4::from_points(pts)).0
    }

    fn eval_d4_lanes(&self, p: Vec3x4) -> F32x4 {
        match self {
            Self::Sphere { radius, .. } => p.length() - F32x4::splat(*radius),
            Self::Box { half, radius, .. } => {
                let q = p.abs() - Vec3x4::splat(*half - Vec3::splat(*radius));
                q.max(Vec3x4::ZERO).length() + q.x.max(q.y.max(q.z)).min(F32x4::ZERO) - F32x4::splat(*radius)
            }
            Self::Capsule { from, to, radius, .. } => {
                let pa = p - Vec3x4::splat(*from);
                let ba_scalar = *to - *from;
                let ba = Vec3x4::splat(ba_scalar);
                let denom = ba_scalar.length_squared();
                let h = if denom > 1e-10 { (pa.dot(ba) / F32x4::splat(denom)).clamp(0.0, 1.0) } else { F32x4::ZERO };
                (pa - ba.scale(h)).length() - F32x4::splat(*radius)
            }
            Self::Torus { major, minor, .. } => {
                let qx = (p.x * p.x + p.y * p.y).sqrt() - F32x4::splat(*major);
                let qy = p.z;
                (qx * qx + qy * qy).sqrt() - F32x4::splat(*minor)
            }
            Self::Cylinder { radius, half_height, bevel, .. } => {
                let r = F32x4::splat(*radius - *bevel);
                let hh = F32x4::splat(*half_height - *bevel);
                let dx = (p.x * p.x + p.z * p.z).sqrt() - r;
                let dy = p.y.abs() - hh;
                let mx = dx.max(F32x4::ZERO);
                let my = dy.max(F32x4::ZERO);
                dx.max(dy).min(F32x4::ZERO) + (mx * mx + my * my).sqrt() - F32x4::splat(*bevel)
            }
            Self::Ellipsoid { inv_r, inv_r2, .. } => {
                let k0 = (p * Vec3x4::splat(*inv_r)).length();
                let k1 = (p * Vec3x4::splat(*inv_r2)).length();
                let fall = F32x4::splat(-1.0 / inv_r.max_element());
                let val = k0 * (k0 - F32x4::ONE) / k1.max(F32x4::splat(1e-6));
                k0.select_lt(1e-6, fall, val)
            }
            Self::Extrude { grid, half_depth, bevel, dome, .. } => {
                let d2 = F32x4([
                    grid.sample(Vec2::new(p.x.0[0], p.y.0[0])),
                    grid.sample(Vec2::new(p.x.0[1], p.y.0[1])),
                    grid.sample(Vec2::new(p.x.0[2], p.y.0[2])),
                    grid.sample(Vec2::new(p.x.0[3], p.y.0[3])),
                ]);
                let pillow = if *dome > 0.0 {
                    let u = (-d2 / F32x4::splat(grid.max_interior)).clamp(0.0, 1.0);
                    let one_minus_u = F32x4::ONE - u;
                    F32x4::splat(*dome) * (F32x4::ONE - one_minus_u * one_minus_u)
                } else {
                    F32x4::ZERO
                };
                let h = F32x4::splat(*half_depth) + pillow;
                let r = F32x4::splat(*bevel).min((h - F32x4::splat(0.002)).max(F32x4::splat(0.001)));
                let dr = d2 + r;
                let wy = p.z.abs() - (h - r).max(F32x4::splat(0.001));
                let md = dr.max(F32x4::ZERO);
                let mw = wy.max(F32x4::ZERO);
                let raw = dr.max(wy).min(F32x4::ZERO) + (md * md + mw * mw).sqrt() - r;
                if *dome > 0.0 { raw * F32x4::splat(0.88) } else { raw }
            }
            Self::Transform { translate, inv_rot, inv_scale, min_scale, child, .. } => {
                let v = p - Vec3x4::splat(*translate);
                let rx = F32x4::splat(inv_rot.x_axis.x) * v.x
                    + F32x4::splat(inv_rot.y_axis.x) * v.y
                    + F32x4::splat(inv_rot.z_axis.x) * v.z;
                let ry = F32x4::splat(inv_rot.x_axis.y) * v.x
                    + F32x4::splat(inv_rot.y_axis.y) * v.y
                    + F32x4::splat(inv_rot.z_axis.y) * v.z;
                let rz = F32x4::splat(inv_rot.x_axis.z) * v.x
                    + F32x4::splat(inv_rot.y_axis.z) * v.y
                    + F32x4::splat(inv_rot.z_axis.z) * v.z;
                let q = Vec3x4::new(rx, ry, rz) * Vec3x4::splat(*inv_scale);
                child.eval_d4_lanes(q) * F32x4::splat(*min_scale)
            }
            Self::Twist { axis, angle, child, .. } => child.eval_d4_lanes(twist_point4(p, *axis, *angle)),
            Self::Round { radius, child, .. } => child.eval_d4_lanes(p) - F32x4::splat(*radius),
            Self::Union { children, smooth, .. } => {
                let mut d = children[0].eval_d4_lanes(p);
                for child in &children[1..] {
                    d = smin4(d, child.eval_d4_lanes(p), *smooth);
                }
                d
            }
            Self::Subtract { base, cut, smooth, .. } => smax4(base.eval_d4_lanes(p), -cut.eval_d4_lanes(p), *smooth),
            Self::Intersect { a, b, smooth, .. } => smax4(a.eval_d4_lanes(p), b.eval_d4_lanes(p), *smooth),
            Self::Morph { from, to, t, bulge, orb_radius, .. } => {
                if *t <= 1e-5 {
                    return from.eval_d4_lanes(p);
                }
                if *t >= 1.0 - 1e-5 {
                    return to.eval_d4_lanes(p);
                }
                if *bulge <= 1e-5 {
                    let da = from.eval_d4_lanes(p);
                    let db = to.eval_d4_lanes(p);
                    return da + (db - da) * F32x4::splat(*t);
                }
                let bell = (PI * *t).sin().max(0.0);
                let b_clamped = bulge.min(1.5);
                let pa = twist_point4(p, TwistAxis::Y, bell * 0.48 * b_clamped);
                let pb = twist_point4(p, TwistAxis::Y, -bell * 0.48 * b_clamped);
                let da = from.eval_d4_lanes(pa);
                let db = to.eval_d4_lanes(pb);
                let shape_t = F32x4::splat(smoothstep(0.06, 0.94, *t));
                let d_direct = da + (db - da) * shape_t;
                let ripple = F32x4::splat(0.032 * bell)
                    * (p.x * F32x4::splat(3.6) + F32x4::splat(*t * TAU)).sin()
                    * (p.y * F32x4::splat(3.6) - F32x4::splat(*t * 4.5)).cos();
                let d_orb = p.length() - (F32x4::splat(*orb_radius) + ripple);
                let orb_w = F32x4::splat((bell * bell) * (bulge * 0.62).clamp(0.0, 0.88));
                let d_mix = d_direct + (d_orb - d_direct) * orb_w;
                let d_soft = smin4(d_direct, d_orb, 0.18 * b_clamped);
                d_mix + (d_soft - d_mix) * F32x4::splat(0.28 * bell * b_clamped.min(1.0))
            }
        }
    }

    #[inline]
    fn gradient(&self, p: Vec3, eps: f32) -> Vec3 {
        let k0 = Vec3::new(1.0, -1.0, -1.0);
        let k1 = Vec3::new(-1.0, -1.0, 1.0);
        let k2 = Vec3::new(-1.0, 1.0, -1.0);
        let k3 = Vec3::new(1.0, 1.0, 1.0);
        let [d0, d1, d2, d3] = self.eval_d4([p + k0 * eps, p + k1 * eps, p + k2 * eps, p + k3 * eps]);
        (k0 * d0 + k1 * d1 + k2 * d2 + k3 * d3) * (0.25 / eps)
    }
}

pub fn sdf_to_mesh(node: &SdfNode, options: SdfOptions) -> Result<Mesh> {
    if !(MIN_SDF_RESOLUTION..=MAX_SDF_RESOLUTION).contains(&options.resolution) {
        return Err(Error::new(format!(
            "Sdf3D: resolution must be from {MIN_SDF_RESOLUTION} to {MAX_SDF_RESOLUTION}, not {}",
            options.resolution
        )));
    }
    let mut node_count = 0usize;
    let mut lip = 1.0f32;
    let (compiled, auto_lo, auto_hi) = compile_node(node, 0, &mut node_count, &mut lip)?;

    let (bounds_min, bounds_max) = match options.bounds {
        Some([lo, hi]) => {
            if !lo.is_finite() || !hi.is_finite() || (hi - lo).min_element() <= 0.0 {
                return Err(Error::new("Sdf3D: bounds min must be strictly less than max and finite"));
            }
            (lo, hi)
        }
        None => {
            let ext = (auto_hi - auto_lo).max(Vec3::splat(0.1));
            let pad = Vec3::splat((ext.max_element() * 0.08).max(0.06));
            (auto_lo - pad, auto_hi + pad)
        }
    };

    let span = bounds_max - bounds_min;
    let cell = span.max_element() / options.resolution as f32;
    let nx = ((span.x / cell).ceil() as usize).clamp(4, MAX_SDF_RESOLUTION as usize);
    let ny = ((span.y / cell).ceil() as usize).clamp(4, MAX_SDF_RESOLUTION as usize);
    let nz = ((span.z / cell).ceil() as usize).clamp(4, MAX_SDF_RESOLUTION as usize);
    let origin = bounds_min - (Vec3::new(nx as f32, ny as f32, nz as f32) * cell - span) * 0.5;

    let gx = nx + 1;
    let gy = ny + 1;
    let gz = nz + 1;
    let g_stride_y = gx;
    let g_stride_z = gx * gy;

    let bx_n = nx.div_ceil(BLOCK_SIZE);
    let by_n = ny.div_ceil(BLOCK_SIZE);
    let bz_n = nz.div_ceil(BLOCK_SIZE);
    let block_half_diag = (BLOCK_SIZE as f32 * 0.5) * 3.0_f32.sqrt() * cell;
    let cull_thresh = block_half_diag * lip + cell * 1.6;

    let mut active_blocks = vec![false; bx_n * by_n * bz_n];
    let mut active_verts = vec![false; gx * gy * gz];
    for bz in 0..bz_n {
        let z0 = bz * BLOCK_SIZE;
        let z1 = (z0 + BLOCK_SIZE).min(nz);
        for by in 0..by_n {
            let y0 = by * BLOCK_SIZE;
            let y1 = (y0 + BLOCK_SIZE).min(ny);
            for bx in 0..bx_n {
                let x0 = bx * BLOCK_SIZE;
                let x1 = (x0 + BLOCK_SIZE).min(nx);
                let center =
                    origin + Vec3::new((x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5, (z0 + z1) as f32 * 0.5) * cell;
                if compiled.eval_d(center).abs() <= cull_thresh {
                    active_blocks[(bz * by_n + by) * bx_n + bx] = true;
                    for z in z0..=z1 {
                        let oz = z * g_stride_z;
                        for y in y0..=y1 {
                            let oy = oz + y * g_stride_y;
                            for x in x0..=x1 {
                                active_verts[oy + x] = true;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut field = vec![f32::INFINITY; gx * gy * gz];
    for z in 0..gz {
        let pz = origin.z + z as f32 * cell;
        let oz = z * g_stride_z;
        for y in 0..gy {
            let py = origin.y + y as f32 * cell;
            let oy = oz + y * g_stride_y;
            let mut x = 0;
            while x + 4 <= gx {
                let idx = oy + x;
                let a0 = active_verts[idx];
                let a1 = active_verts[idx + 1];
                let a2 = active_verts[idx + 2];
                let a3 = active_verts[idx + 3];
                if a0 && a1 && a2 && a3 {
                    let vals = compiled.eval_d4([
                        Vec3::new(origin.x + x as f32 * cell, py, pz),
                        Vec3::new(origin.x + (x + 1) as f32 * cell, py, pz),
                        Vec3::new(origin.x + (x + 2) as f32 * cell, py, pz),
                        Vec3::new(origin.x + (x + 3) as f32 * cell, py, pz),
                    ]);
                    field[idx] = vals[0];
                    field[idx + 1] = vals[1];
                    field[idx + 2] = vals[2];
                    field[idx + 3] = vals[3];
                } else {
                    if a0 {
                        field[idx] = compiled.eval_d(Vec3::new(origin.x + x as f32 * cell, py, pz));
                    }
                    if a1 {
                        field[idx + 1] = compiled.eval_d(Vec3::new(origin.x + (x + 1) as f32 * cell, py, pz));
                    }
                    if a2 {
                        field[idx + 2] = compiled.eval_d(Vec3::new(origin.x + (x + 2) as f32 * cell, py, pz));
                    }
                    if a3 {
                        field[idx + 3] = compiled.eval_d(Vec3::new(origin.x + (x + 3) as f32 * cell, py, pz));
                    }
                }
                x += 4;
            }
            while x < gx {
                let idx = oy + x;
                if active_verts[idx] {
                    field[idx] = compiled.eval_d(Vec3::new(origin.x + x as f32 * cell, py, pz));
                }
                x += 1;
            }
        }
    }

    const EDGES: [(usize, usize); 12] =
        [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
    const CORNER_OFFS: [Vec3; 8] = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
    ];

    let c_stride_y = nx;
    let c_stride_z = nx * ny;
    let mut cell_to_vert = vec![u32::MAX; nx * ny * nz];
    let mut positions: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut colors: Vec<Vec4> = Vec::new();
    let grad_eps = (cell * 0.22).max(1e-4);

    for bz in 0..bz_n {
        let z0 = bz * BLOCK_SIZE;
        let z1 = (z0 + BLOCK_SIZE).min(nz);
        for by in 0..by_n {
            let y0 = by * BLOCK_SIZE;
            let y1 = (y0 + BLOCK_SIZE).min(ny);
            for bx in 0..bx_n {
                if !active_blocks[(bz * by_n + by) * bx_n + bx] {
                    continue;
                }
                let x0 = bx * BLOCK_SIZE;
                let x1 = (x0 + BLOCK_SIZE).min(nx);
                for z in z0..z1 {
                    let oz0 = z * g_stride_z;
                    let oz1 = oz0 + g_stride_z;
                    let cz = z * c_stride_z;
                    for y in y0..y1 {
                        let oy0 = y * g_stride_y;
                        let oy1 = oy0 + g_stride_y;
                        let cy = cz + y * c_stride_y;
                        for x in x0..x1 {
                            let d = [
                                field[oz0 + oy0 + x],
                                field[oz0 + oy0 + x + 1],
                                field[oz0 + oy1 + x],
                                field[oz0 + oy1 + x + 1],
                                field[oz1 + oy0 + x],
                                field[oz1 + oy0 + x + 1],
                                field[oz1 + oy1 + x],
                                field[oz1 + oy1 + x + 1],
                            ];
                            let mut mask = 0u8;
                            for (ci, &val) in d.iter().enumerate() {
                                if val < 0.0 {
                                    mask |= 1 << ci;
                                }
                            }
                            if mask == 0 || mask == 255 {
                                continue;
                            }
                            let mut sum = Vec3::ZERO;
                            let mut crossings = 0u32;
                            for (a, b) in EDGES {
                                let da = d[a];
                                let db = d[b];
                                if (da < 0.0) != (db < 0.0) {
                                    let denom = db - da;
                                    let t = if denom.abs() > 1e-8 { (-da / denom).clamp(0.0, 1.0) } else { 0.5 };
                                    sum += CORNER_OFFS[a].lerp(CORNER_OFFS[b], t);
                                    crossings += 1;
                                }
                            }
                            if crossings == 0 {
                                continue;
                            }
                            let cell_origin = origin + Vec3::new(x as f32, y as f32, z as f32) * cell;
                            let mut v = cell_origin + (sum / crossings as f32) * cell;
                            for _ in 0..2 {
                                let dv = compiled.eval_d(v);
                                let g = compiled.gradient(v, grad_eps);
                                let g2 = g.length_squared();
                                if g2 > 1e-10 {
                                    v -= g * (dv / g2).clamp(-cell * 0.55, cell * 0.55);
                                }
                            }
                            let n = compiled.gradient(v, grad_eps).normalize_or(Vec3::Y);
                            let srgb = compiled.eval_color(v).1.clamp(Vec3::ZERO, Vec3::ONE);
                            let lin = srgb_color(srgb.x, srgb.y, srgb.z);

                            let v_idx = positions.len() as u32;
                            cell_to_vert[cy + x] = v_idx;
                            positions.push(v);
                            normals.push(n);
                            colors.push(lin.extend(1.0));
                        }
                    }
                }
            }
        }
    }

    let mut indices: Vec<u32> = Vec::with_capacity(positions.len() * 6);
    let emit_quad = |indices: &mut Vec<u32>, positions: &[Vec3], q: [u32; 4], flip: bool| {
        if q.contains(&u32::MAX) {
            return;
        }
        let [a, b, c, d] = if flip { [q[0], q[3], q[2], q[1]] } else { q };
        let diag_ac = positions[a as usize].distance_squared(positions[c as usize]);
        let diag_bd = positions[b as usize].distance_squared(positions[d as usize]);
        if diag_ac <= diag_bd {
            indices.extend([a, b, c, a, c, d]);
        } else {
            indices.extend([a, b, d, b, c, d]);
        }
    };

    for z in 0..nz {
        let oz = z * g_stride_z;
        for y in 0..ny {
            let oy = oz + y * g_stride_y;
            for x in 0..nx {
                let d0 = field[oy + x];
                if !d0.is_finite() {
                    continue;
                }
                let s0 = d0 < 0.0;

                if y > 0 && z > 0 {
                    let dx = field[oy + x + 1];
                    if dx.is_finite() && (dx < 0.0) != s0 {
                        let q = [
                            cell_to_vert[(z - 1) * c_stride_z + (y - 1) * c_stride_y + x],
                            cell_to_vert[(z - 1) * c_stride_z + y * c_stride_y + x],
                            cell_to_vert[z * c_stride_z + y * c_stride_y + x],
                            cell_to_vert[z * c_stride_z + (y - 1) * c_stride_y + x],
                        ];
                        emit_quad(&mut indices, &positions, q, !s0);
                    }
                }

                if x > 0 && z > 0 {
                    let dy = field[oy + g_stride_y + x];
                    if dy.is_finite() && (dy < 0.0) != s0 {
                        let q = [
                            cell_to_vert[(z - 1) * c_stride_z + y * c_stride_y + (x - 1)],
                            cell_to_vert[z * c_stride_z + y * c_stride_y + (x - 1)],
                            cell_to_vert[z * c_stride_z + y * c_stride_y + x],
                            cell_to_vert[(z - 1) * c_stride_z + y * c_stride_y + x],
                        ];
                        emit_quad(&mut indices, &positions, q, !s0);
                    }
                }

                if x > 0 && y > 0 {
                    let dz = field[oy + g_stride_z + x];
                    if dz.is_finite() && (dz < 0.0) != s0 {
                        let q = [
                            cell_to_vert[z * c_stride_z + (y - 1) * c_stride_y + (x - 1)],
                            cell_to_vert[z * c_stride_z + (y - 1) * c_stride_y + x],
                            cell_to_vert[z * c_stride_z + y * c_stride_y + x],
                            cell_to_vert[z * c_stride_z + y * c_stride_y + (x - 1)],
                        ];
                        emit_quad(&mut indices, &positions, q, !s0);
                    }
                }
            }
        }
    }

    refine_color_seams(&compiled, grad_eps, cell, &mut positions, &mut normals, &mut colors, &mut indices);

    let uvs = vec![Vec2::ZERO; positions.len()];
    let mesh = Mesh { positions, normals, uvs, colors, indices, ..Mesh::default() };
    mesh.check()?;
    Ok(mesh)
}

fn refine_color_seams(
    compiled: &CompiledNode,
    grad_eps: f32,
    cell: f32,
    positions: &mut Vec<Vec3>,
    normals: &mut Vec<Vec3>,
    colors: &mut Vec<Vec4>,
    indices: &mut Vec<u32>,
) {
    const SEAM_THRESHOLD: f32 = 0.08;
    const MAX_PASSES: usize = 2;
    let min_edge = cell * 0.18;
    let min_edge_sq = min_edge * min_edge;
    let fine_eps = (grad_eps * 0.5).max(1e-4);

    for _ in 0..MAX_PASSES {
        let mut split_edges: BTreeMap<(u32, u32), (u32, bool)> = BTreeMap::new();
        for &[a, b, c] in indices.as_chunks::<3>().0 {
            let pairs = [(a, b), (b, c), (c, a)];
            let mut has_seam = false;
            for &(u, v) in &pairs {
                let diff = (colors[u as usize].truncate() - colors[v as usize].truncate()).abs().max_element();
                if diff > SEAM_THRESHOLD && positions[u as usize].distance_squared(positions[v as usize]) > min_edge_sq
                {
                    has_seam = true;
                    break;
                }
            }
            if !has_seam {
                continue;
            }
            for &(u, v) in &pairs {
                if positions[u as usize].distance_squared(positions[v as usize]) <= min_edge_sq {
                    continue;
                }
                let key = if u < v { (u, v) } else { (v, u) };
                let edge_seam = (colors[u as usize].truncate() - colors[v as usize].truncate()).abs().max_element()
                    > SEAM_THRESHOLD;
                split_edges.entry(key).and_modify(|e| e.1 |= edge_seam).or_insert((u32::MAX, edge_seam));
            }
        }
        if split_edges.is_empty() {
            break;
        }

        for (&(u, v), (mid_idx, edge_seam)) in &mut split_edges {
            let pu = positions[u as usize];
            let pv = positions[v as usize];
            let mut m = if *edge_seam {
                let cu = colors[u as usize].truncate();
                let cv = colors[v as usize].truncate();
                let mut lo = 0.0f32;
                let mut hi = 1.0f32;
                for _ in 0..5 {
                    let t = 0.5 * (lo + hi);
                    let srgb = compiled.eval_color(pu.lerp(pv, t)).1.clamp(Vec3::ZERO, Vec3::ONE);
                    let cm = srgb_color(srgb.x, srgb.y, srgb.z);
                    if cm.distance_squared(cu) <= cm.distance_squared(cv) {
                        lo = t;
                    } else {
                        hi = t;
                    }
                }
                pu.lerp(pv, (0.5 * (lo + hi)).clamp(0.15, 0.85))
            } else {
                (pu + pv) * 0.5
            };
            let proj_clamp = pu.distance(pv) * 0.35;
            for _ in 0..2 {
                let dv = compiled.eval_d(m);
                let g = compiled.gradient(m, fine_eps);
                let g2 = g.length_squared();
                if g2 > 1e-10 {
                    m -= g * (dv / g2).clamp(-proj_clamp, proj_clamp);
                }
            }
            let n = compiled
                .gradient(m, fine_eps)
                .normalize_or((normals[u as usize] + normals[v as usize]).normalize_or(Vec3::Y));
            let srgb = compiled.eval_color(m).1.clamp(Vec3::ZERO, Vec3::ONE);
            let lin = srgb_color(srgb.x, srgb.y, srgb.z);
            let idx = positions.len() as u32;
            positions.push(m);
            normals.push(n);
            colors.push(lin.extend(1.0));
            *mid_idx = idx;
        }

        let lookup = |u: u32, v: u32| -> Option<u32> {
            let key = if u < v { (u, v) } else { (v, u) };
            split_edges.get(&key).map(|&(idx, _)| idx)
        };

        let mut next_indices: Vec<u32> = Vec::with_capacity(indices.len() + split_edges.len() * 6);
        for &[a, b, c] in indices.as_chunks::<3>().0 {
            let mab = lookup(a, b);
            let mbc = lookup(b, c);
            let mca = lookup(c, a);
            match (mab, mbc, mca) {
                (None, None, None) => next_indices.extend([a, b, c]),
                (Some(m), None, None) => next_indices.extend([a, m, c, m, b, c]),
                (None, Some(m), None) => next_indices.extend([a, b, m, a, m, c]),
                (None, None, Some(m)) => next_indices.extend([a, b, m, m, b, c]),
                (Some(m1), Some(m2), None) => {
                    next_indices.extend([m1, b, m2]);
                    if positions[a as usize].distance_squared(positions[m2 as usize])
                        <= positions[c as usize].distance_squared(positions[m1 as usize])
                    {
                        next_indices.extend([a, m1, m2, a, m2, c]);
                    } else {
                        next_indices.extend([a, m1, c, m1, m2, c]);
                    }
                }
                (None, Some(m2), Some(m3)) => {
                    next_indices.extend([m2, c, m3]);
                    if positions[b as usize].distance_squared(positions[m3 as usize])
                        <= positions[a as usize].distance_squared(positions[m2 as usize])
                    {
                        next_indices.extend([b, m2, m3, b, m3, a]);
                    } else {
                        next_indices.extend([b, m2, a, m2, m3, a]);
                    }
                }
                (Some(m1), None, Some(m3)) => {
                    next_indices.extend([m3, a, m1]);
                    if positions[c as usize].distance_squared(positions[m1 as usize])
                        <= positions[b as usize].distance_squared(positions[m3 as usize])
                    {
                        next_indices.extend([c, m3, m1, c, m1, b]);
                    } else {
                        next_indices.extend([c, m3, b, m3, m1, b]);
                    }
                }
                (Some(m1), Some(m2), Some(m3)) => {
                    next_indices.extend([a, m1, m3, m1, b, m2, m3, m2, c, m1, m2, m3]);
                }
            }
        }
        *indices = next_indices;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_surface_nets_produces_outward_normals_and_accurate_radius() {
        let node = SdfNode::Sphere { radius: 1.0, color: Some(SdfColor::Solid(Vec3::new(0.2, 0.6, 1.0))) };
        let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 32, bounds: None }).expect("builds sphere");
        assert!(mesh.triangle_count() > 500);
        for (&p, &n) in mesh.positions.iter().zip(&mesh.normals) {
            assert!((p.length() - 1.0).abs() < 0.02, "projected radius off: {}", p.length());
            assert!(p.normalize().dot(n) > 0.96, "normal must point outward");
        }
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| mesh.positions[i as usize]);
            let geo_n = (b - a).cross(c - a);
            let avg_n =
                (mesh.normals[tri[0] as usize] + mesh.normals[tri[1] as usize] + mesh.normals[tri[2] as usize]) / 3.0;
            assert!(geo_n.dot(avg_n) > 0.0, "triangle winding must match outward SDF normal");
        }
    }

    #[test]
    fn extrude_svg_supports_holes_and_pillow_dome() {
        let ring_svg = "M 0 0 L 100 0 L 100 100 L 0 100 Z M 30 30 L 70 30 L 70 70 L 30 70 Z";
        let node = SdfNode::ExtrudeSvg {
            path: ring_svg.to_owned(),
            depth: 0.4,
            bevel: 0.06,
            dome: 0.10,
            scale: 1.0,
            normalize: true,
            color: None,
        };
        let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 40, bounds: None }).expect("builds svg ring");
        assert!(mesh.triangle_count() > 800);
        let max_z = mesh.positions.iter().map(|p| p.z).fold(0.0f32, f32::max);
        assert!(max_z > 0.24, "dome should inflate past base half-depth 0.20, got {max_z}");
        let center_verts = mesh.positions.iter().filter(|p| p.x.abs() < 0.2 && p.y.abs() < 0.2).count();
        assert_eq!(center_verts, 0, "inner SVG cutout hole must remain open");
    }

    #[test]
    fn immiscible_union_merges_geometry_while_keeping_colors_sharp() {
        let left = SdfNode::Transform {
            translate: Vec3::new(-0.45, 0.0, 0.0),
            rotate: Vec3::ZERO,
            scale: Vec3::ONE,
            child: Box::new(SdfNode::Sphere { radius: 0.6, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.0, 0.0))) }),
            color: None,
        };
        let right = SdfNode::Transform {
            translate: Vec3::new(0.45, 0.0, 0.0),
            rotate: Vec3::ZERO,
            scale: Vec3::ONE,
            child: Box::new(SdfNode::Sphere { radius: 0.6, color: Some(SdfColor::Solid(Vec3::new(0.0, 0.0, 1.0))) }),
            color: None,
        };
        let node = SdfNode::Union { children: vec![left, right], smooth: 0.15, color_blend: 0.005, color: None };
        let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 36, bounds: None }).expect("builds union");
        let left_pure =
            mesh.positions.iter().zip(&mesh.colors).filter(|(p, _)| p.x < -0.08).all(|(_, c)| c.x > 0.85 && c.z < 0.05);
        let right_pure =
            mesh.positions.iter().zip(&mesh.colors).filter(|(p, _)| p.x > 0.08).all(|(_, c)| c.z > 0.85 && c.x < 0.05);
        assert!(left_pure && right_pure, "immiscible lobes must keep pure distinct colors up to the seam");
    }

    #[test]
    fn morph_and_subtract_are_deterministic_and_validate_inputs() {
        let a = SdfNode::Sphere { radius: 0.8, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.2, 0.2))) };
        let b = SdfNode::Box {
            size: Vec3::splat(1.3),
            radius: 0.15,
            color: Some(SdfColor::Solid(Vec3::new(0.2, 0.6, 1.0))),
        };
        let morph =
            SdfNode::Morph { from: Box::new(a), to: Box::new(b), t: 0.5, bulge: 0.8, color_blend: 0.1, color: None };
        let m1 = sdf_to_mesh(&morph, SdfOptions { resolution: 28, bounds: None }).expect("m1");
        let m2 = sdf_to_mesh(&morph, SdfOptions { resolution: 28, bounds: None }).expect("m2");
        assert_eq!(m1, m2, "SDF mesh extraction must be bit-identical");

        let bad = SdfNode::Sphere { radius: -1.0, color: None };
        assert!(sdf_to_mesh(&bad, SdfOptions::default()).is_err());
        let bad_res = SdfNode::Sphere { radius: 1.0, color: None };
        assert!(sdf_to_mesh(&bad_res, SdfOptions { resolution: 4, bounds: None }).is_err());
    }

    #[test]
    fn diagonal_color_seam_refinement_snaps_vertices_and_keeps_watertight_winding() {
        let a = SdfNode::Transform {
            translate: Vec3::new(-0.32, 0.32, 0.0),
            rotate: Vec3::ZERO,
            scale: Vec3::ONE,
            child: Box::new(SdfNode::Sphere { radius: 0.72, color: Some(SdfColor::Solid(Vec3::new(0.0, 0.85, 0.2))) }),
            color: None,
        };
        let b = SdfNode::Transform {
            translate: Vec3::new(0.32, -0.32, 0.0),
            rotate: Vec3::ZERO,
            scale: Vec3::ONE,
            child: Box::new(SdfNode::Sphere { radius: 0.72, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.82, 0.0))) }),
            color: None,
        };
        let node = SdfNode::Union { children: vec![a, b], smooth: 0.06, color_blend: 0.003, color: None };
        let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 24, bounds: None }).expect("diagonal seam mesh");
        let seam_verts = mesh.positions.iter().filter(|p| (p.x - p.y).abs() < 0.015).count();
        assert!(seam_verts >= 16, "expected refined vertices snapped along x == y seam, got {seam_verts}");
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [p0, p1, p2] = tri.map(|i| mesh.positions[i as usize]);
            let geo_n = (p1 - p0).cross(p2 - p0);
            let avg_n =
                (mesh.normals[tri[0] as usize] + mesh.normals[tri[1] as usize] + mesh.normals[tri[2] as usize]) / 3.0;
            assert!(geo_n.dot(avg_n) >= -1e-4, "refined triangle winding inverted");
        }
    }

    #[test]
    fn eval_d4_matches_scalar_eval_d_bit_for_bit() {
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.37, -0.82, 1.15),
            Vec3::new(-1.42, 0.55, -0.29),
            Vec3::new(0.91, 0.73, 0.14),
        ];
        let nodes = vec![
            SdfNode::Sphere { radius: 0.9, color: None },
            SdfNode::Box { size: Vec3::new(1.2, 0.7, 1.5), radius: 0.12, color: None },
            SdfNode::Capsule {
                from: Vec3::new(-0.5, 0.0, 0.2),
                to: Vec3::new(0.6, 0.4, -0.1),
                radius: 0.3,
                color: None,
            },
            SdfNode::Capsule { from: Vec3::ZERO, to: Vec3::ZERO, radius: 0.4, color: None },
            SdfNode::Torus { major: 0.8, minor: 0.25, color: None },
            SdfNode::Cylinder { radius: 0.5, height: 1.4, bevel: 0.08, color: None },
            SdfNode::Ellipsoid { radii: Vec3::new(1.2, 0.6, 0.8), color: None },
            SdfNode::ExtrudePolygon {
                points: vec![Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)],
                holes: vec![],
                depth: 0.5,
                bevel: 0.05,
                dome: 0.0,
                color: None,
            },
            SdfNode::ExtrudePolygon {
                points: vec![Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)],
                holes: vec![vec![
                    Vec2::new(-0.3, -0.3),
                    Vec2::new(0.3, -0.3),
                    Vec2::new(0.3, 0.3),
                    Vec2::new(-0.3, 0.3),
                ]],
                depth: 0.4,
                bevel: 0.06,
                dome: 0.12,
                color: None,
            },
            SdfNode::Transform {
                translate: Vec3::new(0.2, -0.3, 0.1),
                rotate: Vec3::new(25.0, -40.0, 15.0),
                scale: Vec3::new(0.8, 1.2, 0.9),
                child: Box::new(SdfNode::Box { size: Vec3::new(0.8, 1.0, 0.6), radius: 0.05, color: None }),
                color: None,
            },
            SdfNode::Twist {
                axis: TwistAxis::X,
                angle: 0.8,
                child: Box::new(SdfNode::Box { size: Vec3::new(1.0, 0.5, 0.7), radius: 0.04, color: None }),
                color: None,
            },
            SdfNode::Twist {
                axis: TwistAxis::Y,
                angle: -1.1,
                child: Box::new(SdfNode::Cylinder { radius: 0.4, height: 1.2, bevel: 0.03, color: None }),
                color: None,
            },
            SdfNode::Twist {
                axis: TwistAxis::Z,
                angle: 0.6,
                child: Box::new(SdfNode::Torus { major: 0.6, minor: 0.2, color: None }),
                color: None,
            },
            SdfNode::Round {
                radius: 0.15,
                child: Box::new(SdfNode::Box { size: Vec3::splat(0.8), radius: 0.0, color: None }),
                color: None,
            },
            SdfNode::Union {
                children: vec![
                    SdfNode::Sphere { radius: 0.6, color: None },
                    SdfNode::Transform {
                        translate: Vec3::new(0.4, 0.1, -0.2),
                        rotate: Vec3::ZERO,
                        scale: Vec3::ONE,
                        child: Box::new(SdfNode::Box { size: Vec3::splat(0.7), radius: 0.05, color: None }),
                        color: None,
                    },
                ],
                smooth: 0.2,
                color_blend: 0.1,
                color: None,
            },
            SdfNode::Union {
                children: vec![
                    SdfNode::Sphere { radius: 0.5, color: None },
                    SdfNode::Torus { major: 0.7, minor: 0.2, color: None },
                ],
                smooth: 0.0,
                color_blend: 0.0,
                color: None,
            },
            SdfNode::Subtract {
                base: Box::new(SdfNode::Sphere { radius: 0.9, color: None }),
                cut: Box::new(SdfNode::Box { size: Vec3::splat(0.9), radius: 0.05, color: None }),
                smooth: 0.15,
                color: None,
            },
            SdfNode::Intersect {
                a: Box::new(SdfNode::Sphere { radius: 0.9, color: None }),
                b: Box::new(SdfNode::Cylinder { radius: 0.55, height: 1.6, bevel: 0.04, color: None }),
                smooth: 0.12,
                color_blend: 0.05,
                color: None,
            },
            SdfNode::Morph {
                from: Box::new(SdfNode::Sphere { radius: 0.8, color: None }),
                to: Box::new(SdfNode::Box { size: Vec3::splat(1.2), radius: 0.1, color: None }),
                t: 0.0,
                bulge: 0.6,
                color_blend: 0.1,
                color: None,
            },
            SdfNode::Morph {
                from: Box::new(SdfNode::Sphere { radius: 0.8, color: None }),
                to: Box::new(SdfNode::Box { size: Vec3::splat(1.2), radius: 0.1, color: None }),
                t: 1.0,
                bulge: 0.6,
                color_blend: 0.1,
                color: None,
            },
            SdfNode::Morph {
                from: Box::new(SdfNode::Sphere { radius: 0.8, color: None }),
                to: Box::new(SdfNode::Box { size: Vec3::splat(1.2), radius: 0.1, color: None }),
                t: 0.45,
                bulge: 0.0,
                color_blend: 0.1,
                color: None,
            },
            SdfNode::Morph {
                from: Box::new(SdfNode::Sphere { radius: 0.8, color: None }),
                to: Box::new(SdfNode::Box { size: Vec3::splat(1.2), radius: 0.1, color: None }),
                t: 0.45,
                bulge: 0.85,
                color_blend: 0.1,
                color: None,
            },
        ];
        for (idx, node) in nodes.iter().enumerate() {
            let mut count = 0usize;
            let mut lip = 1.0f32;
            let (compiled, _, _) = compile_node(node, 0, &mut count, &mut lip).expect("compile node");
            let got = compiled.eval_d4(pts);
            let expected = pts.map(|p| compiled.eval_d(p));
            for lane in 0..4 {
                assert_eq!(
                    got[lane].to_bits(),
                    expected[lane].to_bits(),
                    "node {idx} lane {lane}: got {}, expected {}",
                    got[lane],
                    expected[lane]
                );
            }
        }
    }
}
