use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{Progress, report, stage::lock};

const SOONEST: Duration = Duration::from_millis(250);
const LATEST: Duration = Duration::from_millis(500);
const SHARES: u32 = 20;

#[derive(Default)]
struct Meter {
    last: Option<Progress>,
    first: Option<(Instant, u32)>,
    told: Option<Instant>,
    next_share: u32,
    ended: bool,
}

impl Meter {
    fn take(&mut self, progress: Progress, now: Instant) -> bool {
        let done = progress.done();
        if done == 0 {
            return false;
        }
        self.first.get_or_insert((now, done));
        let due = done >= self.next_share
            || done == progress.total
            || self.told.is_none_or(|told| now.duration_since(told) >= SOONEST);
        if due {
            self.next_share = done + (progress.total / SHARES).max(1);
        }
        self.last = Some(progress);
        due
    }

    fn fps(&self, now: Instant) -> Option<f64> {
        let (since, already) = self.first?;
        let drawn = self.last.as_ref()?.done() - already;
        let seconds = now.duration_since(since).as_secs_f64();
        (drawn > 0 && seconds > 0.0).then(|| f64::from(drawn) / seconds)
    }

    fn line(&mut self, now: Instant) -> Value {
        self.told = Some(now);
        let Some(last) = &self.last else {
            return json!({ "type": "progress", "stage": "prepare", "done": 0 });
        };
        let left = last.total - last.done();
        let fps = self.fps(now);
        let eta = if left == 0 { Some(0.0) } else { fps.map(|fps| f64::from(left) / fps) };
        json!({
            "type": "progress",
            "stage": if left == 0 { "finish" } else { "render" },
            "frame": last.done() - 1,
            "done": last.done(),
            "total": last.total,
            "painted": last.painted,
            "held": last.deduped,
            "fps": fps.map(hundredths),
            "eta": eta.map(hundredths),
        })
    }
}

fn hundredths(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

type Shared = Arc<(Mutex<Meter>, Condvar)>;

pub(crate) struct ProgressLines {
    shared: Shared,
    ticker: Option<JoinHandle<()>>,
}

impl ProgressLines {
    pub(crate) fn start() -> Self {
        let shared = Shared::default();
        report::emit(&lock(&shared.0).line(Instant::now()));
        let ticking = shared.clone();
        let ticker = thread::Builder::new().name("supermotion-progress".into()).spawn(move || tick(&ticking)).ok();
        Self { shared, ticker }
    }

    pub(crate) fn taker(&self) -> impl FnMut(Progress) + Send + 'static {
        let shared = self.shared.clone();
        move |progress| {
            let mut meter = lock(&shared.0);
            let now = Instant::now();
            if meter.take(progress, now) {
                report::emit(&meter.line(now));
            }
        }
    }
}

impl Drop for ProgressLines {
    fn drop(&mut self) {
        lock(&self.shared.0).ended = true;
        self.shared.1.notify_all();
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
    }
}

fn tick((meter, wake): &(Mutex<Meter>, Condvar)) {
    let mut meter = lock(meter);
    while !meter.ended {
        let quiet = meter.told.map_or(LATEST, |told| told.elapsed());
        if quiet >= LATEST {
            report::emit(&meter.line(Instant::now()));
            continue;
        }
        meter = wake.wait_timeout(meter, LATEST - quiet).unwrap_or_else(PoisonError::into_inner).0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(done: u32, total: u32) -> Progress {
        Progress { frame: done - 1, total, painted: done, deduped: 0 }
    }

    #[test]
    fn the_speed_and_the_time_left_count_from_the_first_written_frame() {
        let start = Instant::now();
        let mut meter = Meter::default();
        assert_eq!(meter.line(start), json!({ "type": "progress", "stage": "prepare", "done": 0 }));
        let drawing = start + Duration::from_secs(9);
        assert!(meter.take(at(1, 101), drawing));
        let first = meter.line(drawing);
        assert_eq!((&first["fps"], &first["eta"]), (&Value::Null, &Value::Null), "one frame has no speed");
        let later = drawing + Duration::from_secs(2);
        assert!(meter.take(at(21, 101), later));
        let line = meter.line(later);
        assert_eq!((&line["fps"], &line["eta"]), (&json!(10.0), &json!(8.0)));
        assert_eq!((&line["stage"], &line["frame"], &line["done"]), (&json!("render"), &json!(20), &json!(21)));
        meter.take(at(101, 101), later);
        assert_eq!(meter.line(later)["stage"], "finish");
    }

    #[test]
    fn a_fast_render_prints_a_line_for_each_share_and_not_for_each_frame() {
        let now = Instant::now();
        let mut meter = Meter::default();
        let mut lines = 0;
        for done in 1..=1000 {
            if meter.take(at(done, 1000), now) {
                meter.line(now);
                lines += 1;
            }
        }
        assert!((20..=22).contains(&lines), "{lines}");
    }
}
