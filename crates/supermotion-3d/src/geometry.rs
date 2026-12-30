use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Vec2, Vec3, Vec4};
use rustc_hash::FxHashMap;

use crate::error::{Error, Result};
use crate::mesh_files::smooth_normals;
use crate::scene::Mesh;

const RING: u32 = 48;
const STACKS: u32 = 24;
const TUBE_RINGS: u32 = 160;
const TUBE_SIDES: u32 = 16;

struct Args<'a> {
    geometry: &'a str,
    values: &'a [f32],
}

impl Args<'_> {
    fn non_negative(&self, index: usize, default: f32) -> Result<f32> {
        let value = self.values.get(index).copied().unwrap_or(default);
        if value.is_finite() && value >= 0.0 {
            Ok(value)
        } else {
            Err(Error::new(format!(
                "geometry \"{}\" needs a non-negative argument {index}, not {value}",
                self.geometry
            )))
        }
    }

    fn positive(&self, index: usize, default: f32) -> Result<f32> {
        let value = self.values.get(index).copied().unwrap_or(default);
        if value.is_finite() && value > 0.0 {
            Ok(value)
        } else {
            Err(Error::new(format!("geometry \"{}\" needs a positive argument {index}, not {value}", self.geometry)))
        }
    }

    fn detail(&self, index: usize) -> Result<u32> {
        let value = self.values.get(index).copied().unwrap_or(0.0);
        if value.fract() == 0.0 && (0.0..=4.0).contains(&value) {
            Ok(value as u32)
        } else {
            Err(Error::new(format!("geometry \"{}\" needs a whole detail from 0 to 4, not {value}", self.geometry)))
        }
    }

    fn count(&self, index: usize, default: u32) -> Result<u32> {
        let value = self.positive(index, default as f32)?.round();
        if (1.0..=512.0).contains(&value) {
            Ok(value as u32)
        } else {
            Err(Error::new(format!("geometry \"{}\" needs a segment count from 1 to 512, not {value}", self.geometry)))
        }
    }

    fn segments(&self, index: usize, default: u32) -> Result<u32> {
        let value = self.values.get(index).copied().unwrap_or(default as f32);
        if value.is_finite() && value.fract() == 0.0 && (3.0..=512.0).contains(&value) {
            Ok(value as u32)
        } else {
            Err(Error::new(format!(
                "geometry \"{}\" needs a whole segment count from 3 to 512, not {value}",
                self.geometry
            )))
        }
    }
}

pub fn primitive(kind: &str, args: &[f32]) -> Result<Mesh> {
    let args = Args { geometry: kind, values: args };
    let mesh = match kind {
        "box" => cuboid(args.positive(0, 1.0)?, args.positive(1, 1.0)?, args.positive(2, 1.0)?, 0.0),
        "roundedBox" => {
            let (width, height, depth) = (args.positive(0, 1.0)?, args.positive(1, 1.0)?, args.positive(2, 1.0)?);
            let radius = args.positive(3, 0.15)?;
            let limit = width.min(height).min(depth) / 2.0;
            if radius > limit {
                return Err(Error::new(format!(
                    "geometry \"roundedBox\" radius {radius} is more than half its smallest side"
                )));
            }
            cuboid(width, height, depth, radius)
        }
        "chamferBox" => chamfer_box(
            args.positive(0, 1.0)?,
            args.positive(1, 1.0)?,
            args.positive(2, 1.0)?,
            args.non_negative(3, 0.1)?,
            args.count(4, 1)?,
        )?,
        "plane" => plane(args.positive(0, 1.0)?, args.positive(1, 1.0)?),
        "sphere" => sphere(args.positive(0, 1.0)?),
        "cylinder" => cylinder(args.positive(0, 0.5)?, args.positive(1, 1.0)?),
        "cone" => cone(args.positive(0, 0.5)?, args.positive(1, 1.0)?),
        "frustum" => frustum(
            args.non_negative(0, 0.5)?,
            args.non_negative(1, 0.25)?,
            args.positive(2, 1.0)?,
            args.segments(3, 32)?,
        )?,
        "circle" => circle(args.positive(0, 1.0)?, args.segments(1, 32)?)?,
        "capsule" => capsule(args.positive(0, 0.4)?, args.positive(1, 1.0)?),
        "torus" => torus(args.positive(0, 1.0)?, args.positive(1, 0.35)?),
        "icosahedron" => icosahedron(args.positive(0, 1.0)?, args.detail(1)?),
        "tetrahedron" => tetrahedron(args.positive(0, 1.0)?, args.detail(1)?),
        "octahedron" => octahedron(args.positive(0, 1.0)?, args.detail(1)?),
        "dodecahedron" => dodecahedron(args.positive(0, 1.0)?, args.detail(1)?),
        "torusKnot" => torus_knot(&args)?,
        "ring" => ring(args.non_negative(0, 0.5)?, args.positive(1, 1.0)?, args.count(2, 32)?)?,
        "convex" => {
            if args.values.len() < 12 || !args.values.len().is_multiple_of(3) {
                return Err(Error::new(
                    "geometry \"convex\" needs a flat list of at least 4 3D points (multiple of 3 floats)",
                ));
            }
            let points: Vec<Vec3> =
                args.values.as_chunks::<3>().0.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
            convex_hull(&points)?
        }
        other => return Err(Error::new(format!("unknown geometry \"{other}\""))),
    };
    mesh.check()?;
    Ok(mesh)
}

pub fn surface(columns: u32, rows: u32, positions: &[Vec3], colors: Option<Vec<Vec4>>) -> Result<Mesh> {
    if columns < 2 || rows < 2 {
        return Err(Error::new(format!("a surface needs at least 2 columns and 2 rows, not {columns}x{rows}")));
    }
    let count = columns as usize * rows as usize;
    if positions.len() != count {
        return Err(Error::new(format!("a surface of {columns}x{rows} needs {count} points, not {}", positions.len())));
    }
    let at = |row: u32, column: u32| positions[(row * columns + column) as usize];
    let mut mesh = Mesh {
        positions: Vec::with_capacity(count),
        normals: Vec::with_capacity(count),
        uvs: Vec::with_capacity(count),
        indices: Vec::with_capacity((columns as usize - 1) * (rows as usize - 1) * 6),
        ..Mesh::default()
    };
    for row in 0..rows {
        for column in 0..columns {
            let before = column.saturating_sub(1);
            let after = (column + 1).min(columns - 1);
            let up = row.saturating_sub(1);
            let down = (row + 1).min(rows - 1);
            let du = at(row, after) - at(row, before);
            let dv = at(down, column) - at(up, column);
            let normal = du.cross(dv).try_normalize().unwrap_or(Vec3::Y);
            mesh.positions.push(at(row, column));
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(column as f32 / (columns - 1) as f32, row as f32 / (rows - 1) as f32));
        }
    }
    for row in 0..rows - 1 {
        for column in 0..columns - 1 {
            let a = row * columns + column;
            push_quad(&mut mesh, a, a + 1, a + columns + 1, a + columns);
        }
    }
    if let Some(colors) = colors {
        mesh.colors = colors;
    }
    mesh.check()?;
    Ok(mesh)
}

pub fn ring(inner_radius: f32, outer_radius: f32, segments: u32) -> Result<Mesh> {
    if !(inner_radius.is_finite() && inner_radius >= 0.0) {
        return Err(Error::new(format!("ring innerRadius must be 0 or more, not {inner_radius}")));
    }
    if !(outer_radius.is_finite() && outer_radius > inner_radius) {
        return Err(Error::new(format!(
            "ring outerRadius {outer_radius} must be greater than innerRadius {inner_radius}"
        )));
    }
    if !(3..=512).contains(&segments) {
        return Err(Error::new(format!("ring segments must be from 3 to 512, not {segments}")));
    }
    let verts = (segments as usize + 1) * 2;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(verts),
        normals: Vec::with_capacity(verts),
        uvs: Vec::with_capacity(verts),
        indices: Vec::with_capacity(segments as usize * 6),
        ..Mesh::default()
    };
    let ratio = inner_radius / outer_radius;
    for i in 0..=segments {
        let angle = i as f32 / segments as f32 * TAU;
        let (sin, cos) = angle.sin_cos();
        mesh.positions.push(Vec3::new(inner_radius * cos, inner_radius * sin, 0.0));
        mesh.normals.push(Vec3::Z);
        mesh.uvs.push(Vec2::new(0.5 + 0.5 * ratio * cos, 0.5 - 0.5 * ratio * sin));
        mesh.positions.push(Vec3::new(outer_radius * cos, outer_radius * sin, 0.0));
        mesh.normals.push(Vec3::Z);
        mesh.uvs.push(Vec2::new(0.5 + 0.5 * cos, 0.5 - 0.5 * sin));
    }
    for i in 0..segments {
        let base = i * 2;
        push_quad(&mut mesh, base, base + 1, base + 3, base + 2);
    }
    let mesh = finish(mesh);
    mesh.check()?;
    Ok(mesh)
}

pub fn lathe_mesh(
    points: &[Vec2],
    segments: u32,
    phi_start: f32,
    phi_length: f32,
    colors: Option<&[Vec4]>,
) -> Result<Mesh> {
    if points.len() < 2 {
        return Err(Error::new("lathe needs at least 2 profile points"));
    }
    if points.iter().any(|p| !p.is_finite() || p.x < 0.0) {
        return Err(Error::new("lathe points must be finite with non-negative radius"));
    }
    if !(3..=512).contains(&segments) {
        return Err(Error::new(format!("lathe segments must be from 3 to 512, not {segments}")));
    }
    if !phi_start.is_finite() || !(phi_length.is_finite() && phi_length > 0.0) {
        return Err(Error::new("lathe phiStart must be finite and phiLength must be above 0"));
    }
    let columns = segments + 1;
    let total_vertices = points.len() * columns as usize;
    if let Some(c) = colors
        && c.len() != points.len()
        && c.len() != total_vertices
    {
        return Err(Error::new(format!(
            "lathe colors must have {} (per-ring) or {total_vertices} (per-vertex) entries, not {}",
            points.len(),
            c.len()
        )));
    }
    let signed: f32 = points.windows(2).map(|w| (w[0].x + w[1].x) * (w[1].y - w[0].y)).sum();
    let sign = if signed >= 0.0 { 1.0 } else { -1.0 };
    let seg_normals: Vec<Vec2> = points
        .windows(2)
        .map(|w| {
            let d = w[1] - w[0];
            Vec2::new(d.y * sign, -d.x * sign).normalize_or_zero()
        })
        .collect();
    let mut profile_normals = Vec::with_capacity(points.len());
    for i in 0..points.len() {
        let prev = if i > 0 { seg_normals[i - 1] } else { Vec2::ZERO };
        let next = if i < seg_normals.len() { seg_normals[i] } else { Vec2::ZERO };
        let combined = if prev.length_squared() > 0.0 && next.length_squared() > 0.0 {
            if prev.dot(next) < -0.99 { next } else { (prev + next).normalize_or(next) }
        } else if next.length_squared() > 0.0 {
            next
        } else if prev.length_squared() > 0.0 {
            prev
        } else {
            Vec2::X
        };
        profile_normals.push(combined);
    }
    let mut arc = Vec::with_capacity(points.len());
    let mut length = 0.0f32;
    for (i, &p) in points.iter().enumerate() {
        if i > 0 {
            length += p.distance(points[i - 1]);
        }
        arc.push(length);
    }
    let total_arc = length.max(f32::MIN_POSITIVE);
    let mut mesh = Mesh::default();
    mesh.positions.reserve(total_vertices);
    mesh.normals.reserve(total_vertices);
    mesh.uvs.reserve(total_vertices);
    mesh.indices.reserve((points.len() - 1) * segments as usize * 6);
    if colors.is_some() {
        mesh.colors.reserve(total_vertices);
    }
    for (row, (&pt, (&norm, &along))) in points.iter().zip(profile_normals.iter().zip(&arc)).enumerate() {
        for col in 0..columns {
            let u = col as f32 / segments as f32;
            let angle = phi_start + u * phi_length;
            let (sin, cos) = angle.sin_cos();
            mesh.positions.push(Vec3::new(pt.x * cos, pt.y, pt.x * sin));
            let n = Vec3::new(norm.x * cos, norm.y, norm.x * sin).normalize_or(Vec3::Y);
            mesh.normals.push(n);
            mesh.uvs.push(Vec2::new(u, along / total_arc));
            if let Some(c) = colors {
                let color = if c.len() == points.len() { c[row] } else { c[row * columns as usize + col as usize] };
                mesh.colors.push(color);
            }
        }
    }
    for row in 0..points.len() as u32 - 1 {
        for col in 0..segments {
            let a = row * columns + col;
            push_quad(&mut mesh, a, a + columns, a + columns + 1, a + 1);
        }
    }
    let mesh = finish(mesh);
    mesh.check()?;
    Ok(mesh)
}

pub fn polygon(points: &[Vec2]) -> Result<Mesh> {
    if points.iter().any(|p| !p.is_finite()) {
        return Err(Error::new("polygon points must be finite"));
    }
    let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
    for &p in points {
        if pts.last().is_none_or(|prev| prev.distance_squared(p) > 1e-10) {
            pts.push(p);
        }
    }
    while pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.distance_squared(*b) <= 1e-10) {
        pts.pop();
    }
    if pts.len() < 3 {
        return Err(Error::new("polygon needs at least 3 distinct points"));
    }
    let area: f32 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() * 0.5;
    if area.abs() <= 1e-12 {
        return Err(Error::new("polygon has zero area"));
    }
    if area < 0.0 {
        pts.reverse();
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &p in &pts {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    let span_x = (max_x - min_x).max(1e-6);
    let span_y = (max_y - min_y).max(1e-6);
    let n_pts = pts.len();
    let mut mesh = Mesh {
        positions: Vec::with_capacity(n_pts),
        normals: Vec::with_capacity(n_pts),
        uvs: Vec::with_capacity(n_pts),
        uvs1: Vec::new(),
        colors: Vec::new(),
        indices: Vec::with_capacity(n_pts.saturating_sub(2) * 3),
        laid_on: Vec::new(),
    };
    for &p in &pts {
        mesh.positions.push(Vec3::new(p.x, p.y, 0.0));
        mesh.normals.push(Vec3::Z);
        mesh.uvs.push(Vec2::new((p.x - min_x) / span_x, 1.0 - (p.y - min_y) / span_y));
    }
    let mut prev_of: Vec<usize> = (0..n_pts).map(|i| (i + n_pts - 1) % n_pts).collect();
    let mut next_of: Vec<usize> = (0..n_pts).map(|i| (i + 1) % n_pts).collect();
    let mut remaining = n_pts;
    let mut head = 0usize;
    let mut guard = n_pts * n_pts + 4;
    while remaining > 3 && guard > 0 {
        guard -= 1;
        let mut clipped = false;
        let mut curr = head;
        let steps = remaining;
        for _ in 0..steps {
            let prev = prev_of[curr];
            let next = next_of[curr];
            let (a, b, c) = (pts[prev], pts[curr], pts[next]);
            if cross2(b - a, c - a) > 1e-12 {
                let mut has_inside = false;
                let mut scan = next_of[next];
                while scan != prev {
                    if point_in_tri(pts[scan], a, b, c) {
                        has_inside = true;
                        break;
                    }
                    scan = next_of[scan];
                }
                if !has_inside {
                    mesh.indices.extend_from_slice(&[prev as u32, curr as u32, next as u32]);
                    next_of[prev] = next;
                    prev_of[next] = prev;
                    if head == curr {
                        head = next;
                    }
                    remaining -= 1;
                    clipped = true;
                    break;
                }
            }
            curr = next;
        }
        if !clipped {
            break;
        }
    }
    if remaining == 3 {
        let p0 = head;
        let p1 = next_of[p0];
        let p2 = next_of[p1];
        mesh.indices.extend_from_slice(&[p0 as u32, p1 as u32, p2 as u32]);
    } else if remaining > 3 {
        let p0 = head;
        let mut p1 = next_of[p0];
        let mut p2 = next_of[p1];
        while p2 != p0 {
            mesh.indices.extend_from_slice(&[p0 as u32, p1 as u32, p2 as u32]);
            p1 = p2;
            p2 = next_of[p1];
        }
    }
    let mesh = finish(mesh);
    mesh.check()?;
    Ok(mesh)
}

fn cross2(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn point_in_tri(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c0 = cross2(b - a, p - a);
    let c1 = cross2(c - b, p - b);
    let c2 = cross2(a - c, p - c);
    c0 >= -1e-9 && c1 >= -1e-9 && c2 >= -1e-9
}

struct Ring {
    center: Vec3,
    tangent: Vec3,
    normal: Vec3,
    v: f32,
    at: f32,
}

fn check_draw([from, to]: [f32; 2]) -> Result<()> {
    if (0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to) {
        Ok(())
    } else {
        Err(Error::new("draw must be within 0..1"))
    }
}

fn lengths(points: &[Vec3]) -> Vec<f32> {
    let mut total = 0.0f32;
    let mut out = Vec::with_capacity(points.len());
    out.push(0.0);
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
        out.push(total);
    }
    out
}

fn position_at(cum: &[f32], distance: f32) -> (usize, f32) {
    let segment = cum.partition_point(|&c| c <= distance).clamp(1, cum.len() - 1) - 1;
    let part = (distance - cum[segment]) / (cum[segment + 1] - cum[segment]).max(1e-9);
    match part {
        p if p <= 1e-4 => (segment, 0.0),
        p if p >= 1.0 - 1e-4 => (segment + 1, 0.0),
        p => (segment, p),
    }
}

pub fn cut_polyline_with_colors(points: &[Vec3], colors: &[Vec4], draw: [f32; 2]) -> Result<(Vec<Vec3>, Vec<Vec4>)> {
    check_draw(draw)?;
    if !colors.is_empty() && colors.len() != points.len() {
        return Err(Error::new(format!(
            "colors length ({}) must match points length ({})",
            colors.len(),
            points.len()
        )));
    }
    if draw == [0.0, 1.0] || points.len() < 2 {
        return Ok((points.to_vec(), colors.to_vec()));
    }
    let cum = lengths(points);
    let total = cum[cum.len() - 1];
    if (draw[1] - draw[0]) * total <= total * 1e-6 {
        return Ok((Vec::new(), Vec::new()));
    }
    let point = |(i, f): (usize, f32)| if f == 0.0 { points[i] } else { points[i].lerp(points[i + 1], f) };
    let (from, to) = (position_at(&cum, draw[0] * total), position_at(&cum, draw[1] * total));
    let mut out_points = vec![point(from)];
    out_points.extend((from.0 + 1..points.len()).take_while(|&i| (i, 0.0) < to).map(|i| points[i]));
    out_points.push(point(to));
    let out_colors = if colors.is_empty() {
        Vec::new()
    } else {
        let color = |(i, f): (usize, f32)| if f == 0.0 { colors[i] } else { colors[i].lerp(colors[i + 1], f) };
        let mut out = vec![color(from)];
        out.extend((from.0 + 1..colors.len()).take_while(|&i| (i, 0.0) < to).map(|i| colors[i]));
        out.push(color(to));
        out
    };
    Ok((out_points, out_colors))
}

fn cut_rings(rings: Vec<Ring>, cum: &[f32], draw: [f32; 2]) -> Vec<Ring> {
    let total = cum[cum.len() - 1];
    if draw == [0.0, 1.0] {
        return rings;
    }
    if (draw[1] - draw[0]) * total <= total * 1e-6 {
        return Vec::new();
    }
    let sample = |(i, f): (usize, f32)| {
        let a = &rings[i];
        if f == 0.0 {
            return Ring { ..*a };
        }
        let b = &rings[i + 1];
        let tangent = a.tangent.lerp(b.tangent, f).normalize_or(a.tangent);
        let normal = a.normal.lerp(b.normal, f);
        Ring {
            center: a.center.lerp(b.center, f),
            tangent,
            normal: (normal - tangent * normal.dot(tangent)).normalize_or(a.normal),
            v: a.v + (b.v - a.v) * f,
            at: a.at + (b.at - a.at) * f,
        }
    };
    let (from, to) = (position_at(cum, draw[0] * total), position_at(cum, draw[1] * total));
    let mut out = vec![sample(from)];
    out.extend((from.0 + 1..rings.len()).take_while(|&i| (i, 0.0) < to).map(|i| Ring { ..rings[i] }));
    out.push(sample(to));
    out
}

fn radius_at(radii: &[f32], at: f32, total: f32) -> (f32, f32) {
    let [first, ..] = radii else { return (0.0, 0.0) };
    if radii.len() == 1 {
        return (*first, 0.0);
    }
    let spans = (radii.len() - 1) as f32;
    let x = at * spans;
    let i = (x.floor() as usize).min(radii.len() - 2);
    let step = radii[i + 1] - radii[i];
    (radii[i] + step * (x - i as f32), step * spans / total.max(1e-9))
}

fn cap(mesh: &mut Mesh, ring: &Ring, radius: f32, outward: Vec3, radial_segments: u32) {
    if radius <= 0.0 {
        return;
    }
    let side = ring.tangent.cross(ring.normal).normalize_or(Vec3::Z);
    let base = mesh.positions.len() as u32;
    mesh.positions.push(ring.center);
    mesh.normals.push(outward);
    mesh.uvs.push(Vec2::splat(0.5));
    for col in 0..=radial_segments {
        let (sin, cos) = (col as f32 / radial_segments as f32 * TAU).sin_cos();
        mesh.positions.push(ring.center + (ring.normal * cos + side * sin) * radius);
        mesh.normals.push(outward);
        mesh.uvs.push(Vec2::new(0.5 + 0.5 * cos, 0.5 + 0.5 * sin));
    }
    let forward = ring.normal.cross(side).dot(outward) >= 0.0;
    for col in 1..=radial_segments {
        let (a, b) = if forward { (col, col + 1) } else { (col + 1, col) };
        mesh.indices.extend_from_slice(&[base, base + a, base + b]);
    }
}

pub fn tube(
    path: &[Vec3],
    radii: &[f32],
    draw: [f32; 2],
    caps: bool,
    tubular_segments: Option<u32>,
    radial_segments: u32,
    closed: bool,
) -> Result<Mesh> {
    let min_points = if closed { 3 } else { 2 };
    if path.len() < min_points {
        return Err(Error::new(format!("tube needs at least {min_points} path points")));
    }
    if path.iter().any(|p| !p.is_finite()) {
        return Err(Error::new("tube path points must be finite"));
    }
    match radii {
        [radius] if !(radius.is_finite() && *radius > 0.0) => {
            return Err(Error::new(format!("tube radius must be above 0, not {radius}")));
        }
        _ if !radii.iter().all(|r| r.is_finite() && *r >= 0.0) || !radii.iter().any(|&r| r > 0.0) => {
            return Err(Error::new("radius values must be 0 or above, one above 0"));
        }
        _ => {}
    }
    check_draw(draw)?;
    if !(3..=256).contains(&radial_segments) {
        return Err(Error::new(format!("tube radialSegments must be from 3 to 256, not {radial_segments}")));
    }
    if let Some(segs) = tubular_segments
        && !(1..=2048).contains(&segs)
    {
        return Err(Error::new(format!("tube tubularSegments must be from 1 to 2048, not {segs}")));
    }
    let mut raw: Vec<Vec3> = Vec::with_capacity(path.len() + usize::from(closed));
    for &p in path {
        if raw.last().is_none_or(|prev| prev.distance_squared(p) > 1e-12) {
            raw.push(p);
        }
    }
    if closed && raw.len() > 1 && raw.first().zip(raw.last()).is_some_and(|(a, b)| a.distance_squared(*b) <= 1e-12) {
        raw.pop();
    }
    if raw.len() < min_points {
        return Err(Error::new("tube path has too few distinct points"));
    }
    if closed {
        raw.push(raw[0]);
    }
    let centers: Vec<Vec3> = match tubular_segments {
        None => raw,
        Some(segs) => resample_polyline(&raw, segs as usize),
    };
    let rings = centers.len() - 1;
    let tangents: Vec<Vec3> = (0..=rings)
        .map(|i| {
            let dir = if closed && (i == 0 || i == rings) {
                centers[1] - centers[rings - 1]
            } else if i == 0 {
                centers[1] - centers[0]
            } else if i == rings {
                centers[rings] - centers[rings - 1]
            } else {
                centers[i + 1] - centers[i - 1]
            };
            dir.try_normalize().unwrap_or(Vec3::Y)
        })
        .collect();
    let first_t = tangents[0];
    let helper = if first_t.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let mut normal = first_t.cross(helper).normalize_or(Vec3::X);
    let mut frames = Vec::with_capacity(rings + 1);
    for i in 0..=rings {
        let t = tangents[i];
        if i > 0 {
            let prev_t = tangents[i - 1];
            let axis = prev_t.cross(t);
            let axis_len = axis.length();
            if axis_len > 1e-6 {
                let axis = axis / axis_len;
                let angle = prev_t.dot(t).clamp(-1.0, 1.0).acos();
                let (s, c) = angle.sin_cos();
                normal = normal * c + axis.cross(normal) * s + axis * (axis.dot(normal) * (1.0 - c));
            }
            normal = (normal - t * normal.dot(t)).normalize_or(normal);
        }
        frames.push(Ring { center: centers[i], tangent: t, normal, v: i as f32 / rings as f32, at: 0.0 });
    }
    if closed {
        let (t0, n0, n_end) = (frames[0].tangent, frames[0].normal, frames[rings].normal);
        let twist = n_end.cross(n0).dot(t0).atan2(n_end.dot(n0));
        for (i, ring) in frames.iter_mut().enumerate() {
            let angle = twist * (i as f32 / rings as f32);
            let (s, c) = angle.sin_cos();
            ring.normal = (ring.normal * c + ring.tangent.cross(ring.normal) * s).normalize_or(ring.normal);
        }
    }
    let cum = lengths(&centers);
    let total = cum[rings];
    for (ring, &distance) in frames.iter_mut().zip(&cum) {
        ring.at = distance / total.max(1e-9);
    }
    let frames = cut_rings(frames, &cum, draw);
    let mut mesh = Mesh::default();
    let Some(spans) = frames.len().checked_sub(1) else { return Ok(mesh) };
    let columns = radial_segments + 1;
    mesh.positions.reserve(frames.len() * columns as usize);
    mesh.normals.reserve(frames.len() * columns as usize);
    mesh.uvs.reserve(frames.len() * columns as usize);
    for ring in &frames {
        let Ring { center, tangent, normal: n, v, at } = *ring;
        let b = tangent.cross(n).normalize_or(Vec3::Z);
        let (radius, slope) = radius_at(radii, at, total);
        for col in 0..columns {
            let u = col as f32 / radial_segments as f32;
            let (sin, cos) = (u * TAU).sin_cos();
            let radial = (n * cos + b * sin).normalize_or(n);
            mesh.positions.push(center + radial * radius);
            mesh.normals.push(if slope == 0.0 { radial } else { (radial - tangent * slope).normalize_or(radial) });
            mesh.uvs.push(Vec2::new(u, v));
        }
    }
    for row in 0..spans as u32 {
        for col in 0..radial_segments {
            let a = row * columns + col;
            push_quad(&mut mesh, a, a + columns, a + columns + 1, a + 1);
        }
    }
    let mut mesh = finish(mesh);
    if caps && !(closed && draw == [0.0, 1.0]) {
        let (first, last) = (&frames[0], &frames[spans]);
        cap(&mut mesh, first, radius_at(radii, first.at, total).0, -first.tangent, radial_segments);
        cap(&mut mesh, last, radius_at(radii, last.at, total).0, last.tangent, radial_segments);
    }
    mesh.check()?;
    Ok(mesh)
}

pub fn edges(mesh: &Mesh, threshold_degrees: f32) -> Result<Vec<[Vec3; 2]>> {
    mesh.check()?;
    if !(threshold_degrees.is_finite() && (0.0..=180.0).contains(&threshold_degrees)) {
        return Err(Error::new(format!(
            "Edges3D: threshold must be a finite number from 0 to 180, not {threshold_degrees}"
        )));
    }
    if mesh.positions.iter().any(|p| !p.is_finite()) {
        return Err(Error::new("Edges3D: mesh positions must be finite"));
    }
    if mesh.indices.is_empty() {
        return Ok(Vec::new());
    }
    let max_abs = mesh.positions.iter().map(|p| p.abs().max_element()).fold(1.0f32, f32::max);
    let quant_scale = 1e5 / f64::from(max_abs);
    type VertexKey = [i64; 3];
    type EdgeKey = (VertexKey, VertexKey);
    let keys: Vec<VertexKey> = mesh
        .positions
        .iter()
        .map(|p| {
            [
                (f64::from(p.x) * quant_scale).round() as i64,
                (f64::from(p.y) * quant_scale).round() as i64,
                (f64::from(p.z) * quant_scale).round() as i64,
            ]
        })
        .collect();
    struct EdgeEntry {
        points: [Vec3; 2],
        first: Vec3,
        second: Option<Vec3>,
        extra: Vec<Vec3>,
    }
    let mut map: FxHashMap<EdgeKey, EdgeEntry> =
        FxHashMap::with_capacity_and_hasher(mesh.indices.len() / 2, Default::default());
    for tri in mesh.indices.as_chunks::<3>().0 {
        let [i0, i1, i2] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let [p0, p1, p2] = [mesh.positions[i0], mesh.positions[i1], mesh.positions[i2]];
        let cross = (p1 - p0).cross(p2 - p0);
        if cross.length_squared() <= 1e-20 {
            continue;
        }
        let normal = cross.normalize();
        for (a_idx, b_idx) in [(i0, i1), (i1, i2), (i2, i0)] {
            let (ka, kb) = (keys[a_idx], keys[b_idx]);
            if ka == kb {
                continue;
            }
            let (edge_key, seg) = if ka < kb {
                ((ka, kb), [mesh.positions[a_idx], mesh.positions[b_idx]])
            } else {
                ((kb, ka), [mesh.positions[b_idx], mesh.positions[a_idx]])
            };
            match map.get_mut(&edge_key) {
                Some(entry) => {
                    if entry.second.is_none() {
                        entry.second = Some(normal);
                    } else {
                        entry.extra.push(normal);
                    }
                }
                None => {
                    map.insert(edge_key, EdgeEntry { points: seg, first: normal, second: None, extra: Vec::new() });
                }
            }
        }
    }
    let exceeds = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).acos().to_degrees() >= threshold_degrees;
    let mut kept: Vec<(EdgeKey, [Vec3; 2])> = Vec::new();
    for (edge_key, entry) in map {
        let keep = match entry.second {
            None => true,
            Some(second) if entry.extra.is_empty() => exceeds(entry.first, second),
            Some(second) => {
                exceeds(entry.first, second)
                    || entry.extra.iter().any(|&n| exceeds(entry.first, n) || exceeds(second, n))
                    || entry.extra.iter().enumerate().any(|(i, &a)| entry.extra[i + 1..].iter().any(|&b| exceeds(a, b)))
            }
        };
        if keep {
            kept.push((edge_key, entry.points));
        }
    }
    kept.sort_unstable_by_key(|a| a.0);
    Ok(kept.into_iter().map(|(_, seg)| seg).collect())
}

fn resample_polyline(points: &[Vec3], segments: usize) -> Vec<Vec3> {
    let mut cum = Vec::with_capacity(points.len());
    let mut total = 0.0f32;
    cum.push(0.0);
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
        cum.push(total);
    }
    if total <= 1e-9 {
        return vec![points[0]; segments + 1];
    }
    let mut out = Vec::with_capacity(segments + 1);
    let mut cursor = 0usize;
    for i in 0..=segments {
        let target = total * (i as f32 / segments as f32);
        while cursor + 1 < cum.len() - 1 && cum[cursor + 1] < target {
            cursor += 1;
        }
        let span = (cum[cursor + 1] - cum[cursor]).max(1e-9);
        let t = ((target - cum[cursor]) / span).clamp(0.0, 1.0);
        out.push(points[cursor].lerp(points[cursor + 1], t));
    }
    out
}

const WELD: f32 = 1e-5;

pub(crate) struct Topology {
    pub(crate) indices: Vec<u32>,
    pub(crate) at: Vec<u32>,
    pub(crate) first: Vec<u32>,
    pub(crate) copies: Vec<u32>,
}

pub(crate) fn topology(shape: &Mesh, same: impl Fn(usize, usize) -> bool) -> Topology {
    let (at, first) = weld(&shape.positions, same);
    let mut held = Topology { indices: shape.indices.clone(), at, first, copies: Vec::new() };
    unfold(&shape.positions, &mut held);
    held
}

pub(crate) struct SubdivisionPlan {
    copies: Vec<u32>,
    first: Vec<u32>,
    levels: Vec<SplitPlan>,
    midpoints: Vec<[u32; 2]>,
    at: Vec<u32>,
    corners: Vec<u32>,
    indices: Vec<u32>,
}

struct SplitPlan {
    vertex_rules: Vec<VertexRule>,
    neighbors: Vec<u32>,
    edge_rules: Vec<EdgeRule>,
}

enum VertexRule {
    Keep,
    Crease([u32; 2]),
    Smooth { self_weight: f32, beta: f32, start: u32, len: u32 },
}

struct EdgeRule {
    ends: [u32; 2],
    across: Option<[u32; 2]>,
}

impl SubdivisionPlan {
    pub(crate) fn build(shape: &Topology, levels: u32) -> Self {
        let mut indices = shape.indices.clone();
        let mut at = shape.at.clone();
        let mut point_count = shape.first.len();
        let mut plans = Vec::with_capacity(levels as usize);
        let mut midpoints = Vec::new();
        for _ in 0..levels {
            let (plan, next_indices, next_at) = build_split_plan(&indices, point_count, &at, &mut midpoints);
            point_count += plan.edge_rules.len();
            plans.push(plan);
            indices = next_indices;
            at = next_at;
        }
        let corners = indices.iter().map(|&corner| at[corner as usize]).collect();
        Self {
            copies: shape.copies.clone(),
            first: shape.first.clone(),
            levels: plans,
            midpoints,
            at,
            corners,
            indices,
        }
    }

    pub(crate) fn apply(&self, mesh: &Mesh) -> Mesh {
        let base = mesh.positions.len();
        let mut points: Vec<Vec3> = self
            .first
            .iter()
            .map(|&vertex| {
                let index = vertex as usize;
                if index < base { mesh.positions[index] } else { mesh.positions[self.copies[index - base] as usize] }
            })
            .collect();
        for level in &self.levels {
            let mut moved: Vec<Vec3> = Vec::with_capacity(points.len() + level.edge_rules.len());
            moved.extend(points.iter().zip(&level.vertex_rules).map(|(&point, rule)| match *rule {
                VertexRule::Keep => point,
                VertexRule::Crease([a, b]) => {
                    point * 0.75 + (Vec3::ZERO + points[a as usize] + points[b as usize]) * 0.125
                }
                VertexRule::Smooth { self_weight, beta, start, len } => {
                    let mut all = Vec3::ZERO;
                    for &neighbor in &level.neighbors[start as usize..(start + len) as usize] {
                        all += points[neighbor as usize];
                    }
                    point * self_weight + all * beta
                }
            }));
            moved.extend(level.edge_rules.iter().map(|rule| {
                let ends = points[rule.ends[0] as usize] + points[rule.ends[1] as usize];
                match rule.across {
                    Some([a, b]) => ends * 0.375 + (Vec3::ZERO + points[a as usize] + points[b as usize]) * 0.125,
                    None => ends * 0.5,
                }
            }));
            points = moved;
        }
        let normals = smooth_normals(&points, &self.corners);
        Mesh {
            positions: self.at.iter().map(|&point| points[point as usize]).collect(),
            normals: self.at.iter().map(|&point| normals[point as usize]).collect(),
            uvs: interpolate_vec2(&mesh.uvs, &self.copies, &self.midpoints),
            uvs1: interpolate_vec2(&mesh.uvs1, &self.copies, &self.midpoints),
            colors: interpolate_vec4(&mesh.colors, &self.copies, &self.midpoints),
            indices: self.indices.clone(),
            laid_on: mesh.laid_on.clone(),
        }
    }
}

fn interpolate_vec2(source: &[Vec2], copies: &[u32], midpoints: &[[u32; 2]]) -> Vec<Vec2> {
    if source.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(source.len() + copies.len() + midpoints.len());
    out.extend_from_slice(source);
    for &from in copies {
        out.push(out[from as usize]);
    }
    for &[i, j] in midpoints {
        out.push((out[i as usize] + out[j as usize]) * 0.5);
    }
    out
}

fn interpolate_vec4(source: &[Vec4], copies: &[u32], midpoints: &[[u32; 2]]) -> Vec<Vec4> {
    if source.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(source.len() + copies.len() + midpoints.len());
    out.extend_from_slice(source);
    for &from in copies {
        out.push(out[from as usize]);
    }
    for &[i, j] in midpoints {
        out.push((out[i as usize] + out[j as usize]) * 0.5);
    }
    out
}

pub(crate) fn subdivide(mesh: &Mesh, shape: Option<&Topology>, levels: u32) -> Mesh {
    let own;
    let shape = match shape {
        Some(shape) => shape,
        None => {
            own = topology(mesh, |_, _| true);
            &own
        }
    };
    SubdivisionPlan::build(shape, levels).apply(mesh)
}

fn weld(positions: &[Vec3], same: impl Fn(usize, usize) -> bool) -> (Vec<u32>, Vec<u32>) {
    let (low, high) =
        positions.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), &at| (low.min(at), high.max(at)));
    let span = (high - low).max_element();
    let near = (span * WELD).max(f32::MIN_POSITIVE);
    let cell_size = near * 2.0;
    let inv_cell = if span > 0.0 {
        let inv = 1.0 / cell_size;
        if inv.is_finite() { inv } else { 0.0 }
    } else {
        0.0
    };
    let near_sq = near * near;
    let mut cells: FxHashMap<[i64; 3], Vec<u32>> = FxHashMap::default();
    let mut first: Vec<u32> = Vec::with_capacity(positions.len());
    let at = positions
        .iter()
        .enumerate()
        .map(|(vertex, &position)| {
            let scaled = (position - low) * inv_cell;
            let cell = scaled.to_array().map(|value| value.floor() as i64);
            let step = [
                if scaled.x - cell[0] as f32 >= 0.5 { 1i64 } else { -1 },
                if scaled.y - cell[1] as f32 >= 0.5 { 1i64 } else { -1 },
                if scaled.z - cell[2] as f32 >= 0.5 { 1i64 } else { -1 },
            ];
            let found = (0..8).find_map(|bits: u8| {
                let dx = if bits & 1 == 0 { 0 } else { step[0] };
                let dy = if bits & 2 == 0 { 0 } else { step[1] };
                let dz = if bits & 4 == 0 { 0 } else { step[2] };
                let held = cells.get(&[cell[0] + dx, cell[1] + dy, cell[2] + dz])?;
                held.iter().copied().find(|&point| {
                    let other = first[point as usize] as usize;
                    positions[other].distance_squared(position) <= near_sq && same(other, vertex)
                })
            });
            found.unwrap_or_else(|| {
                let point = first.len() as u32;
                first.push(vertex as u32);
                cells.entry(cell).or_default().push(point);
                point
            })
        })
        .collect();
    (at, first)
}

const FOLDED: f32 = 0.999;

#[derive(Clone, Copy)]
struct Side {
    corners: [usize; 2],
    out: Vec3,
    forward: bool,
}

enum Sides {
    Empty,
    One(Side),
    Two([Side; 2]),
    Many(Vec<Side>),
}

impl Sides {
    fn push(&mut self, side: Side) {
        *self = match std::mem::replace(self, Self::Empty) {
            Self::Empty => Self::One(side),
            Self::One(first) => Self::Two([first, side]),
            Self::Two([a, b]) => Self::Many(vec![a, b, side]),
            Self::Many(mut list) => {
                list.push(side);
                Self::Many(list)
            }
        };
    }

    fn as_slice(&self) -> &[Side] {
        match self {
            Self::Empty => &[],
            Self::One(side) => std::slice::from_ref(side),
            Self::Two(pair) => pair.as_slice(),
            Self::Many(list) => list.as_slice(),
        }
    }
}

fn root(parents: &mut [usize], mut at: usize) -> usize {
    while parents[at] != at {
        parents[at] = parents[parents[at]];
        at = parents[at];
    }
    at
}

fn unfold(positions: &[Vec3], shape: &mut Topology) {
    let point = |shape: &Topology, corner: usize| shape.at[shape.indices[corner] as usize];
    let place = |shape: &Topology, point: u32| positions[shape.first[point as usize] as usize];
    let tri_count = shape.indices.len() / 3;
    let flat: Vec<bool> = (0..tri_count)
        .map(|triangle| {
            let [a, b, c] = [0, 1, 2].map(|side| point(shape, triangle * 3 + side));
            a == b || b == c || c == a
        })
        .collect();
    let est_edges = shape.indices.len() / 2;
    let mut known: FxHashMap<u64, usize> = FxHashMap::with_capacity_and_hasher(est_edges, Default::default());
    let mut edges: Vec<([u32; 2], Sides)> = Vec::with_capacity(est_edges);
    for (triangle, _) in flat.iter().enumerate().filter(|(_, flat)| !**flat) {
        for side in 0..3 {
            let [i, j, k] = [side, (side + 1) % 3, (side + 2) % 3].map(|side| triangle * 3 + side);
            let (p, q) = (point(shape, i), point(shape, j));
            let (ends, corners) = if p < q { ([p, q], [i, j]) } else { ([q, p], [j, i]) };
            let key = ((ends[0] as u64) << 32) | ends[1] as u64;
            let index = *known.entry(key).or_insert_with(|| {
                edges.push((ends, Sides::Empty));
                edges.len() - 1
            });
            let start = place(shape, ends[0]);
            let along = (place(shape, ends[1]) - start).normalize_or_zero();
            let third = place(shape, point(shape, k)) - start;
            let out = (third - along * third.dot(along)).normalize_or_zero();
            edges[index].1.push(Side { corners, out, forward: p < q });
        }
    }
    let folded = |a: &Side, b: &Side| a.out.dot(b.out) > FOLDED;
    let folds: Vec<bool> = edges
        .iter()
        .map(|(_, sides)| {
            let sides = sides.as_slice();
            sides.iter().enumerate().any(|(at, a)| sides[at + 1..].iter().any(|b| folded(a, b)))
        })
        .collect();
    if !folds.contains(&true) {
        return;
    }
    let mut doubled = vec![false; shape.first.len()];
    for ((ends, _), _) in edges.iter().zip(&folds).filter(|(_, folds)| **folds) {
        ends.iter().for_each(|&end| doubled[end as usize] = true);
    }
    let mut parents: Vec<usize> = (0..shape.indices.len()).collect();
    let mut join = |a: &Side, b: &Side| {
        for (a, b) in a.corners.into_iter().zip(b.corners) {
            let (a, b) = (root(&mut parents, a), root(&mut parents, b));
            parents[a.max(b)] = a.min(b);
        }
    };
    for ((_, sides), &folds) in edges.iter().zip(&folds) {
        let sides = sides.as_slice();
        if !folds {
            sides.iter().skip(1).for_each(|side| join(&sides[0], side));
            continue;
        }
        let mate = |at: usize| {
            let side = &sides[at];
            let mut held: Vec<usize> =
                (0..sides.len()).filter(|&other| other != at && !folded(side, &sides[other])).collect();
            if held.len() > 1 {
                held.retain(|&other| sides[other].forward != side.forward);
            }
            (held.len() == 1).then(|| held[0])
        };
        for at in 0..sides.len() {
            if let Some(other) = mate(at).filter(|&other| other > at && mate(other) == Some(at)) {
                join(&sides[at], &sides[other]);
            }
        }
    }
    let welded = shape.at.clone();
    let mut sheets: FxHashMap<usize, u32> = FxHashMap::default();
    let mut taken = vec![false; shape.first.len()];
    let mut vertices: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    let mut placed = vec![false; welded.len()];
    for corner in 0..shape.indices.len() {
        let vertex = shape.indices[corner];
        let held = welded[vertex as usize];
        if flat[corner / 3] || !doubled[held as usize] {
            continue;
        }
        let sheet = *sheets.entry(root(&mut parents, corner)).or_insert_with(|| {
            if !std::mem::replace(&mut taken[held as usize], true) {
                return held;
            }
            shape.first.push(shape.first[held as usize]);
            (shape.first.len() - 1) as u32
        });
        shape.indices[corner] = *vertices.entry((vertex, sheet)).or_insert_with(|| {
            if !std::mem::replace(&mut placed[vertex as usize], true) {
                shape.at[vertex as usize] = sheet;
                return vertex;
            }
            shape.copies.push(vertex);
            shape.at.push(sheet);
            (shape.at.len() - 1) as u32
        });
    }
}

fn build_split_plan(
    indices: &[u32],
    point_count: usize,
    at: &[u32],
    midpoints: &mut Vec<[u32; 2]>,
) -> (SplitPlan, Vec<u32>, Vec<u32>) {
    let edge_key = |a: u32, b: u32| {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        ((lo as u64) << 32) | hi as u64
    };
    let est_edges = indices.len() / 2;
    let mut known: FxHashMap<u64, usize> = FxHashMap::with_capacity_and_hasher(est_edges, Default::default());
    struct EdgeBuild {
        ends: [u32; 2],
        across: [u32; 2],
        faces: u32,
    }
    let mut edges: Vec<EdgeBuild> = Vec::with_capacity(est_edges);
    for triangle in indices.as_chunks::<3>().0 {
        let held = triangle.map(|corner| at[corner as usize]);
        let flat = held[0] == held[1] || held[1] == held[2] || held[2] == held[0];
        for side in 0..3 {
            let ends = [held[side], held[(side + 1) % 3]];
            let index = *known.entry(edge_key(ends[0], ends[1])).or_insert_with(|| {
                edges.push(EdgeBuild { ends, across: [0, 0], faces: 0 });
                edges.len() - 1
            });
            if !flat {
                let edge = &mut edges[index];
                if edge.faces < 2 {
                    edge.across[edge.faces as usize] = held[(side + 2) % 3];
                }
                edge.faces += 1;
            }
        }
    }
    let mut all_neighbors: Vec<Vec<u32>> = vec![Vec::new(); point_count];
    let mut rim_neighbors: Vec<Vec<u32>> = vec![Vec::new(); point_count];
    for edge in edges.iter().filter(|edge| edge.faces > 0) {
        let [a, b] = edge.ends;
        for (from, to) in [(a, b), (b, a)] {
            all_neighbors[from as usize].push(to);
            if edge.faces != 2 {
                rim_neighbors[from as usize].push(to);
            }
        }
    }
    let mut neighbors = Vec::new();
    let mut vertex_rules = Vec::with_capacity(point_count);
    for (all, rim) in all_neighbors.into_iter().zip(rim_neighbors) {
        let valence = all.len() as u32;
        let rule = match (rim.len(), valence) {
            (2, _) => VertexRule::Crease([rim[0], rim[1]]),
            (0, valence @ 1..) => {
                let beta = if valence == 3 { 3.0 / 16.0 } else { 3.0 / (8.0 * valence as f32) };
                let start = neighbors.len() as u32;
                neighbors.extend_from_slice(&all);
                VertexRule::Smooth { self_weight: 1.0 - valence as f32 * beta, beta, start, len: valence }
            }
            _ => VertexRule::Keep,
        };
        vertex_rules.push(rule);
    }
    let edge_rules: Vec<EdgeRule> = edges
        .into_iter()
        .map(|edge| EdgeRule { ends: edge.ends, across: (edge.faces == 2).then_some(edge.across) })
        .collect();
    let mut held = at.to_vec();
    let mut middles: FxHashMap<u64, u32> = FxHashMap::with_capacity_and_hasher(est_edges, Default::default());
    let mut next_indices = Vec::with_capacity(indices.len() * 4);
    for triangle in indices.as_chunks::<3>().0 {
        let [a, b, c] = *triangle;
        let [ab, bc, ca] = [(a, b), (b, c), (c, a)].map(|(from, to)| {
            *middles.entry(edge_key(from, to)).or_insert_with(|| {
                let (i, j) = (from as usize, to as usize);
                let (p, q) = (held[i], held[j]);
                held.push(if p == q { p } else { (point_count + known[&edge_key(p, q)]) as u32 });
                midpoints.push([from, to]);
                (held.len() - 1) as u32
            })
        });
        next_indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
    }
    (SplitPlan { vertex_rules, neighbors, edge_rules }, next_indices, held)
}

pub(crate) fn push_quad(mesh: &mut Mesh, a: u32, b: u32, c: u32, d: u32) {
    mesh.indices.extend_from_slice(&[a, b, c, a, c, d]);
}

fn finish(mut mesh: Mesh) -> Mesh {
    let front = mesh.indices.as_chunks::<3>().0.iter().find_map(|tri| {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let cross = (mesh.positions[b] - mesh.positions[a]).cross(mesh.positions[c] - mesh.positions[a]);
        (cross.length_squared() > 1e-20).then(|| {
            let normal = mesh.normals[a] + mesh.normals[b] + mesh.normals[c];
            cross.dot(normal) >= 0.0
        })
    });
    if front == Some(false) {
        for tri in mesh.indices.as_chunks_mut::<3>().0 {
            tri.swap(1, 2);
        }
    }
    mesh
}

fn face(
    mesh: &mut Mesh,
    center: Vec3,
    axes: (Vec3, Vec3),
    normal: Vec3,
    cells: u32,
    shape: &dyn Fn(Vec3, Vec3) -> (Vec3, Vec3),
) {
    let (u, v) = if axes.0.cross(axes.1).dot(normal) < 0.0 { (axes.1, axes.0) } else { axes };
    let base = mesh.positions.len() as u32;
    let stride = cells + 1;
    for j in 0..=cells {
        for i in 0..=cells {
            let s = i as f32 / cells as f32 * 2.0 - 1.0;
            let t = j as f32 / cells as f32 * 2.0 - 1.0;
            let (position, normal) = shape(center + u * s + v * t, normal);
            mesh.positions.push(position);
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(i as f32 / cells as f32, j as f32 / cells as f32));
        }
    }
    for j in 0..cells {
        for i in 0..cells {
            let a = base + j * stride + i;
            push_quad(mesh, a, a + 1, a + stride + 1, a + stride);
        }
    }
}

fn cuboid(width: f32, height: f32, depth: f32, radius: f32) -> Mesh {
    let half = Vec3::new(width, height, depth) / 2.0;
    let inner = half - Vec3::splat(radius);
    let rounded = |position: Vec3, normal: Vec3| {
        if radius <= 0.0 {
            return (position, normal);
        }
        let clamped = position.clamp(-inner, inner);
        let offset = position - clamped;
        if offset.length_squared() > 1e-12 {
            let direction = offset.normalize();
            (clamped + direction * radius, direction)
        } else {
            (position, normal)
        }
    };
    let cells = if radius > 0.0 { 10 } else { 1 };
    let (hx, hy, hz) = (Vec3::X * half.x, Vec3::Y * half.y, Vec3::Z * half.z);
    let mut mesh = Mesh::default();
    face(&mut mesh, hx, (-hz, hy), Vec3::X, cells, &rounded);
    face(&mut mesh, -hx, (hz, hy), -Vec3::X, cells, &rounded);
    face(&mut mesh, hy, (-hx, hz), Vec3::Y, cells, &rounded);
    face(&mut mesh, -hy, (hx, hz), -Vec3::Y, cells, &rounded);
    face(&mut mesh, hz, (hx, hy), Vec3::Z, cells, &rounded);
    face(&mut mesh, -hz, (-hx, hy), -Vec3::Z, cells, &rounded);
    finish(mesh)
}

pub fn chamfer_box(width: f32, height: f32, depth: f32, chamfer: f32, segments: u32) -> Result<Mesh> {
    if !(width.is_finite() && width > 0.0) {
        return Err(Error::new(format!("geometry \"chamferBox\" needs a positive width, not {width}")));
    }
    if !(height.is_finite() && height > 0.0) {
        return Err(Error::new(format!("geometry \"chamferBox\" needs a positive height, not {height}")));
    }
    if !(depth.is_finite() && depth > 0.0) {
        return Err(Error::new(format!("geometry \"chamferBox\" needs a positive depth, not {depth}")));
    }
    if !(chamfer.is_finite() && chamfer >= 0.0) {
        return Err(Error::new(format!("geometry \"chamferBox\" needs a non-negative chamfer, not {chamfer}")));
    }
    let limit = width.min(height).min(depth) * 0.5;
    if chamfer > limit {
        return Err(Error::new(format!(
            "geometry \"chamferBox\" chamfer {chamfer} is more than half its smallest side"
        )));
    }
    if chamfer <= 1e-6 {
        let mesh = cuboid(width, height, depth, 0.0);
        mesh.check()?;
        return Ok(mesh);
    }
    let segs = segments.clamp(1, 32);
    let half = Vec3::new(width, height, depth) * 0.5;
    let inner = (half - Vec3::splat(chamfer)).max(Vec3::ZERO);
    let mut mesh = Mesh::default();

    let faces = [
        (Vec3::X * half.x, Vec3::NEG_Z, Vec3::Y, Vec3::X, inner.z, inner.y, half.z, half.y),
        (Vec3::NEG_X * half.x, Vec3::Z, Vec3::Y, Vec3::NEG_X, inner.z, inner.y, half.z, half.y),
        (Vec3::Y * half.y, Vec3::X, Vec3::NEG_Z, Vec3::Y, inner.x, inner.z, half.x, half.z),
        (Vec3::NEG_Y * half.y, Vec3::X, Vec3::Z, Vec3::NEG_Y, inner.x, inner.z, half.x, half.z),
        (Vec3::Z * half.z, Vec3::X, Vec3::Y, Vec3::Z, inner.x, inner.y, half.x, half.y),
        (Vec3::NEG_Z * half.z, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z, inner.x, inner.y, half.x, half.y),
    ];
    for (center, u_axis, v_axis, normal, hu, hv, full_u, full_v) in faces {
        if hu <= 1e-7 || hv <= 1e-7 {
            continue;
        }
        let u0 = (chamfer / (2.0 * full_u)).clamp(0.0, 0.5);
        let u1 = 1.0 - u0;
        let v0 = (chamfer / (2.0 * full_v)).clamp(0.0, 0.5);
        let v1 = 1.0 - v0;
        let base = mesh.positions.len() as u32;
        for (su, sv, tu, tv) in [(-1.0, -1.0, u0, v0), (1.0, -1.0, u1, v0), (1.0, 1.0, u1, v1), (-1.0, 1.0, u0, v1)] {
            mesh.positions.push(center + u_axis * (su * hu) + v_axis * (sv * hv));
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(tu, tv));
        }
        push_quad(&mut mesh, base, base + 1, base + 2, base + 3);
    }

    let strips = [
        (Vec3::X, Vec3::Y, Vec3::Z, inner.x, inner.y, inner.z, half.z),
        (Vec3::Y, Vec3::NEG_X, Vec3::Z, inner.y, inner.x, inner.z, half.z),
        (Vec3::NEG_X, Vec3::NEG_Y, Vec3::Z, inner.x, inner.y, inner.z, half.z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z, inner.y, inner.x, inner.z, half.z),
        (Vec3::Y, Vec3::Z, Vec3::X, inner.y, inner.z, inner.x, half.x),
        (Vec3::Z, Vec3::NEG_Y, Vec3::X, inner.z, inner.y, inner.x, half.x),
        (Vec3::NEG_Y, Vec3::NEG_Z, Vec3::X, inner.y, inner.z, inner.x, half.x),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X, inner.z, inner.y, inner.x, half.x),
        (Vec3::Z, Vec3::X, Vec3::Y, inner.z, inner.x, inner.y, half.y),
        (Vec3::X, Vec3::NEG_Z, Vec3::Y, inner.x, inner.z, inner.y, half.y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y, inner.z, inner.x, inner.y, half.y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y, inner.x, inner.z, inner.y, half.y),
    ];
    for (n0, n1, axis, in0, in1, half_len, full_half) in strips {
        if half_len <= 1e-7 {
            continue;
        }
        let v0 = (chamfer / (2.0 * full_half)).clamp(0.0, 0.5);
        let v1 = 1.0 - v0;
        let flat_normal = (n0 + n1).normalize();
        let anchor = n0 * in0 + n1 * in1;
        let base = mesh.positions.len() as u32;
        for step in 0..=segs {
            let t = step as f32 / segs as f32;
            let (sin, cos) = (t * FRAC_PI_2).sin_cos();
            let dir = n0 * cos + n1 * sin;
            let normal = if segs == 1 { flat_normal } else { dir };
            let mid = anchor + dir * chamfer;
            mesh.positions.push(mid - axis * half_len);
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(t, v0));
            mesh.positions.push(mid + axis * half_len);
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(t, v1));
        }
        for step in 0..segs {
            let a = base + step * 2;
            push_quad(&mut mesh, a, a + 2, a + 3, a + 1);
        }
    }

    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let anchor = Vec3::new(sx * inner.x, sy * inner.y, sz * inner.z);
                let flat_normal = Vec3::new(sx, sy, sz).normalize();
                let flip = sx * sy * sz > 0.0;
                let base = mesh.positions.len() as u32;
                for row in 0..=segs {
                    let phi = row as f32 / segs as f32 * FRAC_PI_2;
                    let (sin_phi, cos_phi) = phi.sin_cos();
                    for col in 0..=row {
                        let theta = if row == 0 { 0.0 } else { col as f32 / row as f32 * FRAC_PI_2 };
                        let (sin_theta, cos_theta) = theta.sin_cos();
                        let dir = Vec3::new(sx * sin_phi * cos_theta, sy * cos_phi, sz * sin_phi * sin_theta);
                        let normal = if segs == 1 { flat_normal } else { dir };
                        let u = if row == 0 { 0.5 } else { col as f32 / row as f32 };
                        let v = row as f32 / segs as f32;
                        mesh.positions.push(anchor + dir * chamfer);
                        mesh.normals.push(normal);
                        mesh.uvs.push(Vec2::new(u, v));
                    }
                }
                let mut row_start = base;
                for row in 0..segs {
                    let next_start = row_start + row + 1;
                    for col in 0..=row {
                        let a = row_start + col;
                        let b0 = next_start + col;
                        let b1 = next_start + col + 1;
                        if flip {
                            mesh.indices.extend_from_slice(&[a, b1, b0]);
                        } else {
                            mesh.indices.extend_from_slice(&[a, b0, b1]);
                        }
                        if col < row {
                            let a1 = row_start + col + 1;
                            if flip {
                                mesh.indices.extend_from_slice(&[a, a1, b1]);
                            } else {
                                mesh.indices.extend_from_slice(&[a, b1, a1]);
                            }
                        }
                    }
                    row_start = next_start;
                }
            }
        }
    }

    mesh.check()?;
    Ok(mesh)
}

fn plane(width: f32, height: f32) -> Mesh {
    let mut mesh = Mesh::default();
    face(&mut mesh, Vec3::ZERO, (Vec3::X * width / 2.0, Vec3::Y * height / 2.0), Vec3::Z, 1, &|p, n| (p, n));
    finish(mesh)
}

fn lathe(profile: &[(f32, f32, Vec2)]) -> Mesh {
    let columns = RING + 1;
    let mut arc = Vec::with_capacity(profile.len());
    let mut length = 0.0f32;
    for (index, &(radius, y, _)) in profile.iter().enumerate() {
        if index > 0 {
            let (previous_radius, previous_y, _) = profile[index - 1];
            length += (radius - previous_radius).hypot(y - previous_y);
        }
        arc.push(length);
    }
    let total = length.max(f32::MIN_POSITIVE);
    let mut mesh = Mesh::default();
    for (&(radius, y, normal), &along) in profile.iter().zip(&arc) {
        for column in 0..columns {
            let angle = column as f32 / RING as f32 * TAU;
            let (sin, cos) = angle.sin_cos();
            mesh.positions.push(Vec3::new(radius * cos, y, radius * sin));
            mesh.normals.push(Vec3::new(normal.x * cos, normal.y, normal.x * sin).normalize_or_zero());
            mesh.uvs.push(Vec2::new(column as f32 / RING as f32, along / total));
        }
    }
    for row in 0..profile.len() as u32 - 1 {
        for column in 0..RING {
            let a = row * columns + column;
            push_quad(&mut mesh, a, a + columns, a + columns + 1, a + 1);
        }
    }
    finish(mesh)
}

fn sphere(radius: f32) -> Mesh {
    let profile: Vec<(f32, f32, Vec2)> = (0..=STACKS)
        .map(|stack| {
            let theta = stack as f32 / STACKS as f32 * PI;
            (radius * theta.sin(), radius * theta.cos(), Vec2::new(theta.sin(), theta.cos()))
        })
        .collect();
    lathe(&profile)
}

fn cylinder(radius: f32, height: f32) -> Mesh {
    let half = height / 2.0;
    lathe(&[
        (0.0, -half, Vec2::new(0.0, -1.0)),
        (radius, -half, Vec2::new(0.0, -1.0)),
        (radius, -half, Vec2::new(1.0, 0.0)),
        (radius, half, Vec2::new(1.0, 0.0)),
        (radius, half, Vec2::new(0.0, 1.0)),
        (0.0, half, Vec2::new(0.0, 1.0)),
    ])
}

fn cone(radius: f32, height: f32) -> Mesh {
    let half = height / 2.0;
    let slope = Vec2::new(height, radius).normalize();
    lathe(&[
        (0.0, -half, Vec2::new(0.0, -1.0)),
        (radius, -half, Vec2::new(0.0, -1.0)),
        (radius, -half, slope),
        (0.0, half, slope),
    ])
}

fn frustum(bottom_radius: f32, top_radius: f32, height: f32, segments: u32) -> Result<Mesh> {
    if !(bottom_radius > 0.0 || top_radius > 0.0) {
        return Err(Error::new("geometry \"frustum\" needs at least one positive radius"));
    }
    let half = height / 2.0;
    let slope = Vec2::new(height, bottom_radius - top_radius).normalize();
    let columns = segments + 1;
    let mut mesh = Mesh::default();
    for (row, (radius, y)) in [(bottom_radius, -half), (top_radius, half)].into_iter().enumerate() {
        let v = row as f32;
        for col in 0..columns {
            let u = col as f32 / segments as f32;
            let (sin, cos) = (u * TAU).sin_cos();
            mesh.positions.push(Vec3::new(radius * cos, y, radius * sin));
            mesh.normals.push(Vec3::new(slope.x * cos, slope.y, slope.x * sin).normalize_or_zero());
            mesh.uvs.push(Vec2::new(u, v));
        }
    }
    for col in 0..segments {
        let bot = col;
        let top = columns + col;
        if bottom_radius > 0.0 && top_radius > 0.0 {
            push_quad(&mut mesh, bot, top, top + 1, bot + 1);
        } else if top_radius == 0.0 {
            mesh.indices.extend_from_slice(&[bot, top, bot + 1]);
        } else {
            mesh.indices.extend_from_slice(&[bot, top, top + 1]);
        }
    }
    for (radius, y, normal_y, flip) in [(bottom_radius, -half, -1.0, false), (top_radius, half, 1.0, true)] {
        if radius <= 0.0 {
            continue;
        }
        let center = mesh.positions.len() as u32;
        let normal = Vec3::new(0.0, normal_y, 0.0);
        mesh.positions.push(Vec3::new(0.0, y, 0.0));
        mesh.normals.push(normal);
        mesh.uvs.push(Vec2::new(0.5, 0.5));
        for col in 0..columns {
            let angle = col as f32 / segments as f32 * TAU;
            let (sin, cos) = angle.sin_cos();
            mesh.positions.push(Vec3::new(radius * cos, y, radius * sin));
            mesh.normals.push(normal);
            let uv_y = if flip { 0.5 - 0.5 * sin } else { 0.5 + 0.5 * sin };
            mesh.uvs.push(Vec2::new(0.5 + 0.5 * cos, uv_y));
        }
        for col in 0..segments {
            if flip {
                mesh.indices.extend_from_slice(&[center, center + 2 + col, center + 1 + col]);
            } else {
                mesh.indices.extend_from_slice(&[center, center + 1 + col, center + 2 + col]);
            }
        }
    }
    Ok(finish(mesh))
}

fn circle(radius: f32, segments: u32) -> Result<Mesh> {
    let mut mesh = Mesh::default();
    mesh.positions.push(Vec3::ZERO);
    mesh.normals.push(Vec3::Z);
    mesh.uvs.push(Vec2::new(0.5, 0.5));
    for col in 0..=segments {
        let angle = col as f32 / segments as f32 * TAU;
        let (sin, cos) = angle.sin_cos();
        mesh.positions.push(Vec3::new(radius * cos, radius * sin, 0.0));
        mesh.normals.push(Vec3::Z);
        mesh.uvs.push(Vec2::new(0.5 + 0.5 * cos, 0.5 - 0.5 * sin));
    }
    for col in 0..segments {
        mesh.indices.extend_from_slice(&[0, 1 + col, 2 + col]);
    }
    Ok(finish(mesh))
}

fn capsule(radius: f32, length: f32) -> Mesh {
    let half = length / 2.0;
    let arc = |start: f32, end: f32, center: f32| -> Vec<(f32, f32, Vec2)> {
        (0..=STACKS)
            .map(|stack| {
                let theta = start + (end - start) * stack as f32 / STACKS as f32;
                (radius * theta.sin(), center + radius * theta.cos(), Vec2::new(theta.sin(), theta.cos()))
            })
            .collect()
    };
    let mut profile = arc(0.0, PI / 2.0, half);
    profile.extend(arc(PI / 2.0, PI, -half));
    lathe(&profile)
}

fn grid(rows: u32, columns: u32, sample: impl Fn(f32, f32) -> (Vec3, Vec3)) -> Mesh {
    let mut mesh = Mesh::default();
    for row in 0..=rows {
        for column in 0..=columns {
            let s = row as f32 / rows as f32;
            let t = column as f32 / columns as f32;
            let (position, normal) = sample(s, t);
            mesh.positions.push(position);
            mesh.normals.push(normal);
            mesh.uvs.push(Vec2::new(t, s));
        }
    }
    let stride = columns + 1;
    for row in 0..rows {
        for column in 0..columns {
            let a = row * stride + column;
            push_quad(&mut mesh, a, a + stride, a + stride + 1, a + 1);
        }
    }
    finish(mesh)
}

fn torus(major: f32, minor: f32) -> Mesh {
    grid(TUBE_RINGS, TUBE_SIDES * 3, |s, t| {
        let (sin_u, cos_u) = (s * TAU).sin_cos();
        let (sin_v, cos_v) = (t * TAU).sin_cos();
        let ring = major + minor * cos_v;
        (
            Vec3::new(ring * cos_u, minor * sin_v, ring * sin_u),
            Vec3::new(cos_v * cos_u, sin_v, cos_v * sin_u).normalize(),
        )
    })
}

fn torus_knot(args: &Args) -> Result<Mesh> {
    let (major, minor) = (args.positive(0, 1.0)?, args.positive(1, 0.4)?);
    let (p, q) = (args.count(2, 2)? as f32, args.count(3, 3)? as f32);
    let tube = args.positive(4, 0.12)?;
    let curve = move |s: f32| {
        let angle = s * TAU;
        let ring = major + minor * (q * angle).cos();
        Vec3::new(ring * (p * angle).cos(), ring * (p * angle).sin(), minor * (q * angle).sin())
    };
    let frames = knot_frames(&curve, TUBE_RINGS);
    Ok(grid(TUBE_RINGS, TUBE_SIDES, |s, t| {
        let row = ((s * TUBE_RINGS as f32).round() as usize).min(TUBE_RINGS as usize);
        let [center, normal_axis, binormal] = frames[row];
        let (sin_t, cos_t) = (t * TAU).sin_cos();
        let radial = normal_axis * cos_t + binormal * sin_t;
        (center + radial * tube, radial)
    }))
}

fn knot_frames(curve: &impl Fn(f32) -> Vec3, rings: u32) -> Vec<[Vec3; 3]> {
    const STEP: f32 = 1e-3;
    let step = 1.0 / rings as f32;
    let tangent = |s: f32| (curve(s + STEP) - curve(s - STEP)).normalize();
    let first = tangent(0.0);
    let helper = if first.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let mut normal = first.cross(helper).normalize();
    let mut transported = Vec::with_capacity(rings as usize + 1);
    for index in 0..=rings {
        let s = index as f32 * step;
        let t = tangent(s);
        if index > 0 {
            normal = (normal - t * normal.dot(t)).normalize();
        }
        transported.push((curve(s), t, normal));
    }
    let (_, _, last) = transported[rings as usize];
    let (_, _, start) = transported[0];
    let twist = last.cross(start).dot(first).atan2(last.dot(start));
    transported
        .into_iter()
        .enumerate()
        .map(|(index, (center, t, n))| {
            let angle = twist * index as f32 / rings as f32;
            let normal = n * angle.cos() + t.cross(n) * angle.sin();
            [center, normal, t.cross(normal)]
        })
        .collect()
}

fn subdivided_polyhedron(triangles: Vec<[Vec3; 3]>, radius: f32, detail: u32) -> Mesh {
    let mut verts: Vec<Vec3> = Vec::with_capacity(triangles.len() * 3);
    let mut vert_map: FxHashMap<[u32; 3], u32> = FxHashMap::default();
    let mut intern = |p: Vec3| -> u32 {
        let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        if let Some(&idx) = vert_map.get(&key) {
            idx
        } else {
            let idx = verts.len() as u32;
            verts.push(p);
            vert_map.insert(key, idx);
            idx
        }
    };
    let mut faces: Vec<[u32; 3]> = triangles.into_iter().map(|[a, b, c]| [intern(a), intern(b), intern(c)]).collect();
    drop(vert_map);

    let steps = detail.min(4);
    if steps > 0 {
        let mut midpoints: FxHashMap<(u32, u32), u32> = FxHashMap::default();
        for _ in 0..steps {
            let next_faces_len = faces.len() * 4;
            midpoints.clear();
            midpoints.reserve(faces.len() * 3 / 2);
            let mut next_faces = Vec::with_capacity(next_faces_len);
            for [a, b, c] in faces {
                let mut mid = |u: u32, v: u32| -> u32 {
                    let key = if u < v { (u, v) } else { (v, u) };
                    if let Some(&idx) = midpoints.get(&key) {
                        idx
                    } else {
                        let p = ((verts[u as usize] + verts[v as usize]) * 0.5).normalize();
                        let idx = verts.len() as u32;
                        verts.push(p);
                        midpoints.insert(key, idx);
                        idx
                    }
                };
                let ab = mid(a, b);
                let bc = mid(b, c);
                let ca = mid(c, a);
                next_faces.push([a, ab, ca]);
                next_faces.push([ab, b, bc]);
                next_faces.push([ca, bc, c]);
                next_faces.push([ab, bc, ca]);
            }
            faces = next_faces;
        }
    }

    let out_len = faces.len() * 3;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(out_len),
        normals: Vec::with_capacity(out_len),
        uvs: Vec::with_capacity(out_len),
        uvs1: Vec::new(),
        colors: Vec::new(),
        indices: Vec::with_capacity(out_len),
        laid_on: Vec::new(),
    };
    for [ia, ib, ic] in faces {
        let (a, b, c) = (verts[ia as usize] * radius, verts[ib as usize] * radius, verts[ic as usize] * radius);
        let mut normal = (b - a).cross(c - a).normalize();
        let (b, c) = if normal.dot(a + b + c) < 0.0 {
            normal = -normal;
            (c, b)
        } else {
            (b, c)
        };
        let base = mesh.positions.len() as u32;
        mesh.positions.extend([a, b, c]);
        mesh.normals.extend([normal; 3]);
        mesh.uvs.extend(seam_free([sphere_uv(a), sphere_uv(b), sphere_uv(c)]));
        mesh.indices.extend([base, base + 1, base + 2]);
    }
    mesh
}

fn tetrahedron(radius: f32, detail: u32) -> Mesh {
    let vertices =
        [Vec3::new(1.0, 1.0, 1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::new(1.0, -1.0, -1.0)]
            .map(Vec3::normalize);
    const FACES: [[usize; 3]; 4] = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let triangles = FACES.iter().map(|face| face.map(|index| vertices[index])).collect();
    subdivided_polyhedron(triangles, radius, detail)
}

fn octahedron(radius: f32, detail: u32) -> Mesh {
    let vertices = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, -1.0),
    ];
    const FACES: [[usize; 3]; 8] =
        [[0, 2, 4], [4, 2, 1], [1, 2, 5], [5, 2, 0], [0, 4, 3], [4, 1, 3], [1, 5, 3], [5, 0, 3]];
    let triangles = FACES.iter().map(|face| face.map(|index| vertices[index])).collect();
    subdivided_polyhedron(triangles, radius, detail)
}

fn dodecahedron(radius: f32, detail: u32) -> Mesh {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let r = 1.0 / t;
    let vertices = [
        Vec3::new(-1.0, -1.0, -1.0),
        Vec3::new(-1.0, -1.0, 1.0),
        Vec3::new(-1.0, 1.0, -1.0),
        Vec3::new(-1.0, 1.0, 1.0),
        Vec3::new(1.0, -1.0, -1.0),
        Vec3::new(1.0, -1.0, 1.0),
        Vec3::new(1.0, 1.0, -1.0),
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(0.0, -r, -t),
        Vec3::new(0.0, -r, t),
        Vec3::new(0.0, r, -t),
        Vec3::new(0.0, r, t),
        Vec3::new(-r, -t, 0.0),
        Vec3::new(-r, t, 0.0),
        Vec3::new(r, -t, 0.0),
        Vec3::new(r, t, 0.0),
        Vec3::new(-t, 0.0, -r),
        Vec3::new(t, 0.0, -r),
        Vec3::new(-t, 0.0, r),
        Vec3::new(t, 0.0, r),
    ]
    .map(Vec3::normalize);
    const PENTAGONS: [[usize; 5]; 12] = [
        [3, 11, 7, 15, 13],
        [6, 10, 2, 13, 15],
        [1, 12, 14, 5, 9],
        [0, 8, 4, 14, 12],
        [7, 19, 17, 6, 15],
        [5, 14, 4, 17, 19],
        [2, 16, 18, 3, 13],
        [1, 18, 16, 0, 12],
        [7, 11, 9, 5, 19],
        [3, 18, 1, 9, 11],
        [6, 17, 4, 8, 10],
        [2, 10, 8, 0, 16],
    ];
    let triangles = PENTAGONS
        .iter()
        .flat_map(|&[a, b, c, d, e]| [[a, b, c], [a, c, d], [a, d, e]])
        .map(|face| face.map(|index| vertices[index]))
        .collect();
    subdivided_polyhedron(triangles, radius, detail)
}

fn icosahedron(radius: f32, detail: u32) -> Mesh {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let vertices = [
        Vec3::new(-1.0, t, 0.0),
        Vec3::new(1.0, t, 0.0),
        Vec3::new(-1.0, -t, 0.0),
        Vec3::new(1.0, -t, 0.0),
        Vec3::new(0.0, -1.0, t),
        Vec3::new(0.0, 1.0, t),
        Vec3::new(0.0, -1.0, -t),
        Vec3::new(0.0, 1.0, -t),
        Vec3::new(t, 0.0, -1.0),
        Vec3::new(t, 0.0, 1.0),
        Vec3::new(-t, 0.0, -1.0),
        Vec3::new(-t, 0.0, 1.0),
    ]
    .map(Vec3::normalize);
    const FACES: [[usize; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let triangles = FACES.iter().map(|face| face.map(|index| vertices[index])).collect();
    subdivided_polyhedron(triangles, radius, detail)
}

fn convex_hull(points: &[Vec3]) -> Result<Mesh> {
    if points.len() < 4 {
        return Err(Error::new("geometry \"convex\" needs at least 4 points"));
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err(Error::new("geometry \"convex\" points must be finite"));
    }
    let cmp_vec =
        |a: &Vec3, b: &Vec3| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)).then_with(|| a.z.total_cmp(&b.z));
    let i0 = (0..points.len()).min_by(|&a, &b| cmp_vec(&points[a], &points[b])).unwrap();
    let i1 = (0..points.len())
        .max_by(|&a, &b| points[a].distance_squared(points[i0]).total_cmp(&points[b].distance_squared(points[i0])))
        .unwrap();
    let scale = points[i1].distance(points[i0]);
    if scale <= 1e-6 {
        return Err(Error::new("geometry \"convex\" needs at least 4 non-coplanar points"));
    }
    let dir = (points[i1] - points[i0]) / scale;
    let line_dist_sq = |p: Vec3| {
        let v = p - points[i0];
        (v - dir * v.dot(dir)).length_squared()
    };
    let i2 = (0..points.len()).max_by(|&a, &b| line_dist_sq(points[a]).total_cmp(&line_dist_sq(points[b]))).unwrap();
    if line_dist_sq(points[i2]).sqrt() <= 1e-6 * scale {
        return Err(Error::new("geometry \"convex\" needs at least 4 non-coplanar points"));
    }
    let tri_normal = (points[i1] - points[i0]).cross(points[i2] - points[i0]).normalize();
    let plane_dist = |p: Vec3| (p - points[i0]).dot(tri_normal).abs();
    let i3 = (0..points.len()).max_by(|&a, &b| plane_dist(points[a]).total_cmp(&plane_dist(points[b]))).unwrap();
    let eps = 1e-6 * scale;
    if plane_dist(points[i3]) <= eps {
        return Err(Error::new("geometry \"convex\" needs at least 4 non-coplanar points"));
    }

    let interior = (points[i0] + points[i1] + points[i2] + points[i3]) * 0.25;
    let make_face = |a: usize, b: usize, c: usize| -> ([usize; 3], Vec3) {
        let (pa, pb, pc) = (points[a], points[b], points[c]);
        let n = (pb - pa).cross(pc - pa);
        if n.dot(interior - pa) > 0.0 {
            ([a, c, b], -n.normalize_or_zero())
        } else {
            ([a, b, c], n.normalize_or_zero())
        }
    };

    let mut faces: Vec<([usize; 3], Vec3)> =
        vec![make_face(i0, i1, i2), make_face(i0, i1, i3), make_face(i1, i2, i3), make_face(i2, i0, i3)];

    for p_idx in 0..points.len() {
        if p_idx == i0 || p_idx == i1 || p_idx == i2 || p_idx == i3 {
            continue;
        }
        let p = points[p_idx];
        let mut visible = Vec::new();
        for (fi, &(tri, normal)) in faces.iter().enumerate() {
            if (p - points[tri[0]]).dot(normal) > eps {
                visible.push(fi);
            }
        }
        if visible.is_empty() {
            continue;
        }
        let mut is_visible = vec![false; faces.len()];
        for &fi in &visible {
            is_visible[fi] = true;
        }
        let mut visible_edges: FxHashMap<(usize, usize), usize> = FxHashMap::default();
        for &fi in &visible {
            let [a, b, c] = faces[fi].0;
            for edge in [(a, b), (b, c), (c, a)] {
                *visible_edges.entry(edge).or_insert(0) += 1;
            }
        }
        let mut horizon = Vec::new();
        for &fi in &visible {
            let [a, b, c] = faces[fi].0;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if !visible_edges.contains_key(&(v, u)) {
                    horizon.push((u, v));
                }
            }
        }
        let mut kept = Vec::with_capacity(faces.len() - visible.len() + horizon.len());
        for (fi, face) in faces.into_iter().enumerate() {
            if !is_visible[fi] {
                kept.push(face);
            }
        }
        for (u, v) in horizon {
            let face = make_face(u, v, p_idx);
            if face.1.length_squared() > 0.0 {
                kept.push(face);
            }
        }
        faces = kept;
    }

    let out_len = faces.len() * 3;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(out_len),
        normals: Vec::with_capacity(out_len),
        uvs: Vec::with_capacity(out_len),
        uvs1: Vec::new(),
        colors: Vec::new(),
        indices: Vec::with_capacity(out_len),
        laid_on: Vec::new(),
    };
    for ([ia, ib, ic], normal) in faces {
        let (a, b, c) = (points[ia], points[ib], points[ic]);
        let base = mesh.positions.len() as u32;
        mesh.positions.extend([a, b, c]);
        mesh.normals.extend([normal; 3]);
        mesh.uvs.extend(seam_free([sphere_uv(a), sphere_uv(b), sphere_uv(c)]));
        mesh.indices.extend([base, base + 1, base + 2]);
    }
    mesh.check()?;
    Ok(mesh)
}

fn sphere_uv(point: Vec3) -> Vec2 {
    let direction = point.normalize_or_zero();
    Vec2::new(0.5 + direction.z.atan2(direction.x) / TAU, 0.5 + direction.y.clamp(-1.0, 1.0).asin() / PI)
}

fn seam_free(mut uvs: [Vec2; 3]) -> [Vec2; 3] {
    let (low, high) = uvs.iter().fold((f32::MAX, f32::MIN), |(low, high), uv| (low.min(uv.x), high.max(uv.x)));
    if high - low > 0.5 {
        for uv in &mut uvs {
            if uv.x < 0.5 {
                uv.x += 1.0;
            }
        }
    }
    uvs
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3, Vec3Swizzles, Vec4};

    use super::{
        Mesh, RING, SubdivisionPlan, TUBE_RINGS, TUBE_SIDES, chamfer_box, cut_polyline_with_colors, edges, primitive,
        subdivide, topology,
    };

    #[test]
    fn lathe_shapes_carry_a_vertical_texture_coordinate() {
        let sphere = primitive("sphere", &[1.0]).expect("a sphere");
        let stride = RING as usize + 1;
        let first_ring = sphere.uvs[0].y;
        let second_ring = sphere.uvs[stride].y;
        assert!(second_ring > first_ring, "successive rings differ in v: {first_ring} then {second_ring}");
        assert!(sphere.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.y)), "v stays within 0 to 1");
        let last = sphere.uvs.last().expect("a vertex").y;
        assert!((last - 1.0).abs() < 1e-5, "the last ring closes at v 1, not {last}");
    }

    #[test]
    fn a_torus_knot_tube_has_no_twist_between_rings() {
        let knot = primitive("torusKnot", &[0.9, 0.3, 2.0, 3.0, 0.1]).expect("a knot");
        let stride = TUBE_SIDES as usize + 1;
        let normal = |row: usize| knot.normals[row * stride];
        for row in 0..TUBE_RINGS as usize {
            let turn = normal(row).dot(normal(row + 1));
            assert!(turn > 0.98, "ring {row} and {} turn by more than 11 degrees: {turn}", row + 1);
        }
        let closure = normal(0).dot(normal(TUBE_RINGS as usize));
        assert!(closure > 0.999, "the frame closes on itself: {closure}");
    }

    #[test]
    fn every_closed_shape_winds_its_front_faces_outward() {
        let shapes: [(&str, &[f32]); 13] = [
            ("box", &[1.0, 1.0, 1.0]),
            ("chamferBox", &[1.0, 0.8, 0.6, 0.1, 1.0]),
            ("chamferBox", &[1.0, 0.8, 0.6, 0.1, 3.0]),
            ("sphere", &[1.0]),
            ("cylinder", &[0.5, 1.0]),
            ("cone", &[0.5, 1.0]),
            ("frustum", &[0.5, 0.25, 1.0, 16.0]),
            ("capsule", &[0.4, 1.0]),
            ("icosahedron", &[1.0, 1.0]),
            ("tetrahedron", &[1.0, 1.0]),
            ("octahedron", &[1.0, 1.0]),
            ("dodecahedron", &[1.0, 1.0]),
            ("torusKnot", &[0.9, 0.3, 2.0, 3.0, 0.1]),
        ];
        for (name, args) in shapes {
            let mesh = primitive(name, args).expect("a primitive");
            for tri in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|index| mesh.positions[index as usize]);
                let face = (b - a).cross(c - a);
                if face.length_squared() < 1e-12 {
                    continue;
                }
                let outward: Vec3 = [tri[0], tri[1], tri[2]].iter().map(|&index| mesh.normals[index as usize]).sum();
                assert!(face.dot(outward) >= -1e-6, "{name} has an inward-wound triangle");
            }
        }
    }

    #[test]
    fn a_drawn_tube_is_cut_by_length_without_turning_and_tapers() {
        let path = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 3.0, 0.0)];
        let build =
            |radii: &[f32], draw, caps| super::tube(&path, radii, draw, caps, Some(16), 8, false).expect("tube");
        let full = build(&[0.1], [0.0, 1.0], false);
        let half = build(&[0.1], [0.0, 0.5], false);
        assert_eq!(half.positions[..9], full.positions[..9], "ring 0 stays");
        assert_eq!(half.positions[9..81], full.positions[9..81], "whole rings behind the tip do not turn");
        let centre =
            |mesh: &super::Mesh, ring: usize| mesh.positions[ring * 9..ring * 9 + 8].iter().sum::<Vec3>() / 8.0;
        let rings = half.positions.len() / 9;
        assert!((centre(&half, rings - 1) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5, "ends at mid length");

        let odd = build(&[0.1], [0.3, 0.55], false);
        assert!((centre(&odd, 0) - Vec3::new(1.0, 0.2, 0.0)).length() < 1e-5);
        assert!((centre(&odd, odd.positions.len() / 9 - 1) - Vec3::new(1.0, 1.2, 0.0)).length() < 1e-5);

        let taper = build(&[0.2, 0.02], [0.0, 1.0], false);
        assert!((taper.positions[0].distance(centre(&taper, 0)) - 0.2).abs() < 1e-5);
        assert!((taper.positions[16 * 9].distance(centre(&taper, 16)) - 0.02).abs() < 1e-5);

        let capped = build(&[0.1], [0.0, 0.5], true);
        assert_eq!(capped.triangle_count(), half.triangle_count() + 16);
        for tri in capped.indices[half.indices.len()..].as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| capped.positions[i as usize]);
            assert!((b - a).cross(c - a).dot(capped.normals[tri[0] as usize]) > 0.0, "caps face out");
        }
        assert_eq!(build(&[0.2, 0.0], [0.0, 1.0], true).triangle_count(), 16 * 16 + 8, "a point needs no cap");

        assert!(build(&[0.1], [0.4, 0.4], true).indices.is_empty());
        let error = |radii: &[f32], draw| {
            super::tube(&path, radii, draw, false, None, 8, false).expect_err("an error").message().to_owned()
        };
        assert_eq!(error(&[0.1], [0.0, 1.5]), "draw must be within 0..1");
        assert_eq!(error(&[0.0, 0.0], [0.0, 1.0]), "radius values must be 0 or above, one above 0");
    }

    #[test]
    fn ring_lathe_polygon_and_tube_build_valid_outward_meshes() {
        use glam::{Vec2, Vec4};
        use std::f32::consts::TAU;

        let ring = primitive("ring", &[0.4, 1.0, 24.0]).expect("ring");
        assert_eq!(ring.triangle_count(), 48);
        assert!(ring.normals.iter().all(|n| (n.z - 1.0).abs() < 1e-5));

        let profile = [Vec2::new(0.5, -1.0), Vec2::new(1.0, 0.0), Vec2::new(0.3, 1.0)];
        let ring_colors = [Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0), Vec4::new(0.0, 0.0, 1.0, 1.0)];
        let lathe = super::lathe_mesh(&profile, 16, 0.0, TAU, Some(&ring_colors)).expect("lathe");
        assert_eq!(lathe.colors.len(), lathe.positions.len());
        assert_eq!(lathe.colors[0], ring_colors[0]);
        assert_eq!(lathe.colors[17], ring_colors[1]);
        for tri in lathe.indices.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| lathe.positions[i as usize]);
            let face = (b - a).cross(c - a);
            if face.length_squared() < 1e-12 {
                continue;
            }
            let outward: Vec3 = [tri[0], tri[1], tri[2]].iter().map(|&i| lathe.normals[i as usize]).sum();
            assert!(face.dot(outward) >= -1e-5, "lathe triangle wound outward");
        }

        let concave = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        let poly = super::polygon(&concave).expect("polygon");
        let area: f32 = poly
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| poly.positions[i as usize]);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-5, "concave L polygon area {area}");

        let path = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.5, 0.0), Vec3::new(2.0, 0.0, 1.0)];
        let open_tube = super::tube(&path, &[0.15], [0.0, 1.0], false, Some(12), 8, false).expect("open tube");
        assert_eq!(open_tube.triangle_count(), 12 * 8 * 2);

        let loop_path: Vec<Vec3> = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * TAU;
                Vec3::new(a.cos(), 0.2 * (2.0 * a).sin(), a.sin())
            })
            .collect();
        let closed_tube = super::tube(&loop_path, &[0.1], [0.0, 1.0], false, Some(32), 8, true).expect("closed tube");
        let stride = 9usize;
        let closure = closed_tube.normals[0].dot(closed_tube.normals[32 * stride]);
        assert!(closure > 0.99, "closed tube frame closes smoothly: {closure}");
    }

    #[test]
    fn platonic_solids_have_exact_counts_radii_outward_normals_and_subdivision() {
        let cases = [("tetrahedron", 4usize), ("octahedron", 8usize), ("dodecahedron", 36usize)];
        for (name, base_tris) in cases {
            let radius = 1.75f32;
            for detail in [0u32, 1, 2] {
                let mesh = primitive(name, &[radius, detail as f32]).expect(name);
                mesh.check().expect("valid mesh");
                let expected_tris = base_tris * 4usize.pow(detail);
                assert_eq!(mesh.triangle_count(), expected_tris, "{name} detail {detail} triangles");
                for p in &mesh.positions {
                    assert!((p.length() - radius).abs() < 1e-4, "{name} vertex radius {} != {radius}", p.length());
                }
                for (n, uv) in mesh.normals.iter().zip(&mesh.uvs) {
                    assert!((n.length() - 1.0).abs() < 1e-4, "{name} normal not unit: {n:?}");
                    assert!(uv.is_finite(), "{name} uv not finite: {uv:?}");
                }
                let mut signed_volume = 0.0f32;
                for tri in mesh.indices.as_chunks::<3>().0 {
                    let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.positions[i as usize]);
                    let face = (b - a).cross(c - a);
                    signed_volume += a.dot(face) / 6.0;
                    let centroid = (a + b + c) / 3.0;
                    let normal = mesh.normals[tri[0] as usize];
                    assert!(normal.dot(centroid) > 0.0, "{name} detail {detail} inward normal");
                    assert!(face.dot(normal) > 0.0, "{name} detail {detail} inward winding");
                }
                assert!(signed_volume > 0.0, "{name} detail {detail} positive volume {signed_volume}");
            }
            let default_mesh = primitive(name, &[]).expect("default args");
            assert_eq!(default_mesh.triangle_count(), base_tris);
            assert!((default_mesh.positions[0].length() - 1.0).abs() < 1e-4);
            assert!(primitive(name, &[0.0, 0.0]).is_err(), "{name} rejects zero radius");
            assert!(primitive(name, &[-1.0, 0.0]).is_err(), "{name} rejects negative radius");
            assert!(primitive(name, &[f32::NAN, 0.0]).is_err(), "{name} rejects NaN radius");
            assert!(primitive(name, &[1.0, 5.0]).is_err(), "{name} rejects detail > 4");
            assert!(primitive(name, &[1.0, 1.5]).is_err(), "{name} rejects fractional detail");
        }
    }

    fn assert_outward_closed_mesh(mesh: &crate::scene::Mesh, label: &str) {
        mesh.check().expect("valid mesh");
        let mut signed_volume = 0.0f32;
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.positions[i as usize]);
            let face = (b - a).cross(c - a);
            assert!(face.length_squared() > 1e-12, "{label} has degenerate triangle");
            signed_volume += a.dot(face) / 6.0;
            let outward: Vec3 = [tri[0], tri[1], tri[2]].iter().map(|&i| mesh.normals[i as usize]).sum();
            assert!(face.dot(outward) > 0.0, "{label} has inward-wound triangle");
        }
        assert!(signed_volume > 0.0, "{label} signed volume {signed_volume} must be positive");
        for (n, uv) in mesh.normals.iter().zip(&mesh.uvs) {
            assert!((n.length() - 1.0).abs() < 1e-4, "{label} normal not unit: {n:?}");
            assert!(uv.is_finite(), "{label} uv not finite: {uv:?}");
        }
    }

    #[test]
    fn frustum_builds_capped_and_pointed_meshes_with_outward_winding() {
        let normal = primitive("frustum", &[0.8, 0.4, 1.5, 16.0]).expect("frustum");
        assert_outward_closed_mesh(&normal, "frustum");
        assert_eq!(normal.triangle_count(), 16 * 4);
        let min_y = normal.positions.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        let max_y = normal.positions.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((min_y + 0.75).abs() < 1e-5, "min_y {min_y}");
        assert!((max_y - 0.75).abs() < 1e-5, "max_y {max_y}");
        assert!(normal.normals.iter().any(|n| (*n - Vec3::Y).length() < 1e-5), "top cap present");
        assert!(normal.normals.iter().any(|n| (*n + Vec3::Y).length() < 1e-5), "bottom cap present");

        let defaults = primitive("frustum", &[]).expect("default frustum");
        assert_outward_closed_mesh(&defaults, "default frustum");
        assert_eq!(defaults.triangle_count(), 32 * 4);

        let pointed = primitive("frustum", &[0.6, 0.0, 1.2, 16.0]).expect("pointed frustum");
        assert_outward_closed_mesh(&pointed, "pointed frustum");
        assert_eq!(pointed.triangle_count(), 16 * 2);
        assert!(!pointed.normals.iter().any(|n| (*n - Vec3::Y).length() < 1e-5), "top cap omitted");
        assert!(pointed.normals.iter().any(|n| (*n + Vec3::Y).length() < 1e-5), "bottom cap present");

        let inverted = primitive("frustum", &[0.0, 0.6, 1.2, 16.0]).expect("inverted frustum");
        assert_outward_closed_mesh(&inverted, "inverted frustum");
        assert_eq!(inverted.triangle_count(), 16 * 2);
        assert!(inverted.normals.iter().any(|n| (*n - Vec3::Y).length() < 1e-5), "top cap present");
        assert!(!inverted.normals.iter().any(|n| (*n + Vec3::Y).length() < 1e-5), "bottom cap omitted");

        for bad in [
            &[0.0, 0.0, 1.0][..],
            &[-0.5, 0.2, 1.0][..],
            &[0.5, -0.2, 1.0][..],
            &[f32::NAN, 0.2, 1.0][..],
            &[0.5, 0.2, 0.0][..],
            &[0.5, 0.2, -1.0][..],
            &[0.5, 0.2, 1.0, 2.0][..],
            &[0.5, 0.2, 1.0, 513.0][..],
            &[0.5, 0.2, 1.0, 4.5][..],
        ] {
            assert!(primitive("frustum", bad).is_err(), "frustum rejects {bad:?}");
        }
    }

    #[test]
    fn circle_builds_xy_disc_facing_pos_z() {
        let disc = primitive("circle", &[0.75, 24.0]).expect("circle");
        disc.check().expect("valid mesh");
        assert_eq!(disc.positions.len(), 26);
        assert_eq!(disc.triangle_count(), 24);
        assert!(disc.positions.iter().all(|p| p.z.abs() < 1e-6), "circle lies in XY plane");
        let max_r = disc.positions.iter().map(|p| p.xy().length()).fold(0.0f32, f32::max);
        assert!((max_r - 0.75).abs() < 1e-5, "max radius {max_r}");
        assert!(disc.normals.iter().all(|n| (*n - Vec3::Z).length() < 1e-5), "circle faces +Z");
        for tri in disc.indices.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| disc.positions[i as usize]);
            let face = (b - a).cross(c - a);
            assert!(face.z > 0.0, "circle triangle faces +Z: {face:?}");
        }

        let defaults = primitive("circle", &[]).expect("default circle");
        defaults.check().expect("valid mesh");
        assert_eq!(defaults.positions.len(), 34);
        assert_eq!(defaults.triangle_count(), 32);

        for bad in [&[0.0][..], &[-1.0][..], &[f32::NAN][..], &[1.0, 2.0][..], &[1.0, 513.0][..], &[1.0, 5.5][..]] {
            assert!(primitive("circle", bad).is_err(), "circle rejects {bad:?}");
        }
    }

    #[test]
    fn edges_extracts_exact_cube_edges_and_respects_threshold() {
        let cube = primitive("box", &[1.0, 1.0, 1.0]).expect("box");
        let crease = edges(&cube, 15.0).expect("cube edges at 15 deg");
        assert_eq!(crease.len(), 12, "unit cube has 12 crease edges, not diagonal splits");
        for [a, b] in &crease {
            let len = (*b - *a).length();
            assert!((len - 1.0).abs() < 1e-4, "cube edge length should be 1.0, got {len}");
        }
        let high = edges(&cube, 91.0).expect("cube edges at 91 deg");
        assert!(high.is_empty(), "90 deg cube creases vanish above 91 deg: {}", high.len());

        let plane = primitive("plane", &[2.0, 1.0]).expect("plane");
        let boundary = edges(&plane, 15.0).expect("plane boundary edges");
        assert_eq!(boundary.len(), 4, "single plane has 4 boundary edges");

        let cylinder = primitive("cylinder", &[0.5, 1.0]).expect("cylinder");
        let cyl_edges = edges(&cylinder, 15.0).expect("cylinder rim edges");
        assert_eq!(
            cyl_edges.len(),
            RING as usize * 2,
            "cylinder keeps top and bottom rims without cap spokes or wall seams"
        );

        for bad in [-1.0, 181.0, f32::NAN, f32::INFINITY] {
            let err = edges(&cube, bad).expect_err("invalid threshold").to_string();
            assert!(err.contains("Edges3D"), "expected Edges3D in error for {bad}: {err}");
        }
    }

    #[test]
    fn subdivision_plan_matches_fresh_subdivide_bit_for_bit_on_morphed_frames() {
        let assert_bit_eq = |actual: &Mesh, expected: &Mesh, label: &str| {
            let vec3_bits = |values: &[Vec3]| values.iter().map(|v| v.to_array().map(f32::to_bits)).collect::<Vec<_>>();
            let vec2_bits = |values: &[Vec2]| values.iter().map(|v| v.to_array().map(f32::to_bits)).collect::<Vec<_>>();
            let vec4_bits = |values: &[Vec4]| values.iter().map(|v| v.to_array().map(f32::to_bits)).collect::<Vec<_>>();
            assert_eq!(vec3_bits(&actual.positions), vec3_bits(&expected.positions), "{label} positions");
            assert_eq!(vec3_bits(&actual.normals), vec3_bits(&expected.normals), "{label} normals");
            assert_eq!(vec2_bits(&actual.uvs), vec2_bits(&expected.uvs), "{label} uvs");
            assert_eq!(vec2_bits(&actual.uvs1), vec2_bits(&expected.uvs1), "{label} uvs1");
            assert_eq!(vec4_bits(&actual.colors), vec4_bits(&expected.colors), "{label} colors");
            assert_eq!(actual.indices, expected.indices, "{label} indices");
        };

        for kind in ["box", "plane"] {
            let mut base = primitive(kind, &[1.0, 1.0, 1.0]).expect("primitive");
            base.uvs1 = base.uvs.iter().map(|uv| Vec2::new(1.0 - uv.x, uv.y * 0.5)).collect();
            base.colors = base
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| Vec4::new(p.x + 0.5, p.y + 0.5, (i % 3) as f32 * 0.25, 1.0))
                .collect();
            let shape = topology(&base, |_, _| true);
            for levels in 0..=2 {
                let plan = SubdivisionPlan::build(&shape, levels);
                for frame in 0..3 {
                    let t = (frame as f32 + 1.0) * 0.25;
                    let mut morphed = base.clone();
                    for (i, pos) in morphed.positions.iter_mut().enumerate() {
                        let scale = 1.0 + t * (0.2 + (i % 5) as f32 * 0.05);
                        pos.x *= scale;
                        pos.y += t * 0.15 * pos.x;
                        pos.z -= t * 0.1 * ((i % 2) as f32 - 0.5);
                    }
                    let via_plan = plan.apply(&morphed);
                    let fresh = subdivide(&morphed, Some(&shape), levels);
                    assert_bit_eq(&via_plan, &fresh, &format!("{kind} level {levels} frame {frame}"));
                }
            }
        }
    }

    #[test]
    fn chamfer_box_builds_crisp_and_smooth_bevels_with_zero_chamfer_fallback() {
        let crisp = primitive("chamferBox", &[1.2, 0.8, 0.6, 0.1]).expect("chamferBox default segments");
        assert_outward_closed_mesh(&crisp, "chamferBox segs=1");
        assert_eq!(crisp.triangle_count(), 44);
        let (min, max) = crisp
            .positions
            .iter()
            .fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
        assert!((min - Vec3::new(-0.6, -0.4, -0.3)).length() < 1e-5, "min {min:?}");
        assert!((max - Vec3::new(0.6, 0.4, 0.3)).length() < 1e-5, "max {max:?}");
        assert!(crisp.normals.iter().any(|n| (*n - Vec3::X).length() < 1e-5), "flat +X face normal");
        let bevel_45 = Vec3::new(1.0, 1.0, 0.0).normalize();
        assert!(crisp.normals.iter().any(|n| (*n - bevel_45).length() < 1e-5), "crisp 45 deg bevel normal");
        let corner_n = Vec3::ONE.normalize();
        assert!(crisp.normals.iter().any(|n| (*n - corner_n).length() < 1e-5), "corner tri normal");

        let smooth = primitive("chamferBox", &[1.2, 0.8, 0.6, 0.1, 3.0]).expect("chamferBox segs=3");
        assert_outward_closed_mesh(&smooth, "chamferBox segs=3");
        assert_eq!(smooth.triangle_count(), 12 + 12 * 3 * 2 + 8 * 9);
        assert!(smooth.triangle_count() > crisp.triangle_count());

        let zero = chamfer_box(1.2, 0.8, 0.6, 0.0, 1).expect("zero chamfer fallback");
        assert_outward_closed_mesh(&zero, "chamferBox zero chamfer");
        assert_eq!(zero.triangle_count(), 12);

        let full_bevel = chamfer_box(1.0, 1.0, 1.0, 0.5, 1).expect("full chamfer octahedron");
        assert_outward_closed_mesh(&full_bevel, "chamferBox full chamfer");
        assert_eq!(full_bevel.triangle_count(), 8);

        for bad in [
            &[0.0, 1.0, 1.0, 0.1][..],
            &[1.0, -1.0, 1.0, 0.1][..],
            &[1.0, 1.0, f32::NAN, 0.1][..],
            &[1.0, 1.0, 1.0, -0.05][..],
            &[1.0, 0.4, 1.0, 0.25][..],
            &[1.0, 1.0, 1.0, 0.1, 0.0][..],
        ] {
            assert!(primitive("chamferBox", bad).is_err(), "chamferBox rejects {bad:?}");
        }
    }

    #[test]
    fn cut_polyline_with_colors_interpolates_and_validates() {
        let red = Vec4::new(1.0, 0.0, 0.0, 1.0);
        let green = Vec4::new(0.0, 1.0, 0.0, 0.5);
        let blue = Vec4::new(0.0, 0.0, 1.0, 1.0);
        let (pts, cols) =
            cut_polyline_with_colors(&[Vec3::ZERO, Vec3::X * 2.0], &[red, blue], [0.0, 0.5]).expect("half cut");
        assert_eq!(pts, vec![Vec3::ZERO, Vec3::X]);
        assert_eq!(cols, vec![red, Vec4::new(0.5, 0.0, 0.5, 1.0)]);

        let (pts, cols) =
            cut_polyline_with_colors(&[Vec3::ZERO, Vec3::X, Vec3::X * 2.0], &[red, green, blue], [0.25, 0.75])
                .expect("middle cut");
        assert_eq!(pts, vec![Vec3::X * 0.5, Vec3::X, Vec3::X * 1.5]);
        assert_eq!(cols, vec![red.lerp(green, 0.5), green, green.lerp(blue, 0.5)]);

        let (pts, cols) = cut_polyline_with_colors(&[Vec3::ZERO, Vec3::X], &[red, blue], [0.0, 0.0]).expect("empty");
        assert!(pts.is_empty() && cols.is_empty());

        let (pts, cols) = cut_polyline_with_colors(&[Vec3::ZERO, Vec3::X * 2.0], &[], [0.0, 0.5]).expect("no colors");
        assert_eq!(pts, vec![Vec3::ZERO, Vec3::X]);
        assert!(cols.is_empty());

        let err = cut_polyline_with_colors(&[Vec3::ZERO, Vec3::X], &[red], [0.0, 0.5]).expect_err("mismatch");
        assert!(err.message().contains("colors length (1) must match points length (2)"), "{}", err.message());
    }
}
