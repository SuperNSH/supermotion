//! The edit list of an MP4 audio track. An AAC or ALAC file starts its audio late: the first edit's media time says
//! how many leading frames a player skips. symphonia 0.5 reads the edit list but does not apply it.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// The longest `moov` box read into memory. Larger ones are treated as malformed.
const MAX_MOOV: u64 = 64 * 1024 * 1024;

/// The first audio track's first edit: `media_time` in units of `timescale`, the track's media time scale. The
/// media time is `None` when the track has no edit list, or its first edit is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioEdit {
    pub(crate) media_time: Option<u64>,
    pub(crate) timescale: u32,
}

/// The first audio track's edit of the MP4 file at `path`. `None` when the file is not readable MP4 or has no audio
/// track. Malformed boxes end the search; nothing here panics.
/// Whether the file starts with an `ftyp` box. The container is judged by its content, not its name.
pub(crate) fn is_mp4(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 8];
    file.read_exact(&mut header).is_ok() && &header[4..8] == b"ftyp"
}

/// The edit of the `ordinal`th audio track of the MP4 file at `path` (0 is the first). `None` when the file is not
/// MP4, has no such track, or is malformed.
pub(crate) fn audio_edit(path: &Path, ordinal: usize) -> Option<AudioEdit> {
    if !is_mp4(path) {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let moov = read_moov(&mut file)?;
    audio_edit_in_moov(&moov, ordinal)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Starts {
    pub(crate) file_s: f64,
    audio_s: Vec<f64>,
}

impl Starts {
    pub(crate) fn read(path: &Path) -> Self {
        let moov = is_mp4(path).then(|| File::open(path).ok()).flatten().and_then(|mut file| read_moov(&mut file));
        moov.map(|moov| Self::in_moov(&moov)).unwrap_or_default()
    }

    fn in_moov(moov: &[u8]) -> Self {
        let top = boxes(moov);
        let scale = body_of(&top, b"mvhd").and_then(timescale_of).unwrap_or(0);
        let (mut first, mut audio_s) = (f64::INFINITY, Vec::new());
        for (_, trak) in top.iter().filter(|(kind, _)| kind == b"trak") {
            let trak = boxes(trak);
            let handler = body_of(&trak, b"mdia").and_then(|mdia| body_of(&boxes(mdia), b"hdlr")?.get(8..12));
            let start = body_of(&trak, b"edts").and_then(|edts| body_of(&boxes(edts), b"elst")).and_then(empty_edit);
            let start = start.filter(|_| scale > 0).map_or(0.0, |units| units as f64 / f64::from(scale));
            match handler {
                Some(b"soun") => audio_s.push(start),
                Some(b"vide") => {}
                _ => continue,
            }
            first = first.min(start);
        }
        Self { file_s: if first.is_finite() { first } else { 0.0 }, audio_s }
    }

    pub(crate) fn audio_lead_s(&self, ordinal: usize) -> f64 {
        self.audio_s.get(ordinal).map_or(0.0, |start| start - self.file_s)
    }
}

fn empty_edit(elst: &[u8]) -> Option<u64> {
    let (length, media_time) = match *elst.first()? {
        1 => (be_u64(elst, 8)?, be_u64(elst, 16)? as i64),
        _ => (u64::from(be_u32(elst, 8)?), i64::from(be_u32(elst, 12)? as i32)),
    };
    (be_u32(elst, 4)? > 0 && media_time == -1).then_some(length)
}

fn timescale_of(header: &[u8]) -> Option<u32> {
    be_u32(header, if *header.first()? == 1 { 20 } else { 12 })
}

/// Finds the `moov` box at the top level and returns its body. Other top-level boxes are skipped by their sizes.
fn read_moov(file: &mut File) -> Option<Vec<u8>> {
    let length = file.metadata().ok()?.len();
    let mut position = 0u64;
    while position.checked_add(8)? <= length {
        file.seek(SeekFrom::Start(position)).ok()?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8]).ok()?;
        let kind: [u8; 4] = header[4..8].try_into().ok()?;
        let (size, header_len) = match u32::from_be_bytes(header[..4].try_into().ok()?) {
            // Size 0: the box runs to the end of the file.
            0 => (length - position, 8),
            1 => {
                file.read_exact(&mut header[8..16]).ok()?;
                (u64::from_be_bytes(header[8..16].try_into().ok()?), 16)
            }
            size => (u64::from(size), 8),
        };
        if size < header_len {
            return None;
        }
        if &kind == b"moov" {
            let body = size - header_len;
            if body > MAX_MOOV {
                return None;
            }
            let mut data = vec![0u8; body as usize];
            file.read_exact(&mut data).ok()?;
            return Some(data);
        }
        // Every box is at least 8 bytes, so this always moves forward.
        position = position.checked_add(size)?;
    }
    None
}

fn audio_edit_in_moov(moov: &[u8], ordinal: usize) -> Option<AudioEdit> {
    boxes(moov)
        .into_iter()
        .filter(|(kind, _)| kind == b"trak")
        .filter_map(|(_, trak)| audio_trak_edit(trak))
        .nth(ordinal)
}

/// The edit of one track, when it is an audio track (its handler is `soun`).
fn audio_trak_edit(trak: &[u8]) -> Option<AudioEdit> {
    let trak_boxes = boxes(trak);
    let mdia = boxes(body_of(&trak_boxes, b"mdia")?);
    let handler = body_of(&mdia, b"hdlr")?;
    if handler.get(8..12)? != b"soun" {
        return None;
    }
    let timescale = timescale_of(body_of(&mdia, b"mdhd")?)?;
    let media_time =
        body_of(&trak_boxes, b"edts").and_then(|edts| body_of(&boxes(edts), b"elst")).and_then(first_media_time);
    Some(AudioEdit { media_time, timescale })
}

/// The media time of the first edit that plays media (not an empty edit, which has media time -1).
fn first_media_time(elst: &[u8]) -> Option<u64> {
    let version = *elst.first()?;
    let (entry_len, media_time_at) = if version == 1 { (20, 8) } else { (12, 4) };
    let count = be_u32(elst, 4)? as usize;
    for index in 0..count.min(elst.len() / entry_len) {
        let at = 8 + index * entry_len + media_time_at;
        let media_time = if version == 1 {
            i64::from_be_bytes(elst.get(at..at + 8)?.try_into().ok()?)
        } else {
            i64::from(i32::from_be_bytes(elst.get(at..at + 4)?.try_into().ok()?))
        };
        if let Ok(media_time) = u64::try_from(media_time) {
            return Some(media_time);
        }
    }
    None
}

/// The body of the first child box named `kind`.
fn body_of<'a>(children: &[([u8; 4], &'a [u8])], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children.iter().find(|(name, _)| name == kind).map(|(_, body)| *body)
}

/// The child boxes of `data` as (type, body). A malformed size ends the list.
fn boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut position = 0usize;
    while position + 8 <= data.len() {
        let kind: [u8; 4] = [data[position + 4], data[position + 5], data[position + 6], data[position + 7]];
        let remaining = data.len() - position;
        let (size, header_len) = match be_u32(data, position) {
            // Size 0: the box runs to the end of `data`.
            Some(0) => (remaining, 8),
            Some(1) => match be_u64(data, position + 8).and_then(|large| usize::try_from(large).ok()) {
                Some(large) => (large, 16),
                None => break,
            },
            Some(size) => (size as usize, 8),
            None => break,
        };
        if size < header_len || size > remaining {
            break;
        }
        found.push((kind, &data[position + header_len..position + size]));
        position += size;
    }
    found
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be_u64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box with `kind` and `body`.
    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// An audio trak with timescale 48000 and a version 0 edit list starting at `media_time`.
    fn audio_trak(media_time: i32) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"soun");
        let mut mdhd = vec![0u8; 12];
        mdhd.extend_from_slice(&48_000u32.to_be_bytes());
        let mut elst = vec![0u8; 4];
        elst.extend_from_slice(&1u32.to_be_bytes());
        elst.extend_from_slice(&0u32.to_be_bytes());
        elst.extend_from_slice(&media_time.to_be_bytes());
        elst.extend_from_slice(&[0, 1, 0, 0]);
        let mdia = [boxed(b"mdhd", &mdhd), boxed(b"hdlr", &hdlr)].concat();
        let edts = boxed(b"elst", &elst);
        [boxed(b"mdia", &mdia), boxed(b"edts", &edts)].concat()
    }

    #[test]
    fn reads_the_first_audio_edit() {
        let moov = boxed(b"moov", &boxed(b"trak", &audio_trak(1024)));
        let edit = audio_edit_in_moov(&moov[8..], 0).unwrap();
        assert_eq!(edit, AudioEdit { media_time: Some(1024), timescale: 48_000 });
    }

    #[test]
    fn a_late_track_leads_in_by_what_it_starts_after_the_file() {
        let header = |start: usize| [vec![0u8; start], 1_000u32.to_be_bytes().to_vec()].concat();
        let track = |kind: &[u8; 4], late: u32| {
            let edits = [2, late, u32::MAX, 0x1_0000, 5_000, 0, 0x1_0000].map(u32::to_be_bytes).concat();
            let handler = boxed(b"hdlr", &[&[0; 8], kind.as_slice()].concat());
            let edits = boxed(b"edts", &boxed(b"elst", &[vec![0; 4], edits].concat()));
            boxed(b"trak", &[boxed(b"mdia", &handler), edits].concat())
        };
        let moov = |tracks: &[Vec<u8>]| Starts::in_moov(&[boxed(b"mvhd", &header(12)), tracks.concat()].concat());
        let starts = moov(&[track(b"vide", 200), track(b"tmcd", 0), track(b"soun", 700), track(b"soun", 200)]);
        assert_eq!((starts.file_s, starts.audio_lead_s(0), starts.audio_lead_s(1)), (0.2, 0.7 - 0.2, 0.0));
        assert_eq!(moov(&[]), Starts { file_s: 0.0, audio_s: Vec::new() });
    }

    #[test]
    fn a_track_without_an_edit_list_has_no_media_time() {
        let mut trak = audio_trak(0);
        // Drop the edts box: it is the second child, after mdia.
        let mdia_len = u32::from_be_bytes(trak[..4].try_into().unwrap()) as usize;
        trak.drain(mdia_len..);
        let edit = audio_trak_edit(&trak).unwrap();
        assert_eq!(edit.media_time, None);
        assert_eq!(edit.timescale, 48_000);
    }

    #[test]
    fn an_empty_first_edit_is_skipped() {
        // One version 0 entry: segment duration 5, media time -1 (an empty edit).
        let elst = [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 5, 0xff, 0xff, 0xff, 0xff, 0, 1, 0, 0];
        assert_eq!(first_media_time(&elst), None);
    }

    #[test]
    fn a_file_without_an_ftyp_box_is_not_mp4() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not-mp4.m4a");
        std::fs::write(&path, b"moov\0\0\0\x08moov\0\0\0\0").unwrap();
        assert!(!is_mp4(&path));
        assert_eq!(audio_edit(&path, 0), None);
    }

    #[test]
    fn malformed_sizes_end_the_search_without_panicking() {
        assert!(audio_edit_in_moov(&[0, 0, 0, 2, b't', b'r', b'a', b'k'], 0).is_none());
        assert!(audio_edit_in_moov(&[0, 0, 0, 200, b't', b'r', b'a', b'k'], 0).is_none());
        assert!(boxes(&[0, 0, 0, 1, b'x', b'x', b'x', b'x']).is_empty());
        assert!(audio_edit_in_moov(&[], 0).is_none());
    }

    #[test]
    fn a_video_track_is_not_read_as_audio() {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"vide");
        let mdia = [boxed(b"hdlr", &hdlr)].concat();
        assert!(audio_trak_edit(&boxed(b"mdia", &mdia)).is_none());
    }
}
