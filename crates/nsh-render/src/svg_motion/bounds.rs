use roxmltree::Node;
use skia_safe::{Matrix as SkMatrix, Path, PathBuilder, Rect, utils::parse_path};

use super::{
    Page,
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

fn length(node: Node, name: &str, whole: f64) -> Option<f32> {
    let list = quantities(node.attribute(name)?)?;
    super::transform::length_of(list.first()?).map(|length| length.of(whole) as f32)
}

fn outline(node: Node, page: &Page, out: &mut PathBuilder, placed: &SkMatrix, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Lengths { width, height } = page.lengths;
    let across = |name| length(node, name, width).unwrap_or(0.0);
    let down = |name| length(node, name, height).unwrap_or(0.0);
    let shape: Option<Path> = match node.tag_name().name() {
        "rect" | "image" | "foreignObject" => {
            Some(Path::rect(Rect::from_xywh(across("x"), down("y"), across("width"), down("height")), None))
        }
        "circle" => Some(oval(across("cx"), down("cy"), across("r"), across("r"))),
        "ellipse" => Some(oval(across("cx"), down("cy"), across("rx"), down("ry"))),
        "line" => parse_path::from_svg(format!("M{} {}L{} {}", across("x1"), down("y1"), across("x2"), down("y2"))),
        "polyline" | "polygon" => {
            node.attribute("points").and_then(|points| parse_path::from_svg(format!("M{points}")))
        }
        "path" => node.attribute("d").and_then(parse_path::from_svg),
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
