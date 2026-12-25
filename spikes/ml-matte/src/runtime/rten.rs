use std::path::Path;
use std::sync::Arc;

use rten::{RunOptions, ThreadPool};
use rten_tensor::NdTensor;

use super::{Model, Worker};
use crate::Fallible;
use crate::picture::Picture;

pub struct Rten(rten::Model);

impl Rten {
    pub fn load(path: &Path) -> Fallible<Self> {
        Ok(Self(rten::Model::load_file(path)?))
    }
}

impl Model for Rten {
    fn worker(&self, threads: usize) -> Fallible<Worker<'_>> {
        let pool = Arc::new(ThreadPool::with_num_threads(threads));
        Ok(Box::new(move |picture: &Picture| {
            let input =
                NdTensor::from_data([1, 3, picture.height, picture.width], picture.planes());
            let options = RunOptions::default().with_thread_pool(Some(pool.clone()));
            let output: NdTensor<f32, 4> =
                self.0.run_one(input.into(), Some(options))?.try_into()?;
            Ok(output.into_data())
        }))
    }
}
