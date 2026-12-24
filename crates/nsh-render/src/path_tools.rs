use skia_safe::{
    Matrix, Paint as SkPaint, PaintJoin, PaintStyle, Path, PathBuilder, PathFillType, PathOp, PathVerb, Point,
    path_utils::fill_path_with_paint,
};

pub(crate) const KAPPA: f64 = 0.5522847498;
pub(crate) const NEAR: f64 = 1.0e-6;
const OUTLINE_PRECISION: f32 = 16.0;
const MITER_LIMIT: f64 = 4.0;

pub(crate) type Pt = [f64; 2];
pub(crate) type Segment = [Pt; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct Subpath {
    pub start: [f64; 2],
    pub curves: Vec<[f64; 6]>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathBoolean {
    Union,
    Difference,
    Intersect,
    Exclude,
}

pub fn offset_path(path: &[Subpath], amount: f64, join: OffsetJoin) -> Vec<Subpath> {
    let join = match join {
        OffsetJoin::Miter => PaintJoin::Miter,
        OffsetJoin::Round => PaintJoin::Round,
        OffsetJoin::Bevel => PaintJoin::Bevel,
    };
    let mut geom = geom_of(path);
    offset_geoms(&mut [&mut geom], amount, join, MITER_LIMIT);
    subpaths_of(&geom)
}

pub fn round_path(path: &[Subpath], radius: f64) -> Vec<Subpath> {
    let mut geom = geom_of(path);
    round_corners(&mut geom, radius);
    subpaths_of(&geom)
}

pub fn combine_paths(a: &[Subpath], b: &[Subpath], operation: PathBoolean) -> Result<Vec<Subpath>, String> {
    let mode = match operation {
        PathBoolean::Union => MergeMode::Add,
        PathBoolean::Difference => MergeMode::Subtract,
        PathBoolean::Intersect => MergeMode::Intersect,
        PathBoolean::Exclude => MergeMode::Exclude,
    };
    merge_geoms(&[geom_of(a), geom_of(b)], mode).map(|geom| subpaths_of(&geom))
}

fn geom_of(path: &[Subpath]) -> Geom {
    path.iter()
        .filter(|subpath| !subpath.curves.is_empty())
        .map(|subpath| {
            let mut points = vec![Vertex::corner(subpath.start)];
            for &[ax, ay, bx, by, x, y] in &subpath.curves {
                let (mut out, mut into, end) = ([ax, ay], [bx, by], [x, y]);
                if let Some(last) = points.last_mut() {
                    if distance(out, mix(last.p, end, 1.0 / 3.0)) < NEAR
                        && distance(into, mix(last.p, end, 2.0 / 3.0)) < NEAR
                    {
                        (out, into) = (last.p, end);
                    }
                    last.o = out;
                }
                points.push(Vertex { p: end, i: into, o: end });
            }
            if subpath.closed && points.len() > 1 && distance(points[0].p, points[points.len() - 1].p) < NEAR {
                let seam = points.remove(points.len() - 1);
                points[0].i = seam.i;
            }
            Contour { closed: subpath.closed, points }
        })
        .collect()
}

fn subpaths_of(geom: &Geom) -> Vec<Subpath> {
    geom.iter()
        .filter_map(|contour| {
            let start = contour.points.first()?.p;
            let curves = contour
                .segments()
                .map(|[from, mut out, mut into, to]| {
                    if out == from && into == to {
                        (out, into) = (mix(from, to, 1.0 / 3.0), mix(from, to, 2.0 / 3.0));
                    }
                    [out[0], out[1], into[0], into[1], to[0], to[1]]
                })
                .collect();
            Some(Subpath { start, curves, closed: contour.closed })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Vertex {
    pub(crate) p: Pt,
    pub(crate) i: Pt,
    pub(crate) o: Pt,
}

impl Vertex {
    pub(crate) fn corner(p: Pt) -> Self {
        Self { p, i: p, o: p }
    }

    fn is_corner(&self) -> bool {
        distance(self.p, self.i) < NEAR && distance(self.p, self.o) < NEAR
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Contour {
    pub(crate) closed: bool,
    pub(crate) points: Vec<Vertex>,
}

pub(crate) type Geom = Vec<Contour>;

impl Contour {
    fn segment_count(&self) -> usize {
        if self.closed { self.points.len() } else { self.points.len().saturating_sub(1) }
    }

    pub(crate) fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        (0..self.segment_count()).map(|index| self.segment(index))
    }

    pub(crate) fn segment(&self, index: usize) -> Segment {
        let from = self.points[index];
        let to = self.points[(index + 1) % self.points.len()];
        [from.p, from.o, to.i, to.p]
    }

    pub(crate) fn reversed(&self) -> Self {
        let turn = |vertex: &Vertex| Vertex { p: vertex.p, i: vertex.o, o: vertex.i };
        let mut points: Vec<Vertex> = self.points.iter().rev().map(turn).collect();
        if self.closed && !points.is_empty() {
            points.rotate_right(1);
        }
        Self { closed: self.closed, points }
    }
}

pub(crate) fn distance(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(crate) fn mix(a: Pt, b: Pt, t: f64) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

pub(crate) fn round_corners(geom: &mut Geom, radius: f64) {
    if radius.is_nan() || radius <= 0.0 {
        return;
    }
    for contour in geom {
        let count = contour.points.len();
        if count < 2 {
            continue;
        }
        let mut points = Vec::with_capacity(count * 2);
        for (index, vertex) in contour.points.iter().enumerate() {
            let at_end = !contour.closed && (index == 0 || index == count - 1);
            if at_end || !vertex.is_corner() {
                points.push(*vertex);
                continue;
            }
            let before = contour.points[(index + count - 1) % count].p;
            let after = contour.points[(index + 1) % count].p;
            let cut = |other: Pt| {
                let reach = distance(vertex.p, other);
                if reach > 0.0 { (reach / 2.0).min(radius) / reach } else { 0.0 }
            };
            let entry = mix(vertex.p, before, cut(before));
            let exit = mix(vertex.p, after, cut(after));
            points.push(Vertex { p: entry, i: entry, o: mix(entry, vertex.p, KAPPA) });
            points.push(Vertex { p: exit, i: mix(exit, vertex.p, KAPPA), o: exit });
        }
        contour.points = points;
    }
}

pub(crate) fn signed_area(contour: &Contour) -> f64 {
    let cross = |a: Pt, b: Pt| a[0] * b[1] - b[0] * a[1];
    let beside = |[start, first, second, end]: Segment| {
        let [a, b, c] = [first, second, end].map(|point| [point[0] - start[0], point[1] - start[1]]);
        cross(start, end) / 2.0 + 0.15 * (cross(a, b) + cross(a, c) + 2.0 * cross(b, c))
    };
    contour.segments().map(beside).sum()
}

pub(crate) fn offset_geoms(geoms: &mut [&mut Geom], amount: f64, join: PaintJoin, miter: f64) {
    if !amount.is_finite() || amount == 0.0 {
        return;
    }
    let solids: Vec<(Path, f64)> = geoms
        .iter()
        .flat_map(|geom| geom.iter())
        .filter(|contour| contour.closed)
        .map(|contour| (to_path(std::iter::once(contour), false), signed_area(contour)))
        .collect();
    for geom in geoms {
        let mut grown = Vec::new();
        for contour in geom.iter() {
            let Some(start) = contour.points.first() else {
                continue;
            };
            let outline = outline_of(contour, amount.abs() * 2.0, join, miter);
            if !contour.closed {
                grown.extend(from_path(&outline));
                continue;
            }
            let area = signed_area(contour);
            let at = Point::new(start.p[0] as f32, start.p[1] as f32);
            let is_hole = solids
                .iter()
                .any(|(solid, other)| other * area < 0.0 && other.abs() > area.abs() && solid.contains(at));
            let grows = (amount > 0.0) != is_hole;
            let body = to_path(std::iter::once(contour), false);
            let operation = if grows { PathOp::Union } else { PathOp::Difference };
            let result = body.op(&outline, operation).and_then(|path| path.as_winding()).unwrap_or(body);
            let mut moved = from_path(&result);
            if moved.iter().map(signed_area).sum::<f64>() * area < 0.0 {
                moved = moved.iter().map(Contour::reversed).collect();
            }
            grown.extend(moved);
        }
        **geom = grown;
    }
}

fn outline_of(contour: &Contour, width: f64, join: PaintJoin, miter: f64) -> Path {
    let mut paint = SkPaint::default();
    paint.set_style(PaintStyle::Stroke).set_stroke_width(width as f32).set_stroke_join(join);
    paint.set_stroke_miter(miter as f32);
    let path = to_path(std::iter::once(contour), false);
    let mut outline = PathBuilder::new();
    fill_path_with_paint(&path, &paint, &mut outline, None, Matrix::scale((OUTLINE_PRECISION, OUTLINE_PRECISION)));
    let outline = outline.detach();
    outline.simplify().and_then(|path| path.as_winding()).unwrap_or(outline)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MergeMode {
    Merge,
    Add,
    Subtract,
    Intersect,
    Exclude,
}

pub(crate) fn merge_geoms(geoms: &[Geom], mode: MergeMode) -> Result<Geom, String> {
    let operation = match mode {
        MergeMode::Merge => return Ok(geoms.concat()),
        MergeMode::Add => PathOp::Union,
        MergeMode::Subtract => PathOp::Difference,
        MergeMode::Intersect => PathOp::Intersect,
        MergeMode::Exclude => PathOp::XOR,
    };
    let mut paths = geoms.iter().map(|geom| to_path(geom, false));
    let Some(mut merged) = paths.next() else {
        return Ok(Vec::new());
    };
    for path in paths {
        merged = merged.op(&path, operation).ok_or("a merge of these paths cannot be computed")?;
    }
    Ok(from_path(&merged.as_winding().unwrap_or(merged)))
}

pub(crate) fn to_path<'a>(contours: impl IntoIterator<Item = &'a Contour>, even_odd: bool) -> Path {
    let mut builder =
        PathBuilder::new_with_fill_type(if even_odd { PathFillType::EvenOdd } else { PathFillType::Winding });
    let point = |p: Pt| Point::new(p[0] as f32, p[1] as f32);
    for contour in contours {
        if contour.points.len() < 2 {
            continue;
        }
        builder.move_to(point(contour.points[0].p));
        for [start, out, into, end] in contour.segments() {
            if start == out && into == end {
                builder.line_to(point(end));
            } else {
                builder.cubic_to(point(out), point(into), point(end));
            }
        }
        if contour.closed {
            builder.close();
        }
    }
    builder.detach()
}

pub(crate) fn from_path(path: &Path) -> Geom {
    let mut geom: Geom = Vec::new();
    let mut points: Vec<Vertex> = Vec::new();
    let flat = |point: &Point| [f64::from(point.x), f64::from(point.y)];
    let finish = |points: &mut Vec<Vertex>, closed: bool, geom: &mut Geom| {
        let mut points = std::mem::take(points);
        if closed && points.len() > 1 && distance(points[0].p, points[points.len() - 1].p) < NEAR {
            let seam = points.remove(points.len() - 1);
            points[0].i = seam.i;
        }
        if points.len() > 1 {
            geom.push(Contour { closed, points });
        }
    };
    let bend = |points: &mut Vec<Vertex>, out: Pt, into: Pt, end: Pt| {
        if let Some(last) = points.last_mut() {
            last.o = out;
        }
        points.push(Vertex { p: end, i: into, o: end });
    };
    let quad = |points: &mut Vec<Vertex>, control: Pt, end: Pt| {
        if let Some(start) = points.last().map(|last| last.p) {
            bend(points, mix(start, control, 2.0 / 3.0), mix(end, control, 2.0 / 3.0), end);
        }
    };
    for record in path.iter() {
        let at = record.points();
        match record.verb() {
            PathVerb::Move => {
                finish(&mut points, false, &mut geom);
                points.push(Vertex::corner(flat(&at[0])));
            }
            PathVerb::Line => points.push(Vertex::corner(flat(&at[1]))),
            PathVerb::Quad => quad(&mut points, flat(&at[1]), flat(&at[2])),
            PathVerb::Conic => {
                let mut quads = [Point::default(); 9];
                let count = Path::convert_conic_to_quads(at[0], at[1], at[2], record.conic_weight(), &mut quads, 2)
                    .unwrap_or(0);
                for pair in quads[1..=count * 2].as_chunks::<2>().0 {
                    quad(&mut points, flat(&pair[0]), flat(&pair[1]));
                }
            }
            PathVerb::Cubic => bend(&mut points, flat(&at[1]), flat(&at[2]), flat(&at[3])),
            PathVerb::Close => finish(&mut points, true, &mut geom),
        }
    }
    finish(&mut points, false, &mut geom);
    geom
}
