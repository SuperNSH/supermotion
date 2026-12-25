use std::path::Path;
use std::sync::Arc;

use tract_linalg::multithread::{Executor, multithread_tract_scope};
use tract_onnx::prelude::*;

use super::{Model, Worker};
use crate::Fallible;
use crate::picture::Picture;

pub struct Tract(Arc<TypedRunnableModel>);

impl Tract {
    pub fn load(path: &Path, picture: &Picture, threads: usize) -> Fallible<Self> {
        let input = f32::fact([1, 3, picture.height, picture.width]);
        let plan = multithread_tract_scope(executor(threads), || {
            tract_onnx::onnx()
                .with_ignore_value_info(true)
                .model_for_path(path)?
                .with_input_fact(0, input.into())?
                .into_optimized()?
                .into_runnable()
        })?;
        Ok(Self(plan))
    }
}

impl Model for Tract {
    fn worker(&self, threads: usize) -> Fallible<Worker<'_>> {
        let executor = executor(threads);
        Ok(Box::new(move |picture: &Picture| {
            let shape = [1, 3, picture.height, picture.width];
            let input = Tensor::from_shape(&shape, &picture.planes())?;
            let outputs = multithread_tract_scope(executor.clone(), || {
                self.0.run(tvec!(input.into_tvalue()))
            })?;
            Ok(outputs[0].to_plain_array_view::<f32>()?.iter().copied().collect())
        }))
    }
}

fn executor(threads: usize) -> Executor {
    if threads == 1 { Executor::SingleThread } else { Executor::multithread(threads) }
}
