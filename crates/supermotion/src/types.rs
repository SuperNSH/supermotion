use std::path::{Path, PathBuf};

use nsh_core::element::{Registry, description::SetDescription};
use serde_json::{Value, json};

use crate::{Error, Extensions, bundle, preview::ensure_ignore};

pub(crate) const TSCONFIG: &str = "tsconfig.json";
pub(crate) const GENERATED: &str = ".supermotion";

const OWN_TSCONFIG: &str = r#"{
  "extends": "./.supermotion/tsconfig.json",
  "include": ["**/*.ts", "**/*.tsx"]
}
"#;

pub(crate) fn own_tsconfig() -> &'static str {
    OWN_TSCONFIG
}

pub(crate) fn write_generated(dir: &Path, extensions: &Extensions) -> Result<(), Error> {
    let root = dir.join(GENERATED);
    ensure_ignore(&root)?;
    let types = root.join("types");
    if types.symlink_metadata().is_ok() {
        std::fs::remove_dir_all(&types).map_err(|error| Error::io(format!("removing {}", types.display()), error))?;
    }
    for (name, contents) in declarations(extensions) {
        write(&types.join(name), &contents)?;
    }
    write(&root.join(TSCONFIG), &base_tsconfig()?)
}

pub fn refresh_types(dir: &Path, extensions: &Extensions) -> Result<Vec<PathBuf>, Error> {
    write_generated(dir, extensions)?;
    let mut written = vec![dir.join(GENERATED)];
    let own = dir.join(TSCONFIG);
    if !own.exists() {
        write(&own, OWN_TSCONFIG)?;
        written.push(own);
    }
    Ok(written)
}

pub(crate) fn unused_tsconfig(dir: &Path) -> Option<PathBuf> {
    let own = dir.join(TSCONFIG);
    let text = std::fs::read_to_string(&own).ok()?;
    (!text.contains(".supermotion/tsconfig.json")).then_some(own)
}

fn declarations(extensions: &Extensions) -> Vec<(String, String)> {
    let sets: Vec<SetDescription> =
        extensions.ui_sets().iter().flat_map(Registry::sets).map(SetDescription::from).collect();
    let mut files = nsh_js::type_definitions(&sets);
    files.extend(nsh_bundler::type_definitions());
    let tokens = nsh_base::Theme::default().into_tokens();
    files.push(("nsh/tokens.d.ts".to_owned(), nsh_bundler::tokens_declaration(&tokens)));
    files.push(("nsh/translations.d.ts".to_owned(), nsh_bundler::translations_declaration(&Default::default())));
    files.extend(bundle::module_sources().map(|(path, source)| (path, source.to_owned())));
    files
}

fn base_tsconfig() -> Result<String, Error> {
    let json: String = nsh_bundler::TSCONFIG_BASE.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
    let mut config: Value =
        serde_json::from_str(&json).map_err(|error| Error::invalid(format!("nsh's tsconfig.json: {error}")))?;
    let paths = &mut config["compilerOptions"]["paths"];
    paths["supermotion"] = json!(["./types/supermotion/index.tsx"]);
    paths["supermotion/player"] = json!(["./types/supermotion/player.tsx"]);
    paths["nsh-webgpu"] = json!(["./types/supermotion/webgpu.tsx"]);
    Ok(format!("{config:#}\n"))
}

fn write(path: &Path, contents: &str) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    }
    std::fs::write(path, contents).map_err(|error| Error::io(format!("writing {}", path.display()), error))
}
