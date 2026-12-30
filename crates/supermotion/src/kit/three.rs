use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use supermotion_3d::{
    Clumps, FontBook, FractureOptions, Glyph3D, ModelPart, ScatterOptions, Text3DOptions, TextAlign, fracture,
    image_grid, noise::Seed, primitive, scatter, surface, text_contours, text_glyphs, triangles,
};

use super::Kit;
use crate::render::resolve_media;

const DEFAULT_LINE_HEIGHT: f32 = 1.25;

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    match name {
        "three-scene" => Some(store(args, kit)),
        "three-text" => Some(outline_handle(args, kit)),
        "model-info" => Some(model_info(args, kit)),
        "fracture" => Some(fractured(args, |src| kit.three.model_parts(src))),
        "model-pose" => Some(model_pose(args, kit).map_err(|error| format!("useModelPose: {error}"))),
        "image-grid" => Some(grid(args, kit).map_err(|error| format!("useImageGrid: {error}"))),
        "scatter" => Some(scattered(args, kit).map_err(|error| format!("useScatter: {error}"))),
        _ => None,
    }
}

fn store(args: &Value, kit: &Kit) -> Result<Value, String> {
    let scene =
        args["scene"].as_str().ok_or_else(|| "Scene3D: the scene must be the JSON text of a scene".to_owned())?;
    kit.three.store(scene).map(Value::from).map_err(|error| error.to_string())
}

fn grid(args: &Value, kit: &Kit) -> Result<Value, String> {
    let src = args["src"].as_str().ok_or("src must be a string")?;
    let side = |name: &str| {
        args[name].as_u64().and_then(|side| u32::try_from(side).ok()).ok_or(format!("{name} must be a whole number"))
    };
    let path = resolve_media(src, &kit.assets, "image").map_err(|error| error.to_string())?;
    let bytes = std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    let grid = image_grid(&bytes, side("columns")?, side("rows")?).map_err(|error| error.message().to_owned())?;
    let colors: Vec<String> = grid
        .colors
        .iter()
        .map(|&[r, g, b, a]| match a {
            255 => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
        })
        .collect();
    Ok(json!({ "values": grid.values, "colors": colors }))
}

fn scattered(args: &Value, kit: &Kit) -> Result<Value, String> {
    let number = |value: &Value, what: &str| value.as_f64().ok_or_else(|| format!("{what} must be a number"));
    let count = args["count"].as_u64().ok_or("count must be a whole number")? as usize;
    let clumps = match &args["density"] {
        Value::Null => None,
        density => Some(Clumps {
            scale: number(&density["scale"], "density.scale")? as f32,
            seed: number(&density["seed"], "density.seed")? as u32,
        }),
    };
    let options = ScatterOptions {
        count,
        seed: number(&args["seed"], "seed")? as u32,
        distance: args["distance"].as_f64().map(|distance| distance as f32),
        clumps,
        upright: args["upright"].as_bool() == Some(true),
        scale: [number(&args["scale"][0], "scale")? as f32, number(&args["scale"][1], "scale")? as f32],
    };
    let places = scatter(&source_triangles(args, kit)?, &options).map_err(|error| error.message().to_owned())?;
    Ok(json!({
        "matrices": places.iter().map(|place| place.to_cols_array().to_vec()).collect::<Vec<_>>(),
        "positions": places.iter().map(|place| place.w_axis.truncate().to_array()).collect::<Vec<_>>(),
    }))
}

fn source_triangles(args: &Value, kit: &Kit) -> Result<Vec<[glam::Vec3; 3]>, String> {
    let message = |error: supermotion_3d::Error| error.message().to_owned();
    if let Some(src) = args["src"].as_str() {
        let parts = kit.three.model_parts(src).map_err(message)?;
        return Ok(parts.iter().flat_map(|part| triangles(&part.mesh, part.matrix)).collect());
    }
    let numbers = |value: &Value| -> Result<Vec<f32>, String> {
        let list = value.as_array().ok_or("the source must have src, geometry or fn")?;
        list.iter()
            .map(|item| item.as_f64().map(|item| item as f32).ok_or_else(|| "the source takes numbers".to_owned()))
            .collect()
    };
    let mesh = match args["geometry"].as_str() {
        Some(kind) => primitive(kind, &numbers(&args["args"])?),
        None => {
            let points: Vec<glam::Vec3> =
                numbers(&args["points"])?.as_chunks::<3>().0.iter().map(|&p| p.into()).collect();
            let columns = args["columns"].as_u64().ok_or("the source must have src, geometry or fn")? as u32;
            surface(columns, columns, &points, None)
        }
    };
    Ok(triangles(&mesh.map_err(message)?, glam::Mat4::IDENTITY).collect())
}

pub(crate) fn fractured(
    args: &Value,
    parts: impl FnOnce(&str) -> supermotion_3d::Result<Vec<ModelPart>>,
) -> Result<Value, String> {
    let options = fracture_options(args).map_err(|error| format!("fracture: {error}"))?;
    let src = args["src"].as_str().ok_or("fracture: src must be a string")?;
    let pieces = parts(src)
        .and_then(|parts| fracture(&parts, &options))
        .map_err(|error| format!("fracture: {src}: {}", error.message()))?;
    let pieces: Vec<Value> = pieces
        .iter()
        .map(|piece| {
            json!({
                "center": piece.center.to_array(),
                "points": piece.points.iter().map(|at| at.to_array()).collect::<Vec<_>>(),
                "planes": piece.planes.iter().map(|plane| plane.to_array()).collect::<Vec<_>>(),
                "volume": piece.volume,
                "neighbors": piece.neighbors,
            })
        })
        .collect();
    Ok(Value::Array(pieces))
}

fn fracture_options(args: &Value) -> Result<FractureOptions, String> {
    let default = FractureOptions::default();
    let number = |value: &Value, name: &str| {
        value.as_f64().map(|number| number as f32).ok_or_else(|| format!("{name} must be a number, got {value}"))
    };
    let vector = |name: &str| match &args[name] {
        Value::Null => Ok(None),
        value => match value.as_array().map(Vec::as_slice) {
            Some([x, y, z]) => Ok(Some(glam::Vec3::new(number(x, name)?, number(y, name)?, number(z, name)?))),
            _ => Err(format!("{name} must be [x, y, z], got {value}")),
        },
    };
    Ok(FractureOptions {
        pieces: match &args["pieces"] {
            Value::Null => default.pieces,
            value => value.as_u64().ok_or_else(|| format!("pieces must be a whole number, got {value}"))? as usize,
        },
        at: vector("at")?,
        spread: match &args["spread"] {
            value @ Value::Number(_) => Some(glam::Vec3::splat(number(value, "spread")?)),
            _ => vector("spread")?,
        },
        size: vector("size")?,
        grain: vector("grain")?.unwrap_or(default.grain),
        seed: match &args["seed"] {
            Value::Null => default.seed,
            Value::String(text) => Seed::Text(text.clone()),
            value => {
                let number = value.as_u64().and_then(|number| u32::try_from(number).ok());
                Seed::Number(number.ok_or_else(|| format!("seed must be text or a whole number, got {value}"))?)
            }
        },
        thickness: match &args["thickness"] {
            Value::Null => default.thickness,
            value => number(value, "thickness")?,
        },
        fill: args["fill"].as_bool().unwrap_or(default.fill),
    })
}

fn model_info(args: &Value, kit: &Kit) -> Result<Value, String> {
    let src = args["src"].as_str().ok_or_else(|| "useModelInfo: src must be a string".to_owned())?;
    let info = kit.three.model_info(src).map_err(|error| format!("useModelInfo: {}", error.message()))?;
    let cameras: Vec<Value> = info
        .cameras
        .iter()
        .map(|(name, camera)| {
            json!({
                "name": name,
                "position": camera.position.to_array(),
                "target": camera.target.to_array(),
                "up": camera.up.to_array(),
                "fov": camera.fov_y_degrees,
                "orthoHeight": camera.ortho_height,
                "near": camera.near,
                "far": camera.far,
            })
        })
        .collect();
    Ok(json!({
        "clips": info.clips.iter().map(|clip| json!({ "name": clip.name, "duration": clip.seconds, "stride": clip.stride })).collect::<Vec<_>>(),
        "variants": info.variants,
        "cameras": cameras,
        "lights": info.lights,
        "materials": info.materials,
        "nodes": info.nodes,
        "morphs": info.morphs,
        "rig": info.rig.iter().map(|node| json!({ "name": node.name, "parent": node.parent, "position": node.position.to_array() })).collect::<Vec<_>>(),
        "parts": info.parts,
        "vertices": info.vertices,
        "triangles": info.triangles,
        "bounds": { "min": info.bounds[0].to_array(), "max": info.bounds[1].to_array() },
    }))
}

fn model_pose(args: &Value, kit: &Kit) -> Result<Value, String> {
    let src = args["src"].as_str().ok_or("src must be a string")?;
    let nodes = kit.three.model_pose(src, &args["posing"]).map_err(|error| error.message().to_owned())?;
    let mut matrices = Map::new();
    for (name, matrix) in nodes {
        matrices.entry(name).or_insert_with(|| json!(matrix.to_cols_array()));
    }
    Ok(Value::Object(matrices))
}

fn outline_handle(args: &Value, kit: &Kit) -> Result<Value, String> {
    if args["split"].as_bool() == Some(true) {
        return glyph_handles(args, kit);
    }
    let contours = outline(args, kit)?;
    let count = contours.len();
    let points = contours
        .into_iter()
        .map(|contour| contour.as_chunks::<2>().0.iter().map(|&[x, y]| glam::Vec2::new(x, y)).collect())
        .collect();
    Ok(json!({ "outline": kit.three.store_outline(points), "count": count }))
}

fn glyph_handles(args: &Value, kit: &Kit) -> Result<Value, String> {
    let glyphs: Vec<Value> = glyphs(args, kit)?
        .into_iter()
        .filter_map(|glyph| {
            let (middle, contours) = glyph.centred()?;
            Some(json!({ "index": glyph.index, "x": middle.x, "y": middle.y, "outline": kit.three.store_outline(contours) }))
        })
        .collect();
    Ok(json!({ "glyphs": glyphs }))
}

fn request<'a>(args: &'a Value) -> Result<TextRequest<'a>, String> {
    let text = args["text"].as_str().ok_or_else(|| "Text3D: text must be a string".to_owned())?;
    let weight = args["fontWeight"]
        .as_u64()
        .and_then(|weight| u16::try_from(weight).ok())
        .filter(|weight| (1..=1000).contains(weight))
        .ok_or_else(|| format!("Text3D: fontWeight must be from 1 to 1000, not {}", args["fontWeight"]))?;
    let size = args["size"]
        .as_f64()
        .filter(|size| size.is_finite() && *size > 0.0)
        .ok_or_else(|| format!("Text3D: size must be above 0, not {}", args["size"]))? as f32;
    let line_height = match args.get("lineHeight") {
        None | Some(Value::Null) => DEFAULT_LINE_HEIGHT,
        Some(value) => value
            .as_f64()
            .filter(|height| height.is_finite() && *height > 0.0)
            .ok_or_else(|| format!("Text3D: lineHeight must be above 0, not {value}"))? as f32,
    };
    let align = match args["align"].as_str() {
        Some("left") => TextAlign::Left,
        Some("center") => TextAlign::Center,
        Some("right") => TextAlign::Right,
        other => return Err(format!("Text3D: align must be left, center or right, not {other:?}")),
    };
    let family = match args.get("fontFamily").or_else(|| args.get("font")).filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(value.as_str().ok_or_else(|| "Text3D: fontFamily must be a string".to_owned())?),
    };
    let font_path = match args.get("fontPath").or_else(|| args.get("fontSrc")).filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(value.as_str().ok_or_else(|| "Text3D: fontPath must be a string".to_owned())?),
    };
    let font_data = match args.get("fontData").filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(value.as_str().ok_or_else(|| "Text3D: fontData must be a string".to_owned())?),
    };

    let spec = TextSpec { size, line_height, align, weight, family };
    Ok(TextRequest { text, spec, font_path, font_data })
}

fn outline(args: &Value, kit: &Kit) -> Result<Vec<Vec<f32>>, String> {
    let TextRequest { text, spec, font_path, font_data } = request(args)?;
    if font_path.is_none() && font_data.is_none() {
        return outline_registered(text, &spec, kit);
    }
    let (book, options) = custom_font(&spec, font_path, font_data, kit)?;
    let raw = text_contours(text, &options, &book).map_err(|error| error.message().to_owned())?;
    Ok(raw.into_iter().map(|contour| contour.into_iter().flat_map(|point| [point.x, point.y]).collect()).collect())
}

fn glyphs(args: &Value, kit: &Kit) -> Result<Vec<Glyph3D>, String> {
    let TextRequest { text, spec, font_path, font_data } = request(args)?;
    if font_path.is_none() && font_data.is_none() {
        return registered_glyphs(text, &spec, kit);
    }
    let (book, options) = custom_font(&spec, font_path, font_data, kit)?;
    text_glyphs(text, &options, &book).map_err(|error| error.message().to_owned())
}

struct TextRequest<'a> {
    text: &'a str,
    spec: TextSpec<'a>,
    font_path: Option<&'a str>,
    font_data: Option<&'a str>,
}

struct TextSpec<'a> {
    size: f32,
    line_height: f32,
    align: TextAlign,
    weight: u16,
    family: Option<&'a str>,
}

fn custom_font(
    spec: &TextSpec<'_>,
    font_path: Option<&str>,
    font_data: Option<&str>,
    kit: &Kit,
) -> Result<(FontBook, Text3DOptions), String> {
    let mut book = FontBook::new();
    let mut registered_family = None;
    if let Some(src) = font_path {
        let path = resolve_media(src, &kit.assets, "3D font").map_err(|error| format!("Text3D: {error}"))?;
        let bytes = std::fs::read(&path).map_err(|error| format!("Text3D: reading {}: {error}", path.display()))?;
        registered_family = Some(book.register_bytes(bytes).map_err(|error| error.message().to_owned())?);
    }
    if let Some(encoded) = font_data {
        let bytes = decode_font_data(encoded)?;
        registered_family = Some(book.register_bytes(bytes).map_err(|error| error.message().to_owned())?);
    }
    let mut options = Text3DOptions::default();
    options.size = spec.size;
    options.line_height = spec.line_height;
    options.align = spec.align;
    options.font_weight = spec.weight;
    options.font_family = spec.family.map(str::to_owned).or(registered_family).unwrap_or_else(|| "Inter".to_owned());
    Ok((book, options))
}

fn registered_glyphs(text: &str, spec: &TextSpec<'_>, kit: &Kit) -> Result<Vec<Glyph3D>, String> {
    let pieces = registered_layout(registered_fonts(kit)?, text, spec)?;
    Ok(pieces
        .into_iter()
        .map(|piece| Glyph3D {
            index: piece.index,
            origin: piece.origin,
            contours: piece
                .contours
                .iter()
                .map(|contour| contour.iter().map(|&[x, y]| glam::Vec2::new(x, y)).collect())
                .collect(),
        })
        .collect())
}

fn outline_registered(text: &str, spec: &TextSpec<'_>, kit: &Kit) -> Result<Vec<Vec<f32>>, String> {
    let family = spec.family.unwrap_or("Inter");
    let fonts = registered_fonts(kit)?;
    outline_registered_with_fonts(fonts, text, family, spec.weight, spec.size, spec.line_height, spec.align)
}

fn registered_fonts(kit: &Kit) -> Result<&nsh_render::FontRegistry, String> {
    let fonts = kit.fonts().ok_or_else(|| "Text3D needs the renderer's fonts, and this run has none".to_owned())?;
    Ok(fonts)
}

pub(crate) fn outline_registered_with_fonts(
    fonts: &nsh_render::FontRegistry,
    text: &str,
    family: &str,
    weight: u16,
    size: f32,
    line_height: f32,
    align: TextAlign,
) -> Result<Vec<Vec<f32>>, String> {
    let spec = TextSpec { size, line_height, align, weight, family: Some(family) };
    let pieces = registered_layout(fonts, text, &spec)?;
    Ok(pieces
        .into_iter()
        .flat_map(|Piece { origin, contours, .. }| {
            contours
                .into_iter()
                .map(move |contour| contour.iter().flat_map(|&[x, y]| [x + origin.x, y + origin.y]).collect())
        })
        .collect())
}

struct Piece {
    index: usize,
    origin: glam::Vec2,
    contours: Vec<Vec<[f32; 2]>>,
}

fn registered_layout(fonts: &nsh_render::FontRegistry, text: &str, spec: &TextSpec<'_>) -> Result<Vec<Piece>, String> {
    let family = spec.family.unwrap_or("Inter");
    let line_step = spec.size * spec.line_height;
    let mut placed: Vec<Piece> = Vec::new();
    let mut before = 0;
    for (line_index, raw_line) in text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let outline =
            fonts.text_outline(line, family, spec.weight, spec.size).map_err(|error| format!("Text3D: {error}"))?;
        let shift = match spec.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => -outline.advance / 2.0,
            TextAlign::Right => -outline.advance,
        };
        let mut clusters: BTreeMap<usize, Piece> = BTreeMap::new();
        for (glyph, (&start, &[x, y])) in outline.glyph_starts.iter().zip(&outline.glyph_origins).enumerate() {
            let origin = glam::Vec2::new(x + shift, y - line_index as f32 * line_step);
            let piece = clusters.entry(start).or_insert_with(|| Piece {
                index: before + line[..start].chars().count(),
                origin,
                contours: Vec::new(),
            });
            let apart = origin - piece.origin;
            let moved = |contour: &Vec<[f32; 2]>| contour.iter().map(|&[x, y]| [x + apart.x, y + apart.y]).collect();
            piece.contours.extend(outline.glyph(glyph).iter().map(moved));
        }
        placed.extend(clusters.into_values());
        before += line.chars().count();
    }
    Ok(placed)
}

fn decode_font_data(encoded: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;

    let payload = if let Some(rest) = encoded.strip_prefix("data:") {
        let (meta, data) = rest.split_once(',').ok_or_else(|| "Text3D: fontData data URI is missing ','".to_owned())?;
        if !meta.to_ascii_lowercase().ends_with(";base64") {
            return Err("Text3D: fontData data URI must be base64-encoded".to_owned());
        }
        data
    } else {
        encoded
    };
    let compact: String = payload.chars().filter(|ch| !ch.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|error| format!("Text3D: fontData has invalid base64: {error}"))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, OnceLock};

    use base64::Engine as _;
    use nsh_render::FontRegistry;
    use serde_json::json;

    use super::*;
    use crate::{assets::AssetResolver, three::ThreeScenes};

    const CUSTOM_FONT: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fonts/Custom.ttf"));

    fn test_kit(root: &std::path::Path, with_fonts: bool) -> Kit {
        let assets = Arc::new(AssetResolver::new(root, &[]).expect("resolver"));
        let three = Arc::new(ThreeScenes::new(assets.clone()));
        let fonts = OnceLock::new();
        if with_fonts {
            let _ = fonts.set(crate::kit::SharedFonts::from_registry(Arc::new(FontRegistry::new(false))));
        }
        Kit::for_test(assets, three, fonts)
    }

    fn bounds(contours: &[Vec<f32>]) -> (f32, f32, f32, f32) {
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for contour in contours {
            for &[x, y] in contour.as_chunks::<2>().0 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
        (min_x, max_x, min_y, max_y)
    }

    #[test]
    fn multiline_registered_text_respects_line_height_and_align() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kit = test_kit(dir.path(), true);

        let compact = outline(
            &json!({
                "text": "II\nWWW",
                "fontFamily": "Inter",
                "fontWeight": 700,
                "size": 1.0,
                "lineHeight": 1.0,
                "align": "left",
            }),
            &kit,
        )
        .expect("compact outlines");
        let spaced = outline(
            &json!({
                "text": "II\nWWW",
                "fontFamily": "Inter",
                "fontWeight": 700,
                "size": 1.0,
                "lineHeight": 2.0,
                "align": "left",
            }),
            &kit,
        )
        .expect("spaced outlines");
        let right = outline(
            &json!({
                "text": "II\nWWW",
                "fontFamily": "Inter",
                "fontWeight": 700,
                "size": 1.0,
                "lineHeight": 1.2,
                "align": "right",
            }),
            &kit,
        )
        .expect("right outlines");

        let (min_x_c, max_x_c, min_y_c, max_y_c) = bounds(&compact);
        let (_, _, min_y_s, max_y_s) = bounds(&spaced);
        let (min_x_r, max_x_r, _, _) = bounds(&right);
        assert!(min_y_s < min_y_c - 0.8, "lineHeight pushes second line lower: {min_y_c} vs {min_y_s}");
        assert!((max_y_c - max_y_s).abs() < 1e-4, "top line stays anchored at origin");
        assert!(min_x_c >= -0.05 && max_x_c > 1.0, "left aligned starts near 0");
        assert!(max_x_r <= 0.05 && min_x_r < -1.0, "right aligned ends near 0");
    }

    #[test]
    fn custom_font_path_and_font_data_outline_multiline_without_font_registry() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("Custom.ttf"), CUSTOM_FONT).expect("write font");
        let kit = test_kit(dir.path(), false);

        let from_path = outline(
            &json!({
                "text": "Hello\nmotion",
                "fontPath": "Custom.ttf",
                "fontWeight": 700,
                "size": 0.9,
                "lineHeight": 1.3,
                "align": "center",
            }),
            &kit,
        )
        .expect("outlines from fontPath");
        assert!(!from_path.is_empty());

        let b64 = base64::engine::general_purpose::STANDARD.encode(CUSTOM_FONT);
        let from_data = outline(
            &json!({
                "text": "Hello\nmotion",
                "fontData": format!("data:font/ttf;base64,{b64}"),
                "fontWeight": 700,
                "size": 0.9,
                "lineHeight": 1.3,
                "align": "center",
            }),
            &kit,
        )
        .expect("outlines from fontData");
        assert_eq!(from_path, from_data);
    }

    #[test]
    fn a_text_outline_is_answered_as_a_handle_the_scene_store_resolves() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kit = test_kit(dir.path(), true);
        let args = json!({ "text": "Hi", "fontFamily": "Inter", "fontWeight": 700, "size": 1.0, "align": "center" });
        let answer = outline_handle(&args, &kit).expect("a handle");
        assert!(answer.get("contours").is_none(), "the contours stay in the renderer");
        assert_eq!(answer["count"].as_u64(), Some(outline(&args, &kit).expect("contours").len() as u64));
        assert_eq!(outline_handle(&args, &kit).expect("a handle"), answer, "equal text has one handle");
    }

    #[test]
    fn split_text_answers_one_centred_outline_per_drawn_glyph() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("Custom.ttf"), CUSTOM_FONT).expect("write font");
        let kit = test_kit(dir.path(), true);
        for font in [json!({ "fontFamily": "Inter" }), json!({ "fontPath": "Custom.ttf" })] {
            let mut args = json!({ "text": "l l", "fontWeight": 700, "size": 1.0, "align": "center", "split": true });
            args.as_object_mut().expect("an object").extend(font.as_object().expect("an object").clone());
            let answer = outline_handle(&args, &kit).expect("glyphs");
            let glyphs = answer["glyphs"].as_array().expect("glyphs");
            assert_eq!(glyphs.iter().map(|glyph| glyph["index"].as_u64()).collect::<Vec<_>>(), [Some(0), Some(2)]);
            assert_eq!(glyphs[0]["outline"], glyphs[1]["outline"], "equal letters share one outline: {font}");
            let (left, right) = (glyphs[0]["x"].as_f64().expect("x"), glyphs[1]["x"].as_f64().expect("x"));
            assert!((left + right).abs() < 0.01 && left < 0.0, "centred text mirrors about 0: {left} {right}");
        }
    }

    #[test]
    fn split_and_whole_registered_text_lay_out_alike() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kit = test_kit(dir.path(), true);
        for align in ["left", "center", "right"] {
            let args =
                json!({ "text": "AV i\r\n\nWo", "fontWeight": 700, "size": 1.3, "lineHeight": 1.1, "align": align });
            let whole = outline(&args, &kit).expect("whole text");
            let split: Vec<Vec<f32>> = glyphs(&args, &kit)
                .expect("split text")
                .iter()
                .flat_map(|glyph| {
                    glyph
                        .contours
                        .iter()
                        .map(|contour| contour.iter().flat_map(|&point| (glyph.origin + point).to_array()).collect())
                })
                .collect();
            assert_eq!(whole.len(), split.len(), "{align}");
            for (whole, split) in whole.iter().zip(&split) {
                assert_eq!(whole.len(), split.len(), "{align}");
                assert!(whole.iter().zip(split).all(|(a, b)| (a - b).abs() < 1e-4), "{align}: {whole:?} {split:?}");
            }
        }
    }

    #[test]
    fn registered_text_is_kerned_and_split_by_cluster() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kit = test_kit(dir.path(), true);
        let args = |text: &str, family: &str| json!({ "text": text, "fontFamily": family, "fontWeight": 400, "size": 100.0, "align": "left" });
        let width = |text: &str| bounds(&outline(&args(text, "Inter"), &kit).expect("outlines")).1;
        let advance =
            |text: &str| FontRegistry::new(false).text_outline(text, "Inter", 400, 100.0).expect("Inter").advance;
        assert!(width("AV") < advance("A") + width("V") - 2.0, "the pair is drawn closer than its letters");
        let indices: Vec<usize> =
            glyphs(&args("a\nfix", "Newsreader"), &kit).expect("glyphs").iter().map(|glyph| glyph.index).collect();
        assert_eq!(indices, [0, 1, 3], "a glyph keeps the place of its first character in the text");
    }

    #[test]
    fn unknown_font_error_names_text3d_and_the_missing_family() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kit = test_kit(dir.path(), true);
        let error = outline(
            &json!({ "text": "L", "fontFamily": "Nope", "fontWeight": 700, "size": 1.2, "align": "center" }),
            &kit,
        )
        .expect_err("missing font");
        assert!(error.contains("Text3D") && error.contains("Nope"), "{error}");
    }
}
