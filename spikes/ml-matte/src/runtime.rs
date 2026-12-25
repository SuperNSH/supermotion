#[cfg(feature = "rten")]
mod rten;
#[cfg(feature = "tract")]
mod tract;

use std::path::PathBuf;

use crate::Fallible;
use crate::picture::Picture;

pub type Worker<'a> = Box<dyn FnMut(&Picture) -> Fallible<Vec<f32>> + 'a>;

pub trait Model: Sync {
    fn worker(&self, threads: usize) -> Fallible<Worker<'_>>;
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub runtime: String,
    pub path: PathBuf,
}

impl Spec {
    pub fn parse(text: &str) -> Fallible<Self> {
        let (runtime, path) =
            text.split_once(':').ok_or_else(|| format!("{text:?} is not RUNTIME:MODEL.onnx"))?;
        Ok(Self { runtime: runtime.to_owned(), path: path.into() })
    }

    #[cfg_attr(not(any(feature = "rten", feature = "tract")), expect(unused_variables))]
    pub fn load(&self, picture: &Picture, threads: usize) -> Fallible<Box<dyn Model>> {
        match self.runtime.as_str() {
            #[cfg(feature = "rten")]
            "rten" => Ok(Box::new(rten::Rten::load(&self.path)?)),
            #[cfg(feature = "tract")]
            "tract" => Ok(Box::new(tract::Tract::load(&self.path, picture, threads)?)),
            other => Err(format!("this build has no runtime {other:?}").into()),
        }
    }
}
