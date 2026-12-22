use skia_safe::M44;

use super::{
    eval::Cx,
    geometry::Mat,
    json::Object,
    shapes::{is_split, split_position},
    value::{Track, VecProp, prop_or},
};

pub(super) type Mat4 = [[f64; 4]; 4];

pub(super) const IDENTITY4: Mat4 =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub(super) fn mul4(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|row| std::array::from_fn(|column| (0..4).map(|index| a[row][index] * b[index][column]).sum()))
}

fn chain(parts: &[Mat4]) -> Mat4 {
    parts.iter().fold(IDENTITY4, |product, part| mul4(&product, part))
}

pub(super) fn translation([x, y, z]: [f64; 3]) -> Mat4 {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]]
}

pub(super) fn turn(axis: usize, degrees: f64) -> Mat4 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (first, second) = [(1, 2), (2, 0), (0, 1)][axis];
    let mut matrix = IDENTITY4;
    matrix[first][first] = cos;
    matrix[first][second] = -sin;
    matrix[second][first] = sin;
    matrix[second][second] = cos;
    matrix
}

fn turns([x, y, z]: [f64; 3]) -> Mat4 {
    chain(&[turn(0, x), turn(1, y), turn(2, z)])
}

pub(super) fn flat(m: &Mat) -> Mat4 {
    [[m[0], m[2], 0.0, m[4]], [m[1], m[3], 0.0, m[5]], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

pub(super) fn on_plane(m: &Mat4) -> Mat {
    [m[0][0], m[1][0], m[0][1], m[1][1], m[0][3], m[1][3]]
}

pub(super) fn to_m44(m: &Mat4) -> M44 {
    let row: [f32; 16] = std::array::from_fn(|index| m[index / 4][index % 4] as f32);
    M44::row_major(&row)
}

pub(super) fn is_finite4(m: &Mat4) -> bool {
    m.iter().flatten().all(|value| value.is_finite())
}

pub(super) fn inverse4(m: &Mat4) -> Option<Mat4> {
    let mut left = *m;
    let mut right = IDENTITY4;
    for column in 0..4 {
        let pivot = (column..4).max_by(|a, b| left[*a][column].abs().total_cmp(&left[*b][column].abs()))?;
        if left[pivot][column].abs() < 1.0e-12 {
            return None;
        }
        left.swap(column, pivot);
        right.swap(column, pivot);
        let scale = left[column][column].recip();
        for index in 0..4 {
            left[column][index] *= scale;
            right[column][index] *= scale;
        }
        for row in (0..4).filter(|row| *row != column) {
            let factor = left[row][column];
            for index in 0..4 {
                left[row][index] -= factor * left[column][index];
                right[row][index] -= factor * right[column][index];
            }
        }
    }
    Some(right)
}

pub(super) fn place(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|row| m[row][0] * p[0] + m[row][1] * p[1] + m[row][2] * p[2] + m[row][3])
}

#[derive(Clone)]
pub(super) struct LayerTransform {
    anchor: VecProp,
    has_anchor: bool,
    position: VecProp,
    split: Option<(VecProp, VecProp, VecProp)>,
    scale: VecProp,
    rotation: [VecProp; 3],
    orientation: VecProp,
    skew: VecProp,
    skew_axis: VecProp,
    opacity: VecProp,
}

fn triple(value: &[f64], fallback: f64) -> [f64; 3] {
    std::array::from_fn(|axis| value.get(axis).copied().unwrap_or(fallback))
}

impl LayerTransform {
    pub(super) fn parse(raw: &Object, where_: &str) -> Result<Self, String> {
        let split = match split_position(raw, where_)? {
            Some((x, y)) => {
                let depth = raw["p"].as_object().map(|p| prop_or(p, "z", where_, &[0.0]));
                Some((x, y, depth.unwrap_or_else(|| Ok(VecProp::fixed(vec![0.0])))?))
            }
            None => None,
        };
        let turn = if raw.contains_key("r") { "r" } else { "rz" };
        Ok(Self {
            anchor: prop_or(raw, "a", where_, &[0.0, 0.0, 0.0])?,
            has_anchor: raw.contains_key("a"),
            position: if is_split(raw) {
                VecProp::fixed(vec![0.0, 0.0, 0.0])
            } else {
                prop_or(raw, "p", where_, &[0.0, 0.0, 0.0])?
            },
            split,
            scale: prop_or(raw, "s", where_, &[100.0, 100.0, 100.0])?,
            rotation: [
                prop_or(raw, "rx", where_, &[0.0])?,
                prop_or(raw, "ry", where_, &[0.0])?,
                prop_or(raw, turn, where_, &[0.0])?,
            ],
            orientation: prop_or(raw, "or", where_, &[0.0, 0.0, 0.0])?,
            skew: prop_or(raw, "sk", where_, &[0.0])?,
            skew_axis: prop_or(raw, "sa", where_, &[0.0])?,
            opacity: prop_or(raw, "o", where_, &[100.0])?,
        })
    }

    pub(super) fn opacity(&self, cx: &Cx<'_>, time: f64) -> f64 {
        cx.ratio(&self.opacity, time)
    }

    pub(super) fn position(&self, cx: &Cx<'_>, time: f64) -> [f64; 3] {
        match &self.split {
            Some((x, y, z)) => [cx.num(x, time), cx.num(y, time), cx.num(z, time)],
            None => triple(&cx.vec(&self.position, time), 0.0),
        }
    }

    pub(super) fn anchor(&self, cx: &Cx<'_>, time: f64) -> [f64; 2] {
        cx.pair(&self.anchor, time)
    }

    fn heading(&self, cx: &Cx<'_>, time: f64) -> f64 {
        const STEP: f64 = 0.01;
        let before = self.position(cx, time - STEP);
        let after = self.position(cx, time + STEP);
        let (dx, dy) = (after[0] - before[0], after[1] - before[1]);
        if dx.abs() + dy.abs() <= 1.0e-12 { 0.0 } else { dy.atan2(dx).to_degrees() }
    }

    fn orientation(&self, cx: &Cx<'_>, time: f64) -> [f64; 3] {
        let value = match (&self.orientation.track, self.orientation.expression) {
            (track @ Track::Keys(_), None) => track.sample_orientation(time),
            _ => cx.vec(&self.orientation, time),
        };
        triple(&value, 0.0)
    }

    fn rotations(&self, cx: &Cx<'_>, time: f64) -> [f64; 3] {
        self.rotation.each_ref().map(|prop| cx.num(prop, time))
    }

    pub(super) fn at(&self, cx: &Cx<'_>, time: f64, in_space: bool, follows_path: bool) -> Mat4 {
        let mut position = self.position(cx, time);
        let mut anchor = triple(&cx.vec(&self.anchor, time), 0.0);
        let scale = cx.vec(&self.scale, time);
        let even = scale.first().copied().unwrap_or(100.0);
        let mut size = [even, scale.get(1).copied().unwrap_or(even), scale.get(2).copied().unwrap_or(100.0)];
        let mut angles = self.rotations(cx, time);
        if follows_path {
            angles[2] += self.heading(cx, time);
        }
        let mut orientation = [0.0; 3];
        if in_space {
            orientation = self.orientation(cx, time);
        } else {
            (position[2], anchor[2], size[2]) = (0.0, 0.0, 100.0);
            (angles[0], angles[1]) = (0.0, 0.0);
        }
        let mut stretch = IDENTITY4;
        (0..3).for_each(|axis| stretch[axis][axis] = size[axis] / 100.0);
        let skew = super::geometry::mat_skew(cx.num(&self.skew, time), cx.num(&self.skew_axis, time));
        chain(&[
            translation(position),
            turns(orientation),
            turns(angles),
            flat(&skew),
            stretch,
            translation(anchor.map(|value| -value)),
        ])
    }

    pub(super) fn camera(&self, cx: &Cx<'_>, time: f64) -> Mat4 {
        let position = self.position(cx, time);
        let look = if self.has_anchor {
            let target = triple(&cx.vec(&self.anchor, time), 0.0);
            let [dx, dy, dz]: [f64; 3] = std::array::from_fn(|axis| target[axis] - position[axis]);
            let yaw = dx.atan2(dz).to_degrees();
            let pitch = (-dy).atan2(dx.hypot(dz)).to_degrees();
            mul4(&turn(1, yaw), &turn(0, pitch))
        } else {
            IDENTITY4
        };
        chain(&[translation(position), look, turns(self.orientation(cx, time)), turns(self.rotations(cx, time))])
    }
}

#[derive(Clone, Copy)]
pub(super) struct View {
    to_camera: Mat4,
    projection: Mat4,
}

impl View {
    pub(super) fn new(camera: &Mat4, zoom: f64, [width, height]: [f64; 2]) -> Option<Self> {
        if zoom.is_nan() || zoom <= 0.0 {
            return None;
        }
        let (cx, cy) = (width / 2.0, height / 2.0);
        Some(Self {
            to_camera: inverse4(camera)?,
            projection: [
                [1.0, 0.0, cx / zoom, 0.0],
                [0.0, 1.0, cy / zoom, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, zoom.recip(), 0.0],
            ],
        })
    }

    pub(super) fn without_camera([width, height]: [f64; 2]) -> Option<Self> {
        let zoom = width.hypot(height);
        Self::new(&translation([width / 2.0, height / 2.0, -zoom]), zoom, [width, height])
    }

    pub(super) fn onto_screen(&self, world: &Mat4) -> Mat4 {
        chain(&[self.projection, self.to_camera, *world])
    }

    pub(super) fn depth(&self, world: &Mat4, center: [f64; 2]) -> f64 {
        place(&self.to_camera, place(world, [center[0], center[1], 0.0]))[2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(matrix: &Mat4, [x, y]: [f64; 2]) -> [f64; 2] {
        let row = |index: usize| matrix[index][0] * x + matrix[index][1] * y + matrix[index][3];
        [row(0) / row(3), row(1) / row(3)]
    }

    fn near(actual: [f64; 2], expected: [f64; 2]) {
        let close = (0..2).all(|axis| (actual[axis] - expected[axis]).abs() < 1.0e-6);
        assert!(close, "{actual:?} is not {expected:?}");
    }

    #[test]
    fn the_plane_of_the_composition_stays_where_it_is() {
        let view = View::without_camera([200.0, 100.0]).unwrap();
        near(screen(&view.onto_screen(&IDENTITY4), [30.0, 80.0]), [30.0, 80.0]);
    }

    #[test]
    fn a_layer_further_away_shrinks_towards_the_center() {
        let zoom = 200.0f64.hypot(100.0);
        let view = View::without_camera([200.0, 100.0]).unwrap();
        let far = translation([0.0, 0.0, zoom]);
        near(screen(&view.onto_screen(&far), [0.0, 0.0]), [50.0, 25.0]);
        assert!(view.depth(&far, [0.0, 0.0]) > view.depth(&IDENTITY4, [0.0, 0.0]));
    }

    #[test]
    fn a_camera_keeps_its_point_of_interest_in_the_middle() {
        let transform = LayerTransform::parse(
            serde_json::json!({"p": {"k": [400, -120, -300]}, "a": {"k": [70, 20, 50]}}).as_object().unwrap(),
            "camera",
        )
        .unwrap();
        let colors = Default::default();
        let camera = transform.camera(&Cx::new(&colors, None), 0.0);
        let view = View::new(&camera, 300.0, [200.0, 100.0]).unwrap();
        near(screen(&view.onto_screen(&translation([70.0, 20.0, 50.0])), [0.0, 0.0]), [100.0, 50.0]);
    }

    #[test]
    fn an_inverse_undoes_its_matrix() {
        let matrix = chain(&[translation([3.0, -4.0, 5.0]), turns([20.0, 30.0, 40.0])]);
        let product = mul4(&inverse4(&matrix).unwrap(), &matrix);
        for (row, expected) in product.iter().flatten().zip(IDENTITY4.iter().flatten()) {
            assert!((row - expected).abs() < 1.0e-9);
        }
    }
}
