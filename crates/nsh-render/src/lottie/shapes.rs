use serde_json::Value;
use skia_safe::{PaintCap, PaintJoin};

use super::{
    eval::{Cx, unit},
    geometry::{
        Geom, IDENTITY, Mat, MergeMode, Polystar, ellipse_geom, mat_is_finite, mat_mul, mat_rotation, mat_scaling,
        mat_skew, mat_translation, merge_geoms, offset_geoms, path_geom, polystar_geom, pucker_bloat, rect_geom,
        round_corners, transform_geom, trim_geoms, zig_zag,
    },
    json::{Object, integer_of, name_of, number_of, rec_of},
    paint::{Blend, ColorDef, FillStyle, NORMAL},
    value::{PathProp, VecProp, path_prop, prop_or},
};

const MAX_SHAPE_DEPTH: usize = 64;
const MAX_COPIES: f64 = 1000.0;
const MAX_POLYSTAR_POINTS: f64 = 10000.0;
const MAX_RIDGES: f64 = 1000.0;

#[derive(Clone)]
pub(super) struct Transform2d {
    anchor: VecProp,
    position: VecProp,
    split: Option<(VecProp, VecProp)>,
    scale: VecProp,
    rotation: VecProp,
    skew: VecProp,
    skew_axis: VecProp,
    opacity: VecProp,
}

impl Transform2d {
    fn parse(raw: &Object, where_: &str) -> Result<Self, String> {
        Ok(Self {
            anchor: prop_or(raw, "a", where_, &[0.0, 0.0])?,
            split: split_position(raw, where_)?,
            position: if is_split(raw) {
                VecProp::fixed(vec![0.0, 0.0])
            } else {
                prop_or(raw, "p", where_, &[0.0, 0.0])?
            },
            scale: prop_or(raw, "s", where_, &[100.0, 100.0])?,
            rotation: prop_or(raw, "r", where_, &[0.0])?,
            skew: prop_or(raw, "sk", where_, &[0.0])?,
            skew_axis: prop_or(raw, "sa", where_, &[0.0])?,
            opacity: prop_or(raw, "o", where_, &[100.0])?,
        })
    }

    fn at(&self, cx: &Cx<'_>, time: f64) -> (Mat, f64) {
        let [ax, ay] = cx.pair(&self.anchor, time);
        let [px, py] = match &self.split {
            Some((x, y)) => [cx.num(x, time), cx.num(y, time)],
            None => cx.pair(&self.position, time),
        };
        let [sx, sy] = scale_pair(&cx.vec(&self.scale, time));
        let turn = mat_rotation(cx.num(&self.rotation, time).to_radians());
        let skew = mat_skew(cx.num(&self.skew, time), cx.num(&self.skew_axis, time));
        let inner = mat_mul(&mat_scaling(sx, sy), &mat_translation(-ax, -ay));
        let matrix = mat_mul(&mat_translation(px, py), &mat_mul(&turn, &mat_mul(&skew, &inner)));
        (matrix, cx.ratio(&self.opacity, time))
    }
}

pub(super) fn is_split(raw: &Object) -> bool {
    raw.get("p").and_then(|p| p.get("s")) == Some(&Value::Bool(true))
}

pub(super) fn split_position(raw: &Object, where_: &str) -> Result<Option<(VecProp, VecProp)>, String> {
    if !is_split(raw) {
        return Ok(None);
    }
    let position = rec_of(&raw["p"], where_)?;
    let label = format!("{where_} position");
    Ok(Some((prop_or(position, "x", &label, &[0.0])?, prop_or(position, "y", &label, &[0.0])?)))
}

pub(super) fn scale_pair(scale: &[f64]) -> [f64; 2] {
    let x = scale.first().copied().unwrap_or(100.0);
    [x / 100.0, scale.get(1).copied().unwrap_or(x) / 100.0]
}

#[derive(Clone)]
struct StrokeDef {
    width: VecProp,
    cap: PaintCap,
    join: PaintJoin,
    miter: VecProp,
    dashes: Vec<VecProp>,
    dash_offset: Option<VecProp>,
}

#[derive(Clone)]
struct RepeatDef {
    copies: VecProp,
    offset: VecProp,
    first_on_top: bool,
    anchor: VecProp,
    position: VecProp,
    scale: VecProp,
    rotation: VecProp,
    start: VecProp,
    end: VecProp,
}

#[derive(Clone)]
struct PolystarDef {
    star: bool,
    reversed: bool,
    position: VecProp,
    points: VecProp,
    rotation: VecProp,
    outer: VecProp,
    inner: VecProp,
    outer_roundness: VecProp,
    inner_roundness: VecProp,
}

#[derive(Clone)]
struct PaintDef {
    color: ColorDef,
    opacity: VecProp,
    even_odd: bool,
    stroke: Option<StrokeDef>,
    blend: Blend,
}

#[derive(Clone)]
enum Modifier {
    Trim { start: VecProp, end: VecProp, offset: VecProp, joined: bool },
    Round { radius: VecProp },
    Pucker { amount: VecProp },
    ZigZag { size: VecProp, ridges: VecProp, points: VecProp },
    Offset { amount: VecProp, join: PaintJoin, miter: VecProp },
}

#[derive(Clone)]
enum ShapeItem {
    Group { items: Vec<ShapeItem>, transform: Box<Transform2d>, blend: Blend },
    Path { path: PathProp, reversed: bool },
    Rect { position: VecProp, size: VecProp, roundness: VecProp, reversed: bool },
    Ellipse { position: VecProp, size: VecProp, reversed: bool },
    Polystar(Box<PolystarDef>),
    Paint(Box<PaintDef>),
    Modify(Box<Modifier>),
    Merge(MergeMode),
    Repeat(Box<RepeatDef>),
}

#[derive(Clone)]
pub(super) struct Shapes(Vec<ShapeItem>);

impl Shapes {
    pub(super) fn parse(list: Option<&Value>, where_: &str) -> Result<Self, String> {
        let list = list.and_then(Value::as_array).ok_or_else(|| format!("Lottie: {where_} has no list of shapes"))?;
        Ok(Self(items_of(list, where_, 0)?.0))
    }

    pub(super) fn at(&self, cx: &Cx<'_>, time: f64) -> Result<Picture, String> {
        let mut leaves = Vec::new();
        let nodes = evaluate(&self.0, cx, time, &mut leaves)?.nodes;
        Ok(Picture { leaves, nodes })
    }
}

pub(super) fn join_of(value: Option<&Value>, where_: &str) -> Result<PaintJoin, String> {
    Ok(match integer_of(value, &format!("{where_} line join"), 2)? {
        1 => PaintJoin::Miter,
        2 => PaintJoin::Round,
        3 => PaintJoin::Bevel,
        other => return Err(format!("Lottie: {where_} has an unknown line join {other}")),
    })
}

fn cap_of(value: Option<&Value>, where_: &str) -> Result<PaintCap, String> {
    Ok(match integer_of(value, &format!("{where_} line cap"), 2)? {
        1 => PaintCap::Butt,
        2 => PaintCap::Round,
        3 => PaintCap::Square,
        other => return Err(format!("Lottie: {where_} has an unknown line cap {other}")),
    })
}

fn stroke_of(raw: &Object, where_: &str) -> Result<StrokeDef, String> {
    let mut dashes = Vec::new();
    let mut dash_offset = None;
    for entry in raw.get("d").and_then(Value::as_array).into_iter().flatten() {
        let label = format!("{where_} dash");
        let dash = rec_of(entry, &label)?;
        let value = prop_or(dash, "v", &label, &[0.0])?;
        match dash.get("n").and_then(Value::as_str).unwrap_or("d") {
            "d" | "g" => dashes.push(value),
            "o" => dash_offset = Some(value),
            other => return Err(format!("Lottie: {where_} dash kind {other:?} is not supported")),
        }
    }
    let miter = number_of(raw.get("ml"), &format!("{where_} miter limit"), 4.0)?;
    Ok(StrokeDef {
        width: prop_or(raw, "w", where_, &[1.0])?,
        cap: cap_of(raw.get("lc"), where_)?,
        join: join_of(raw.get("lj"), where_)?,
        miter: prop_or(raw, "ml2", where_, &[miter])?,
        dashes,
        dash_offset,
    })
}

fn paint_of(raw: &Object, gradient: bool, stroke: bool, where_: &str) -> Result<ShapeItem, String> {
    Ok(ShapeItem::Paint(Box::new(PaintDef {
        color: if gradient { ColorDef::gradient(raw, where_)? } else { ColorDef::solid(raw, where_)? },
        opacity: prop_or(raw, "o", where_, &[100.0])?,
        even_odd: !stroke && integer_of(raw.get("r"), &format!("{where_} fill rule"), 1)? == 2,
        stroke: stroke.then(|| stroke_of(raw, where_)).transpose()?,
        blend: Blend::parse(raw.get("bm"), where_)?,
    })))
}

fn repeat_of(raw: &Object, where_: &str) -> Result<RepeatDef, String> {
    let step = raw.get("tr").and_then(Value::as_object).ok_or_else(|| format!("Lottie: {where_} has no transform"))?;
    Ok(RepeatDef {
        copies: prop_or(raw, "c", where_, &[1.0])?,
        offset: prop_or(raw, "o", where_, &[0.0])?,
        first_on_top: number_of(raw.get("m"), &format!("{where_} order"), 1.0)? != 2.0,
        anchor: prop_or(step, "a", where_, &[0.0, 0.0])?,
        position: prop_or(step, "p", where_, &[0.0, 0.0])?,
        scale: prop_or(step, "s", where_, &[100.0, 100.0])?,
        rotation: prop_or(step, "r", where_, &[0.0])?,
        start: prop_or(step, "so", where_, &[100.0])?,
        end: prop_or(step, "eo", where_, &[100.0])?,
    })
}

fn polystar_of(raw: &Object, reversed: bool, where_: &str) -> Result<ShapeItem, String> {
    let points = prop_or(raw, "pt", where_, &[5.0])?;
    if let Some(count) =
        points.values().filter_map(|value| value.first()).find(|count| !(0.0..=MAX_POLYSTAR_POINTS).contains(*count))
    {
        return Err(format!(
            "Lottie: {where_} polystar has {count} points, outside the limit of 0 to {MAX_POLYSTAR_POINTS}"
        ));
    }
    Ok(ShapeItem::Polystar(Box::new(PolystarDef {
        star: match integer_of(raw.get("sy"), &format!("{where_} star type"), 1)? {
            1 => true,
            2 => false,
            other => return Err(format!("Lottie: {where_} star type {other} is not supported")),
        },
        reversed,
        position: prop_or(raw, "p", where_, &[0.0, 0.0])?,
        points,
        rotation: prop_or(raw, "r", where_, &[0.0])?,
        outer: prop_or(raw, "or", where_, &[0.0])?,
        inner: prop_or(raw, "ir", where_, &[0.0])?,
        outer_roundness: prop_or(raw, "os", where_, &[0.0])?,
        inner_roundness: prop_or(raw, "is", where_, &[0.0])?,
    })))
}

fn items_of(list: &[Value], owner: &str, depth: usize) -> Result<(Vec<ShapeItem>, Option<Transform2d>), String> {
    if depth > MAX_SHAPE_DEPTH {
        return Err(format!("Lottie: {owner} nests its groups deeper than {MAX_SHAPE_DEPTH}"));
    }
    let mut items = Vec::with_capacity(list.len());
    let mut transform = None;
    for entry in list {
        let raw = rec_of(entry, &format!("{owner} shape"))?;
        let ty = raw.get("ty").and_then(Value::as_str).unwrap_or("");
        let where_ = format!("{owner} shape {:?}", name_of(raw, ty));
        let where_ = where_.as_str();
        if raw.get("hd") == Some(&Value::Bool(true)) && ty != "tr" {
            continue;
        }
        let reversed = raw.get("d").and_then(Value::as_f64) == Some(3.0);
        let modify = |modifier: Modifier| ShapeItem::Modify(Box::new(modifier));
        items.push(match ty {
            "gr" => {
                let inner = raw.get("it").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                let (items, transform) = items_of(inner, owner, depth + 1)?;
                let transform = match transform {
                    Some(transform) => transform,
                    None => Transform2d::parse(&Object::new(), where_)?,
                };
                ShapeItem::Group { items, transform: Box::new(transform), blend: Blend::parse(raw.get("bm"), where_)? }
            }
            "tr" => {
                transform = Some(Transform2d::parse(raw, where_)?);
                continue;
            }
            "no" => continue,
            "sh" => {
                let path = raw.get("ks").ok_or_else(|| format!("Lottie: {where_} has no path"))?;
                ShapeItem::Path { path: path_prop(path, &format!("{where_} path"))?, reversed }
            }
            "rc" => ShapeItem::Rect {
                position: prop_or(raw, "p", where_, &[0.0, 0.0])?,
                size: prop_or(raw, "s", where_, &[0.0, 0.0])?,
                roundness: prop_or(raw, "r", where_, &[0.0])?,
                reversed,
            },
            "el" => ShapeItem::Ellipse {
                position: prop_or(raw, "p", where_, &[0.0, 0.0])?,
                size: prop_or(raw, "s", where_, &[0.0, 0.0])?,
                reversed,
            },
            "sr" => polystar_of(raw, reversed, where_)?,
            "fl" => paint_of(raw, false, false, where_)?,
            "gf" => paint_of(raw, true, false, where_)?,
            "st" => paint_of(raw, false, true, where_)?,
            "gs" => paint_of(raw, true, true, where_)?,
            "tm" => modify(Modifier::Trim {
                start: prop_or(raw, "s", where_, &[0.0])?,
                end: prop_or(raw, "e", where_, &[100.0])?,
                offset: prop_or(raw, "o", where_, &[0.0])?,
                joined: match integer_of(raw.get("m"), &format!("{where_} trim mode"), 1)? {
                    1 => false,
                    2 => true,
                    other => return Err(format!("Lottie: {where_} trim mode {other} is not supported")),
                },
            }),
            "rd" => modify(Modifier::Round { radius: prop_or(raw, "r", where_, &[0.0])? }),
            "pb" => modify(Modifier::Pucker { amount: prop_or(raw, "a", where_, &[0.0])? }),
            "zz" => modify(Modifier::ZigZag {
                size: prop_or(raw, "s", where_, &[0.0])?,
                ridges: prop_or(raw, "r", where_, &[0.0])?,
                points: prop_or(raw, "pt", where_, &[1.0])?,
            }),
            "op" => modify(Modifier::Offset {
                amount: prop_or(raw, "a", where_, &[0.0])?,
                join: join_of(raw.get("lj"), where_)?,
                miter: prop_or(raw, "ml", where_, &[4.0])?,
            }),
            "mm" => ShapeItem::Merge(match integer_of(raw.get("mm"), &format!("{where_} merge mode"), 1)? {
                1 => MergeMode::Merge,
                2 => MergeMode::Add,
                3 => MergeMode::Subtract,
                4 => MergeMode::Intersect,
                5 => MergeMode::Exclude,
                other => return Err(format!("Lottie: {where_} merge mode {other} is not supported")),
            }),
            "rp" => ShapeItem::Repeat(Box::new(repeat_of(raw, where_)?)),
            other => return Err(format!("Lottie: {where_} is a shape of type {other:?}, which is not supported")),
        });
    }
    Ok((items, transform))
}

pub(super) type LeafRef = (usize, Mat);

#[derive(Clone)]
pub(super) struct StrokeStyle {
    pub(super) width: f64,
    pub(super) cap: PaintCap,
    pub(super) join: PaintJoin,
    pub(super) miter: f64,
    pub(super) dash: Vec<f64>,
    pub(super) dash_offset: f64,
}

#[derive(Clone)]
pub(super) struct PaintNode {
    pub(super) leaves: Vec<LeafRef>,
    pub(super) style: FillStyle,
    pub(super) stroke: Option<StrokeStyle>,
    pub(super) even_odd: bool,
    pub(super) alpha: f64,
    pub(super) blend: Blend,
}

#[derive(Clone)]
pub(super) enum Node {
    Group { matrix: Mat, alpha: f64, blend: Blend, nodes: Vec<Node> },
    Paint(PaintNode),
}

pub(super) struct Picture {
    pub(super) leaves: Vec<Geom>,
    pub(super) nodes: Vec<Node>,
}

impl Node {
    pub(super) fn count(&self) -> usize {
        match self {
            Self::Group { nodes, .. } => nodes.iter().map(Self::count).sum(),
            Self::Paint(_) => 1,
        }
    }

    pub(super) fn blends(&self) -> bool {
        match self {
            Self::Group { blend, nodes, .. } => *blend != NORMAL || nodes.iter().any(Self::blends),
            Self::Paint(paint) => paint.blend != NORMAL,
        }
    }

    fn on_copied_leaves(&self, new_index: &dyn Fn(usize) -> usize) -> Self {
        match self {
            Self::Group { matrix, alpha, blend, nodes } => Self::Group {
                matrix: *matrix,
                alpha: *alpha,
                blend: *blend,
                nodes: nodes.iter().map(|node| node.on_copied_leaves(new_index)).collect(),
            },
            Self::Paint(paint) => {
                let leaves = paint.leaves.iter().map(|(index, matrix)| (new_index(*index), *matrix)).collect();
                Self::Paint(PaintNode { leaves, ..paint.clone() })
            }
        }
    }
}

#[derive(Default)]
struct Scope {
    leaves: Vec<LeafRef>,
    nodes: Vec<Node>,
}

fn evaluate(items: &[ShapeItem], cx: &Cx<'_>, time: f64, arena: &mut Vec<Geom>) -> Result<Scope, String> {
    let mut scope = Scope::default();
    for item in items {
        let geom = match item {
            ShapeItem::Path { path, reversed } => path_geom(&cx.path(path, time), *reversed),
            ShapeItem::Rect { position, size, roundness, reversed } => {
                rect_geom(cx.pair(position, time), cx.pair(size, time), cx.num(roundness, time), *reversed)
            }
            ShapeItem::Ellipse { position, size, reversed } => {
                ellipse_geom(cx.pair(position, time), cx.pair(size, time), *reversed)
            }
            ShapeItem::Polystar(shape) => polystar_geom(&Polystar {
                star: shape.star,
                center: cx.pair(&shape.position, time),
                points: cx.num(&shape.points, time).min(MAX_POLYSTAR_POINTS),
                rotation: cx.num(&shape.rotation, time),
                outer: cx.num(&shape.outer, time),
                inner: cx.num(&shape.inner, time),
                outer_roundness: cx.num(&shape.outer_roundness, time),
                inner_roundness: cx.num(&shape.inner_roundness, time),
                reversed: shape.reversed,
            }),
            ShapeItem::Group { items, transform, blend } => {
                let (matrix, alpha) = transform.at(cx, time);
                let inner = evaluate(items, cx, time, arena)?;
                if !mat_is_finite(&matrix) {
                    return Err("Lottie: a shape group has a transform that is not finite".to_owned());
                }
                scope.leaves.extend(inner.leaves.iter().map(|(index, own)| (*index, mat_mul(&matrix, own))));
                scope.nodes.push(Node::Group { matrix, alpha, blend: *blend, nodes: inner.nodes });
                continue;
            }
            ShapeItem::Paint(paint) => {
                scope.leaves.iter().try_for_each(|(index, _)| cx.count_points(points_of(&arena[*index]).max(1)))?;
                scope.nodes.push(Node::Paint(PaintNode {
                    leaves: scope.leaves.clone(),
                    style: paint.color.at(cx, time),
                    stroke: paint.stroke.as_ref().map(|stroke| stroke_at(stroke, cx, time)),
                    even_odd: paint.even_odd,
                    alpha: cx.ratio(&paint.opacity, time),
                    blend: paint.blend,
                }));
                continue;
            }
            ShapeItem::Modify(modifier) => {
                modify(modifier, cx, time, &scope.leaves, arena)?;
                continue;
            }
            ShapeItem::Merge(mode) => {
                let placed: Vec<Geom> =
                    scope.leaves.iter().map(|(index, matrix)| transform_geom(&arena[*index], matrix)).collect();
                scope = Scope::default();
                if *mode != MergeMode::Merge {
                    cx.count_joined(placed.iter().map(points_of).sum())?;
                }
                merge_geoms(&placed, *mode).map_err(|error| format!("Lottie: {error}"))?
            }
            ShapeItem::Repeat(repeat) => {
                scope = repeat_scope(repeat, cx, time, &scope, arena)?;
                continue;
            }
        };
        cx.count_points(points_of(&geom))?;
        scope.leaves.push((arena.len(), IDENTITY));
        arena.push(geom);
    }
    Ok(scope)
}

fn points_of(geom: &Geom) -> usize {
    geom.iter().map(|contour| contour.points.len()).sum()
}

fn modify(modifier: &Modifier, cx: &Cx<'_>, time: f64, leaves: &[LeafRef], arena: &mut [Geom]) -> Result<(), String> {
    let used: Vec<bool> = {
        let mut used = vec![false; arena.len()];
        leaves.iter().for_each(|(index, _)| used[*index] = true);
        used
    };
    let mut geoms: Vec<&mut Geom> =
        arena.iter_mut().zip(used).filter_map(|(geom, used)| used.then_some(geom)).collect();
    match modifier {
        Modifier::Trim { start, end, offset, joined } => {
            trim_geoms(&mut geoms, cx.num(start, time), cx.num(end, time), cx.num(offset, time), *joined);
        }
        Modifier::Round { radius } => {
            let radius = cx.num(radius, time);
            geoms.iter_mut().for_each(|geom| round_corners(geom, radius));
        }
        Modifier::Pucker { amount } => {
            let amount = cx.num(amount, time);
            geoms.iter_mut().for_each(|geom| pucker_bloat(geom, amount));
        }
        Modifier::ZigZag { size, ridges, points } => {
            let ridges = cx.num(ridges, time).clamp(0.0, MAX_RIDGES);
            let smooth = cx.num(points, time) == 2.0;
            let size = cx.num(size, time);
            let points: usize = geoms.iter().map(|geom| points_of(geom)).sum();
            cx.count_points(points.saturating_mul(ridges as usize + 1))?;
            geoms.iter_mut().for_each(|geom| zig_zag(geom, size, ridges, smooth));
        }
        Modifier::Offset { amount, join, miter } => {
            let mut contours = geoms.iter().flat_map(|geom| geom.iter());
            contours.try_for_each(|contour| cx.count_joined(contour.points.len()))?;
            offset_geoms(&mut geoms, cx.num(amount, time), *join, cx.num(miter, time));
        }
    }
    Ok(())
}

fn stroke_at(stroke: &StrokeDef, cx: &Cx<'_>, time: f64) -> StrokeStyle {
    StrokeStyle {
        width: cx.num(&stroke.width, time),
        cap: stroke.cap,
        join: stroke.join,
        miter: cx.num(&stroke.miter, time),
        dash: stroke.dashes.iter().map(|dash| cx.num(dash, time)).collect(),
        dash_offset: stroke.dash_offset.as_ref().map_or(0.0, |offset| cx.num(offset, time)),
    }
}

fn repeat_scope(
    repeat: &RepeatDef,
    cx: &Cx<'_>,
    time: f64,
    source: &Scope,
    arena: &mut Vec<Geom>,
) -> Result<Scope, String> {
    let copies = copies_of(repeat, cx, time)?;
    let shapes = source.leaves.len() + source.nodes.iter().map(Node::count).sum::<usize>();
    cx.count_repeated(shapes.saturating_mul(copies.len()))?;
    let mut scope = Scope::default();
    let points: usize = source.leaves.iter().map(|(index, _)| points_of(&arena[*index])).sum();
    cx.count_points(points.saturating_mul(copies.len()))?;
    for (matrix, alpha) in copies {
        let base = arena.len();
        for (index, own) in &source.leaves {
            scope.leaves.push((arena.len(), mat_mul(&matrix, own)));
            arena.push(arena[*index].clone());
        }
        let new_index = |index: usize| {
            let place = source.leaves.iter().position(|(leaf, _)| *leaf == index);
            place.map_or(index, |place| base + place)
        };
        if !source.nodes.is_empty() {
            let nodes = source.nodes.iter().map(|node| node.on_copied_leaves(&new_index)).collect();
            scope.nodes.push(Node::Group { matrix, alpha, blend: NORMAL, nodes });
        }
    }
    if !repeat.first_on_top {
        scope.nodes.reverse();
    }
    Ok(scope)
}

fn copies_of(repeat: &RepeatDef, cx: &Cx<'_>, time: f64) -> Result<Vec<(Mat, f64)>, String> {
    let count = cx.num(&repeat.copies, time).ceil();
    if !(0.0..=MAX_COPIES).contains(&count) {
        return Err(format!("Lottie: a repeater of {count} copies is outside 0 to {MAX_COPIES}"));
    }
    let offset = cx.num(&repeat.offset, time);
    let [ax, ay] = cx.pair(&repeat.anchor, time);
    let [px, py] = cx.pair(&repeat.position, time);
    let [sx, sy] = scale_pair(&cx.vec(&repeat.scale, time));
    let turn = cx.num(&repeat.rotation, time).to_radians();
    let from = cx.num(&repeat.start, time);
    let to = cx.num(&repeat.end, time);
    Ok((0..count as usize)
        .map(|copy| {
            let steps = copy as f64 + offset;
            let share = if count > 1.0 { copy as f64 / (count - 1.0) } else { 0.0 };
            let scale = mat_scaling(repeated_scale(sx, steps), repeated_scale(sy, steps));
            let inner = mat_mul(&scale, &mat_translation(-ax, -ay));
            let place = mat_translation(ax + px * steps, ay + py * steps);
            let matrix = mat_mul(&place, &mat_mul(&mat_rotation(turn * steps), &inner));
            (matrix, unit((from + (to - from) * share) / 100.0))
        })
        .filter(|(matrix, _)| mat_is_finite(matrix))
        .collect())
}

fn repeated_scale(step: f64, steps: f64) -> f64 {
    let whole = steps.trunc();
    let rest = 1.0 + (step - 1.0) * (steps - whole).abs();
    step.powi(whole as i32) * if steps < 0.0 { rest.recip() } else { rest }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::{super::geometry::Contour, *};

    fn picture(shapes: Value) -> Picture {
        let colors = BTreeMap::new();
        Shapes::parse(Some(&shapes), "layer").unwrap().at(&Cx::new(&colors, None), 0.0).unwrap()
    }

    fn rect(size: f64) -> Value {
        json!({"ty": "rc", "p": {"k": [0, 0]}, "s": {"k": [size, size]}, "r": {"k": 0}})
    }

    fn length(picture: &Picture, paint: &PaintNode) -> f64 {
        paint.leaves.iter().flat_map(|(index, _)| &picture.leaves[*index]).map(Contour::length).sum()
    }

    #[test]
    fn a_trim_reaches_paths_in_groups_and_paints_above_it() {
        let shapes = picture(json!([
            {"ty": "gr", "it": [rect(10.0), {"ty": "fl", "c": {"k": [1, 0, 0]}}, {"ty": "tr"}]},
            {"ty": "tm", "s": {"k": 0}, "e": {"k": 25}, "o": {"k": 0}, "m": 1}
        ]));
        let Node::Group { nodes, .. } = &shapes.nodes[0] else { panic!("a group") };
        let Node::Paint(paint) = &nodes[0] else { panic!("a fill") };
        assert!((length(&shapes, paint) - 10.0).abs() < 1.0e-9);
    }

    #[test]
    fn a_fractional_repeater_offset_scales_part_of_a_step() {
        assert_eq!(repeated_scale(3.0, 0.5), 2.0);
        assert_eq!(repeated_scale(-1.0, 0.5), 0.0);
        assert_eq!(repeated_scale(-1.0, 3.0), -1.0);
        assert_eq!(repeated_scale(2.0, -1.0), 0.5);
    }

    #[test]
    fn a_repeater_rounds_its_copies_up() {
        let shapes = picture(json!([
            rect(10.0),
            {"ty": "fl", "c": {"k": [1, 0, 0]}},
            {"ty": "rp", "c": {"k": 2.2}, "o": {"k": 0}, "m": 1, "tr": {"p": {"k": [5, 0]}, "so": {"k": 100}, "eo": {"k": 0}}}
        ]));
        let alphas: Vec<f64> = shapes
            .nodes
            .iter()
            .map(|node| match node {
                Node::Group { alpha, .. } => *alpha,
                Node::Paint(_) => panic!("copies are groups"),
            })
            .collect();
        assert_eq!(alphas, [1.0, 0.5, 0.0]);
    }

    #[test]
    fn a_merge_replaces_the_paints_above_it() {
        let shapes = picture(json!([
            rect(10.0),
            {"ty": "fl", "c": {"k": [1, 0, 0]}},
            rect(4.0),
            {"ty": "mm", "mm": 3},
            {"ty": "fl", "c": {"k": [0, 1, 0]}}
        ]));
        assert_eq!(shapes.nodes.len(), 1);
    }

    #[test]
    fn a_twist_is_refused_by_name() {
        let twist = json!([{"ty": "tw", "nm": "Swirl", "a": {"k": 20}}]);
        let error = Shapes::parse(Some(&twist), "layer \"Card\"").err().unwrap();
        assert!(error.contains("Swirl") && error.contains("Card"), "{error}");
    }
}
