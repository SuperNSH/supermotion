use super::{
    css::arguments_of,
    value::{Lengths, Quantity, absolute_unit, mix, quantities, round},
};

pub(super) type Matrix = [f64; 6];

pub(super) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Length {
    px: f64,
    share: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Translate(Length, Length),
    Scale(f64, f64),
    Rotate(f64),
    RotateAbout(f64, f64, f64),
    TurnX(f64),
    TurnY(f64),
    Skew(f64, f64),
    Matrix(Matrix),
}

pub(super) fn product(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub(super) fn matrix_text(matrix: Matrix) -> String {
    let numbers = matrix.map(|number| round(number).to_string());
    format!("matrix({})", numbers.join(" "))
}

pub(super) fn moved(x: f64, y: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub(super) fn turned(degrees: f64) -> Matrix {
    let (sin, cos) = match degrees.rem_euclid(360.0) {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        other => other.to_radians().sin_cos(),
    };
    [cos, sin, -sin, cos, 0.0, 0.0]
}

pub(super) fn length_of(quantity: &Quantity) -> Option<Length> {
    Some(match quantity.unit.as_str() {
        "" => Length { px: quantity.number, share: 0.0 },
        "%" => Length { px: 0.0, share: quantity.number / 100.0 },
        unit => Length { px: quantity.number * absolute_unit(unit)?, share: 0.0 },
    })
}

impl Length {
    pub(super) const fn share(share: f64) -> Self {
        Self { px: 0.0, share }
    }

    pub(super) fn of(self, whole: f64) -> f64 {
        self.px + self.share * whole
    }

    fn toward(self, other: Self, amount: f64) -> Self {
        Self { px: mix(self.px, other.px, amount), share: mix(self.share, other.share, amount) }
    }
}

pub(super) fn degrees(quantity: &Quantity) -> Option<f64> {
    let scale = match quantity.unit.as_str() {
        "" | "deg" => 1.0,
        "rad" => 180.0 / std::f64::consts::PI,
        "grad" => 0.9,
        "turn" => 360.0,
        _ => return None,
    };
    Some(quantity.number * scale)
}

fn factor(quantity: &Quantity) -> Option<f64> {
    match quantity.unit.as_str() {
        "" => Some(quantity.number),
        "%" => Some(quantity.number / 100.0),
        _ => None,
    }
}

pub(super) fn steps(text: &str) -> Option<Vec<Step>> {
    let mut rest = text.trim();
    let mut steps = Vec::new();
    if rest == "none" {
        return Some(steps);
    }
    while !rest.is_empty() {
        let (name, inside) = rest.split_once('(')?;
        let (arguments, after) = arguments_of(inside);
        steps.push(step(name.trim(), &quantities(arguments)?)?);
        rest = after.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }
    Some(steps)
}

fn step(name: &str, given: &[Quantity]) -> Option<Step> {
    let zero = Length::default();
    Some(match (name.to_ascii_lowercase().as_str(), given) {
        ("translate" | "translatex", [x]) => Step::Translate(length_of(x)?, zero),
        ("translate", [x, y]) | ("translate3d", [x, y, _]) => Step::Translate(length_of(x)?, length_of(y)?),
        ("translatey", [y]) => Step::Translate(zero, length_of(y)?),
        ("translatez", [_]) => Step::Translate(zero, zero),
        ("scale", [both]) => Step::Scale(factor(both)?, factor(both)?),
        ("scale", [x, y]) | ("scale3d", [x, y, _]) => Step::Scale(factor(x)?, factor(y)?),
        ("scalex", [x]) => Step::Scale(factor(x)?, 1.0),
        ("scaley", [y]) => Step::Scale(1.0, factor(y)?),
        ("scalez", [_]) => Step::Scale(1.0, 1.0),
        ("rotate" | "rotatez", [angle]) => Step::Rotate(degrees(angle)?),
        ("rotate", [angle, x, y]) => Step::RotateAbout(degrees(angle)?, x.number, y.number),
        ("rotatex", [angle]) => Step::TurnX(degrees(angle)?),
        ("rotatey", [angle]) => Step::TurnY(degrees(angle)?),
        ("skew" | "skewx", [x]) => Step::Skew(degrees(x)?, 0.0),
        ("skew", [x, y]) => Step::Skew(degrees(x)?, degrees(y)?),
        ("skewy", [y]) => Step::Skew(0.0, degrees(y)?),
        ("matrix", [a, b, c, d, e, f]) => Step::Matrix([a, b, c, d, e, f].map(|quantity| quantity.number)),
        _ => return None,
    })
}

impl Step {
    pub(super) fn matrix(self, lengths: Lengths) -> Matrix {
        match self {
            Self::Translate(x, y) => moved(x.of(lengths.width), y.of(lengths.height)),
            Self::Scale(x, y) => [x, 0.0, 0.0, y, 0.0, 0.0],
            Self::Rotate(angle) => turned(angle),
            Self::RotateAbout(angle, x, y) => product(product(moved(x, y), turned(angle)), moved(-x, -y)),
            Self::TurnX(angle) => [1.0, 0.0, 0.0, turned(angle)[0], 0.0, 0.0],
            Self::TurnY(angle) => [turned(angle)[0], 0.0, 0.0, 1.0, 0.0, 0.0],
            Self::Skew(x, y) => [1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0],
            Self::Matrix(matrix) => matrix,
        }
    }

    fn nothing(self) -> Self {
        match self {
            Self::Translate(..) => Self::Translate(Length::default(), Length::default()),
            Self::Scale(..) => Self::Scale(1.0, 1.0),
            Self::Rotate(_) => Self::Rotate(0.0),
            Self::RotateAbout(_, x, y) => Self::RotateAbout(0.0, x, y),
            Self::TurnX(_) => Self::TurnX(0.0),
            Self::TurnY(_) => Self::TurnY(0.0),
            Self::Skew(..) => Self::Skew(0.0, 0.0),
            Self::Matrix(_) => Self::Matrix(IDENTITY),
        }
    }

    fn toward(self, other: Self, amount: f64) -> Option<Self> {
        let mix = |a, b| mix(a, b, amount);
        Some(match (self, other) {
            (Self::Translate(ax, ay), Self::Translate(bx, by)) => {
                Self::Translate(ax.toward(bx, amount), ay.toward(by, amount))
            }
            (Self::Scale(ax, ay), Self::Scale(bx, by)) => Self::Scale(mix(ax, bx), mix(ay, by)),
            (Self::Rotate(a), Self::Rotate(b)) => Self::Rotate(mix(a, b)),
            (Self::RotateAbout(a, ax, ay), Self::RotateAbout(b, bx, by)) => {
                Self::RotateAbout(mix(a, b), mix(ax, bx), mix(ay, by))
            }
            (Self::TurnX(a), Self::TurnX(b)) => Self::TurnX(mix(a, b)),
            (Self::TurnY(a), Self::TurnY(b)) => Self::TurnY(mix(a, b)),
            (Self::Skew(ax, ay), Self::Skew(bx, by)) => Self::Skew(mix(ax, bx), mix(ay, by)),
            (Self::Matrix(a), Self::Matrix(b)) => Self::Matrix(between(a, b, amount)?),
            _ => return None,
        })
    }
}

pub(super) fn whole(steps: &[Step], lengths: Lengths) -> Matrix {
    steps.iter().fold(IDENTITY, |matrix, step| product(matrix, step.matrix(lengths)))
}

pub(super) fn toward(a: &[Step], b: &[Step], amount: f64, lengths: Lengths) -> Matrix {
    let count = a.len().max(b.len());
    let pairs = (0..count).map(|index| match (a.get(index), b.get(index)) {
        (Some(a), Some(b)) => a.toward(*b, amount),
        (Some(a), None) => a.toward(a.nothing(), amount),
        (None, Some(b)) => b.nothing().toward(*b, amount),
        (None, None) => None,
    });
    if let Some(steps) = pairs.collect::<Option<Vec<_>>>() {
        return whole(&steps, lengths);
    }
    let (a, b) = (whole(a, lengths), whole(b, lengths));
    between(a, b, amount).unwrap_or(if amount < 0.5 { a } else { b })
}

struct Parts {
    x: f64,
    y: f64,
    scale_x: f64,
    scale_y: f64,
    angle: f64,
    shear: [f64; 4],
}

fn parts([a, b, c, d, x, y]: Matrix) -> Option<Parts> {
    let determinant = a * d - b * c;
    if determinant.abs() < 1e-12 {
        return None;
    }
    let mut scale_x = a.hypot(b);
    let mut scale_y = c.hypot(d);
    if determinant < 0.0 {
        if a < d {
            scale_x = -scale_x;
        } else {
            scale_y = -scale_y;
        }
    }
    let (row_x, row_y) = ([a / scale_x, b / scale_x], [c / scale_y, d / scale_y]);
    let angle = row_x[1].atan2(row_x[0]);
    let (sin, cos) = (-angle).sin_cos();
    let back = |[x, y]: [f64; 2]| [cos * x - sin * y, sin * x + cos * y];
    let ([a, b], [c, d]) = (back(row_x), back(row_y));
    Some(Parts { x, y, scale_x, scale_y, angle: angle.to_degrees(), shear: [a, b, c, d] })
}

fn between(from: Matrix, to: Matrix, amount: f64) -> Option<Matrix> {
    let (mut a, mut b) = (parts(from)?, parts(to)?);
    if (a.scale_x < 0.0 && b.scale_y < 0.0) || (a.scale_y < 0.0 && b.scale_x < 0.0) {
        a.scale_x = -a.scale_x;
        a.scale_y = -a.scale_y;
        a.angle += if a.angle < 0.0 { 180.0 } else { -180.0 };
    }
    if (a.angle - b.angle).abs() > 180.0 {
        if a.angle > b.angle {
            a.angle -= 360.0;
        } else {
            b.angle -= 360.0;
        }
    }
    let mix = |a, b| mix(a, b, amount);
    let shear = [0, 1, 2, 3].map(|at| mix(a.shear[at], b.shear[at]));
    let placed = product(moved(mix(a.x, b.x), mix(a.y, b.y)), turned(mix(a.angle, b.angle)));
    let sheared = product(placed, [shear[0], shear[1], shear[2], shear[3], 0.0, 0.0]);
    Some(product(sheared, [mix(a.scale_x, b.scale_x), 0.0, 0.0, mix(a.scale_y, b.scale_y), 0.0, 0.0]))
}

#[cfg(test)]
mod tests {
    use super::{Lengths, matrix_text, steps, toward, whole};

    const BOX: Lengths = Lengths { width: 200.0, height: 100.0 };

    fn between(a: &str, b: &str, amount: f64) -> String {
        matrix_text(toward(&steps(a).expect("a"), &steps(b).expect("b"), amount, BOX))
    }

    #[test]
    fn transforms_are_read_with_css_and_svg_spellings() {
        for (text, expected) in [
            ("translate(10px, 50%)", "matrix(1 0 0 1 10 50)"),
            ("translateX(10) scale(2)", "matrix(2 0 0 2 10 0)"),
            ("rotate(0.25turn)", "matrix(0 1 -1 0 0 0)"),
            ("rotate(90 10 0)", "matrix(0 1 -1 0 10 -10)"),
            ("rotateY(60deg)", "matrix(0.5 0 0 1 0 0)"),
            ("skewX(45)", "matrix(1 0 1 1 0 0)"),
            ("translate3d(1px,2px,0) scaleY(50%)", "matrix(1 0 0 0.5 1 2)"),
            ("none", "matrix(1 0 0 1 0 0)"),
        ] {
            assert_eq!(matrix_text(whole(&steps(text).expect(text), BOX)), expected, "{text}");
        }
        assert!(steps("perspective(40px)").is_none());
    }

    #[test]
    fn like_functions_mix_one_by_one_and_unlike_ones_as_matrices() {
        assert_eq!(between("rotate(0deg)", "rotate(360deg)", 0.25), "matrix(0 1 -1 0 0 0)");
        assert_eq!(between("none", "translate(10px) scale(3)", 0.5), "matrix(2 0 0 2 5 0)");
        assert_eq!(between("scale(1)", "translateX(10px)", 0.5), "matrix(1 0 0 1 5 0)");
        assert_eq!(between("matrix(1 0 0 1 0 0)", "matrix(0 1 -1 0 0 0)", 1.0), "matrix(0 1 -1 0 0 0)");
        assert_eq!(between("scale(1)", "rotate(90deg)", 0.5), "matrix(0.70711 0.70711 -0.70711 0.70711 0 0)");
    }
}
