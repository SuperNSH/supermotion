use serde_json::Value;

use super::{
    expression::PROPERTY_ID,
    json::{Object, number_of, numbers_of, rec_of},
};

const LINEAR_OUT: f64 = 1.0 / 3.0;
const LINEAR_IN: f64 = 2.0 / 3.0;
const BISECTIONS: usize = 48;
const ARC_SAMPLES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ease {
    out: [f64; 2],
    into: [f64; 2],
}

impl Ease {
    pub(super) const fn new(out: [f64; 2], into: [f64; 2]) -> Self {
        Self { out, into }
    }

    pub(super) fn at(&self, progress: f64) -> f64 {
        if progress <= 0.0 {
            return 0.0;
        }
        if progress >= 1.0 {
            return 1.0;
        }
        let x1 = self.out[0].clamp(0.0, 1.0);
        let x2 = self.into[0].clamp(0.0, 1.0);
        let mut low = 0.0;
        let mut high = 1.0;
        for _ in 0..BISECTIONS {
            let middle = (low + high) / 2.0;
            if bezier_axis(x1, x2, middle) < progress {
                low = middle;
            } else {
                high = middle;
            }
        }
        bezier_axis(self.out[1], self.into[1], (low + high) / 2.0)
    }
}

fn bezier_axis(p1: f64, p2: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}

#[derive(Clone, Debug)]
pub(super) struct Key<T> {
    pub(super) time: f64,
    hold: bool,
    pub(super) value: T,
    eases: Vec<Ease>,
    leave: Option<Vec<f64>>,
    arrive: Option<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub(super) enum Track<T> {
    Const(T),
    Keys(Vec<Key<T>>),
}

#[derive(Clone, Debug)]
pub(super) struct Prop<T> {
    pub(super) track: Track<T>,
    pub(super) expression: Option<u32>,
}

pub(super) type VecProp = Prop<Vec<f64>>;
pub(super) type PathProp = Prop<PathValue>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PathValue {
    pub(super) closed: bool,
    pub(super) v: Vec<[f64; 2]>,
    pub(super) i: Vec<[f64; 2]>,
    pub(super) o: Vec<[f64; 2]>,
}

impl<T> Prop<T> {
    pub(super) fn fixed(value: T) -> Self {
        Self { track: Track::Const(value), expression: None }
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &T> {
        let (one, keys) = match &self.track {
            Track::Const(value) => (Some(value), [].as_slice()),
            Track::Keys(keys) => (None, keys.as_slice()),
        };
        one.into_iter().chain(keys.iter().map(|key| &key.value))
    }
}

impl<T> Track<T> {
    pub(super) fn keys(&self) -> &[Key<T>] {
        match self {
            Self::Const(_) => &[],
            Self::Keys(keys) => keys,
        }
    }

    fn span(&self, time: f64) -> Span<'_, T> {
        let keys = match self {
            Self::Const(value) => return Span::Still(value),
            Self::Keys(keys) => keys,
        };
        let after = keys.partition_point(|key| key.time <= time);
        if after == 0 {
            return Span::Still(&keys[0].value);
        }
        let from = &keys[after - 1];
        match keys.get(after) {
            Some(to) if !from.hold => Span::Between(from, to, (time - from.time) / (to.time - from.time)),
            _ => Span::Still(&from.value),
        }
    }
}

enum Span<'a, T> {
    Still(&'a T),
    Between(&'a Key<T>, &'a Key<T>, f64),
}

impl Track<Vec<f64>> {
    pub(super) fn sample(&self, time: f64) -> Vec<f64> {
        let (from, to, progress) = match self.span(time) {
            Span::Still(value) => return value.clone(),
            Span::Between(from, to, progress) => (from, to, progress),
        };
        if let (Some(leave), Some(arrive)) = (&from.leave, &from.arrive)
            && from.value.len() >= 2
            && to.value.len() >= 2
        {
            return point_on_motion_path(from, to, leave, arrive, progress);
        }
        from.value
            .iter()
            .enumerate()
            .map(|(axis, start)| {
                let end = to.value.get(axis).copied().unwrap_or(*start);
                start + (end - start) * from.ease(axis).at(progress)
            })
            .collect()
    }

    pub(super) fn sample_orientation(&self, time: f64) -> Vec<f64> {
        match self.span(time) {
            Span::Still(value) => value.clone(),
            Span::Between(from, to, progress) => {
                let start = quaternion_of(&from.value);
                let end = quaternion_of(&to.value);
                euler_of(slerp(start, end, from.ease(0).at(progress))).to_vec()
            }
        }
    }
}

impl Track<PathValue> {
    pub(super) fn sample(&self, time: f64) -> PathValue {
        let (from, to, progress) = match self.span(time) {
            Span::Still(value) => return value.clone(),
            Span::Between(from, to, progress) => (from, to, progress),
        };
        if from.value.v.len() != to.value.v.len() {
            return from.value.clone();
        }
        let eased = from.ease(0).at(progress);
        let blend = |from: &[[f64; 2]], to: &[[f64; 2]]| -> Vec<[f64; 2]> {
            from.iter().zip(to).map(|(a, b)| [a[0] + (b[0] - a[0]) * eased, a[1] + (b[1] - a[1]) * eased]).collect()
        };
        PathValue {
            closed: from.value.closed,
            v: blend(&from.value.v, &to.value.v),
            i: blend(&from.value.i, &to.value.i),
            o: blend(&from.value.o, &to.value.o),
        }
    }
}

impl<T> Key<T> {
    fn ease(&self, axis: usize) -> Ease {
        self.eases
            .get(axis)
            .or_else(|| self.eases.first())
            .copied()
            .unwrap_or(Ease::new([LINEAR_OUT, LINEAR_OUT], [LINEAR_IN, LINEAR_IN]))
    }
}

fn point_on_motion_path(
    from: &Key<Vec<f64>>,
    to: &Key<Vec<f64>>,
    leave: &[f64],
    arrive: &[f64],
    progress: f64,
) -> Vec<f64> {
    let dimensions = from.value.len().min(to.value.len()).min(3);
    let axis = |list: &[f64], index: usize| list.get(index).copied().unwrap_or(0.0);
    let point = |t: f64| -> [f64; 3] {
        let u = 1.0 - t;
        std::array::from_fn(|index| {
            if index >= dimensions {
                return 0.0;
            }
            let start = from.value[index];
            let end = to.value[index];
            u * u * u * start
                + 3.0 * u * u * t * (start + axis(leave, index))
                + 3.0 * u * t * t * (end + axis(arrive, index))
                + t * t * t * end
        })
    };
    let mut lengths = [0.0f64; ARC_SAMPLES + 1];
    let mut previous = point(0.0);
    for step in 1..=ARC_SAMPLES {
        let next = point(step as f64 / ARC_SAMPLES as f64);
        let moved = (0..3).map(|index| (next[index] - previous[index]).powi(2)).sum::<f64>().sqrt();
        lengths[step] = lengths[step - 1] + moved;
        previous = next;
    }
    let total = lengths[ARC_SAMPLES];
    if total <= 0.0 {
        return from.value.clone();
    }
    let target = from.ease(0).at(progress) * total;
    let step = lengths[1..ARC_SAMPLES].partition_point(|length| *length < target) + 1;
    let before = lengths[step - 1];
    let span = lengths[step] - before;
    let fraction = if span > 0.0 { (target - before) / span } else { 0.0 };
    let t = ((step - 1) as f64 + fraction) / ARC_SAMPLES as f64;
    point(t)[..dimensions].to_vec()
}

fn quaternion_of(degrees: &[f64]) -> [f64; 4] {
    let half = |index: usize| degrees.get(index).copied().unwrap_or(0.0).to_radians() / 2.0;
    let (sx, cx) = half(0).sin_cos();
    let (sy, cy) = half(1).sin_cos();
    let (sz, cz) = half(2).sin_cos();
    [sx * cy * cz + cx * sy * sz, cx * sy * cz - sx * cy * sz, cx * cy * sz + sx * sy * cz, cx * cy * cz - sx * sy * sz]
}

fn euler_of([x, y, z, w]: [f64; 4]) -> [f64; 3] {
    [
        (2.0 * (w * x - y * z)).atan2(1.0 - 2.0 * (x * x + y * y)).to_degrees(),
        (2.0 * (x * z + w * y)).clamp(-1.0, 1.0).asin().to_degrees(),
        (2.0 * (w * z - x * y)).atan2(1.0 - 2.0 * (y * y + z * z)).to_degrees(),
    ]
}

fn slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let dot: f64 = (0..4).map(|index| a[index] * b[index]).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let dot = dot.abs();
    let (start, end) = if 1.0 - dot > 1.0e-6 {
        let angle = dot.acos();
        (((1.0 - t) * angle).sin() / angle.sin(), (t * angle).sin() / angle.sin())
    } else {
        (1.0 - t, t)
    };
    std::array::from_fn(|index| start * a[index] + sign * end * b[index])
}

fn ease_of(frame: &Object, where_: &str) -> Result<Vec<Ease>, String> {
    let axis = |side: &str, name: &str, fallback: f64| -> Result<Vec<f64>, String> {
        match frame.get(side).and_then(|tangent| tangent.get(name)) {
            None | Some(Value::Null) => Ok(vec![fallback]),
            Some(value) => numbers_of(value, where_),
        }
    };
    let (ox, oy) = (axis("o", "x", LINEAR_OUT)?, axis("o", "y", LINEAR_OUT)?);
    let (ix, iy) = (axis("i", "x", LINEAR_IN)?, axis("i", "y", LINEAR_IN)?);
    let count = ox.len().max(oy.len()).max(ix.len()).max(iy.len());
    let pick = |list: &[f64], index: usize| list.get(index).copied().unwrap_or(list[0]);
    Ok((0..count)
        .map(|index| Ease::new([pick(&ox, index), pick(&oy, index)], [pick(&ix, index), pick(&iy, index)]))
        .collect())
}

pub(super) fn keys_of<T>(
    list: &[Value],
    where_: &str,
    read: impl Fn(&Value, &str) -> Result<T, String>,
) -> Result<Vec<Key<T>>, String> {
    let mut keys: Vec<Key<T>> = Vec::with_capacity(list.len());
    let mut previous_end: Option<&Value> = None;
    for (index, entry) in list.iter().enumerate() {
        let label = format!("{where_} keyframe {index}");
        let frame = rec_of(entry, &label)?;
        let value = frame.get("s").or(previous_end).ok_or_else(|| format!("Lottie: {label} has no value"))?;
        let time = number_of(frame.get("t"), &format!("{label} time"), 0.0)?;
        if keys.last().is_some_and(|last| last.time > time) {
            return Err(format!("Lottie: {label} comes before the keyframe in front of it"));
        }
        let tangent = |key: &str| -> Result<Option<Vec<f64>>, String> {
            frame.get(key).filter(|value| !value.is_null()).map(|value| numbers_of(value, where_)).transpose()
        };
        keys.push(Key {
            time,
            hold: frame.get("h").and_then(Value::as_f64) == Some(1.0),
            value: read(value, where_)?,
            eases: ease_of(frame, where_)?,
            leave: tangent("to")?,
            arrive: tangent("ti")?,
        });
        previous_end = frame.get("e");
    }
    if keys.is_empty() {
        return Err(format!("Lottie: {where_} is animated but has no keyframes"));
    }
    Ok(keys)
}

fn is_keyframed(prop: &Object, k: &Value) -> bool {
    prop.get("a").and_then(Value::as_f64) == Some(1.0)
        || k.as_array().and_then(|list| list.first()).is_some_and(|first| first.get("t").is_some())
}

fn track_of<T>(
    prop: &Object,
    where_: &str,
    read: impl Fn(&Value, &str) -> Result<T, String>,
) -> Result<Track<T>, String> {
    let k = prop.get("k").ok_or_else(|| format!("Lottie: {where_} has no value"))?;
    if is_keyframed(prop, k) {
        let list = k.as_array().map(Vec::as_slice).unwrap_or_default();
        return Ok(Track::Keys(keys_of(list, where_, read)?));
    }
    Ok(Track::Const(read(k, where_)?))
}

pub(super) fn vec_track_of(prop: &Object, where_: &str) -> Result<Track<Vec<f64>>, String> {
    track_of(prop, where_, numbers_of)
}

pub(super) fn path_track_of(prop: &Object, where_: &str) -> Result<Track<PathValue>, String> {
    track_of(prop, where_, path_value_of)
}

pub(super) fn expression_of(prop: &Object) -> Option<u32> {
    prop.get("x").and_then(Value::as_str).filter(|source| !source.trim().is_empty())?;
    prop.get(PROPERTY_ID).and_then(Value::as_u64).map(|id| id as u32)
}

pub(super) fn prop_of(raw: &Value, where_: &str) -> Result<VecProp, String> {
    if raw.is_number() || raw.is_array() {
        return Ok(Prop::fixed(numbers_of(raw, where_)?));
    }
    let prop = rec_of(raw, where_)?;
    Ok(Prop { track: vec_track_of(prop, where_)?, expression: expression_of(prop) })
}

pub(super) fn prop_or(raw: &Object, key: &str, where_: &str, fallback: &[f64]) -> Result<VecProp, String> {
    match raw.get(key) {
        None | Some(Value::Null) => Ok(Prop::fixed(fallback.to_vec())),
        Some(value) => prop_of(value, &format!("{where_} {key}")),
    }
}

pub(super) fn path_prop(raw: &Value, where_: &str) -> Result<PathProp, String> {
    let prop = rec_of(raw, where_)?;
    Ok(Prop { track: path_track_of(prop, where_)?, expression: expression_of(prop) })
}

fn points_of(value: Option<&Value>, where_: &str) -> Result<Vec<[f64; 2]>, String> {
    let items = value.and_then(Value::as_array).ok_or_else(|| format!("Lottie: {where_} must be a list of points"))?;
    items
        .iter()
        .map(|point| {
            let pair = numbers_of(point, where_)?;
            Ok([pair[0], pair.get(1).copied().unwrap_or(0.0)])
        })
        .collect()
}

pub(super) fn path_value_of(value: &Value, where_: &str) -> Result<PathValue, String> {
    let shape = match value {
        Value::Array(items) if items.len() == 1 => &items[0],
        other => other,
    };
    let shape = rec_of(shape, where_)?;
    let v = points_of(shape.get("v"), where_)?;
    let i = points_of(shape.get("i"), where_)?;
    let o = points_of(shape.get("o"), where_)?;
    if i.len() != v.len() || o.len() != v.len() {
        return Err(format!("Lottie: {where_} has vertices and tangents of different lengths"));
    }
    Ok(PathValue { closed: shape.get("c") == Some(&Value::Bool(true)), v, i, o })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn close(actual: &[f64], expected: &[f64]) {
        assert_eq!(actual.len(), expected.len(), "{actual:?} {expected:?}");
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() < 1.0e-6, "{actual:?} is not {expected:?}");
        }
    }

    #[test]
    fn a_held_path_keyframe_keeps_its_own_shape() {
        let key = |time: f64, x: f64, hold: bool| json!({"t": time, "h": u8::from(hold), "s": [{"c": true, "v": [[x, 0]], "i": [[0, 0]], "o": [[0, 0]]}]});
        let prop = json!({"a": 1, "k": [key(0.0, 0.0, false), key(10.0, 5.0, true), key(20.0, 9.0, false)]});
        let path = path_prop(&prop, "path").unwrap();
        assert_eq!(path.track.sample(15.0).v, vec![[5.0, 0.0]]);
        assert_eq!(path.track.sample(25.0).v, vec![[9.0, 0.0]]);
    }

    #[test]
    fn old_files_take_a_value_from_the_end_of_the_keyframe_before() {
        let prop = prop_of(&json!({"a": 1, "k": [{"t": 0, "s": [0], "e": [10]}, {"t": 10}]}), "opacity").unwrap();
        close(&prop.track.sample(5.0), &[5.0]);
        close(&prop.track.sample(10.0), &[10.0]);
    }

    #[test]
    fn a_motion_path_bends_in_three_dimensions() {
        let keys = json!({"a": 1, "k": [
            {"t": 0, "s": [0, 0, 0], "to": [0, 0, 40], "ti": [0, 0, 40]},
            {"t": 10, "s": [100, 0, 0]}
        ]});
        close(&prop_of(&keys, "position").unwrap().track.sample(5.0), &[50.0, 0.0, 30.0]);
    }

    #[test]
    fn orientation_turns_along_the_short_way() {
        let keys = json!({"a": 1, "k": [{"t": 0, "s": [0, 0, 350]}, {"t": 10, "s": [0, 0, 10]}]});
        let turned = prop_of(&keys, "orientation").unwrap().track.sample_orientation(5.0);
        close(&turned, &[0.0, 0.0, 0.0]);
        let angles = [25.0, -40.0, 70.0];
        close(&euler_of(quaternion_of(&angles)), &angles);
    }

    #[test]
    fn keyframes_out_of_order_are_refused() {
        let keys = json!({"a": 1, "k": [{"t": 9, "s": [0]}, {"t": 3, "s": [1]}]});
        assert!(prop_of(&keys, "opacity").unwrap_err().contains("before"));
    }
}
