use std::io::{BufRead, BufReader, Read};

use flate2::read::GzDecoder;
use serde_json::{Value, json};

use super::Kit;
use crate::suggest::closest;

const PACKED: &[u8] = include_bytes!("../../assets/icons.tsv.gz");
const SUGGESTED: usize = 3;

pub(super) fn run(name: &str, args: &Value, _: &Kit) -> Option<Result<Value, String>> {
    (name == "icon").then(|| icon(args["name"].as_str().unwrap_or_default()))
}

pub(crate) fn unpacked() -> std::io::Result<String> {
    let mut text = String::new();
    GzDecoder::new(PACKED).read_to_string(&mut text)?;
    Ok(text)
}

fn icon(asked: &str) -> Result<Value, String> {
    let mut known = Vec::new();
    for line in BufReader::new(GzDecoder::new(PACKED)).lines() {
        let line = line.map_err(|error| format!("Icon: reading the icon set: {error}"))?;
        let mut fields = line.split('\t');
        let mut field = || fields.next().unwrap_or_default();
        let (names, path, dots) = (field(), field(), field());
        if names.split(',').any(|name| name == asked) {
            return Ok(json!({ "path": path, "dots": dots }));
        }
        known.extend(names.split(',').map(str::to_owned));
    }
    let near = closest(asked, known.iter().map(String::as_str), SUGGESTED);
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
