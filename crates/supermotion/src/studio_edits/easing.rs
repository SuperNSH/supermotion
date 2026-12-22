use std::borrow::Cow;

const COORDINATE_UNITS: i32 = 10_000;
const COORDINATE_DECIMALS: usize = 4;
const NEWTON_STEPS: usize = 8;
const BISECTION_STEPS: usize = 32;
const SOLVED: f64 = 1e-7;

pub(super) const FORMAT_1_EASINGS: &str = "linear, easeIn, easeOut, easeInOut or spring";
pub(super) const EASINGS: &str = "linear, easeIn, easeOut, easeInOut, spring, hold, bounceOut, elasticOut or \
     cubic-bezier(x1, y1, x2, y2) with x in 0..1, y in -5..5 and at most 4 decimals";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Spring,
    Hold,
    BounceOut,
    ElasticOut,
    Bezier(Bezier),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bezier {
    ten_thousandths: [i32; 4],
}

impl Easing {
    pub fn text(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Linear => "linear",
            Self::EaseIn => "easeIn",
            Self::EaseOut => "easeOut",
            Self::EaseInOut => "easeInOut",
            Self::Spring => "spring",
            Self::Hold => "hold",
            Self::BounceOut => "bounceOut",
            Self::ElasticOut => "elasticOut",
            Self::Bezier(curve) => return Cow::Owned(curve.text()),
        })
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "linear" => Self::Linear,
            "easeIn" => Self::EaseIn,
            "easeOut" => Self::EaseOut,
            "easeInOut" => Self::EaseInOut,
            "spring" => Self::Spring,
            "hold" => Self::Hold,
            "bounceOut" => Self::BounceOut,
            "elasticOut" => Self::ElasticOut,
            _ => return Bezier::parse(text).map(Self::Bezier),
        })
    }

    pub(super) fn in_format_1(self) -> bool {
        matches!(self, Self::Linear | Self::EaseIn | Self::EaseOut | Self::EaseInOut | Self::Spring)
    }
}

impl Bezier {
    fn parse(text: &str) -> Option<Self> {
        let list = text.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
        let numbers: Vec<i32> = list.split(", ").map(coordinate).collect::<Option<_>>()?;
        let ten_thousandths: [i32; 4] = numbers.try_into().ok()?;
        let [x1, y1, x2, y2] = ten_thousandths;
        let inside = [x1, x2].iter().all(|x| (0..=COORDINATE_UNITS).contains(x))
            && [y1, y2].iter().all(|y| (-5 * COORDINATE_UNITS..=5 * COORDINATE_UNITS).contains(y));
        inside.then_some(Self { ten_thousandths })
    }

    fn text(self) -> String {
        let [x1, y1, x2, y2] = self.points();
        format!("cubic-bezier({x1}, {y1}, {x2}, {y2})")
    }

    pub(super) fn points(self) -> [f64; 4] {
        self.ten_thousandths.map(|value| f64::from(value) / f64::from(COORDINATE_UNITS))
    }

    fn at(self, p: f64) -> f64 {
        if p <= 0.0 || p >= 1.0 {
            return p.clamp(0.0, 1.0);
        }
        let [x1, y1, x2, y2] = self.points();
        let along = |t: f64| polynomial(x1, x2, t);
        let mut t = p;
        for _ in 0..NEWTON_STEPS {
            let slope = slope(x1, x2, t);
            if slope.abs() < f64::EPSILON {
                break;
            }
            t -= (along(t) - p) / slope;
        }
        if !((0.0..=1.0).contains(&t) && (along(t) - p).abs() <= SOLVED) {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..BISECTION_STEPS {
                t = (low + high) / 2.0;
                if along(t) < p { low = t } else { high = t }
            }
        }
        polynomial(y1, y2, t)
    }
}

fn coordinate(text: &str) -> Option<i32> {
    let (negative, digits) = text.strip_prefix('-').map_or((false, text), |rest| (true, rest));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !plain(whole) || whole.len() > 1 || !plain(fraction) || fraction.len() > COORDINATE_DECIMALS {
        return None;
    }
    let value = whole.parse::<i32>().ok()? * COORDINATE_UNITS + format!("{fraction:0<4}").parse::<i32>().ok()?;
    Some(if negative { -value } else { value })
}

fn polynomial(first: f64, second: f64, t: f64) -> f64 {
    let c = 3.0 * first;
    let b = 3.0 * (second - first) - c;
    let a = 1.0 - c - b;
    ((a * t + b) * t + c) * t
}

fn slope(first: f64, second: f64, t: f64) -> f64 {
    let c = 3.0 * first;
    let b = 3.0 * (second - first) - c;
    let a = 1.0 - c - b;
    (3.0 * a * t + 2.0 * b) * t + c
}

pub fn ease(easing: Easing, p: f32) -> f32 {
    match easing {
        Easing::Linear => p,
        Easing::EaseIn => p * p * p,
        Easing::EaseOut => 1.0 - (1.0 - p).powi(3),
        Easing::EaseInOut => {
            if p < 0.5 {
                4.0 * p * p * p
            } else {
                1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
            }
        }
        Easing::Spring => 1.0 - (-6.0 * p).exp() * (2.5 * std::f32::consts::PI * p).cos(),
        Easing::Hold => f32::from(u8::from(p >= 1.0)),
        Easing::BounceOut => bounce(f64::from(p)) as f32,
        Easing::ElasticOut => elastic(f64::from(p)) as f32,
        Easing::Bezier(curve) => curve.at(f64::from(p)) as f32,
    }
}

fn bounce(p: f64) -> f64 {
    const STEEPNESS: f64 = 7.5625;
    const SPAN: f64 = 2.75;
    let (peak, floor) = if p < 1.0 / SPAN {
        (0.0, 0.0)
    } else if p < 2.0 / SPAN {
        (1.5, 0.75)
    } else if p < 2.5 / SPAN {
        (2.25, 0.9375)
    } else {
        (2.625, 0.984375)
    };
    let from_peak = p - peak / SPAN;
    STEEPNESS * from_peak * from_peak + floor
}

fn elastic(p: f64) -> f64 {
    if p <= 0.0 || p >= 1.0 {
        return p.clamp(0.0, 1.0);
    }
    2f64.powf(-10.0 * p) * ((10.0 * p - 0.75) * std::f64::consts::TAU / 3.0).sin() + 1.0
}
