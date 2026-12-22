use super::css::{arguments_of, split_top};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Easing {
    Linear,
    Bezier([f64; 4]),
    Steps { count: f64, jump_start: bool, levels: f64 },
    Points(Vec<(f64, f64)>),
}

const BISECTIONS: usize = 48;

impl Easing {
    pub(super) const EASE: Self = Self::Bezier([0.25, 0.1, 0.25, 1.0]);

    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        Some(match text.as_str() {
            "linear" => Self::Linear,
            "ease" => Self::EASE,
            "ease-in" => Self::Bezier([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => Self::Bezier([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => Self::Bezier([0.42, 0.0, 0.58, 1.0]),
            "step-start" => Self::Steps { count: 1.0, jump_start: true, levels: 1.0 },
            "step-end" => Self::Steps { count: 1.0, jump_start: false, levels: 1.0 },
            _ => {
                let (name, inside) = text.split_once('(')?;
                let arguments = split_top(arguments_of(inside).0, ',');
                match name {
                    "cubic-bezier" => Self::bezier(&arguments)?,
                    "steps" => Self::steps(&arguments)?,
                    "linear" => Self::points(&arguments)?,
                    _ => return None,
                }
            }
        })
    }

    fn bezier(arguments: &[&str]) -> Option<Self> {
        let numbers: Vec<f64> = arguments.iter().map(|text| text.parse().ok()).collect::<Option<_>>()?;
        let points: [f64; 4] = numbers.try_into().ok()?;
        ((0.0..=1.0).contains(&points[0]) && (0.0..=1.0).contains(&points[2])).then_some(Self::Bezier(points))
    }

    fn steps(arguments: &[&str]) -> Option<Self> {
        let count = f64::from(arguments.first()?.parse::<u32>().ok()?);
        let (jump_start, levels) = match arguments.get(1).copied().unwrap_or("end") {
            "start" | "jump-start" => (true, count),
            "end" | "jump-end" => (false, count),
            "jump-none" => (false, count - 1.0),
            "jump-both" => (true, count + 1.0),
            _ => return None,
        };
        (levels >= 1.0).then_some(Self::Steps { count, jump_start, levels })
    }

    fn points(arguments: &[&str]) -> Option<Self> {
        let mut stops: Vec<(Option<f64>, f64)> = Vec::new();
        for argument in arguments {
            let mut output = None;
            let mut inputs = Vec::new();
            for word in argument.split_ascii_whitespace() {
                match word.strip_suffix('%') {
                    Some(percent) => inputs.push(percent.parse::<f64>().ok()? / 100.0),
                    None => output = Some(word.parse::<f64>().ok()?),
                }
            }
            let output = output?;
            if inputs.is_empty() {
                stops.push((None, output));
            }
            stops.extend(inputs.into_iter().map(|input| (Some(input), output)));
        }
        if stops.len() < 2 {
            return None;
        }
        stops.first_mut()?.0.get_or_insert(0.0);
        stops.last_mut()?.0.get_or_insert(1.0);
        let mut points: Vec<(f64, f64)> = Vec::with_capacity(stops.len());
        for (index, (input, output)) in stops.iter().enumerate() {
            let last = points.last().map_or(0.0, |point| point.0);
            let input = input.unwrap_or_else(|| {
                let ahead = stops[index..].iter().position(|stop| stop.0.is_some()).unwrap_or(1);
                let next = stops[index + ahead].0.unwrap_or(1.0);
                last + (next - last) / (ahead + 1) as f64
            });
            points.push((input.max(last), *output));
        }
        Some(Self::Points(points))
    }

    pub(super) fn at(&self, progress: f64) -> f64 {
        match self {
            Self::Linear => progress,
            Self::Bezier(points) => bezier(points, progress),
            Self::Steps { count, jump_start, levels } => {
                let step = (progress * count + 1e-9).floor() + f64::from(u8::from(*jump_start));
                step.clamp(0.0, *levels) / levels
            }
            Self::Points(points) => {
                let after = points.partition_point(|point| point.0 <= progress).clamp(1, points.len() - 1);
                let ((x0, y0), (x1, y1)) = (points[after - 1], points[after]);
                if x1 > x0 { y0 + (y1 - y0) * (progress - x0) / (x1 - x0) } else { y1 }
            }
        }
    }
}

pub(super) fn bezier([x1, y1, x2, y2]: &[f64; 4], progress: f64) -> f64 {
    if progress <= 0.0 || progress >= 1.0 {
        return progress.clamp(0.0, 1.0);
    }
    let curve = |a: f64, b: f64, t: f64| {
        let rest = 1.0 - t;
        3.0 * rest * rest * t * a + 3.0 * rest * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..BISECTIONS {
        let middle = (low + high) / 2.0;
        if curve(*x1, *x2, middle) < progress {
            low = middle;
        } else {
            high = middle;
        }
    }
    curve(*y1, *y2, (low + high) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::Easing;

    fn at(text: &str, progress: f64) -> f64 {
        Easing::parse(text).unwrap_or_else(|| panic!("{text} is read")).at(progress)
    }

    #[test]
    fn each_css_timing_function_gives_the_values_the_specification_gives() {
        for (text, progress, expected) in [
            ("linear", 0.3, 0.3),
            ("ease", 0.5, 0.8024),
            ("ease-in-out", 0.5, 0.5),
            ("cubic-bezier(0, 1, 1, 0)", 0.5, 0.5),
            ("steps(4)", 0.26, 0.25),
            ("steps(4, start)", 0.26, 0.5),
            ("steps(3, jump-none)", 0.5, 0.5),
            ("steps(3, jump-both)", 0.0, 0.25),
            ("step-start", 0.0, 1.0),
            ("linear(0, 0.5 20%, 1)", 0.2, 0.5),
            ("linear(0, 0.2, 1)", 0.5, 0.2),
        ] {
            let found = at(text, progress);
            assert!((found - expected).abs() < 1e-3, "{text} at {progress}: {found}");
        }
        assert!(Easing::parse("spring(1)").is_none());
        assert!(Easing::parse("steps(0)").is_none());
    }
}
