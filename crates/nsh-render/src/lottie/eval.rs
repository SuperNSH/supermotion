use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    sync::Arc,
};

use super::{
    expression::Program,
    value::{PathProp, PathValue, VecProp},
};

const MAX_REPEATED_SHAPES: usize = 8192;
const MAX_DRAWN_LAYERS: usize = 20_000;
const MAX_POINTS: usize = 2_000_000;
const MAX_JOINED_POINTS_SQUARED: usize = 10_000_000;

pub(super) struct Cx<'a> {
    pub(super) colors: &'a BTreeMap<String, [f32; 4]>,
    pub(super) program: Option<&'a Arc<Program>>,
    failure: RefCell<Option<String>>,
    repeated: Cell<usize>,
    layers: Cell<usize>,
    points: Cell<usize>,
    joined: Cell<usize>,
}

fn spend(spent: &Cell<usize>, amount: usize, limit: usize, what: &str) -> Result<(), String> {
    let total = spent.get().saturating_add(amount);
    if total > limit {
        return Err(format!("Lottie: {what}"));
    }
    spent.set(total);
    Ok(())
}

impl<'a> Cx<'a> {
    pub(super) fn new(colors: &'a BTreeMap<String, [f32; 4]>, program: Option<&'a Arc<Program>>) -> Self {
        Self {
            colors,
            program,
            failure: RefCell::new(None),
            repeated: Cell::new(0),
            layers: Cell::new(0),
            points: Cell::new(0),
            joined: Cell::new(0),
        }
    }

    pub(super) fn has_failed(&self) -> bool {
        self.failure.borrow().is_some()
    }

    pub(super) fn fail(&self, message: String) {
        self.failure.borrow_mut().get_or_insert(message);
    }

    pub(super) fn finish(&self) -> Result<(), String> {
        self.failure.borrow_mut().take().map_or(Ok(()), Err)
    }

    pub(super) fn vec(&self, prop: &VecProp, time: f64) -> Vec<f64> {
        let raw = prop.track.sample(time);
        let (Some(id), Some(program), false) = (prop.expression, self.program, self.has_failed()) else {
            return raw;
        };
        program.vector(id, time).unwrap_or_else(|error| {
            self.fail(error);
            raw
        })
    }

    pub(super) fn num(&self, prop: &VecProp, time: f64) -> f64 {
        self.vec(prop, time).first().copied().unwrap_or(0.0)
    }

    pub(super) fn pair(&self, prop: &VecProp, time: f64) -> [f64; 2] {
        let value = self.vec(prop, time);
        [value.first().copied().unwrap_or(0.0), value.get(1).copied().unwrap_or(0.0)]
    }

    pub(super) fn ratio(&self, prop: &VecProp, time: f64) -> f64 {
        unit(self.num(prop, time) / 100.0)
    }

    pub(super) fn path(&self, prop: &PathProp, time: f64) -> PathValue {
        let raw = prop.track.sample(time);
        let (Some(id), Some(program), false) = (prop.expression, self.program, self.has_failed()) else {
            return raw;
        };
        program.path(id, time).unwrap_or_else(|error| {
            self.fail(error);
            raw
        })
    }

    pub(super) fn count_repeated(&self, amount: usize) -> Result<(), String> {
        let what = format!("repeater copies exceed the budget of {MAX_REPEATED_SHAPES} shapes");
        spend(&self.repeated, amount, MAX_REPEATED_SHAPES, &what)
    }

    pub(super) fn count_layer(&self) -> Result<(), String> {
        let what = format!("one frame draws more than {MAX_DRAWN_LAYERS} layers, counting each use of a composition");
        spend(&self.layers, 1, MAX_DRAWN_LAYERS, &what)
    }

    pub(super) fn count_points(&self, amount: usize) -> Result<(), String> {
        let what = format!("the shapes of one frame have more than {MAX_POINTS} points");
        spend(&self.points, amount, MAX_POINTS, &what)
    }

    pub(super) fn count_joined(&self, points: usize) -> Result<(), String> {
        let what = "a merge or an offset works on paths with too many points";
        spend(&self.joined, points.saturating_mul(points), MAX_JOINED_POINTS_SQUARED, what)
    }
}

pub(super) fn unit(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) }
}
