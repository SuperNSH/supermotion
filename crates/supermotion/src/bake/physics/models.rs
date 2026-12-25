use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use rapier3d::{geometry::SharedShape, math::Vector};
use serde_json::Value;

use super::{refused, solid};
use crate::Error;

pub(super) fn inputs(spec: &Value) -> Vec<String> {
    let listed = spec["bodies"].as_object().into_iter().flatten();
    let sources: BTreeSet<&str> = listed.filter_map(|(_, body)| body["shape"]["hull"].as_str()).collect();
    sources.into_iter().map(str::to_owned).collect()
}

pub(super) struct Models<'a>(BTreeMap<String, &'a Path>);

impl<'a> Models<'a> {
    pub(super) fn new(spec: &Value, files: &'a [PathBuf]) -> Result<Self, Error> {
        let sources = inputs(spec);
        if sources.iter().any(|source| source.starts_with("data:")) {
            return Err(refused("a model hull is a model file, not a data: URI".to_owned()));
        }
        if sources.len() != files.len() {
            return Err(refused(format!("a model hull could not be fetched: {}", sources.join(", "))));
        }
        Ok(Self(sources.into_iter().zip(files.iter().map(PathBuf::as_path)).collect()))
    }

    pub(super) fn hull(&self, at: &str, source: &str) -> Result<SharedShape, Error> {
        let failed = |why: String| refused(format!("{at}.shape.hull {source}{why}"));
        let file = self.0.get(source).ok_or_else(|| failed(" was not read".to_owned()))?;
        let bytes = std::fs::read(file).map_err(|error| failed(format!(": {error}")))?;
        let parts = supermotion_3d::load_model_asset_with(&bytes, &mut |name| {
            Err(supermotion_3d::Error::new(format!("it needs the file \"{name}\"; use one self-contained .glb")))
        })
        .and_then(|asset| asset.evaluate(None, 0.0, false))
        .map_err(|error| failed(format!(": {}", error.message())))?;
        let points: Vec<Vector> = parts
            .iter()
            .flat_map(|part| {
                part.mesh
                    .positions
                    .iter()
                    .map(|point| Vector::from_array(part.matrix.transform_point3(*point).to_array()))
            })
            .collect();
        solid(&points).ok_or_else(|| failed(" does not enclose a volume".to_owned()))
    }
}
