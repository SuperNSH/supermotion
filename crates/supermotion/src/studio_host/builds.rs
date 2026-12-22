use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use nsh_core::{ApproxTextEngine, Points, Size};
use serde_json::{Map, Value};

use super::protocol::HostError;
use crate::{
    Driver,
    bundle::{Bundle, CompileOptions, Extensions, compile_with},
    driver::CompositionMeta,
    stage::lock,
};

const KEPT_METAS: usize = 32;

type Metas = Arc<Vec<CompositionMeta>>;

pub(super) struct Build {
    pub(super) serial: u64,
    pub(super) bundle: Arc<Bundle>,
    metas: Mutex<BTreeMap<String, Metas>>,
}

impl Build {
    fn metas(&self, props: Option<&Value>) -> Result<Metas, crate::Error> {
        let key = props.map(Value::to_string).unwrap_or_default();
        if let Some(metas) = lock(&self.metas).get(&key) {
            return Ok(metas.clone());
        }
        let viewport = Size::new(Points(1920.0), Points(1080.0));
        let mut driver = Driver::start(&self.bundle, viewport, 1.0, ApproxTextEngine)?;
        if let Some(props) = props {
            driver.set_props(props.clone())?;
        }
        driver.resolve_compositions(None)?;
        let metas = Arc::new(driver.compositions());
        let mut kept = lock(&self.metas);
        if kept.len() >= KEPT_METAS {
            kept.clear();
        }
        kept.insert(key, metas.clone());
        Ok(metas)
    }
}

pub(super) struct Builds {
    pub(super) entry: PathBuf,
    pub(super) extensions: Extensions,
    serial: AtomicU64,
    current: Mutex<Option<Result<Arc<Build>, HostError>>>,
}

impl Builds {
    pub(super) fn new(entry: PathBuf, extensions: Extensions) -> Self {
        Self { entry, extensions, serial: AtomicU64::new(1), current: Mutex::default() }
    }

    pub(super) fn serial(&self) -> u64 {
        self.serial.load(Ordering::SeqCst)
    }

    pub(super) fn current(&self) -> Result<Arc<Build>, HostError> {
        let mut current = lock(&self.current);
        current
            .get_or_insert_with(|| {
                let options =
                    CompileOptions { extensions: self.extensions.clone(), studio: true, ..CompileOptions::default() };
                let bundle = compile_with(&self.entry, &options).map_err(|error| HostError::of(&error, &self.entry))?;
                Ok(self.built(Arc::new(bundle)))
            })
            .clone()
    }

    fn built(&self, bundle: Arc<Bundle>) -> Arc<Build> {
        Arc::new(Build { serial: self.serial(), bundle, metas: Mutex::default() })
    }

    pub(super) fn sources_changed(&self) -> Option<Result<Arc<Build>, HostError>> {
        let was_built = {
            let mut current = lock(&self.current);
            self.serial.fetch_add(1, Ordering::SeqCst);
            current.take().is_some()
        };
        was_built.then(|| self.current())
    }

    pub(super) fn media_changed(&self) {
        let mut current = lock(&self.current);
        self.serial.fetch_add(1, Ordering::SeqCst);
        if let Some(Ok(build)) = &*current {
            *current = Some(Ok(self.built(build.bundle.clone())));
        }
    }

    pub(super) fn composition(
        &self,
        build: &Build,
        id: &str,
        props: Option<&Value>,
    ) -> Result<CompositionMeta, HostError> {
        let metas = build.metas(props).map_err(|error| HostError::of(&error, &self.entry))?;
        let known = || metas.iter().map(|meta| meta.id.as_str()).collect::<Vec<_>>().join(", ");
        metas.iter().find(|meta| meta.id == id).cloned().ok_or_else(|| {
            HostError::new(super::protocol::NOT_FOUND, format!("no composition {id:?}; there is {}", known()))
        })
    }
}

pub(super) struct Edited {
    pub(super) document: Option<Map<String, Value>>,
    pub(super) props: Option<Value>,
}

impl Edited {
    pub(super) fn new(
        document: Option<Map<String, Value>>,
        props: Option<Map<String, Value>>,
    ) -> Result<Self, HostError> {
        let mut document = document;
        let saved = match document.as_mut().and_then(|document| document.remove("props")) {
            None | Some(Value::Null) => None,
            Some(Value::Object(props)) => Some(props),
            Some(_) => return Err(HostError::bad("document.props must be a JSON object")),
        };
        let props = match (saved, props) {
            (Some(mut saved), Some(props)) => {
                saved.extend(props);
                Some(saved)
            }
            (saved, props) => saved.or(props),
        };
        Ok(Self { document, props: props.map(Value::Object) })
    }
}

pub(super) fn is_studio_document(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(".studio.json"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_props_of_a_request_win_over_the_documents() {
        let object = |value: Value| value.as_object().cloned();
        let edited =
            Edited::new(object(json!({ "layers": [], "props": { "a": 1, "b": 1 } })), object(json!({ "b": 2 })));
        let edited = edited.map_err(|_| "refused").unwrap();
        assert_eq!(edited.props, Some(json!({ "a": 1, "b": 2 })));
        assert_eq!(edited.document, object(json!({ "layers": [] })));
        assert!(Edited::new(object(json!({ "props": 3 })), None).is_err());
    }
}
