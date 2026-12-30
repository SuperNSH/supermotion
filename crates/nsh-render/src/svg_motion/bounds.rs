use roxmltree::Node;
use skia_safe::{Matrix as SkMatrix, Path, PathBuilder, RRect, Rect, utils::parse_path};

use super::{
    Page,
    css::{arguments_of, unquoted},
    transform::{Matrix, steps, whole},
    value::{Lengths, quantities},
};

const MAX_DEPTH: usize = 32;

pub(super) fn bounds(node: Node, page: &Page) -> Option<Rect> {
    let mut path = PathBuilder::new();
    outline(node, page, &mut path, &sk_matrix(super::transform::IDENTITY), 0);
    let path = path.detach();
    (!path.is_empty()).then(|| path.compute_tight_bounds())
}

fn sk_matrix(matrix: Matrix) -> SkMatrix {
    let [a, b, c, d, e, f] = matrix.map(|number| number as f32);
    SkMatrix::new_all(a, c, e, b, d, f, 0.0, 0.0, 1.0)
}

fn length(node: Node, page: &Page, name: &str, whole: f64) -> Option<f32> {
    let text = page.sheet.specified(node, name)?;
    let list = quantities(&text)?;
    super::transform::length_of(list.first()?).map(|length| length.of(whole) as f32)
}

fn rounded_rect(node: Node, page: &Page, width: f64, height: f64) -> Path {
    let rect = Rect::from_xywh(
        length(node, page, "x", width).unwrap_or(0.0),
        length(node, page, "y", height).unwrap_or(0.0),
        length(node, page, "width", width).unwrap_or(0.0),
        length(node, page, "height", height).unwrap_or(0.0),
    );
    let rx = length(node, page, "rx", width);
    let ry = length(node, page, "ry", height);
    let (rx, ry) = match (rx, ry) {
        (Some(rx), Some(ry)) => (rx, ry),
        (Some(rx), None) => (rx, rx),
        (None, Some(ry)) => (ry, ry),
        (None, None) => return Path::rect(rect, None),
    };
    if rx > 0.0 && ry > 0.0 { Path::rrect(RRect::new_rect_xy(rect, rx, ry), None) } else { Path::rect(rect, None) }
}

fn outline(node: Node, page: &Page, out: &mut PathBuilder, placed: &SkMatrix, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Lengths { width, height } = page.lengths;
    let across = |name| length(node, page, name, width).unwrap_or(0.0);
    let down = |name| length(node, page, name, height).unwrap_or(0.0);
    let diagonal = ((width.powi(2) + height.powi(2)) / 2.0).sqrt();
    let shape: Option<Path> = match node.tag_name().name() {
        "rect" => Some(rounded_rect(node, page, width, height)),
        "image" | "foreignObject" => {
            Some(Path::rect(Rect::from_xywh(across("x"), down("y"), across("width"), down("height")), None))
        }
        "circle" => {
            let radius = length(node, page, "r", diagonal).unwrap_or(0.0);
            Some(oval(across("cx"), down("cy"), radius, radius))
        }
        "ellipse" => Some(oval(across("cx"), down("cy"), across("rx"), down("ry"))),
        "line" => parse_path::from_svg(format!("M{} {}L{} {}", across("x1"), down("y1"), across("x2"), down("y2"))),
        "polyline" | "polygon" => {
            node.attribute("points").and_then(|points| parse_path::from_svg(format!("M{points}")))
        }
        "path" => page.sheet.specified(node, "d").and_then(|text| {
            let text = text.trim();
            let path = match text.strip_prefix("path(") {
                Some(inside) => unquoted(arguments_of(inside).0.trim()),
                None => text,
            };
            parse_path::from_svg(path)
        }),
        "g" | "a" | "svg" | "symbol" | "switch" => {
            for child in node.children().filter(Node::is_element) {
                inside(child, page, out, placed, depth);
            }
            None
        }
        "use" => {
            let moved = SkMatrix::concat(placed, &SkMatrix::translate((across("x"), down("y"))));
            if let Some(shown) = page.linked(node) {
                inside(shown, page, out, &moved, depth);
            }
            None
        }
        _ => None,
    };
    if let Some(shape) = shape {
        out.add_path_with_transform(&shape, placed, None);
    }
}

fn inside(node: Node, page: &Page, out: &mut PathBuilder, placed: &SkMatrix, depth: usize) {
    let own = page.sheet.specified(node, "transform").and_then(|text| steps(&text)).unwrap_or_default();
    let placed = SkMatrix::concat(placed, &sk_matrix(whole(&own, page.lengths)));
    outline(node, page, out, &placed, depth + 1);
}

fn oval(x: f32, y: f32, rx: f32, ry: f32) -> Path {
    Path::oval(Rect::new(x - rx, y - ry, x + rx, y + ry), None)
}

#[cfg(test)]
mod tests {
    use roxmltree::Document;
    use skia_safe::Rect;

    use super::{Page, bounds};

    fn box_of(body: &str) -> Rect {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{body}</svg>"#);
        let document = Document::parse(&svg).expect("an SVG");
        let page = Page::read(document.root_element());
        let node = document.descendants().find(|node| node.attribute("id") == Some("a")).expect("the element");
        bounds(node, &page).expect("bounds")
    }

    #[test]
    fn css_geometry_and_rounded_rects_set_tight_bounds() {
        let styled = box_of(r#"<style>rect { x: 2px; y: 4px; width: 6px; height: 8px }</style><rect id="a"/>"#);
        assert_eq!(styled, Rect::from_xywh(2.0, 4.0, 6.0, 8.0));

        let pathed = box_of(r#"<style>path { d: path("M1 2h4v6") }</style><path id="a"/>"#);
        assert_eq!(pathed, Rect::new(1.0, 2.0, 5.0, 8.0));

        let rounded =
            box_of(r#"<g id="a"><rect x="0" y="0" width="10" height="10" rx="5" transform="rotate(45 5 5)"/></g>"#);
        assert!(rounded.left.abs() < 0.05 && (rounded.right - 10.0).abs() < 0.05, "{rounded:?}");
        assert!(rounded.top.abs() < 0.05 && (rounded.bottom - 10.0).abs() < 0.05, "{rounded:?}");

        let sharp = box_of(r#"<g id="a"><rect x="0" y="0" width="10" height="10" transform="rotate(45 5 5)"/></g>"#);
        assert!(sharp.left < -1.5 && sharp.right > 11.5, "{sharp:?}");
    }
}
