use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Edge {
    Begin,
    End,
    Repeat(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Moment {
    At(f64),
    After { clock: usize, edge: Edge, offset: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Restart {
    Always,
    WhenNotActive,
    Never,
}

#[derive(Clone, Debug)]
pub(super) struct Clock {
    pub(super) begins: Vec<Moment>,
    pub(super) ends: Option<Vec<Moment>>,
    pub(super) duration: Option<f64>,
    pub(super) repeat_count: Option<f64>,
    pub(super) repeat_duration: Option<f64>,
    pub(super) shortest: f64,
    pub(super) longest: f64,
    pub(super) restart: Restart,
    pub(super) freeze: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub(super) begin: f64,
    pub(super) end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Phase {
    pub(super) begin: f64,
    pub(super) iteration: f64,
    pub(super) progress: f64,
}

const MAX_EVENTS: usize = 100_000;
const SNAP: f64 = 1e-9;

struct Event {
    clock: usize,
    begins: bool,
    cause: Option<Cause>,
}

#[derive(Clone, Copy)]
struct Cause {
    clock: usize,
    interval: usize,
    end: f64,
}

#[derive(Clone, Copy)]
struct Time(f64);

impl PartialEq for Time {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl PartialOrd for Time {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Eq for Time {}

impl Ord for Time {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Clone, Copy)]
struct Follower {
    clock: usize,
    begins: bool,
    edge: Edge,
    offset: f64,
}

struct Timeline<'a> {
    clocks: &'a [Clock],
    followers: Vec<Vec<Follower>>,
    queue: BTreeMap<(Time, usize), Event>,
    queued: usize,
    intervals: Vec<Vec<Interval>>,
    ends: Vec<Vec<f64>>,
}

impl Clock {
    fn active_duration(&self) -> f64 {
        let simple = self.duration.unwrap_or(f64::INFINITY);
        let counted = self.repeat_count.map(|count| if simple.is_finite() { simple * count } else { f64::INFINITY });
        let whole = match (counted, self.repeat_duration) {
            (Some(counted), Some(repeated)) => counted.min(repeated),
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => simple,
        };
        if self.shortest > self.longest { whole } else { whole.clamp(self.shortest, self.longest) }
    }

    pub(super) fn phase(&self, intervals: &[Interval], time: f64) -> Option<Phase> {
        let Interval { begin, end } = *intervals.iter().rev().find(|interval| interval.begin <= time)?;
        let ended = time >= end;
        if ended && !self.freeze {
            return None;
        }
        let elapsed = if ended { end - begin } else { time - begin };
        let Some(duration) = self.duration.filter(|duration| *duration > 0.0) else {
            return Some(Phase { begin, iteration: 0.0, progress: 0.0 });
        };
        let turns = elapsed / duration;
        let whole = turns.round();
        let (iteration, progress) =
            if (turns - whole).abs() < SNAP { (whole, 0.0) } else { (turns.floor(), turns.fract()) };
        Some(if ended && progress == 0.0 && iteration > 0.0 {
            Phase { begin, iteration: iteration - 1.0, progress: 1.0 }
        } else {
            Phase { begin, iteration, progress }
        })
    }
}

fn followers(clocks: &[Clock]) -> Vec<Vec<Follower>> {
    let mut followers = vec![Vec::new(); clocks.len()];
    for (index, clock) in clocks.iter().enumerate() {
        let lists = [(true, Some(&clock.begins)), (false, clock.ends.as_ref())];
        for (begins, moment) in
            lists.into_iter().flat_map(|(begins, list)| list.into_iter().flatten().map(move |m| (begins, m)))
        {
            if let Moment::After { clock: source, edge, offset } = *moment {
                followers[source].push(Follower { clock: index, begins, edge, offset });
            }
        }
    }
    followers
}

pub(super) fn intervals(clocks: &[Clock], until: f64) -> Vec<Vec<Interval>> {
    let mut timeline = Timeline {
        clocks,
        followers: followers(clocks),
        queue: BTreeMap::new(),
        queued: 0,
        intervals: vec![Vec::new(); clocks.len()],
        ends: vec![Vec::new(); clocks.len()],
    };
    for (index, clock) in clocks.iter().enumerate() {
        for begin in &clock.begins {
            if let Moment::At(time) = begin {
                timeline.queue(*time, Event { clock: index, begins: true, cause: None });
            }
        }
        timeline.ends[index] = clock
            .ends
            .iter()
            .flatten()
            .filter_map(|end| if let Moment::At(time) = end { Some(*time) } else { None })
            .collect();
    }
    while timeline.queued < MAX_EVENTS
        && let Some(((Time(time), _), event)) = timeline.queue.pop_first()
        && time <= until
    {
        timeline.run(time, &event);
    }
    timeline.intervals
}

impl Timeline<'_> {
    fn queue(&mut self, time: f64, event: Event) {
        if time.is_finite() {
            self.queued += 1;
            self.queue.insert((Time(time), self.queued), event);
        }
    }

    fn run(&mut self, time: f64, event: &Event) {
        if event.cause.is_some_and(|cause| self.intervals[cause.clock][cause.interval].end != cause.end) {
            return;
        }
        let active = self.intervals[event.clock].last().copied().filter(|last| time < last.end);
        if event.begins {
            self.begin(event.clock, time, active);
        } else {
            self.ends[event.clock].push(time);
            if active.is_some() {
                self.cut(event.clock, time);
            }
        }
    }

    fn begin(&mut self, index: usize, time: f64, active: Option<Interval>) {
        let clock = &self.clocks[index];
        let last = self.intervals[index].last();
        let refused = match clock.restart {
            Restart::Always => last.is_some_and(|last| last.begin == time),
            Restart::WhenNotActive => active.is_some(),
            Restart::Never => last.is_some(),
        };
        if refused {
            return;
        }
        let named_end = self.ends[index].iter().copied().filter(|end| *end > time).min_by(f64::total_cmp);
        if let Some(ends) = &clock.ends
            && !ends.is_empty()
            && named_end.is_none()
            && ends.iter().all(|end| matches!(end, Moment::At(_)))
        {
            return;
        }
        let end = (time + clock.active_duration()).min(named_end.unwrap_or(f64::INFINITY));
        if end <= 0.0 && time < 0.0 {
            return;
        }
        if active.is_some() {
            self.cut(index, time);
        }
        self.intervals[index].push(Interval { begin: time, end });
        self.tell(index, true);
        self.tell(index, false);
    }

    fn cut(&mut self, index: usize, time: f64) {
        if let Some(last) = self.intervals[index].last_mut() {
            last.end = time;
        }
        self.tell(index, false);
    }

    fn tell(&mut self, source: usize, started: bool) {
        let interval = self.intervals[source].len() - 1;
        let Interval { begin, end } = self.intervals[source][interval];
        for follower in 0..self.followers[source].len() {
            let Follower { clock, begins, edge, offset } = self.followers[source][follower];
            let cause = Some(Cause { clock: source, interval, end });
            match edge {
                Edge::Begin if started => self.queue(begin + offset, Event { clock, begins, cause: None }),
                Edge::End if !started => self.queue(end + offset, Event { clock, begins, cause }),
                Edge::Repeat(count) if started => {
                    let at = begin + f64::from(count) * self.clocks[source].duration.unwrap_or(f64::INFINITY);
                    if at < end {
                        self.queue(at + offset, Event { clock, begins, cause });
                    }
                }
                _ => {}
            }
        }
    }
}

pub(super) fn clock_value(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.contains(':') {
        let mut seconds = 0.0;
        for part in text.split(':') {
            seconds = seconds * 60.0 + positive(part)?;
        }
        return Some(seconds);
    }
    let units = [("ms", 0.001), ("min", 60.0), ("h", 3600.0), ("s", 1.0), ("", 1.0)];
    units.into_iter().find_map(|(unit, scale)| Some(positive(text.strip_suffix(unit)?.trim_end())? * scale))
}

fn positive(text: &str) -> Option<f64> {
    text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        .then(|| text.parse().ok())?
        .filter(|n: &f64| n.is_finite())
}

pub(super) fn offset_value(text: &str) -> Option<f64> {
    let text = text.trim();
    match text.as_bytes().first()? {
        b'-' => clock_value(&text[1..]).map(|time| -time),
        b'+' => clock_value(&text[1..]),
        _ => clock_value(text),
    }
}

pub(super) fn named_moment(text: &str) -> Option<(&str, Edge, f64)> {
    let after = |mark: &str| text.rfind(mark).map(|at| (&text[..at], &text[at + mark.len()..]));
    let (id, edge, rest) = if let Some((id, rest)) = after(".begin") {
        (id, Edge::Begin, rest)
    } else if let Some((id, rest)) = after(".end") {
        (id, Edge::End, rest)
    } else {
        let (id, rest) = after(".repeat(")?;
        let (count, rest) = rest.split_once(')')?;
        (id, Edge::Repeat(count.trim().parse().ok()?), rest)
    };
    let offset = match rest.trim() {
        "" => 0.0,
        rest if rest.starts_with(['+', '-']) => offset_value(rest)?,
        _ => return None,
    };
    Some((id.trim(), edge, offset))
}

#[cfg(test)]
mod tests {
    use super::{Clock, Edge, Interval, Moment, Restart, clock_value, intervals, named_moment, offset_value};

    fn clock(begins: Vec<Moment>, duration: f64) -> Clock {
        Clock {
            begins,
            ends: None,
            duration: Some(duration),
            repeat_count: None,
            repeat_duration: None,
            shortest: 0.0,
            longest: f64::INFINITY,
            restart: Restart::Always,
            freeze: true,
        }
    }

    fn after(clock: usize, edge: Edge, offset: f64) -> Moment {
        Moment::After { clock, edge, offset }
    }

    fn told(clocks: &[Clock], until: f64) -> Vec<Vec<(f64, f64)>> {
        let pair = |interval: &Interval| (interval.begin, interval.end);
        intervals(clocks, until).iter().map(|list| list.iter().map(pair).collect()).collect()
    }

    #[test]
    fn two_animations_that_start_each_other_loop() {
        let clocks =
            [clock(vec![Moment::At(0.0), after(1, Edge::End, 0.5)], 1.0), clock(vec![after(0, Edge::End, 0.0)], 2.0)];
        let found = told(&clocks, 7.5);
        assert_eq!(found[0], [(0.0, 1.0), (3.5, 4.5), (7.0, 8.0)]);
        assert_eq!(found[1], [(1.0, 3.0), (4.5, 6.5)]);
    }

    #[test]
    fn a_restart_ends_the_interval_that_runs_and_moves_what_follows_it() {
        let clocks = [clock(vec![Moment::At(0.0), Moment::At(1.0)], 4.0), clock(vec![after(0, Edge::End, 0.0)], 1.0)];
        assert_eq!(told(&clocks, 9.0), [vec![(0.0, 1.0), (1.0, 5.0)], vec![(1.0, 2.0), (5.0, 6.0)]]);
        let mut kept = clocks.to_vec();
        kept[0].restart = Restart::WhenNotActive;
        assert_eq!(told(&kept, 9.0), [vec![(0.0, 4.0)], vec![(4.0, 5.0)]]);
    }

    #[test]
    fn many_animations_that_start_together_are_timed_quickly() {
        let mut clocks = vec![clock(vec![Moment::At(0.0)], 1.0); 20_000];
        clocks.push(clock(vec![after(3, Edge::End, 0.5)], 1.0));
        let start = std::time::Instant::now();
        assert_eq!(told(&clocks, 9.0)[20_000], [(1.5, 2.5)]);
        assert!(start.elapsed().as_secs() < 5);
    }

    #[test]
    fn a_frozen_animation_holds_the_end_of_its_last_turn() {
        let mut held = clock(vec![Moment::At(0.0)], 0.1);
        held.repeat_count = Some(3.0);
        let found = &intervals(&[held.clone()], 5.0)[0];
        let phase = held.phase(found, 5.0).expect("held");
        assert_eq!((phase.iteration, phase.progress), (2.0, 1.0));
        held.freeze = false;
        assert!(held.phase(found, 5.0).is_none());
        let turning = held.phase(found, 0.1 + 0.1).expect("runs");
        assert_eq!((turning.iteration, turning.progress), (2.0, 0.0));
    }

    #[test]
    fn an_end_and_a_repeat_time_bound_the_animation() {
        let mut ended = clock(vec![Moment::At(0.0)], 1.0);
        ended.repeat_count = Some(f64::INFINITY);
        ended.ends = Some(vec![Moment::At(2.5)]);
        assert_eq!(told(&[ended.clone()], 9.0)[0], [(0.0, 2.5)]);
        ended.repeat_duration = Some(1.5);
        assert_eq!(told(&[ended], 9.0)[0], [(0.0, 1.5)]);
    }

    #[test]
    fn times_are_read_in_every_notation() {
        for (text, seconds) in [
            ("2.5s", 2.5),
            ("200ms", 0.2),
            ("1.5min", 90.0),
            ("1h", 3600.0),
            ("3", 3.0),
            ("01:30", 90.0),
            ("1:00:01.5", 3601.5),
        ] {
            assert_eq!(clock_value(text), Some(seconds), "{text}");
        }
        assert_eq!(offset_value("-1s"), Some(-1.0));
        assert_eq!(clock_value("click"), None);
        assert_eq!(named_moment("a-1.end-0.5s"), Some(("a-1", Edge::End, -0.5)));
        assert_eq!(named_moment("dot.repeat(2)+1s"), Some(("dot", Edge::Repeat(2), 1.0)));
        assert_eq!(named_moment("button.click"), None);
    }
}
