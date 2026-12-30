use glam::DVec2;

const PARALLEL: f64 = 1e-5;
const TINY: f64 = 1e-9;

#[derive(Clone, Copy)]
pub(super) struct Disc {
    pub(super) at: DVec2,
    pub(super) velocity: DVec2,
    pub(super) radius: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Line {
    point: DVec2,
    direction: DVec2,
}

#[derive(Clone, Copy)]
pub(super) struct Timing {
    pub(super) horizon: f64,
    pub(super) step: f64,
}

#[derive(Clone, Copy)]
enum Best {
    Near(DVec2),
    Along(DVec2),
}

pub(super) fn unit_or(vector: DVec2, fallback: DVec2) -> DVec2 {
    let length = vector.length();
    if length > TINY { vector / length } else { fallback }
}

pub(super) fn line(me: &Disc, other: &Disc, timing: Timing, share: f64, apart: DVec2) -> Line {
    let gap = other.at - me.at;
    let relative = me.velocity - other.velocity;
    let radius = me.radius + other.radius;
    let distance = gap.length_squared();
    let cut_off = |inverse: f64| {
        let from_center = relative - gap * inverse;
        let normal = unit_or(from_center, apart);
        (DVec2::new(normal.y, -normal.x), normal * (radius * inverse - from_center.length()))
    };
    let (direction, change) = if distance > radius * radius {
        let from_center = relative - gap / timing.horizon;
        let ahead = from_center.dot(gap);
        if ahead < 0.0 && ahead * ahead > radius * radius * from_center.length_squared() {
            cut_off(1.0 / timing.horizon)
        } else {
            let leg = (distance - radius * radius).sqrt();
            let direction = if gap.perp_dot(from_center) > 0.0 {
                DVec2::new(gap.x * leg - gap.y * radius, gap.x * radius + gap.y * leg) / distance
            } else {
                -DVec2::new(gap.x * leg + gap.y * radius, gap.y * leg - gap.x * radius) / distance
            };
            (direction, direction * relative.dot(direction) - relative)
        }
    } else {
        cut_off(1.0 / timing.step)
    };
    Line { point: me.velocity + change * share, direction }
}

pub(super) fn velocity(lines: &[Line], fixed: usize, top: f64, wanted: DVec2) -> DVec2 {
    match solve(lines, top, Best::Near(wanted)) {
        Ok(found) => found,
        Err((failed, found)) => least_bad(lines, fixed, failed, top, found),
    }
}

fn solve(lines: &[Line], top: f64, best: Best) -> Result<DVec2, (usize, DVec2)> {
    let mut found = match best {
        Best::Near(wanted) if wanted.length_squared() > top * top => unit_or(wanted, DVec2::ZERO) * top,
        Best::Near(wanted) => wanted,
        Best::Along(direction) => direction * top,
    };
    for (index, line) in lines.iter().enumerate() {
        if line.direction.perp_dot(line.point - found) > 0.0 {
            found = on_line(&lines[..index], line, top, best).ok_or((index, found))?;
        }
    }
    Ok(found)
}

fn on_line(before: &[Line], line: &Line, top: f64, best: Best) -> Option<DVec2> {
    let middle = line.point.dot(line.direction);
    let room = middle * middle + top * top - line.point.length_squared();
    if room < 0.0 {
        return None;
    }
    let reach = room.sqrt();
    let (mut low, mut high) = (-middle - reach, -middle + reach);
    for other in before {
        let across = line.direction.perp_dot(other.direction);
        let offset = other.direction.perp_dot(line.point - other.point);
        if across.abs() <= PARALLEL {
            if offset < 0.0 {
                return None;
            }
            continue;
        }
        let at = offset / across;
        if across >= 0.0 {
            high = high.min(at);
        } else {
            low = low.max(at);
        }
        if low > high {
            return None;
        }
    }
    let at = match best {
        Best::Along(direction) if direction.dot(line.direction) > 0.0 => high,
        Best::Along(_) => low,
        Best::Near(wanted) => line.direction.dot(wanted - line.point).max(low).min(high),
    };
    Some(line.point + line.direction * at)
}

fn least_bad(lines: &[Line], fixed: usize, failed: usize, top: f64, mut found: DVec2) -> DVec2 {
    let mut worst = 0.0;
    for (index, line) in lines.iter().enumerate().skip(failed) {
        if line.direction.perp_dot(line.point - found) <= worst {
            continue;
        }
        let mut between = lines[..fixed.min(index)].to_vec();
        for other in lines[..index].iter().skip(fixed) {
            let across = line.direction.perp_dot(other.direction);
            let point = if across.abs() <= PARALLEL {
                if line.direction.dot(other.direction) > 0.0 {
                    continue;
                }
                (line.point + other.point) * 0.5
            } else {
                let at = other.direction.perp_dot(line.point - other.point) / across;
                line.point + line.direction * at
            };
            between.push(Line { point, direction: unit_or(other.direction - line.direction, DVec2::X) });
        }
        let inward = DVec2::new(-line.direction.y, line.direction.x);
        if let Ok(better) = solve(&between, top, Best::Along(inward)) {
            found = better;
        }
        worst = line.direction.perp_dot(line.point - found);
    }
    found
}
