use std::{collections::HashMap, io::Read, sync::OnceLock};

use flate2::read::GzDecoder;
use serde_json::{Value, json};

use super::Kit;
use crate::suggest::closest;

const PACKED: &[u8] = include_bytes!("../../assets/icons.tsv.gz");
const SUGGESTED: usize = 3;

struct IconIndex {
    text: &'static str,
    entries: HashMap<&'static str, (&'static str, &'static str)>,
    names: Vec<&'static str>,
}

fn index() -> Result<&'static IconIndex, String> {
    static INDEX: OnceLock<Result<IconIndex, String>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let mut text = String::new();
            GzDecoder::new(PACKED)
                .read_to_string(&mut text)
                .map_err(|error| format!("Icon: reading the icon set: {error}"))?;
            let text: &'static str = Box::leak(text.into_boxed_str());
            let mut entries = HashMap::new();
            let mut names = Vec::new();
            for line in text.lines() {
                let mut fields = line.split('\t');
                let mut field = || fields.next().unwrap_or_default();
                let (aliases, path, dots) = (field(), field(), field());
                for alias in aliases.split(',') {
                    entries.insert(alias, (path, dots));
                    names.push(alias);
                }
            }
            Ok(IconIndex { text, entries, names })
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub(super) fn run(name: &str, args: &Value, _: &Kit) -> Option<Result<Value, String>> {
    (name == "icon").then(|| icon(args["name"].as_str().unwrap_or_default()))
}

pub(crate) fn unpacked() -> std::io::Result<&'static str> {
    index().map(|index| index.text).map_err(std::io::Error::other)
}

fn icon(asked: &str) -> Result<Value, String> {
    let index = index()?;
    if let Some(&(path, dots)) = index.entries.get(asked) {
        return Ok(json!({ "path": path, "dots": dots }));
    }
    let near = closest(asked, index.names.iter().copied(), SUGGESTED);
    let hint = match near.as_slice() {
        [] => "the names are at https://lucide.dev/icons".to_owned(),
        [only] => format!("did you mean {only:?}?"),
        [first @ .., last] => {
            let first: Vec<String> = first.iter().map(|name| format!("{name:?}")).collect();
            format!("did you mean {} or {last:?}?", first.join(", "))
        }
    };
    Err(format!("Icon: no icon {asked:?}; {hint}"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_name_is_given_once_and_every_icon_has_a_path() {
        let text = unpacked().expect("the icon set");
        let mut names = HashSet::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 3, "{line}");
            assert!(fields[1].starts_with('M'), "{line}");
            assert!(fields[0].split(',').all(|name| names.insert(name)), "{line}");
        }
        assert!(names.len() > 2_500, "{} names", names.len());
    }

    #[test]
    fn logos_are_left_out() {
        for logo in ["bluetooth", "creative-commons", "github", "figma", "chrome"] {
            assert!(icon(logo).is_err(), "{logo}");
        }
    }

    #[test]
    fn a_name_that_is_not_there_gets_the_nearest_ones() {
        let error = |asked| icon(asked).expect_err(asked);
        assert_eq!(error("rocet"), r#"Icon: no icon "rocet"; did you mean "rocket"?"#);
        assert!(error("ArrowRight").contains(r#"did you mean "arrow-right""#), "{}", error("ArrowRight"));
        assert!(error("shopping-trolley").contains("\"shopping-"), "{}", error("shopping-trolley"));
        assert_eq!(error("qqqqqqqq"), r#"Icon: no icon "qqqqqqqq"; the names are at https://lucide.dev/icons"#);
    }
}
