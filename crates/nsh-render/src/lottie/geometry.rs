use skia_safe::Matrix;

use super::value::PathValue;
pub(super) use crate::path_tools::{
    Contour, Geom, MergeMode, Pt, Vertex, distance, merge_geoms, offset_geoms, round_corners, to_path,
};
use crate::path_tools::{KAPPA, NEAR, Segment, mix};

const LENGTH_SAMPLES: usize = 32;

pub(super) type Mat = [f64; 6];
pub(super) const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub(super) fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(super) fn mat_translation(x: f64, y: f64) -> Mat {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub(super) fn mat_rotation(radians: f64) -> Mat {
    let (sin, cos) = radians.sin_cos();
    [cos, sin, -sin, cos, 0.0, 0.0]
}

pub(super) fn mat_scaling(x: f64, y: f64) -> Mat {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}

pub(super) fn mat_skew(degrees: f64, axis_degrees: f64) -> Mat {
    let axis = axis_degrees.to_radians();
    let shear = [1.0, 0.0, (-degrees.to_radians()).tan(), 1.0, 0.0, 0.0];
    mat_mul(&mat_rotation(axis), &mat_mul(&shear, &mat_rotation(-axis)))
}

pub(super) fn apply_mat(m: &Mat, p: Pt) -> Pt {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

pub(super) fn mat_is_finite(matrix: &Mat) -> bool {
    matrix.iter().all(|value| value.is_finite())
}

pub(super) fn to_skia_matrix(m: &Mat) -> Matrix {
    Matrix::new_all(m[0] as f32, m[2] as f32, m[4] as f32, m[1] as f32, m[3] as f32, m[5] as f32, 0.0, 0.0, 1.0)
}

impl Contour {
    pub(super) fn length(&self) -> f64 {
        self.segments().map(|segment| Arc::of(segment).length()).sum()
    }

    fn slice(&self, from: f64, to: f64) -> Self {
        let mut points: Vec<Vertex> = Vec::new();
        let mut base = 0.0;
        for segment in self.segments() {
            let arc = Arc::of(segment);
            let length = arc.length();
            let start = (from - base).max(0.0);
            let end = (to - base).min(length);
            base += length;
            if end <= start || length <= 0.0 {
                continue;
            }
            let piece = slice_cubic(&segment, arc.parameter_at(start), arc.parameter_at(end));
            match points.last_mut() {
                Some(last) => last.o = piece[1],
                None => points.push(Vertex { p: piece[0], i: piece[0], o: piece[1] }),
            }
            points.push(Vertex { p: piece[3], i: piece[2], o: piece[3] });
        }
        Self { closed: false, points }
    }
}

pub(super) fn cubic_at(segment: &Segment, t: f64) -> Pt {
    let u = 1.0 - t;
    let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    std::array::from_fn(|axis| (0..4).map(|index| weights[index] * segment[index][axis]).sum())
}

fn cubic_tangent(segment: &Segment, t: f64) -> Pt {
    let u = 1.0 - t;
    let weights = [u * u, 2.0 * u * t, t * t];
    let slope: Pt = std::array::from_fn(|axis| {
        (0..3).map(|index| weights[index] * (segment[index + 1][axis] - segment[index][axis])).sum()
    });
    if slope[0].hypot(slope[1]) > NEAR { slope } else { [segment[3][0] - segment[0][0], segment[3][1] - segment[0][1]] }
}

fn split_cubic(segment: &Segment, t: f64) -> (Segment, Segment) {
    let ab = mix(segment[0], segment[1], t);
    let bc = mix(segment[1], segment[2], t);
    let cd = mix(segment[2], segment[3], t);
    let abc = mix(ab, bc, t);
    let bcd = mix(bc, cd, t);
    let middle = mix(abc, bcd, t);
    ([segment[0], ab, abc, middle], [middle, bcd, cd, segment[3]])
}

fn slice_cubic(segment: &Segment, from: f64, to: f64) -> Segment {
    if from <= 0.0 && to >= 1.0 {
        return *segment;
    }
    let (head, _) = split_cubic(segment, to);
    if to <= 0.0 { head } else { split_cubic(&head, from / to).1 }
}

struct Arc {
    lengths: [f64; LENGTH_SAMPLES + 1],
}

impl Arc {
    fn of(segment: Segment) -> Self {
        let mut lengths = [0.0; LENGTH_SAMPLES + 1];
        let mut previous = segment[0];
        for step in 1..=LENGTH_SAMPLES {
            let next = cubic_at(&segment, step as f64 / LENGTH_SAMPLES as f64);
            lengths[step] = lengths[step - 1] + distance(previous, next);
            previous = next;
        }
        Self { lengths }
    }

    fn length(&self) -> f64 {
        self.lengths[LENGTH_SAMPLES]
    }

    fn parameter_at(&self, length: f64) -> f64 {
        if length <= 0.0 {
            return 0.0;
        }
        if length >= self.length() {
            return 1.0;
        }
        let step = self.lengths.partition_point(|reached| *reached < length);
        let before = self.lengths[step - 1];
        let span = self.lengths[step] - before;
        let fraction = if span > 0.0 { (length - before) / span } else { 0.0 };
        ((step - 1) as f64 + fraction) / LENGTH_SAMPLES as f64
    }
}

fn directed(contour: Contour, reversed: bool) -> Geom {
    vec![if reversed { contour.reversed() } else { contour }]
}

pub(super) fn rect_geom(center: Pt, size: Pt, radius: f64, reversed: bool) -> Geom {
    let (half_width, half_height) = (size[0] / 2.0, size[1] / 2.0);
    let r = radius.min(half_width.abs()).min(half_height.abs()).max(0.0);
    let (x0, y0) = (center[0] - half_width, center[1] - half_height);
    let (x1, y1) = (center[0] + half_width, center[1] + half_height);
    let points = if r <= 0.0 {
        [[x1, y0], [x1, y1], [x0, y1], [x0, y0]].map(Vertex::corner).to_vec()
    } else {
        let k = KAPPA * r;
        let enter = |p: Pt, o: Pt| Vertex { p, i: p, o };
        let leave = |p: Pt, i: Pt| Vertex { p, i, o: p };
        vec![
            leave([x1, y0 + r], [x1, y0 + r - k]),
            enter([x1, y1 - r], [x1, y1 - r + k]),
            leave([x1 - r, y1], [x1 - r + k, y1]),
            enter([x0 + r, y1], [x0 + r - k, y1]),
            leave([x0, y1 - r], [x0, y1 - r + k]),
            enter([x0, y0 + r], [x0, y0 + r - k]),
            leave([x0 + r, y0], [x0 + r - k, y0]),
            enter([x1 - r, y0], [x1 - r + k, y0]),
        ]
    };
    directed(Contour { closed: true, points }, reversed)
}

pub(super) fn ellipse_geom([cx, cy]: Pt, size: Pt, reversed: bool) -> Geom {
    let (rx, ry) = (size[0] / 2.0, size[1] / 2.0);
    let (kx, ky) = (KAPPA * rx, KAPPA * ry);
    let points = vec![
        Vertex { p: [cx, cy - ry], i: [cx - kx, cy - ry], o: [cx + kx, cy - ry] },
        Vertex { p: [cx + rx, cy], i: [cx + rx, cy - ky], o: [cx + rx, cy + ky] },
        Vertex { p: [cx, cy + ry], i: [cx + kx, cy + ry], o: [cx - kx, cy + ry] },
        Vertex { p: [cx - rx, cy], i: [cx - rx, cy + ky], o: [cx - rx, cy - ky] },
    ];
    directed(Contour { closed: true, points }, reversed)
}

pub(super) struct Polystar {
    pub(super) star: bool,
    pub(super) center: Pt,
    pub(super) points: f64,
    pub(super) rotation: f64,
    pub(super) outer: f64,
    pub(super) inner: f64,
    pub(super) outer_roundness: f64,
    pub(super) inner_roundness: f64,
    pub(super) reversed: bool,
}

pub(super) fn polystar_geom(shape: &Polystar) -> Geom {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let corners = shape.points.floor().max(3.0) as usize;
    let count = if shape.star { corners * 2 } else { corners };
    let turn = if shape.reversed { -1.0 } else { 1.0 };
    let points = (0..count)
        .map(|index| {
            let (radius, roundness) = if shape.star && index % 2 == 1 {
                (shape.inner, shape.inner_roundness)
            } else {
                (shape.outer, shape.outer_roundness)
            };
            let angle = shape.rotation.to_radians() - FRAC_PI_2 + turn * TAU * index as f64 / count as f64;
            let (sin, cos) = angle.sin_cos();
            let p = [shape.center[0] + radius * cos, shape.center[1] + radius * sin];
            let parts = if shape.star { 2.0 } else { 4.0 };
            let reach = TAU * radius / (count as f64 * parts) * (roundness / 100.0) * turn;
            Vertex { p, i: [p[0] + reach * sin, p[1] - reach * cos], o: [p[0] - reach * sin, p[1] + reach * cos] }
        })
        .collect();
    vec![Contour { closed: true, points }]
}

pub(super) fn path_geom(value: &PathValue, reversed: bool) -> Geom {
    let points = value
        .v
        .iter()
        .zip(&value.i)
        .zip(&value.o)
        .map(|((p, i), o)| Vertex { p: *p, i: [p[0] + i[0], p[1] + i[1]], o: [p[0] + o[0], p[1] + o[1]] })
        .collect();
    directed(Contour { closed: value.closed, points }, reversed)
}

pub(super) fn transform_geom(geom: &Geom, m: &Mat) -> Geom {
    let place =
        |vertex: &Vertex| Vertex { p: apply_mat(m, vertex.p), i: apply_mat(m, vertex.i), o: apply_mat(m, vertex.o) };
    geom.iter()
        .map(|contour| Contour { closed: contour.closed, points: contour.points.iter().map(place).collect() })
        .collect()
}

fn windows_of(low: f64, high: f64, shift: f64, total: f64) -> Vec<(f64, f64)> {
    let span = (high - low) * total;
    if !span.is_finite() || !shift.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    let begin = (low + shift).rem_euclid(1.0) * total;
    let end = begin + span;
    if end <= total { vec![(begin, end)] } else { vec![(begin, total), (0.0, end - total)] }
}

fn trimmed(contour: &Contour, windows: &[(f64, f64)], base: f64, length: f64) -> Vec<Contour> {
    let mut pieces: Vec<Contour> = Vec::new();
    for (from, to) in windows {
        let from = (from - base).max(0.0);
        let to = (to - base).min(length);
        if from <= 0.0 && to >= length {
            return vec![contour.clone()];
        }
        if to <= from {
            continue;
        }
        let piece = contour.slice(from, to);
        if piece.points.len() < 2 {
            continue;
        }
        let meets = contour.closed
            && pieces.last().and_then(|last| last.points.last()).is_some_and(|end| end.p == piece.points[0].p);
        match pieces.last_mut() {
            Some(last) if meets => {
                if let Some(seam) = last.points.last_mut() {
                    seam.o = piece.points[0].o;
                }
                last.points.extend_from_slice(&piece.points[1..]);
            }
            _ => pieces.push(piece),
        }
    }
    pieces
}

pub(super) fn trim_geoms(geoms: &mut [&mut Geom], start_pct: f64, end_pct: f64, offset_deg: f64, joined: bool) {
    let clean = |value: f64| if value.is_nan() { 0.0 } else { value.clamp(0.0, 100.0) / 100.0 };
    let (start, end) = (clean(start_pct), clean(end_pct));
    let (low, high) = (start.min(end), start.max(end));
    if low <= 0.0 && high >= 1.0 {
        return;
    }
    let shift = if offset_deg.is_finite() { offset_deg / 360.0 } else { 0.0 };
    let totals: Vec<f64> = geoms.iter().map(|geom| geom.iter().map(Contour::length).sum()).collect();
    let whole: f64 = totals.iter().sum();
    let mut base = 0.0;
    for (geom, total) in geoms.iter_mut().zip(totals) {
        if !joined {
            base = 0.0;
        }
        let windows = windows_of(low, high, shift, if joined { whole } else { total });
        let mut kept = Vec::new();
        for contour in geom.iter() {
            let length = contour.length();
            kept.extend(trimmed(contour, &windows, base, length));
            base += length;
        }
        **geom = kept;
    }
}

pub(super) fn pucker_bloat(geom: &mut Geom, amount_pct: f64) {
    let amount = amount_pct / 100.0;
    if !amount.is_finite() || amount == 0.0 {
        return;
    }
    for contour in geom {
        let count = contour.points.len() as f64;
        let sum = contour.points.iter().fold([0.0, 0.0], |sum, v| [sum[0] + v.p[0], sum[1] + v.p[1]]);
        let center = [sum[0] / count, sum[1] / count];
        for vertex in &mut contour.points {
            vertex.p = mix(vertex.p, center, amount);
            vertex.i = mix(vertex.i, center, -amount);
            vertex.o = mix(vertex.o, center, -amount);
        }
    }
}

pub(super) fn zig_zag(geom: &mut Geom, amplitude: f64, ridges: f64, smooth: bool) {
    if !amplitude.is_finite() || amplitude == 0.0 {
        return;
    }
    let ridges = ridges.round().max(0.0) as usize;
    let parts = (ridges + 1) as f64;
    for contour in geom {
        let count = contour.points.len();
        if count < 2 {
            continue;
        }
        let mut points = Vec::with_capacity(count * (ridges + 1));
        let mut side = 1.0;
        let mut push = |at: Pt, along: Pt, before: f64, after: f64| {
            let length = along[0].hypot(along[1]);
            let unit = if length > 0.0 { [along[0] / length, along[1] / length] } else { [0.0, 0.0] };
            let p = [at[0] - unit[1] * side * amplitude, at[1] + unit[0] * side * amplitude];
            let handle = |reach: f64| [p[0] + unit[0] * reach, p[1] + unit[1] * reach];
            points.push(if smooth {
                Vertex { p, i: handle(-before / (parts * 2.0)), o: handle(after / (parts * 2.0)) }
            } else {
                Vertex::corner(p)
            });
            side = -side;
        };
        for (index, vertex) in contour.points.iter().enumerate() {
            let first = !contour.closed && index == 0;
            let last = !contour.closed && index == count - 1;
            let before = if first { vertex.p } else { contour.points[(index + count - 1) % count].p };
            let after = if last { vertex.p } else { contour.points[(index + 1) % count].p };
            push(
                vertex.p,
                [after[0] - before[0], after[1] - before[1]],
                distance(before, vertex.p),
                distance(vertex.p, after),
            );
            if last {
                continue;
            }
            let segment = contour.segment(index);
            let reach = distance(segment[0], segment[3]);
            for ridge in 1..=ridges {
                let t = ridge as f64 / parts;
                push(cubic_at(&segment, t), cubic_tangent(&segment, t), reach, reach);
            }
        }
        contour.points = points;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skia_safe::PaintJoin;

    use crate::path_tools::signed_area;

    fn square(size: f64) -> Geom {
        rect_geom([0.0, 0.0], [size, size], 0.0, false)
    }

    fn area(geom: &Geom) -> f64 {
        geom.iter().map(signed_area).sum()
    }

    fn trim(geom: &mut Geom, start: f64, end: f64, offset: f64) {
        trim_geoms(&mut [geom], start, end, offset, false);
    }

    fn near(actual: f64, expected: f64, slack: f64) {
        assert!((actual - expected).abs() <= slack, "{actual} is not within {slack} of {expected}");
    }

    #[test]
    fn a_merge_keeps_the_curves_of_its_paths() {
        let left = ellipse_geom([0.0, 0.0], [100.0, 100.0], false);
        let right = ellipse_geom([50.0, 0.0], [100.0, 100.0], false);
        let circle = std::f64::consts::PI * 2500.0;
        let lens = 2.0 * 2500.0 * (0.5f64).acos() - 25.0 * 7500.0f64.sqrt();
        let merged = |mode| area(&merge_geoms(&[left.clone(), right.clone()], mode).unwrap()).abs();
        near(merged(MergeMode::Add), 2.0 * circle - lens, 25.0);
        near(merged(MergeMode::Intersect), lens, 25.0);
        near(merged(MergeMode::Subtract), circle - lens, 25.0);
    }

    #[test]
    fn a_plain_merge_joins_paths_without_a_boolean() {
        let merged = merge_geoms(&[square(10.0), square(4.0)], MergeMode::Merge).unwrap();
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn a_trim_across_the_start_of_a_closed_path_leaves_no_seam() {
        let mut geom = square(10.0);
        trim(&mut geom, 0.0, 50.0, 270.0);
        assert_eq!(geom.len(), 1, "{geom:?}");
        near(geom[0].length(), 20.0, 1.0e-6);
        assert_eq!(geom[0].points[0].p, [-5.0, -5.0]);
    }

    #[test]
    fn a_trim_is_clamped_to_the_path() {
        let mut geom = square(8.0);
        trim(&mut geom, 100.0, 200.0, 0.0);
        assert!(geom.is_empty());
        let mut geom = square(8.0);
        trim(&mut geom, 0.0, 100.0, 90.0);
        assert_eq!(geom, square(8.0));
    }

    #[test]
    fn a_joined_trim_runs_through_the_paths_in_order() {
        let mut first = square(10.0);
        let mut second = square(10.0);
        trim_geoms(&mut [&mut first, &mut second], 0.0, 50.0, 0.0, true);
        assert_eq!(first, square(10.0));
        assert!(second.is_empty());
    }

    #[test]
    fn an_offset_grows_an_outline_and_shrinks_its_hole() {
        let mut outer = square(20.0);
        let mut hole = rect_geom([0.0, 0.0], [10.0, 10.0], 0.0, true);
        offset_geoms(&mut [&mut outer, &mut hole], 2.0, PaintJoin::Miter, 4.0);
        near(area(&outer).abs(), 24.0 * 24.0, 0.1);
        near(area(&hole).abs(), 6.0 * 6.0, 0.1);
        assert!(area(&outer) * area(&hole) < 0.0, "the hole stays a hole");
        let mut inset = square(20.0);
        offset_geoms(&mut [&mut inset], -3.0, PaintJoin::Miter, 4.0);
        near(area(&inset).abs(), 14.0 * 14.0, 0.1);
    }

    #[test]
    fn an_offset_open_path_becomes_an_outline() {
        let value =
            PathValue { closed: false, v: vec![[0.0, 0.0], [10.0, 0.0]], i: vec![[0.0; 2]; 2], o: vec![[0.0; 2]; 2] };
        let mut line = path_geom(&value, false);
        offset_geoms(&mut [&mut line], 3.0, PaintJoin::Miter, 4.0);
        near(area(&line).abs(), 60.0, 0.1);
    }

    #[test]
    fn round_corners_leave_curved_vertices_and_open_ends() {
        let mut rounded = square(20.0);
        round_corners(&mut rounded, 4.0);
        assert_eq!(rounded[0].points.len(), 8);
        near(area(&rounded).abs(), 400.0 - (4.0 - std::f64::consts::PI) * 16.0, 0.1);
        let mut circle = ellipse_geom([0.0, 0.0], [20.0, 20.0], false);
        let before = circle.clone();
        round_corners(&mut circle, 4.0);
        assert_eq!(circle, before);
        let mut open = square(20.0);
        open[0].closed = false;
        round_corners(&mut open, 4.0);
        assert_eq!(open[0].points.len(), 6);
    }

    #[test]
    fn a_round_star_bends_and_a_reversed_one_turns_back() {
        let star = |outer_roundness: f64, reversed: bool| {
            polystar_geom(&Polystar {
                star: false,
                center: [0.0, 0.0],
                points: 4.0,
                rotation: 0.0,
                outer: 10.0,
                inner: 0.0,
                outer_roundness,
                inner_roundness: 0.0,
                reversed,
            })
        };
        near(area(&star(0.0, false)), 200.0, 1.0e-6);
        assert!(area(&star(100.0, false)) > 270.0);
        near(area(&star(100.0, false)) + area(&star(100.0, true)), 0.0, 1.0e-6);
        near(star(100.0, false)[0].points[0].o[0], std::f64::consts::TAU * 10.0 / 16.0, 1.0e-9);
    }

    #[test]
    fn pucker_pulls_vertices_in_and_pushes_handles_out() {
        let mut geom = square(10.0);
        pucker_bloat(&mut geom, 50.0);
        assert_eq!(geom[0].points[0], Vertex { p: [2.5, -2.5], i: [7.5, -7.5], o: [7.5, -7.5] });
    }

    #[test]
    fn a_zig_zag_alternates_around_the_path() {
        let value =
            PathValue { closed: false, v: vec![[0.0, 0.0], [40.0, 0.0]], i: vec![[0.0; 2]; 2], o: vec![[0.0; 2]; 2] };
        let mut line = path_geom(&value, false);
        zig_zag(&mut line, 5.0, 3.0, false);
        let heights: Vec<f64> = line[0].points.iter().map(|vertex| vertex.p[1]).collect();
        assert_eq!(heights, [5.0, -5.0, 5.0, -5.0, 5.0]);
        assert_eq!(line[0].points[2].p[0], 20.0);
        zig_zag(&mut line, 0.0, 3.0, false);
        assert_eq!(line[0].points.len(), 5);
    }
}
