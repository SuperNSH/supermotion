use nsh_render::{OffsetJoin, PathBoolean, Subpath, combine_paths, offset_path, round_path};
use serde_json::{Value, json};

use super::Kit;

const MAX_CURVES: usize = 20_000;

pub(super) fn run(name: &str, args: &Value, _: &Kit) -> Option<Result<Value, String>> {
    (name == "path-tool").then(|| tool(args))
}

fn tool(args: &Value) -> Result<Value, String> {
    let tool = args.get("tool").and_then(Value::as_str).unwrap_or_default();
    let call = match tool {
        "offset" => "usePathOffset",
        "round" => "useRoundedPath",
        _ => "usePathBoolean",
    };
    let a = subpaths(args, "a", call)?;
    let b = if tool == "boolean" { subpaths(args, "b", call)? } else { Vec::new() };
    let curves: usize = a.iter().chain(&b).map(|subpath| subpath.curves.len()).sum();
    if curves > MAX_CURVES {
        return Err(format!("{call}: at most {MAX_CURVES} path curves, not {curves}"));
    }
    let number = |key: &str| args.get(key).and_then(Value::as_f64).ok_or(format!("{call}: {key} must be a number"));
    let word = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    let result = match tool {
        "offset" => {
            let join = match word("join") {
                "miter" => OffsetJoin::Miter,
                "round" => OffsetJoin::Round,
                "bevel" => OffsetJoin::Bevel,
                other => return Err(format!("{call}: join must be miter, round or bevel, got {other}")),
            };
            offset_path(&a, number("amount")?, join)
        }
        "round" => round_path(&a, number("radius")?),
        "boolean" => {
            let operation = match word("operation") {
                "union" => PathBoolean::Union,
                "difference" => PathBoolean::Difference,
                "intersect" => PathBoolean::Intersect,
                "exclude" => PathBoolean::Exclude,
                other => {
                    return Err(format!(
                        "{call}: operation must be union, difference, intersect or exclude, got {other}"
                    ));
                }
            };
            combine_paths(&a, &b, operation).map_err(|error| format!("{call}: {error}"))?
        }
        other => return Err(format!("supermotion has no path tool `{other}`")),
    };
    Ok(result
        .iter()
        .map(|subpath| {
            let [x, y] = subpath.start;
            json!({ "x": x, "y": y, "curves": subpath.curves, "closed": subpath.closed })
        })
        .collect())
}

fn subpaths(args: &Value, key: &str, call: &str) -> Result<Vec<Subpath>, String> {
    let wrong = || format!("{call}: the path must be SVG path data or a path of finite numbers");
    let numbers = |value: &Value| value.as_f64().ok_or_else(wrong);
    let list = args.get(key).and_then(Value::as_array).ok_or_else(wrong)?;
    list.iter()
        .map(|subpath| {
            let start = [numbers(&subpath["x"])?, numbers(&subpath["y"])?];
            let curves = subpath["curves"]
                .as_array()
                .ok_or_else(wrong)?
                .iter()
                .map(|curve| serde_json::from_value::<[f64; 6]>(curve.clone()).map_err(|_| wrong()))
                .collect::<Result<_, _>>()?;
            Ok(Subpath { start, curves, closed: subpath["closed"].as_bool().unwrap_or(false) })
        })
        .collect()
}
