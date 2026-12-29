use std::{
    collections::{BTreeSet, VecDeque},
    io::Write,
    path::Path,
    sync::{Mutex, MutexGuard},
};

use log::{Level, LevelFilter, Log, Metadata, Record};
use nsh_media::USER_LOG_TARGET;

const APP_TARGET: &str = "js";

const ENGINE_LOG_TARGETS: [&str; 2] = ["nsh_render", "nsh_media"];

fn is_engine_warning(target: &str, level: Level) -> bool {
    level <= Level::Warn
        && ENGINE_LOG_TARGETS
            .iter()
            .any(|prefix| target == *prefix || target.strip_prefix(prefix).is_some_and(|rest| rest.starts_with("::")))
}

const UNCAUGHT: &str = "error: uncaught exception: ";

const RECENT_LINES: usize = 200;

struct AppLog {
    shown: Mutex<BTreeSet<String>>,
    recent: Mutex<Recent>,
    uncaught: Mutex<Uncaught>,
}

static APP_LOG: AppLog = AppLog {
    shown: Mutex::new(BTreeSet::new()),
    recent: Mutex::new(Recent::new()),
    uncaught: Mutex::new(Uncaught { held: None, reported: BTreeSet::new() }),
};

struct Uncaught {
    held: Option<BTreeSet<String>>,
    reported: BTreeSet<String>,
}

impl Uncaught {
    fn unreported(&self) -> Vec<&String> {
        let known = |line: &str| self.reported.iter().any(|message| line.contains(message.as_str()));
        self.held.iter().flatten().filter(|line| !known(line)).collect()
    }
}

#[derive(Default)]
struct WarningRegistry {
    next_id: u64,
    scopes: Vec<(u64, Vec<String>)>,
}

static WARNINGS: Mutex<WarningRegistry> = Mutex::new(WarningRegistry { next_id: 0, scopes: Vec::new() });

pub(crate) struct Warnings {
    id: u64,
}

impl Warnings {
    pub(crate) fn collect() -> Self {
        let mut registry = locked(&WARNINGS);
        registry.next_id += 1;
        let id = registry.next_id;
        registry.scopes.push((id, Vec::new()));
        Self { id }
    }

    pub(crate) fn take(&self) -> Vec<String> {
        let mut registry = locked(&WARNINGS);
        let Some((_, entries)) = registry.scopes.iter_mut().find(|(id, _)| *id == self.id) else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(entries.len());
        for entry in entries.drain(..) {
            if seen.insert(entry.clone()) {
                out.push(entry);
            }
        }
        out
    }
}

impl Drop for Warnings {
    fn drop(&mut self) {
        let mut registry = locked(&WARNINGS);
        registry.scopes.retain(|(id, _)| *id != self.id);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn hold_uncaught() {
    locked(&APP_LOG.uncaught).held.get_or_insert_default();
}

pub(crate) fn uncaught_reported(message: &str) {
    let mut uncaught = locked(&APP_LOG.uncaught);
    if uncaught.held.is_some() {
        uncaught.reported.insert(message.to_owned());
    }
}

pub(crate) fn print_unreported() {
    for line in locked(&APP_LOG.uncaught).unreported() {
        let _ = writeln!(std::io::stderr(), "{line}");
    }
}

pub(crate) struct IgnoredImage<'a> {
    pub(crate) src: &'a str,
    pub(crate) reason: &'a str,
}

impl<'a> IgnoredImage<'a> {
    pub(crate) fn parse(warning: &'a str) -> Option<Self> {
        let (src, reason) = warning.strip_prefix("the image ")?.split_once(" is not granted: ")?;
        Some(Self { src, reason })
    }

    pub(crate) fn fix(&self) -> Option<String> {
        if !self.reason.starts_with("a relative path") {
            return None;
        }
        let name = import_name(self.src);
        let specifier = if self.src.starts_with('.') { self.src.to_owned() } else { format!("./{}", self.src) };
        Some(format!("import the file (import {name} from {specifier:?}) and pass src={{{name}}}"))
    }
}

fn import_name(src: &str) -> String {
    let stem = Path::new(src).file_stem().map(|stem| stem.to_string_lossy()).unwrap_or_default();
    let mut name = String::new();
    for word in stem.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()) {
        if name.is_empty() {
            name.push_str(word);
        } else {
            name.push_str(&word[..1].to_ascii_uppercase());
            name.push_str(&word[1..]);
        }
    }
    if name.starts_with(|c: char| c.is_ascii_alphabetic()) { name } else { format!("image{name}") }
}

struct Recent {
    lines: VecDeque<(String, u64)>,
    total: u64,
}

impl Recent {
    const fn new() -> Self {
        Self { lines: VecDeque::new(), total: 0 }
    }

    fn push(&mut self, line: &str) {
        self.total += 1;
        if let Some((last, repeats)) = self.lines.back_mut()
            && last == line
        {
            *repeats += 1;
            return;
        }
        if self.lines.len() == RECENT_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back((line.to_owned(), 1));
    }

    fn snapshot(&self) -> (u64, Vec<String>) {
        let lines = self
            .lines
            .iter()
            .map(|(line, repeats)| if *repeats > 1 { format!("{line} (x{repeats})") } else { line.clone() })
            .collect();
        (self.total, lines)
    }
}

pub(crate) fn recent_lines() -> (u64, Vec<String>) {
    locked(&APP_LOG.recent).snapshot()
}

pub(crate) fn print_to_stderr() {
    if log::set_logger(&APP_LOG).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}

impl Log for AppLog {
    fn enabled(&self, metadata: &Metadata) -> bool {
        (matches!(metadata.target(), APP_TARGET | USER_LOG_TARGET) && metadata.level() <= Level::Info)
            || is_engine_warning(metadata.target(), metadata.level())
    }

    fn log(&self, record: &Record) {
        let engine = record.target().starts_with("nsh_");
        if record.level() == Level::Warn
            && (engine || record.target() == APP_TARGET || record.target() == USER_LOG_TARGET)
        {
            let text = record.args().to_string();
            let mut registry = locked(&WARNINGS);
            for (_, entries) in &mut registry.scopes {
                entries.push(text.clone());
            }
        }
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = match record.level() {
            Level::Error => format!("error: {}", record.args()),
            Level::Warn => {
                let text = record.args().to_string();
                match IgnoredImage::parse(&text).and_then(|image| Some((image.src, image.fix()?))) {
                    Some((src, fix)) => format!("warning: the image {src} is not drawn: {fix}"),
                    None => format!("warning: {text}"),
                }
            }
            _ => record.args().to_string(),
        };
        locked(&self.recent).push(&line);
        if line.starts_with(UNCAUGHT)
            && let Some(held) = &mut locked(&self.uncaught).held
        {
            held.insert(line);
            return;
        }
        let mut shown = locked(&self.shown);
        if shown.insert(line.clone()) {
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_line_counts_up_and_the_total_keeps_growing() {
        let mut recent = Recent::new();
        recent.push("tick");
        recent.push("tick");
        recent.push("tock");
        assert_eq!(recent.snapshot(), (3, vec!["tick (x2)".to_owned(), "tock".to_owned()]));
    }

    #[test]
    fn only_an_uncaught_exception_nothing_reported_is_left_to_print() {
        let line = |text: &str| format!("{UNCAUGHT}{text}");
        let uncaught = Uncaught {
            held: Some(BTreeSet::from([line("Error: one\n    at a (x.tsx:1:1)"), line("Error: two")])),
            reported: BTreeSet::from(["Error: one\n    at a (x.tsx:1:1)".to_owned()]),
        };
        assert_eq!(uncaught.unreported(), [&line("Error: two")]);
    }

    #[test]
    fn a_relative_image_names_the_import_that_fixes_it() {
        let warning = "the image ./shots/my-photo 2.png is not granted: a relative path names no file in a native app";
        let image = IgnoredImage::parse(warning).expect("an ignored image");
        assert_eq!(image.src, "./shots/my-photo 2.png");
        let fix = image.fix().expect("a fix");
        assert!(fix.contains("import myPhoto2 from \"./shots/my-photo 2.png\""), "{fix}");
        assert_eq!(import_name("3.png"), "image3");
        let remote = IgnoredImage::parse("the image http://a/b.png is not granted: add a host").expect("an image");
        assert_eq!(remote.fix(), None);
    }

    #[test]
    fn the_ring_keeps_the_newest_lines_and_the_total_still_grows() {
        let mut recent = Recent::new();
        for index in 0..RECENT_LINES + 5 {
            recent.push(&format!("line {index}"));
        }
        let (total, lines) = recent.snapshot();
        assert_eq!(total, RECENT_LINES as u64 + 5);
        assert_eq!(lines.len(), RECENT_LINES);
        assert_eq!(lines.last().map(String::as_str), Some("line 204"));
    }

    #[test]
    fn engine_warnings_are_enabled_for_nsh_render_and_nsh_media_only() {
        let enabled = |target: &str, level: Level| {
            let metadata = Metadata::builder().target(target).level(level).build();
            APP_LOG.enabled(&metadata)
        };
        assert!(enabled("nsh_render", Level::Warn));
        assert!(enabled("nsh_render::vulkan_icd", Level::Warn));
        assert!(enabled("nsh_render::gpu", Level::Error));
        assert!(enabled("nsh_media", Level::Warn));
        assert!(enabled("nsh_media::ffmpeg", Level::Warn));
        assert!(!enabled("nsh_render::gpu", Level::Info));
        assert!(!enabled("nsh_media::ffmpeg", Level::Info));
        assert!(!enabled("nsh_render_extra", Level::Warn));
        assert!(!enabled("wgpu_core", Level::Warn));
        assert!(enabled(APP_TARGET, Level::Info));
        assert!(enabled(USER_LOG_TARGET, Level::Info));
    }

    #[test]
    fn warnings_collector_captures_user_log_target_across_threads() {
        let warnings = Warnings::collect();
        let meta = Metadata::builder().target(USER_LOG_TARGET).level(Level::Warn).build();
        std::thread::spawn(move || {
            APP_LOG.log(&Record::builder().metadata(meta).args(format_args!("worker thread warning")).build());
        })
        .join()
        .unwrap();
        let captured = warnings.take();
        assert!(captured.iter().any(|item| item == "worker thread warning"), "{captured:?}");
    }
}
