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

pub(super) struct Cx<'a> {
    pub(super) colors: &'a BTreeMap<String, [f32; 4]>,
    pub(super) program: Option<&'a Arc<Program>>,
    failure: RefCell<Option<String>>,
    repeated: Cell<usize>,
}

impl<'a> Cx<'a> {
    pub(super) fn new(colors: &'a BTreeMap<String, [f32; 4]>, program: Option<&'a Arc<Program>>) -> Self {
        Self { colors, program, failure: RefCell::new(None), repeated: Cell::new(0) }
    }

    pub(super) fn fail(&self, message: String) {
        self.failure.borrow_mut().get_or_insert(message);
    }

    pub(super) fn finish(&self) -> Result<(), String> {
        self.failure.borrow_mut().take().map_or(Ok(()), Err)
    }

    pub(super) fn vec(&self, prop: &VecProp, time: f64) -> Vec<f64> {
        let raw = prop.track.sample(time);
        let (Some(id), Some(program)) = (prop.expression, self.program) else {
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
        let (Some(id), Some(program)) = (prop.expression, self.program) else {
            return raw;
        };
        program.path(id, time).unwrap_or_else(|error| {
            self.fail(error);
            raw
        })
    }

    pub(super) fn count_repeated(&self, amount: usize) -> Result<(), String> {
        let total = self.repeated.get().saturating_add(amount);
        if total > MAX_REPEATED_SHAPES {
            return Err(format!("Lottie: repeater copies exceed the budget of {MAX_REPEATED_SHAPES} shapes"));
        }
        self.repeated.set(total);
        Ok(())
    }
}

pub(super) fn unit(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) }
}
