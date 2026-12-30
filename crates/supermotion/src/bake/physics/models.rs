use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use rapier3d::{geometry::SharedShape, math::Vector};
use serde_json::Value;
use supermotion_3d::ModelAsset;

use super::{refused, solid};
use crate::{Error, bake::puppet};

pub(super) fn inputs(spec: &Value) -> Vec<String> {
    let listed = spec["bodies"].as_object().into_iter().flatten();
    let sources: BTreeSet<&str> =
        listed.filter_map(|(_, body)| body["shape"]["hull"].as_str().or(body["rig"].as_str())).collect();
    sources.into_iter().map(str::to_owned).collect()
}

pub(super) struct Models<'a>(BTreeMap<String, &'a Path>);

impl<'a> Models<'a> {
    pub(super) fn new(spec: &Value, files: &'a [PathBuf]) -> Result<Self, Error> {
        let sources = inputs(spec);
        if spec["bodies"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, body)| body["rig"].as_str().is_some_and(|source| source.starts_with("data:")))
        {
            return Err(refused("the model of a rig is a model file, not a data: URI".to_owned()));
        }
        if sources.iter().any(|source| source.starts_with("data:")) {
            return Err(refused("a model hull is a model file, not a data: URI".to_owned()));
        }
        if sources.len() != files.len() {
            return Err(refused(format!("a model could not be fetched: {}", sources.join(", "))));
        }
        Ok(Self(sources.into_iter().zip(files.iter().map(PathBuf::as_path)).collect()))
    }

    pub(super) fn rig(&self, source: &str) -> Result<ModelAsset, String> {
        let file = self.0.get(source).ok_or_else(|| format!("{source} was not read"))?;
        puppet::load(file).map_err(|why| format!("{source}: {why}"))
    }

    pub(super) fn hull(&self, at: &str, source: &str) -> Result<SharedShape, Error> {
        let failed = |why: String| refused(format!("{at}.shape.hull {source}{why}"));
        let file = self.0.get(source).ok_or_else(|| failed(" was not read".to_owned()))?;
        let parts = puppet::load(file)
            .and_then(|asset| asset.evaluate(None, 0.0, false).map_err(|error| error.message().to_owned()))
            .map_err(|why| failed(format!(": {why}")))?;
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
