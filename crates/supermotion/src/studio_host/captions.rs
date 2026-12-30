use serde_json::{Value, json};

use super::protocol::{BAD_CAPTIONS, HostError};

const MAX_CUES: usize = 4096;
const MAX_CHARS: usize = 42;
const MAX_MS: u64 = 4000;
const GAP_MS: u64 = 800;
const OPENING: &str = "([{“‘「『（【《〈¿¡";
const CLOSING: &str = ")]}”’」』）】》〉!?,.;:。、，．！？；：…‥";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Srt,
    Vtt,
    Json,
}

impl Format {
    pub(super) fn of(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "srt" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    start: u64,
    end: u64,
    speaker: Option<String>,
    space_before: Option<bool>,
    estimated: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Cue {
    text: String,
    start: u64,
    end: u64,
    words: Vec<Word>,
}

pub(super) fn read(bytes: &[u8], format: Format, fps: f64) -> Result<Value, HostError> {
    let text = decode(bytes);
    let cues = match format {
        Format::Srt => subtitle_cues(blocks(&text), Format::Srt)?,
        Format::Vtt => vtt_cues(&text)?,
        Format::Json => chunk(transcript_words(&text)?),
    };
    let cues = in_frames(cues, fps);
    if cues.len() > MAX_CUES {
        return Err(bad(format!("the file has {} cues; a caption layer holds up to {MAX_CUES}", cues.len())));
    }
    Ok(json!({ "cues": cues }))
}

fn bad(message: impl Into<String>) -> HostError {
    HostError::new(BAD_CAPTIONS, message)
}

const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20ac}', '\u{0081}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02c6}',
    '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008d}', '\u{017d}', '\u{008f}', '\u{0090}', '\u{2018}',
    '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02dc}', '\u{2122}', '\u{0161}',
    '\u{203a}', '\u{0153}', '\u{009d}', '\u{017e}', '\u{0178}',
];

fn windows_1252(byte: u8) -> char {
    if (0x80..=0x9f).contains(&byte) { WINDOWS_1252_HIGH[(byte - 0x80) as usize] } else { char::from(byte) }
}

fn decode(bytes: &[u8]) -> String {
    let wide = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|unit| pair(*unit)).collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xff, 0xfe]) {
        return wide(u16::from_le_bytes);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return wide(u16::from_be_bytes);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        // why: legacy SRT files use Windows-1252, where 0x80..=0x9F map to punctuation rather than C1 controls.
        Err(_) => bytes.iter().map(|byte| windows_1252(*byte)).collect(),
    }
}

type Line<'a> = (usize, &'a str);

fn blocks(text: &str) -> Vec<Vec<Line<'_>>> {
    let mut blocks: Vec<Vec<Line<'_>>> = vec![Vec::new()];
    for (index, line) in text.split('\n').flat_map(|line| line.trim_end_matches('\r').split('\r')).enumerate() {
        if line.trim().is_empty() {
            blocks.push(Vec::new());
        } else if let Some(block) = blocks.last_mut() {
            block.push((index + 1, line));
        }
    }
    blocks.retain(|block| !block.is_empty());
    blocks
}

fn vtt_cues(text: &str) -> Result<Vec<Cue>, HostError> {
    let starts_with_word = |line: &str, word: &str| {
        line.strip_prefix(word).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    };
    let mut blocks = blocks(text);
    if !blocks.first().is_some_and(|header| starts_with_word(header[0].1, "WEBVTT")) {
        return Err(bad("the file must start with WEBVTT on its first line"));
    }
    blocks.remove(0);
    blocks.retain(|block| !["NOTE", "STYLE", "REGION"].iter().any(|word| starts_with_word(block[0].1, word)));
    subtitle_cues(blocks, Format::Vtt)
}

struct Timed<'a> {
    start: u64,
    end: u64,
    line: usize,
    lines: Vec<&'a str>,
}

fn subtitle_cues(blocks: Vec<Vec<Line<'_>>>, format: Format) -> Result<Vec<Cue>, HostError> {
    let mut timed: Vec<Timed<'_>> = Vec::new();
    for block in blocks.iter().flat_map(|block| split_cues(block)) {
        let Some(at) = block.iter().position(|(_, text)| text.contains("-->")) else {
            let Some(previous) = timed.last_mut() else {
                return Err(bad(format!("line {}: this block has no \"start --> end\" time line", block[0].0)));
            };
            if !block.iter().all(|(_, text)| is_number(text)) {
                previous.lines.extend(block.iter().map(|(_, text)| *text));
            }
            continue;
        };
        let (line, text) = block[at];
        let Some((start, end)) = time_tokens(text) else {
            let example = match format {
                Format::Vtt => "00:00:01.000 --> 00:00:02.000",
                Format::Srt | Format::Json => "00:00:01,000 --> 00:00:02,000",
            };
            return Err(bad(format!(
                "line {line}: \"{}\" is not a time line; write \"start --> end\", such as {example}",
                text.trim()
            )));
        };
        let time = |token: &str| {
            milliseconds(token).ok_or_else(|| {
                let expected = match format {
                    Format::Vtt => "HH:MM:SS.mmm or MM:SS.mmm",
                    Format::Srt | Format::Json => "HH:MM:SS,mmm or MM:SS.mmm",
                };
                bad(format!("line {line}: \"{token}\" is not a time; write it as {expected}"))
            })
        };
        let (start, end) = (time(start)?, time(end)?);
        let lines = block[at + 1..].iter().map(|(_, text)| *text).collect();
        timed.push(Timed { start, end: end.max(start + 1), line, lines });
    }
    timed.sort_by_key(|cue| cue.start);
    timed.iter().map(subtitle_cue).collect()
}

fn split_cues<'a, 'b>(block: &'b [Line<'a>]) -> Vec<&'b [Line<'a>]> {
    let is_time_line = |text: &str| {
        time_tokens(text).is_some_and(|(start, end)| milliseconds(start).is_some() && milliseconds(end).is_some())
    };
    let starts: Vec<usize> = (0..block.len())
        .filter(|&index| is_time_line(block[index].1))
        .map(|index| if index > 0 && is_number(block[index - 1].1) { index - 1 } else { index })
        .collect();
    if starts.len() < 2 {
        return vec![block];
    }
    let ends = starts.iter().skip(1).copied().chain([block.len()]);
    let first = std::iter::once(0).chain(starts.iter().skip(1).copied());
    first.zip(ends).map(|(from, to)| &block[from..to]).collect()
}

fn is_number(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn time_tokens(text: &str) -> Option<(&str, &str)> {
    let (start, rest) = text.split_once("-->")?;
    let start = start.trim();
    let end = rest.split_whitespace().next()?;
    (!start.is_empty() && !start.contains(char::is_whitespace)).then_some((start, end))
}

fn milliseconds(token: &str) -> Option<u64> {
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit()).then(|| text.parse::<u64>().ok())?;
    let (clock, fraction) = token.rsplit_once(['.', ','])?;
    if fraction.is_empty() || fraction.len() > 3 {
        return None;
    }
    let mut parts = clock.rsplit(':');
    let sixty = |part: Option<&str>| part.filter(|part| part.len() == 2).and_then(digits).filter(|value| *value < 60);
    let seconds = sixty(parts.next())?;
    let minutes = sixty(parts.next())?;
    let hours = parts.next().map_or(Some(0), digits)?;
    if parts.next().is_some() {
        return None;
    }
    let fraction = digits(fraction)? * 10u64.pow(3 - fraction.len() as u32);
    hours.checked_mul(3600)?.checked_add(minutes * 60 + seconds)?.checked_mul(1000)?.checked_add(fraction)
}

fn subtitle_cue(cue: &Timed<'_>) -> Result<Cue, HostError> {
    let raw = cue.lines.join("\n");
    let mut spans: Vec<(u64, u64, String)> = Vec::new();
    let mut from = cue.start;
    let mut text = String::new();
    let mut rest = raw.as_str();
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        let tag = &rest[at..];
        let time = tag.find('>').and_then(|end| Some((milliseconds(&tag[1..end])?, end)));
        if let Some((time, end)) = time {
            let to = time.max(from).min(cue.end);
            spans.push((from, to, plain(&std::mem::take(&mut text))));
            from = to;
            rest = &tag[end + 1..];
        } else {
            text.push('<');
            rest = &tag[1..];
        }
    }
    text.push_str(rest);
    spans.push((from, cue.end, plain(&text)));
    let whole: String = spans.iter().map(|(_, _, text)| text.as_str()).collect();
    let text: Vec<String> = whole
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    let words = if spans.len() > 1 { span_words(&whole, &spans) } else { Vec::new() };
    let text = text.join("\n");
    if text.contains('\0') {
        return Err(bad(format!("line {}: the text holds a zero byte", cue.line)));
    }
    Ok(Cue { text, start: cue.start, end: cue.end, words })
}

fn span_words(whole: &str, spans: &[(u64, u64, String)]) -> Vec<Word> {
    let mut groups: Vec<Vec<&str>> = vec![Vec::new(); spans.len()];
    let mut owner = 0;
    let mut next_start = spans[0].2.len();
    for (offset, unit) in units(whole) {
        while owner + 1 < spans.len() && next_start <= offset {
            owner += 1;
            next_start += spans[owner].2.len();
        }
        groups[owner].push(unit);
    }
    groups.iter().zip(spans).flat_map(|(group, (start, end, _))| share_time(group, *start, *end)).collect()
}

fn plain(raw: &str) -> String {
    entities(&without_tags(&without_styles(raw)))
}

fn without_styles(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find("{\\") {
        let Some(end) = rest[at..].find('}') else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

fn without_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let body = &rest[at + 1..];
        let named = body.strip_prefix('/').unwrap_or(body).starts_with(|c: char| c.is_ascii_alphanumeric());
        match body.find(['<', '>', '\n']) {
            Some(end) if named && body[end..].starts_with('>') => rest = &body[end + 1..],
            _ => {
                out.push('<');
                rest = body;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let body = &rest[at + 1..];
        match body.find(';').and_then(|end| Some((entity(&body[..end])?, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &body[end + 1..];
            }
            None => {
                out.push('&');
                rest = body;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => ' ',
        "lrm" => '\u{200e}',
        "rlm" => '\u{200f}',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x2e80..=0x2fdf | 0x3005 | 0x3007 | 0x3021..=0x3029 | 0x3038..=0x303b | 0x3041..=0x309f | 0x30a1..=0x30fa
        | 0x30fc..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff
        | 0xff66..=0xff9d | 0x1b000..=0x1b16f | 0x20000..=0x3ffff)
}

fn is_hangul(c: char) -> bool {
    matches!(u32::from(c), 0x1100..=0x11ff | 0x3131..=0x318e | 0xa960..=0xa97f | 0xac00..=0xd7ff | 0xffa0..=0xffdc)
}

fn units(text: &str) -> Vec<(usize, &str)> {
    let mut units = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let length = unit_length(&text[at..]);
        if length > 0 {
            units.push((at, &text[at..at + length]));
        }
        at += if length == 0 { first.len_utf8() } else { length };
    }
    units
}

fn unit_length(text: &str) -> usize {
    let run = |from: usize, belongs: &dyn Fn(char) -> bool| {
        text[from..].find(|c| !belongs(c)).map_or(text.len(), |length| from + length)
    };
    let opened = run(0, &|c| OPENING.contains(c));
    let core = match text[opened..].chars().next() {
        Some(c) if is_cjk(c) => opened + c.len_utf8(),
        Some(c) if is_hangul(c) => run(opened, &is_hangul),
        _ => return run(0, &|c| !(c.is_whitespace() || is_cjk(c) || is_hangul(c))),
    };
    run(core, &|c| CLOSING.contains(c))
}

fn share_time(units: &[&str], start: u64, end: u64) -> Vec<Word> {
    let lengths: Vec<u64> = units.iter().map(|unit| unit.chars().count() as u64).collect();
    let total = lengths.iter().sum::<u64>().max(1) as f64;
    let span = end.saturating_sub(start) as f64;
    let mut used = 0;
    let at = |used: u64| start + (span * used as f64 / total).round() as u64;
    units
        .iter()
        .zip(lengths)
        .map(|(unit, length)| {
            let from = at(used);
            used += length;
            Word {
                text: (*unit).to_owned(),
                start: from,
                end: at(used),
                speaker: None,
                space_before: None,
                estimated: false,
            }
        })
        .collect()
}

fn transcript_words(text: &str) -> Result<Vec<Word>, HostError> {
    let root: Value = serde_json::from_str(text).map_err(|error| bad(format!("the file is not JSON: {error}")))?;
    let list = |name: &str| root.get(name).and_then(Value::as_array);
    let segments = list("segments");
    let has_words = segments.is_some_and(|segments| segments.iter().any(|segment| segment["words"].is_array()));
    match (segments, list("words")) {
        (Some(segments), None) => segment_words(segments),
        (Some(segments), Some(_)) if has_words => segment_words(segments),
        (_, Some(words)) => timed_words(words, "words", None),
        (None, None) => Err(bad("the file has no segments and no words: it is not a Whisper or ElevenLabs transcript")),
    }
}

fn segment_words(segments: &[Value]) -> Result<Vec<Word>, HostError> {
    let mut words = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let place = format!("segments[{index}]");
        let speaker = speaker_of(segment);
        match segment["words"].as_array() {
            Some(timed) => words.extend(timed_words(timed, &format!("{place}.words"), speaker)?),
            None => words.extend(entry_words(segment, &["text"], &place, speaker, true)?),
        }
    }
    Ok(words)
}

fn timed_words(entries: &[Value], place: &str, speaker: Option<String>) -> Result<Vec<Word>, HostError> {
    let mut words = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if entry["type"].as_str().is_some_and(|kind| kind != "word") {
            continue;
        }
        let speaker = speaker_of(entry).or_else(|| speaker.clone());
        words.extend(entry_words(entry, &["word", "text"], &format!("{place}[{index}]"), speaker, false)?);
    }
    Ok(words)
}

fn speaker_of(entry: &Value) -> Option<String> {
    [&entry["speaker"], &entry["speaker_id"]].into_iter().find_map(Value::as_str).map(str::to_owned)
}

fn entry_words(
    entry: &Value,
    keys: &[&str],
    place: &str,
    speaker: Option<String>,
    estimated: bool,
) -> Result<Vec<Word>, HostError> {
    let time = |key: &str| {
        let seconds = entry[key].as_f64().filter(|seconds| (0.0..1e9).contains(seconds));
        seconds
            .map(|seconds| (seconds * 1000.0).round() as u64)
            .ok_or_else(|| bad(format!("{place}.{key} must be a number of seconds, 0 or more; got {}", entry[key])))
    };
    let text = keys
        .iter()
        .find_map(|key| entry[*key].as_str())
        .ok_or_else(|| bad(format!("{place}.{} must be a string", keys.join(" or "))))?;
    let start = time("start")?;
    let end = time("end")?.max(start);
    let units: Vec<&str> = units(text).into_iter().map(|(_, unit)| unit).collect();
    let mut words = share_time(&units, start, end);
    for (index, word) in words.iter_mut().enumerate() {
        word.speaker = speaker.clone();
        word.estimated = estimated;
        if index == 0 {
            word.space_before = entry["spaceBefore"].as_bool();
        }
    }
    Ok(words)
}

fn chunk(words: Vec<Word>) -> Vec<Cue> {
    let mut cues: Vec<Cue> = Vec::new();
    for word in words {
        match cues.last_mut().filter(|cue| continues(cue, &word)) {
            Some(cue) => {
                cue.text = joined(&cue.text, &word);
                cue.end = cue.end.max(word.end);
                cue.words.push(word);
            }
            None => {
                cues.push(Cue { text: word.text.clone(), start: word.start, end: word.end, words: vec![word] });
            }
        }
    }
    for cue in &mut cues {
        if cue.words.iter().any(|word| word.estimated) {
            cue.words.clear();
        }
    }
    cues.sort_by_key(|cue| cue.start);
    cues
}

fn continues(cue: &Cue, word: &Word) -> bool {
    let Some(last) = cue.words.last() else { return false };
    let previous_speaker = cue.words.iter().rev().find_map(|entry| entry.speaker.as_deref());
    let same_speaker = match (word.speaker.as_deref(), previous_speaker) {
        (Some(speaker), Some(before)) => speaker == before,
        _ => true,
    };
    same_speaker
        && word.start >= last.start
        && word.start <= cue.end + GAP_MS
        && word.end <= cue.start + MAX_MS
        && joined(&cue.text, word).chars().count() <= MAX_CHARS
}

fn joined(before: &str, word: &Word) -> String {
    let ends_open = before.chars().next_back().is_some_and(|c| OPENING.contains(c));
    let ends_cjk = before.trim_end_matches(|c| CLOSING.contains(c)).chars().next_back().is_some_and(is_cjk);
    let starts_closed = word.text.starts_with(|c| CLOSING.contains(c));
    let starts_cjk = word.text.trim_start_matches(|c| OPENING.contains(c)).chars().next().is_some_and(is_cjk);
    let glued = match word.space_before {
        Some(space) => !space,
        None => (ends_open || ends_cjk) && (starts_closed || starts_cjk),
    };
    if glued { format!("{before}{}", word.text) } else { format!("{before} {}", word.text) }
}

fn in_frames(cues: Vec<Cue>, fps: f64) -> Vec<Value> {
    struct Shown {
        from: u64,
        to: u64,
        text: String,
        words: Vec<(u64, u64, String)>,
    }
    let frame = |ms: u64| (ms as f64 * fps / 1000.0).round() as u64;
    let mut shown: Vec<Shown> = Vec::new();
    for cue in cues.into_iter().filter(|cue| !cue.text.is_empty()) {
        let from = frame(cue.start);
        let to = frame(cue.end).max(from + 1);
        let words = cue.words.iter().map(|word| (frame(word.start), frame(word.end), word.text.clone())).collect();
        match shown.last_mut() {
            Some(before) if before.from == from => {
                before.to = before.to.max(to);
                before.text = format!("{}\n{}", before.text, cue.text);
                before.words.clear();
            }
            Some(before) => {
                before.to = before.to.min(from);
                shown.push(Shown { from, to, text: cue.text, words });
            }
            None => shown.push(Shown { from, to, text: cue.text, words }),
        }
    }
    shown
        .into_iter()
        .map(|cue| {
            let mut value = json!({ "from": cue.from, "to": cue.to, "text": cue.text });
            if !cue.words.is_empty() {
                let mut least = cue.from;
                let words = cue.words.into_iter().map(|(from, to, text)| {
                    let from = from.clamp(least, cue.to - 1);
                    least = from;
                    json!({ "from": from, "to": to.clamp(from + 1, cue.to), "text": text })
                });
                value["words"] = words.collect();
            }
            value
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(text: &str, format: Format, fps: f64) -> Value {
        read(text.as_bytes(), format, fps).unwrap()["cues"].take()
    }

    fn message(text: &str, format: Format) -> String {
        read(text.as_bytes(), format, 30.0).unwrap_err().to_json()["message"].as_str().unwrap().to_owned()
    }

    #[test]
    fn srt_cues_keep_their_lines_and_lose_their_tags() {
        let text = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i> {\\an8}you\r\nR&amp;D <3\r\n\r\n2\r\n00:01:00,5 --> 00:01:01,000\r\nBye\r\n";
        assert_eq!(
            cues(text, Format::Srt, 30.0),
            json!([{ "from": 30, "to": 75, "text": "Hello you\nR&D <3" }, { "from": 1815, "to": 1830, "text": "Bye" }])
        );
    }

    #[test]
    fn cues_without_a_blank_line_between_them_are_told_apart() {
        let text = "1\n00:00:00,000 --> 00:00:01,000\nOne\n2\n00:00:01,000 --> 00:00:02,000\nTwo";
        assert_eq!(
            cues(text, Format::Srt, 10.0),
            json!([{ "from": 0, "to": 10, "text": "One" }, { "from": 10, "to": 20, "text": "Two" }])
        );
    }

    #[test]
    fn overlapping_cues_are_cut_and_cues_that_start_together_become_one() {
        let text = "00:00:02,000 --> 00:00:03,000\nlate\n\n00:00:00,000 --> 00:00:09,000\na\n\n00:00:00,000 --> 00:00:01,000\nb";
        assert_eq!(
            cues(text, Format::Srt, 10.0),
            json!([{ "from": 0, "to": 20, "text": "a\nb" }, { "from": 20, "to": 30, "text": "late" }])
        );
    }

    #[test]
    fn a_vtt_cue_with_inline_times_has_timed_words() {
        let text = "WEBVTT - x\n\nNOTE nothing\n\nintro\n00:01.000 --> 00:03.000 align:start\n<v Ann>One <00:02.000><c>two</c>";
        assert_eq!(
            cues(text, Format::Vtt, 10.0),
            json!([{ "from": 10, "to": 30, "text": "One two", "words": [
                { "from": 10, "to": 20, "text": "One" }, { "from": 20, "to": 30, "text": "two" }] }])
        );
        assert!(message("1\n00:00:01,000 --> 00:00:02,000\nx", Format::Vtt).contains("WEBVTT"));
    }

    #[test]
    fn whisper_words_are_grouped_into_short_cues() {
        let text = json!({ "text": "x", "segments": [{ "start": 0, "end": 9, "text": " Hi there. Bye", "words": [
            { "word": " Hi", "start": 0.0, "end": 0.4 }, { "word": " there.", "start": 0.4, "end": 1.0 },
            { "word": " Bye", "start": 3.0, "end": 3.5 }] }] });
        assert_eq!(
            cues(&text.to_string(), Format::Json, 10.0),
            json!([
                { "from": 0, "to": 10, "text": "Hi there.", "words": [
                    { "from": 0, "to": 4, "text": "Hi" }, { "from": 4, "to": 10, "text": "there." }] },
                { "from": 30, "to": 35, "text": "Bye", "words": [{ "from": 30, "to": 35, "text": "Bye" }] },
            ])
        );
    }

    #[test]
    fn a_segment_without_words_gives_cues_without_words() {
        let text = json!({ "segments": [{ "start": 1, "end": 2, "text": " Hello world" }] });
        assert_eq!(
            cues(&text.to_string(), Format::Json, 30.0),
            json!([{ "from": 30, "to": 60, "text": "Hello world" }])
        );
    }

    #[test]
    fn elevenlabs_words_skip_spacing_and_break_at_a_new_speaker() {
        let word = |text: &str, kind: &str, start: f64, speaker: &str| json!({ "text": text, "type": kind, "start": start, "end": start + 0.5, "speaker_id": speaker });
        let text = json!({ "text": "x", "words": [
            word("日本", "word", 0.0, "a"), word(" ", "spacing", 0.5, "a"), word("語。", "word", 0.5, "a"), word("ok", "word", 1.0, "b")] });
        let cues = cues(&text.to_string(), Format::Json, 10.0);
        assert_eq!(cues[0]["text"], "日本語。");
        assert_eq!(cues[1]["text"], "ok");
    }

    #[test]
    fn a_bad_file_says_which_line_is_wrong() {
        assert!(message("1\n00:00:01 --> 00:00:02,000\nx", Format::Srt).starts_with("line 2: \"00:00:01\""));
        assert!(message("hello", Format::Srt).starts_with("line 1:"));
        assert!(message("{}", Format::Json).contains("no segments"));
        assert!(message("{", Format::Json).contains("not JSON"));
        let late = json!({ "words": [{ "word": "a", "start": 0, "end": 1 }, { "word": "b", "end": 1 }] });
        assert!(message(&late.to_string(), Format::Json).starts_with("words[1].start"));
    }

    #[test]
    fn latin_1_and_utf_16_files_are_read() {
        let latin = b"00:00:00,000 --> 00:00:01,000\ncaf\xe9";
        assert_eq!(read(latin, Format::Srt, 10.0).unwrap()["cues"][0]["text"], "café");
        let cp1252 = b"00:00:00,000 --> 00:00:01,000\n\x93it\x92s \x805 \x97 ok\x94";
        assert_eq!(read(cp1252, Format::Srt, 10.0).unwrap()["cues"][0]["text"], "“it’s €5 — ok”");
        let utf8 = "00:00:00,000 --> 00:00:01,000\ncafé — €5".as_bytes();
        assert_eq!(read(utf8, Format::Srt, 10.0).unwrap()["cues"][0]["text"], "café — €5");
        let mut wide = vec![0xff, 0xfe];
        wide.extend("00:00:00,000 --> 00:00:01,000\n東京".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(read(&wide, Format::Srt, 10.0).unwrap()["cues"][0]["text"], "東京");
    }

    #[test]
    fn an_unlabeled_word_between_two_speakers_does_not_merge_them() {
        let text = json!({ "words": [
            { "word": "Hi", "start": 0.0, "end": 0.3, "speaker": "a" },
            { "word": "um", "start": 0.3, "end": 0.6 },
            { "word": "hey", "start": 0.6, "end": 0.9, "speaker": "b" },
        ] });
        let cues = cues(&text.to_string(), Format::Json, 10.0);
        assert_eq!(cues.as_array().unwrap().len(), 2);
        assert_eq!(cues[0]["text"], "Hi um");
        assert_eq!(cues[1]["text"], "hey");
    }

    #[test]
    fn vtt_errors_use_dot_milliseconds() {
        let bad_line = message("WEBVTT\n\n-->\nhi", Format::Vtt);
        assert!(bad_line.contains("00:00:01.000 --> 00:00:02.000"), "{bad_line}");
        let bad_time = message("WEBVTT\n\n00:00:01 --> 00:00:02.000\nhi", Format::Vtt);
        assert!(bad_time.contains("HH:MM:SS.mmm"), "{bad_time}");
        assert!(!bad_time.contains("HH:MM:SS,mmm"), "{bad_time}");
    }
}
