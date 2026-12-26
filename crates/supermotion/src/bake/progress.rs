use std::{
    cell::RefCell,
    io::{IsTerminal, Write},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const SLOW: Duration = Duration::from_secs(2);
const REDRAW: Duration = Duration::from_millis(100);
const SHARES: u32 = 20;

static SHOWN: AtomicBool = AtomicBool::new(false);

pub(crate) fn show(shown: bool) {
    SHOWN.store(shown, Ordering::Relaxed);
}

pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

struct Meter {
    started: Instant,
    told: Option<Instant>,
    next_share: u32,
    terminal: bool,
}

impl Meter {
    fn take(&mut self, done: u32, total: u32, now: Instant) -> bool {
        if now.duration_since(self.started) < SLOW {
            return false;
        }
        let quiet = if self.terminal { REDRAW } else { SLOW };
        let due = done == total
            || (!self.terminal && done >= self.next_share)
            || self.told.is_none_or(|told| now.duration_since(told) >= quiet);
        if due {
            self.told = Some(now);
            self.next_share = done + (total / SHARES).max(1);
        }
        due
    }
}

pub(crate) struct Progress<'a> {
    name: &'a str,
    total: u32,
    meter: RefCell<Meter>,
}

impl<'a> Progress<'a> {
    pub(crate) fn new(name: &'a str, total: u32) -> Self {
        let terminal = std::io::stderr().is_terminal();
        let meter = Meter { started: Instant::now(), told: None, next_share: 0, terminal };
        Self { name, total, meter: RefCell::new(meter) }
    }

    pub(crate) fn frame(&self, done: u32) {
        if !shown() {
            return;
        }
        let mut meter = self.meter.borrow_mut();
        if meter.take(done, self.total, Instant::now()) {
            let line = format!("baking {}: frame {done} of {}", self.name, self.total);
            let _ = if meter.terminal {
                write!(std::io::stderr(), "\r\x1b[2K{line}")
            } else {
                writeln!(std::io::stderr(), "{line}")
            };
        }
    }
}

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        let meter = self.meter.borrow();
        if meter.terminal && meter.told.is_some() {
            let _ = writeln!(std::io::stderr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(terminal: bool, seconds_per_frame: f64, total: u32) -> Vec<u32> {
        let started = Instant::now();
        let mut meter = Meter { started, told: None, next_share: 0, terminal };
        (1..=total)
            .filter(|&done| {
                let now = started + Duration::from_secs_f64(f64::from(done) * seconds_per_frame);
                meter.take(done, total, now)
            })
            .collect()
    }

    #[test]
    fn a_bake_under_two_seconds_says_nothing() {
        assert_eq!(told(false, 0.01, 100), Vec::<u32>::new());
        assert_eq!(told(true, 0.01, 100), Vec::<u32>::new());
    }

    #[test]
    fn a_long_bake_reports_from_two_seconds_on_and_ends_on_the_last_frame() {
        let lines = told(false, 0.01, 1000);
        assert_eq!((lines.first(), lines.last()), (Some(&200), Some(&1000)), "{lines:?}");
        assert!(lines.len() <= 22, "{lines:?}");
        assert_eq!(told(false, 3.0, 4), [1, 2, 3, 4]);
    }
}
