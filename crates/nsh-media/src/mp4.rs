use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use crate::{MediaError, SphericalProjection};

const MAX_MOOV: u64 = 64 * 1024 * 1024;
const COPY_BUF_LEN: usize = 64 * 1024;
const VISUAL_SAMPLE_ENTRY_HEADER_LEN: usize = 78;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioEdit {
    pub(crate) media_time: Option<u64>,
    pub(crate) timescale: u32,
}

pub(crate) fn is_mp4(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 8];
    file.read_exact(&mut header).is_ok() && &header[4..8] == b"ftyp"
}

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

fn read_moov(file: &mut File) -> Option<Vec<u8>> {
    let length = file.metadata().ok()?.len();
    let mut position = 0u64;
    while position.checked_add(8)? <= length {
        file.seek(SeekFrom::Start(position)).ok()?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8]).ok()?;
        let kind: [u8; 4] = header[4..8].try_into().ok()?;
        let (size, header_len) = match u32::from_be_bytes(header[..4].try_into().ok()?) {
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

fn body_of<'a>(children: &[([u8; 4], &'a [u8])], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children.iter().find(|(name, _)| name == kind).map(|(_, body)| *body)
}

type Mp4Box<'a> = ([u8; 4], &'a [u8]);

fn boxes(data: &[u8]) -> Vec<Mp4Box<'_>> {
    boxes_with_trailer(data).0
}

fn boxes_with_trailer(data: &[u8]) -> (Vec<Mp4Box<'_>>, &[u8]) {
    let mut found = Vec::new();
    let mut position = 0usize;
    while position + 8 <= data.len() {
        let kind: [u8; 4] = [data[position + 4], data[position + 5], data[position + 6], data[position + 7]];
        let remaining = data.len() - position;
        let (size, header_len) = match be_u32(data, position) {
            Some(0) if kind == [0; 4] => break,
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
    (found, &data[position..])
}

fn be_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be_i32(data: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be_u64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn invalid(message: impl Into<String>) -> MediaError {
    MediaError::invalid_config(message)
}

type AvcParamSets = (Vec<Vec<u8>>, Vec<Vec<u8>>);
type HevcParamArrays = Vec<(u8, Vec<Vec<u8>>)>;
type ParsedStts = (Vec<(u32, u32)>, u32, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
enum ParameterSets {
    Avc { sps: Vec<Vec<u8>>, pps: Vec<Vec<u8>> },
    Hevc { arrays: HevcParamArrays },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VideoFormat {
    codec: [u8; 4],
    width: u16,
    height: u16,
    params: ParameterSets,
    stsd_body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StscEntry {
    first_chunk: u32,
    samples_per_chunk: u32,
    sample_desc_index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChunkSpan {
    file_offset: u64,
    byte_len: u64,
    samples_per_chunk: u32,
    sample_desc_index: u32,
}

#[derive(Clone, Debug)]
struct CttsTable {
    version: u8,
    entries: Vec<(u32, i64)>,
}

struct ParsedSegment {
    ftyp_box: Vec<u8>,
    mvhd: Vec<u8>,
    mvhd_timescale: u32,
    tkhd: Vec<u8>,
    mdhd: Vec<u8>,
    mdhd_timescale: u32,
    hdlr: Vec<u8>,
    vmhd: Option<Vec<u8>>,
    dinf: Option<Vec<u8>>,
    elst: Option<Vec<u8>>,
    format: VideoFormat,
    sample_count: u32,
    stts: Vec<(u32, u32)>,
    media_duration: u64,
    stss: Option<Vec<u32>>,
    ctts: Option<CttsTable>,
    sample_sizes: Vec<u32>,
    chunks: Vec<ChunkSpan>,
}

struct MergedTables {
    stts: Vec<(u32, u32)>,
    ctts: Option<CttsTable>,
    stss: Option<Vec<u32>>,
    stsc: Vec<StscEntry>,
    sample_sizes: Vec<u32>,
    chunk_rel_offsets: Vec<u64>,
    media_duration: u64,
    movie_duration: u64,
    total_mdat_payload: u64,
    max_rel_offset: u64,
}

struct TopLevel {
    ftyp_box: Vec<u8>,
    moov_body: Vec<u8>,
    mdat_ranges: Vec<(u64, u64)>,
}

pub fn splice_mp4<P: AsRef<Path>>(segments: &[P], output: &Path) -> Result<(), MediaError> {
    if segments.is_empty() {
        return Err(invalid("cannot splice zero MP4 segments"));
    }
    let mut parsed = Vec::with_capacity(segments.len());
    for (index, path) in segments.iter().enumerate() {
        parsed.push(parse_segment(path.as_ref(), index)?);
    }
    validate_compatible(&parsed)?;
    let merged = merge_segments(&parsed)?;
    let ftyp = &parsed[0].ftyp_box;
    let mdat_header_len =
        if merged.total_mdat_payload.checked_add(8).is_some_and(|n| n <= u64::from(u32::MAX)) { 8u64 } else { 16u64 };
    let (moov, _) = build_faststart_moov(&parsed[0], &merged, ftyp.len() as u64, mdat_header_len)?;
    write_spliced_file(segments, &parsed, ftyp, &moov, merged.total_mdat_payload, output)
}

pub fn inject_spherical_metadata(path: &Path, projection: SphericalProjection) -> Result<(), MediaError> {
    let mut file = File::open(path).map_err(|err| MediaError::io(format!("open {}", path.display()), err))?;
    let Some((at, old)) = find_moov_with_offset(&mut file)
        .map_err(|err| MediaError::io(format!("scan MP4 boxes in {}", path.display()), err))?
    else {
        return Err(invalid(format!("{} does not contain an MP4 moov box", path.display())));
    };
    let new = inject_spherical_in_moov(&old, at, projection)?;
    if new == old {
        return Ok(());
    }
    if new.len() == old.len() {
        drop(file);
        let mut writable = fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|err| MediaError::io(format!("open {} for writing", path.display()), err))?;
        writable
            .seek(SeekFrom::Start(at))
            .and_then(|_| writable.write_all(&new))
            .map_err(|err| MediaError::io(format!("update moov in {}", path.display()), err))?;
        return Ok(());
    }
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.spherical", std::process::id()));
    let mut out = File::create_new(&beside).map_err(|err| MediaError::io(format!("create {}", path.display()), err))?;
    let done = (|| -> io::Result<()> {
        file.rewind()?;
        io::copy(&mut (&mut file).take(at), &mut out)?;
        out.write_all(&new)?;
        file.seek(SeekFrom::Start(at + old.len() as u64))?;
        io::copy(&mut file, &mut out)?;
        out.flush()?;
        Ok(())
    })();
    drop(out);
    drop(file);
    let done = done.and_then(|()| fs::rename(&beside, path));
    if done.is_err() {
        let _ = fs::remove_file(&beside);
    }
    done.map_err(|err| MediaError::io(format!("write spherical MP4 {}", path.display()), err))
}

fn find_moov_with_offset(file: &mut File) -> io::Result<Option<(u64, Vec<u8>)>> {
    let length = file.metadata()?.len();
    let mut at = 0u64;
    while length.saturating_sub(at) >= 8 {
        let mut head = [0u8; 16];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        if size == 0 {
            size = length - at;
        } else if size == 1 && length - at >= 16 {
            file.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes(head[8..16].try_into().unwrap_or([0; 8]));
        }
        if size < 8 || size > length - at {
            break;
        }
        if &head[4..8] == b"moov" {
            if size > MAX_MOOV {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "moov box exceeds limit"));
            }
            let mut moov = vec![0u8; size as usize];
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut moov)?;
            return Ok(Some((at, moov)));
        }
        at += size;
    }
    Ok(None)
}

fn build_full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Result<Vec<u8>, MediaError> {
    let mut full = Vec::with_capacity(4 + body.len());
    let header = (u32::from(version) << 24) | (flags & 0x00ff_ffff);
    full.extend_from_slice(&header.to_be_bytes());
    full.extend_from_slice(body);
    let mut out = Vec::with_capacity(8 + full.len());
    write_box(&mut out, kind, &full)?;
    Ok(out)
}

fn build_spherical_boxes(projection: SphericalProjection) -> Result<Vec<u8>, MediaError> {
    let st3d = build_full_box(b"st3d", 0, 0, &[projection.stereo_mode()])?;
    let svhd = build_full_box(b"svhd", 0, 0, b"supermotion\0")?;
    let prhd = build_full_box(b"prhd", 0, 0, &[0u8; 12])?;
    let equi = build_full_box(b"equi", 0, 0, &[0u8; 16])?;
    let mut proj_body = Vec::with_capacity(prhd.len() + equi.len());
    proj_body.extend_from_slice(&prhd);
    proj_body.extend_from_slice(&equi);
    let mut proj = Vec::with_capacity(8 + proj_body.len());
    write_box(&mut proj, b"proj", &proj_body)?;
    let mut sv3d_body = Vec::with_capacity(svhd.len() + proj.len());
    sv3d_body.extend_from_slice(&svhd);
    sv3d_body.extend_from_slice(&proj);
    let mut sv3d = Vec::with_capacity(8 + sv3d_body.len());
    write_box(&mut sv3d, b"sv3d", &sv3d_body)?;
    let mut both = Vec::with_capacity(st3d.len() + sv3d.len());
    both.extend_from_slice(&st3d);
    both.extend_from_slice(&sv3d);
    Ok(both)
}

fn is_visual_sample_entry(kind: &[u8; 4]) -> bool {
    matches!(
        kind,
        b"avc1"
            | b"avc3"
            | b"hvc1"
            | b"hev1"
            | b"av01"
            | b"vp09"
            | b"mp4v"
            | b"apch"
            | b"apcn"
            | b"apcs"
            | b"apco"
            | b"ap4h"
    )
}

fn inject_spherical_in_moov(moov: &[u8], moov_at: u64, projection: SphericalProjection) -> Result<Vec<u8>, MediaError> {
    let spherical = build_spherical_boxes(projection)?;
    let mut grown = 0i64;
    for _ in 0..4 {
        let mut injected = false;
        let candidate = rebuild_spherical(moov, grown, moov_at, &spherical, &mut injected)?;
        if !injected {
            return Err(invalid("MP4 moov contains no supported video sample entry for spherical metadata"));
        }
        let next_grown = candidate.len() as i64 - moov.len() as i64;
        if next_grown == grown {
            return Ok(candidate);
        }
        grown = next_grown;
    }
    Err(invalid("MP4 moov size did not stabilize when patching spherical metadata"))
}

fn rebuild_spherical(
    mut input: &[u8],
    grown: i64,
    moov_at: u64,
    spherical: &[u8],
    injected: &mut bool,
) -> Result<Vec<u8>, MediaError> {
    let mut out = Vec::with_capacity(input.len() + spherical.len());
    while !input.is_empty() {
        let raw_size = be_u32(input, 0).ok_or_else(|| invalid("truncated MP4 box header"))?;
        let kind: [u8; 4] = input.get(4..8).ok_or_else(|| invalid("truncated MP4 box type"))?.try_into().unwrap();
        let (size, header_len) = match raw_size {
            0 => (input.len(), 8usize),
            1 => {
                let large = be_u64(input, 8)
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| invalid("invalid extended MP4 box size"))?;
                (large, 16usize)
            }
            n => (n as usize, 8usize),
        };
        let (one, rest) = input.split_at_checked(size).ok_or_else(|| invalid("truncated MP4 box payload"))?;
        if size < header_len {
            return Err(invalid("malformed MP4 box size"));
        }
        let body = &one[header_len..];
        let new_body = match &kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                rebuild_spherical(body, grown, moov_at, spherical, injected)?
            }
            b"stsd" => {
                let (fields, inner) = body.split_at_checked(8).ok_or_else(|| invalid("truncated MP4 stsd box"))?;
                let mut rebuilt = fields.to_vec();
                rebuilt.extend_from_slice(&rebuild_spherical(inner, grown, moov_at, spherical, injected)?);
                rebuilt
            }
            other if is_visual_sample_entry(other) => {
                let (fields, inner) = body
                    .split_at_checked(VISUAL_SAMPLE_ENTRY_HEADER_LEN)
                    .ok_or_else(|| invalid("truncated MP4 visual sample entry"))?;
                let mut rebuilt = fields.to_vec();
                let (children, trailer) = boxes_with_trailer(inner);
                for (child_kind, child_body) in children {
                    if &child_kind != b"st3d" && &child_kind != b"sv3d" {
                        write_box(&mut rebuilt, &child_kind, child_body)?;
                    }
                }
                rebuilt.extend_from_slice(spherical);
                // why: QuickTime/AVFoundation sample entries may end with non-box terminator/padding bytes that must follow child boxes.
                rebuilt.extend_from_slice(trailer);
                *injected = true;
                rebuilt
            }
            b"stco" => return_patched_offsets(&mut out, body, 4, grown, moov_at, &mut input, rest)?,
            b"co64" => return_patched_offsets(&mut out, body, 8, grown, moov_at, &mut input, rest)?,
            b"mvex" => return Err(invalid("cannot inject spherical metadata into fragmented MP4")),
            _ => body.to_vec(),
        };
        if &kind != b"stco" && &kind != b"co64" {
            write_box(&mut out, &kind, &new_body)?;
            input = rest;
        }
    }
    Ok(out)
}

fn return_patched_offsets<'a>(
    out: &mut Vec<u8>,
    body: &[u8],
    width: usize,
    grown: i64,
    moov_at: u64,
    input: &mut &'a [u8],
    rest: &'a [u8],
) -> Result<Vec<u8>, MediaError> {
    let count = be_u32(body, 4).ok_or_else(|| invalid("truncated chunk offset table"))? as usize;
    let table_len = count
        .checked_mul(width)
        .and_then(|n| n.checked_add(8))
        .ok_or_else(|| invalid("chunk offset table overflow"))?;
    if body.len() < table_len {
        return Err(invalid("truncated chunk offset entries"));
    }
    let mut offsets = Vec::with_capacity(count);
    let mut need_co64 = width == 8;
    for i in 0..count {
        let at = 8 + i * width;
        let offset = if width == 4 { u64::from(be_u32(body, at).unwrap_or(0)) } else { be_u64(body, at).unwrap_or(0) };
        let moved = if offset > moov_at {
            offset.checked_add_signed(grown).ok_or_else(|| invalid("chunk offset overflow after spherical patch"))?
        } else {
            offset
        };
        if moved > u64::from(u32::MAX) {
            need_co64 = true;
        }
        offsets.push(moved);
    }
    let (kind, patched_body) = build_chunk_offsets(need_co64, &offsets)?;
    write_box(out, &kind, &patched_body)?;
    *input = rest;
    Ok(Vec::new())
}

fn scan_top_level(path: &Path, segment_index: usize) -> Result<TopLevel, MediaError> {
    let mut file = File::open(path).map_err(|err| MediaError::io(format!("open segment {}", path.display()), err))?;
    let length = file.metadata().map_err(|err| MediaError::io(format!("stat segment {}", path.display()), err))?.len();
    let mut position = 0u64;
    let mut ftyp_box = None;
    let mut moov_body = None;
    let mut mdat_ranges = Vec::new();
    while position < length {
        if length - position < 8 {
            return Err(invalid(format!("segment {} has truncated box header at byte {position}", segment_index + 1)));
        }
        file.seek(SeekFrom::Start(position))
            .map_err(|err| MediaError::io(format!("seek segment {}", path.display()), err))?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8])
            .map_err(|err| MediaError::io(format!("read segment {}", path.display()), err))?;
        let kind: [u8; 4] = header[4..8].try_into().map_err(|_| invalid("invalid box type"))?;
        let raw_size = u32::from_be_bytes(header[..4].try_into().map_err(|_| invalid("invalid box size"))?);
        let (size, header_len) = match raw_size {
            0 => (length - position, 8u64),
            1 => {
                if length - position < 16 {
                    return Err(invalid(format!(
                        "segment {} has truncated extended box header at byte {position}",
                        segment_index + 1
                    )));
                }
                file.read_exact(&mut header[8..16])
                    .map_err(|err| MediaError::io(format!("read segment {}", path.display()), err))?;
                (u64::from_be_bytes(header[8..16].try_into().map_err(|_| invalid("invalid extended size"))?), 16u64)
            }
            n => (u64::from(n), 8u64),
        };
        if size < header_len || size > length - position {
            return Err(invalid(format!(
                "segment {} has malformed box {:?} size {size} at byte {position}",
                segment_index + 1,
                String::from_utf8_lossy(&kind)
            )));
        }
        let body_len = size - header_len;
        let body_start = position + header_len;
        match &kind {
            b"ftyp" if ftyp_box.is_none() => {
                let mut raw = vec![0u8; usize::try_from(size).map_err(|_| invalid("ftyp box too large"))?];
                file.seek(SeekFrom::Start(position))
                    .map_err(|err| MediaError::io(format!("seek ftyp in {}", path.display()), err))?;
                file.read_exact(&mut raw)
                    .map_err(|err| MediaError::io(format!("read ftyp in {}", path.display()), err))?;
                ftyp_box = Some(raw);
            }
            b"moov" if moov_body.is_none() => {
                if body_len > MAX_MOOV {
                    return Err(invalid(format!("segment {} moov exceeds {MAX_MOOV} bytes", segment_index + 1)));
                }
                let mut body = vec![0u8; body_len as usize];
                file.read_exact(&mut body)
                    .map_err(|err| MediaError::io(format!("read moov in {}", path.display()), err))?;
                moov_body = Some(body);
            }
            b"mdat" => {
                mdat_ranges.push((body_start, body_start + body_len));
            }
            _ => {}
        }
        position += size;
    }
    let ftyp_box = ftyp_box.ok_or_else(|| invalid(format!("segment {} is missing ftyp box", segment_index + 1)))?;
    let moov_body = moov_body.ok_or_else(|| invalid(format!("segment {} is missing moov box", segment_index + 1)))?;
    if mdat_ranges.is_empty() {
        return Err(invalid(format!("segment {} is missing mdat box", segment_index + 1)));
    }
    Ok(TopLevel { ftyp_box, moov_body, mdat_ranges })
}

fn parse_segment(path: &Path, segment_index: usize) -> Result<ParsedSegment, MediaError> {
    let label = format!("segment {}", segment_index + 1);
    let top = scan_top_level(path, segment_index)?;
    let moov_children = boxes(&top.moov_body);
    if body_of(&moov_children, b"mvex").is_some() {
        return Err(invalid(format!("{label} is fragmented (contains mvex); cannot splice")));
    }
    let mvhd = body_of(&moov_children, b"mvhd").ok_or_else(|| invalid(format!("{label} is missing mvhd")))?;
    let mvhd_timescale = validate_mvhd(mvhd, &label)?;

    let mut video_trak = None;
    for (_, trak) in moov_children.iter().filter(|(kind, _)| kind == b"trak") {
        let trak_children = boxes(trak);
        let mdia = body_of(&trak_children, b"mdia").ok_or_else(|| invalid(format!("{label} trak is missing mdia")))?;
        let mdia_children = boxes(mdia);
        let hdlr = body_of(&mdia_children, b"hdlr").ok_or_else(|| invalid(format!("{label} mdia is missing hdlr")))?;
        let handler = hdlr.get(8..12).ok_or_else(|| invalid(format!("{label} hdlr is truncated")))?;
        match handler {
            b"vide" => {
                if video_trak.is_some() {
                    return Err(invalid(format!("{label} has more than one video track")));
                }
                video_trak = Some(*trak);
            }
            b"soun" => {
                return Err(invalid(format!("{label} contains an audio track; splice video-only segments")));
            }
            _ => {}
        }
    }
    let trak = video_trak.ok_or_else(|| invalid(format!("{label} has no video track")))?;
    let trak_children = boxes(trak);
    let tkhd = body_of(&trak_children, b"tkhd").ok_or_else(|| invalid(format!("{label} is missing tkhd")))?;
    validate_tkhd(tkhd, &label)?;
    let elst = body_of(&trak_children, b"edts").and_then(|edts| body_of(&boxes(edts), b"elst")).map(|b| b.to_vec());
    let mdia = body_of(&trak_children, b"mdia").ok_or_else(|| invalid(format!("{label} is missing mdia")))?;
    let mdia_children = boxes(mdia);
    let mdhd = body_of(&mdia_children, b"mdhd").ok_or_else(|| invalid(format!("{label} is missing mdhd")))?;
    let mdhd_timescale = validate_mdhd(mdhd, &label)?;
    let hdlr = body_of(&mdia_children, b"hdlr").ok_or_else(|| invalid(format!("{label} is missing hdlr")))?;
    let minf = body_of(&mdia_children, b"minf").ok_or_else(|| invalid(format!("{label} is missing minf")))?;
    let minf_children = boxes(minf);
    let vmhd = body_of(&minf_children, b"vmhd").map(|b| b.to_vec());
    let dinf = body_of(&minf_children, b"dinf").map(|b| b.to_vec());
    let stbl = body_of(&minf_children, b"stbl").ok_or_else(|| invalid(format!("{label} is missing stbl")))?;
    let stbl_children = boxes(stbl);

    let stsd = body_of(&stbl_children, b"stsd").ok_or_else(|| invalid(format!("{label} is missing stsd")))?;
    let format = parse_video_stsd(stsd, &label)?;

    let stts_body = body_of(&stbl_children, b"stts").ok_or_else(|| invalid(format!("{label} is missing stts")))?;
    let (stts, stts_samples, media_duration) = parse_stts(stts_body, &label)?;
    if stts_samples == 0 {
        return Err(invalid(format!("{label} has zero video samples")));
    }

    let stsz_body = body_of(&stbl_children, b"stsz").ok_or_else(|| invalid(format!("{label} is missing stsz")))?;
    let sample_sizes = parse_stsz(stsz_body, &label)?;
    if sample_sizes.len() != stts_samples as usize {
        return Err(invalid(format!(
            "{label} sample count mismatch: stts has {stts_samples}, stsz has {}",
            sample_sizes.len()
        )));
    }

    let stsc_body = body_of(&stbl_children, b"stsc").ok_or_else(|| invalid(format!("{label} is missing stsc")))?;
    let stsc = parse_stsc(stsc_body, &label)?;

    let chunk_offsets = match (body_of(&stbl_children, b"stco"), body_of(&stbl_children, b"co64")) {
        (Some(body), None) => parse_chunk_offsets(body, 4, &label)?,
        (None, Some(body)) => parse_chunk_offsets(body, 8, &label)?,
        (Some(_), Some(_)) => return Err(invalid(format!("{label} contains both stco and co64"))),
        (None, None) => return Err(invalid(format!("{label} is missing stco/co64"))),
    };
    let chunks = expand_chunks(&stsc, &chunk_offsets, &sample_sizes, &top.mdat_ranges, &label)?;

    let stss = match body_of(&stbl_children, b"stss") {
        Some(body) => Some(parse_stss(body, stts_samples, &label)?),
        None => None,
    };
    let ctts = match body_of(&stbl_children, b"ctts") {
        Some(body) => Some(parse_ctts(body, stts_samples, &label)?),
        None => None,
    };

    Ok(ParsedSegment {
        ftyp_box: top.ftyp_box,
        mvhd: mvhd.to_vec(),
        mvhd_timescale,
        tkhd: tkhd.to_vec(),
        mdhd: mdhd.to_vec(),
        mdhd_timescale,
        hdlr: hdlr.to_vec(),
        vmhd,
        dinf,
        elst,
        format,
        sample_count: stts_samples,
        stts,
        media_duration,
        stss,
        ctts,
        sample_sizes,
        chunks,
    })
}

fn validate_mvhd(mvhd: &[u8], label: &str) -> Result<u32, MediaError> {
    let version = *mvhd.first().ok_or_else(|| invalid(format!("{label} mvhd is empty")))?;
    let min_len = match version {
        0 => 100,
        1 => 112,
        other => return Err(invalid(format!("{label} unsupported mvhd version {other}"))),
    };
    if mvhd.len() < min_len {
        return Err(invalid(format!("{label} mvhd version {version} is truncated")));
    }
    let scale = timescale_of(mvhd).filter(|&s| s > 0).ok_or_else(|| invalid(format!("{label} mvhd timescale is 0")))?;
    Ok(scale)
}

fn validate_tkhd(tkhd: &[u8], label: &str) -> Result<(), MediaError> {
    let version = *tkhd.first().ok_or_else(|| invalid(format!("{label} tkhd is empty")))?;
    let min_len = match version {
        0 => 84,
        1 => 96,
        other => return Err(invalid(format!("{label} unsupported tkhd version {other}"))),
    };
    if tkhd.len() < min_len {
        return Err(invalid(format!("{label} tkhd version {version} is truncated")));
    }
    Ok(())
}

fn validate_mdhd(mdhd: &[u8], label: &str) -> Result<u32, MediaError> {
    let version = *mdhd.first().ok_or_else(|| invalid(format!("{label} mdhd is empty")))?;
    let min_len = match version {
        0 => 24,
        1 => 36,
        other => return Err(invalid(format!("{label} unsupported mdhd version {other}"))),
    };
    if mdhd.len() < min_len {
        return Err(invalid(format!("{label} mdhd version {version} is truncated")));
    }
    let scale = timescale_of(mdhd).filter(|&s| s > 0).ok_or_else(|| invalid(format!("{label} mdhd timescale is 0")))?;
    Ok(scale)
}

fn parse_video_stsd(stsd: &[u8], label: &str) -> Result<VideoFormat, MediaError> {
    if stsd.len() < 8 {
        return Err(invalid(format!("{label} stsd is truncated")));
    }
    let entry_count = be_u32(stsd, 4).ok_or_else(|| invalid(format!("{label} stsd entry count missing")))?;
    if entry_count != 1 {
        return Err(invalid(format!("{label} stsd must contain exactly 1 sample entry, found {entry_count}")));
    }
    let entries = boxes(&stsd[8..]);
    if entries.len() != 1 {
        return Err(invalid(format!("{label} stsd sample entry is malformed")));
    }
    let (codec, entry_body) = entries[0];
    if entry_body.len() < VISUAL_SAMPLE_ENTRY_HEADER_LEN {
        return Err(invalid(format!("{label} visual sample entry is truncated")));
    }
    let width = be_u16(entry_body, 24).ok_or_else(|| invalid(format!("{label} sample entry width missing")))?;
    let height = be_u16(entry_body, 26).ok_or_else(|| invalid(format!("{label} sample entry height missing")))?;
    let children = boxes(&entry_body[VISUAL_SAMPLE_ENTRY_HEADER_LEN..]);
    let params = match &codec {
        b"avc1" | b"avc3" => {
            let avcc = body_of(&children, b"avcC").ok_or_else(|| {
                invalid(format!("{label} {:?} entry is missing avcC", String::from_utf8_lossy(&codec)))
            })?;
            let (sps, pps) = parse_avcc(avcc, label)?;
            ParameterSets::Avc { sps, pps }
        }
        b"hvc1" | b"hev1" => {
            let hvcc = body_of(&children, b"hvcC").ok_or_else(|| {
                invalid(format!("{label} {:?} entry is missing hvcC", String::from_utf8_lossy(&codec)))
            })?;
            let arrays = parse_hvcc(hvcc, label)?;
            ParameterSets::Hevc { arrays }
        }
        _ => {
            return Err(invalid(format!(
                "{label} unsupported video codec {:?}; only H.264 and HEVC are supported",
                String::from_utf8_lossy(&codec)
            )));
        }
    };
    Ok(VideoFormat { codec, width, height, params, stsd_body: stsd.to_vec() })
}

fn parse_avcc(config: &[u8], label: &str) -> Result<AvcParamSets, MediaError> {
    if config.len() < 7 {
        return Err(invalid(format!("{label} avcC is truncated")));
    }
    let num_sps = usize::from(config[5] & 0x1f);
    let mut at = 6usize;
    let mut sps = Vec::with_capacity(num_sps);
    for _ in 0..num_sps {
        let len = usize::from(be_u16(config, at).ok_or_else(|| invalid(format!("{label} avcC SPS length missing")))?);
        at += 2;
        let end = at.checked_add(len).ok_or_else(|| invalid(format!("{label} avcC SPS length overflow")))?;
        sps.push(config.get(at..end).ok_or_else(|| invalid(format!("{label} avcC SPS is truncated")))?.to_vec());
        at = end;
    }
    let num_pps = usize::from(*config.get(at).ok_or_else(|| invalid(format!("{label} avcC PPS count missing")))?);
    at += 1;
    let mut pps = Vec::with_capacity(num_pps);
    for _ in 0..num_pps {
        let len = usize::from(be_u16(config, at).ok_or_else(|| invalid(format!("{label} avcC PPS length missing")))?);
        at += 2;
        let end = at.checked_add(len).ok_or_else(|| invalid(format!("{label} avcC PPS length overflow")))?;
        pps.push(config.get(at..end).ok_or_else(|| invalid(format!("{label} avcC PPS is truncated")))?.to_vec());
        at = end;
    }
    Ok((sps, pps))
}

fn parse_hvcc(config: &[u8], label: &str) -> Result<HevcParamArrays, MediaError> {
    if config.len() < 23 {
        return Err(invalid(format!("{label} hvcC is truncated")));
    }
    let num_arrays = usize::from(config[22]);
    let mut at = 23usize;
    let mut arrays = Vec::with_capacity(num_arrays);
    for _ in 0..num_arrays {
        let nal_type = *config.get(at).ok_or_else(|| invalid(format!("{label} hvcC array header missing")))? & 0x3f;
        let num_nalus =
            usize::from(be_u16(config, at + 1).ok_or_else(|| invalid(format!("{label} hvcC NAL count missing")))?);
        at += 3;
        let mut nalus = Vec::with_capacity(num_nalus);
        for _ in 0..num_nalus {
            let len =
                usize::from(be_u16(config, at).ok_or_else(|| invalid(format!("{label} hvcC NAL length missing")))?);
            at += 2;
            let end = at.checked_add(len).ok_or_else(|| invalid(format!("{label} hvcC NAL length overflow")))?;
            nalus.push(config.get(at..end).ok_or_else(|| invalid(format!("{label} hvcC NAL is truncated")))?.to_vec());
            at = end;
        }
        arrays.push((nal_type, nalus));
    }
    Ok(arrays)
}

fn parse_stts(body: &[u8], label: &str) -> Result<ParsedStts, MediaError> {
    let count = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} stts is truncated")))? as usize;
    let table_len =
        count.checked_mul(8).and_then(|n| n.checked_add(8)).ok_or_else(|| invalid(format!("{label} stts overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} stts table is truncated")));
    }
    let mut entries = Vec::with_capacity(count);
    let mut total_samples = 0u32;
    let mut total_duration = 0u64;
    for i in 0..count {
        let at = 8 + i * 8;
        let sample_count = be_u32(body, at).ok_or_else(|| invalid(format!("{label} stts entry truncated")))?;
        let sample_delta = be_u32(body, at + 4).ok_or_else(|| invalid(format!("{label} stts entry truncated")))?;
        if sample_delta == 0 {
            return Err(invalid(format!("{label} stts contains zero sample delta")));
        }
        total_samples = total_samples
            .checked_add(sample_count)
            .ok_or_else(|| invalid(format!("{label} stts sample count overflow")))?;
        total_duration = total_duration
            .checked_add(u64::from(sample_count) * u64::from(sample_delta))
            .ok_or_else(|| invalid(format!("{label} stts duration overflow")))?;
        entries.push((sample_count, sample_delta));
    }
    Ok((entries, total_samples, total_duration))
}

fn parse_stsz(body: &[u8], label: &str) -> Result<Vec<u32>, MediaError> {
    let uniform = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} stsz is truncated")))?;
    let count = be_u32(body, 8).ok_or_else(|| invalid(format!("{label} stsz is truncated")))? as usize;
    if uniform != 0 {
        return Ok(vec![uniform; count]);
    }
    let table_len = count
        .checked_mul(4)
        .and_then(|n| n.checked_add(12))
        .ok_or_else(|| invalid(format!("{label} stsz overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} stsz table is truncated")));
    }
    let mut sizes = Vec::with_capacity(count);
    for i in 0..count {
        sizes.push(be_u32(body, 12 + i * 4).ok_or_else(|| invalid(format!("{label} stsz entry truncated")))?);
    }
    Ok(sizes)
}

fn parse_stsc(body: &[u8], label: &str) -> Result<Vec<StscEntry>, MediaError> {
    let count = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} stsc is truncated")))? as usize;
    let table_len = count
        .checked_mul(12)
        .and_then(|n| n.checked_add(8))
        .ok_or_else(|| invalid(format!("{label} stsc overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} stsc table is truncated")));
    }
    if count == 0 {
        return Err(invalid(format!("{label} stsc is empty")));
    }
    let mut entries = Vec::with_capacity(count);
    let mut prev_first = 0u32;
    for i in 0..count {
        let at = 8 + i * 12;
        let first_chunk = be_u32(body, at).ok_or_else(|| invalid(format!("{label} stsc truncated")))?;
        let samples_per_chunk = be_u32(body, at + 4).ok_or_else(|| invalid(format!("{label} stsc truncated")))?;
        let sample_desc_index = be_u32(body, at + 8).ok_or_else(|| invalid(format!("{label} stsc truncated")))?;
        if first_chunk == 0 || first_chunk <= prev_first {
            return Err(invalid(format!("{label} stsc first_chunk values must be strictly increasing from 1")));
        }
        if samples_per_chunk == 0 {
            return Err(invalid(format!("{label} stsc contains zero samples_per_chunk")));
        }
        prev_first = first_chunk;
        entries.push(StscEntry { first_chunk, samples_per_chunk, sample_desc_index });
    }
    if entries[0].first_chunk != 1 {
        return Err(invalid(format!("{label} stsc first entry must start at chunk 1")));
    }
    Ok(entries)
}

fn parse_chunk_offsets(body: &[u8], width: usize, label: &str) -> Result<Vec<u64>, MediaError> {
    let count = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} chunk offset table is truncated")))? as usize;
    let table_len = count
        .checked_mul(width)
        .and_then(|n| n.checked_add(8))
        .ok_or_else(|| invalid(format!("{label} chunk offset overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} chunk offset table is truncated")));
    }
    let mut offsets = Vec::with_capacity(count);
    for i in 0..count {
        let at = 8 + i * width;
        let offset = if width == 4 {
            u64::from(be_u32(body, at).ok_or_else(|| invalid(format!("{label} stco truncated")))?)
        } else {
            be_u64(body, at).ok_or_else(|| invalid(format!("{label} co64 truncated")))?
        };
        offsets.push(offset);
    }
    Ok(offsets)
}

fn parse_stss(body: &[u8], total_samples: u32, label: &str) -> Result<Vec<u32>, MediaError> {
    let count = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} stss is truncated")))? as usize;
    let table_len =
        count.checked_mul(4).and_then(|n| n.checked_add(8)).ok_or_else(|| invalid(format!("{label} stss overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} stss table is truncated")));
    }
    let mut samples = Vec::with_capacity(count);
    for i in 0..count {
        let number = be_u32(body, 8 + i * 4).ok_or_else(|| invalid(format!("{label} stss entry truncated")))?;
        if number == 0 || number > total_samples {
            return Err(invalid(format!("{label} stss sample number {number} out of range 1..={total_samples}")));
        }
        samples.push(number);
    }
    Ok(samples)
}

fn parse_ctts(body: &[u8], total_samples: u32, label: &str) -> Result<CttsTable, MediaError> {
    let version = *body.first().ok_or_else(|| invalid(format!("{label} ctts is empty")))?;
    if version > 1 {
        return Err(invalid(format!("{label} unsupported ctts version {version}")));
    }
    let count = be_u32(body, 4).ok_or_else(|| invalid(format!("{label} ctts is truncated")))? as usize;
    let table_len =
        count.checked_mul(8).and_then(|n| n.checked_add(8)).ok_or_else(|| invalid(format!("{label} ctts overflow")))?;
    if body.len() < table_len {
        return Err(invalid(format!("{label} ctts table is truncated")));
    }
    let mut entries = Vec::with_capacity(count);
    let mut seen = 0u32;
    for i in 0..count {
        let at = 8 + i * 8;
        let sample_count = be_u32(body, at).ok_or_else(|| invalid(format!("{label} ctts truncated")))?;
        let offset = if version == 0 {
            i64::from(be_u32(body, at + 4).ok_or_else(|| invalid(format!("{label} ctts truncated")))?)
        } else {
            i64::from(be_i32(body, at + 4).ok_or_else(|| invalid(format!("{label} ctts truncated")))?)
        };
        seen = seen.checked_add(sample_count).ok_or_else(|| invalid(format!("{label} ctts sample count overflow")))?;
        entries.push((sample_count, offset));
    }
    if seen != total_samples {
        return Err(invalid(format!("{label} ctts covers {seen} samples, expected {total_samples}")));
    }
    Ok(CttsTable { version, entries })
}

fn expand_chunks(
    stsc: &[StscEntry],
    chunk_offsets: &[u64],
    sample_sizes: &[u32],
    mdat_ranges: &[(u64, u64)],
    label: &str,
) -> Result<Vec<ChunkSpan>, MediaError> {
    let mut chunks = Vec::with_capacity(chunk_offsets.len());
    let mut stsc_index = 0usize;
    let mut sample_cursor = 0usize;
    for (idx, &file_offset) in chunk_offsets.iter().enumerate() {
        let chunk_number = u32::try_from(idx + 1).map_err(|_| invalid(format!("{label} chunk count overflow")))?;
        while stsc_index + 1 < stsc.len() && stsc[stsc_index + 1].first_chunk <= chunk_number {
            stsc_index += 1;
        }
        let rule = stsc[stsc_index];
        let next_cursor = sample_cursor
            .checked_add(rule.samples_per_chunk as usize)
            .ok_or_else(|| invalid(format!("{label} chunk sample cursor overflow")))?;
        if next_cursor > sample_sizes.len() {
            return Err(invalid(format!("{label} stsc/stco references more samples than stsz contains")));
        }
        let byte_len = sample_sizes[sample_cursor..next_cursor]
            .iter()
            .try_fold(0u64, |acc, &sz| acc.checked_add(u64::from(sz)))
            .ok_or_else(|| invalid(format!("{label} chunk byte length overflow")))?;
        let end = file_offset.checked_add(byte_len).ok_or_else(|| invalid(format!("{label} chunk offset overflow")))?;
        if !mdat_ranges.iter().any(|&(start, stop)| file_offset >= start && end <= stop) {
            return Err(invalid(format!("{label} chunk {chunk_number} range {file_offset}..{end} is outside mdat")));
        }
        chunks.push(ChunkSpan {
            file_offset,
            byte_len,
            samples_per_chunk: rule.samples_per_chunk,
            sample_desc_index: rule.sample_desc_index,
        });
        sample_cursor = next_cursor;
    }
    if sample_cursor != sample_sizes.len() {
        return Err(invalid(format!(
            "{label} chunk tables cover {sample_cursor} samples, expected {}",
            sample_sizes.len()
        )));
    }
    Ok(chunks)
}

fn validate_compatible(segments: &[ParsedSegment]) -> Result<(), MediaError> {
    let first = &segments[0];
    for (index, seg) in segments.iter().enumerate().skip(1) {
        let label = format!("segment {}", index + 1);
        if seg.mvhd_timescale != first.mvhd_timescale {
            return Err(invalid(format!(
                "{label} movie timescale {} differs from segment 1 timescale {}",
                seg.mvhd_timescale, first.mvhd_timescale
            )));
        }
        if seg.mdhd_timescale != first.mdhd_timescale {
            return Err(invalid(format!(
                "{label} video timescale {} differs from segment 1 timescale {}",
                seg.mdhd_timescale, first.mdhd_timescale
            )));
        }
        if seg.format.codec != first.format.codec {
            return Err(invalid(format!(
                "{label} codec {:?} differs from segment 1 codec {:?}",
                String::from_utf8_lossy(&seg.format.codec),
                String::from_utf8_lossy(&first.format.codec)
            )));
        }
        if seg.format.width != first.format.width || seg.format.height != first.format.height {
            return Err(invalid(format!(
                "{label} dimensions {}x{} differ from segment 1 dimensions {}x{}",
                seg.format.width, seg.format.height, first.format.width, first.format.height
            )));
        }
        match (&first.format.params, &seg.format.params) {
            (ParameterSets::Avc { sps: sps_a, pps: pps_a }, ParameterSets::Avc { sps: sps_b, pps: pps_b }) => {
                if sps_a != sps_b {
                    return Err(invalid(format!("{label} H.264 SPS differs from segment 1")));
                }
                if pps_a != pps_b {
                    return Err(invalid(format!("{label} H.264 PPS differs from segment 1")));
                }
            }
            (ParameterSets::Hevc { arrays: a }, ParameterSets::Hevc { arrays: b }) => {
                if a != b {
                    return Err(invalid(format!("{label} HEVC parameter sets differ from segment 1")));
                }
            }
            _ => return Err(invalid(format!("{label} codec parameter sets do not match segment 1"))),
        }
    }
    Ok(())
}

fn push_stts(out: &mut Vec<(u32, u32)>, count: u32, delta: u32) -> Result<(), MediaError> {
    if count == 0 {
        return Ok(());
    }
    if let Some(last) = out.last_mut()
        && last.1 == delta
        && let Some(merged) = last.0.checked_add(count)
    {
        last.0 = merged;
        return Ok(());
    }
    out.push((count, delta));
    Ok(())
}

fn push_ctts(out: &mut Vec<(u32, i64)>, count: u32, offset: i64) {
    if count == 0 {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.1 == offset
        && let Some(merged) = last.0.checked_add(count)
    {
        last.0 = merged;
        return;
    }
    out.push((count, offset));
}

fn merge_segments(segments: &[ParsedSegment]) -> Result<MergedTables, MediaError> {
    let any_stss = segments.iter().any(|s| s.stss.is_some());
    let any_ctts = segments.iter().any(|s| s.ctts.is_some());
    let ctts_version = segments.iter().filter_map(|s| s.ctts.as_ref().map(|c| c.version)).max().unwrap_or(0);

    let mut stts = Vec::new();
    let mut ctts_entries = Vec::new();
    let mut stss = Vec::new();
    let mut stsc = Vec::new();
    let mut sample_sizes = Vec::new();
    let mut chunk_rel_offsets = Vec::new();
    let mut media_duration = 0u64;
    let mut sample_base = 0u32;
    let mut chunk_number = 0u32;
    let mut rel_offset = 0u64;
    let mut max_rel_offset = 0u64;
    let mut prev_rule: Option<(u32, u32)> = None;

    for seg in segments {
        for &(count, delta) in &seg.stts {
            push_stts(&mut stts, count, delta)?;
        }
        media_duration = media_duration
            .checked_add(seg.media_duration)
            .ok_or_else(|| invalid("combined media duration overflow"))?;

        if any_ctts {
            match &seg.ctts {
                Some(table) => {
                    for &(count, offset) in &table.entries {
                        push_ctts(&mut ctts_entries, count, offset);
                    }
                }
                None => push_ctts(&mut ctts_entries, seg.sample_count, 0),
            }
        }

        if any_stss {
            match &seg.stss {
                Some(sync) => {
                    for &sample in sync {
                        let shifted =
                            sample_base.checked_add(sample).ok_or_else(|| invalid("combined sample index overflow"))?;
                        stss.push(shifted);
                    }
                }
                None => {
                    for local in 1..=seg.sample_count {
                        let shifted =
                            sample_base.checked_add(local).ok_or_else(|| invalid("combined sample index overflow"))?;
                        stss.push(shifted);
                    }
                }
            }
        }

        sample_sizes.extend_from_slice(&seg.sample_sizes);

        for chunk in &seg.chunks {
            chunk_number = chunk_number.checked_add(1).ok_or_else(|| invalid("combined chunk count overflow"))?;
            let rule = (chunk.samples_per_chunk, chunk.sample_desc_index);
            if prev_rule != Some(rule) {
                stsc.push(StscEntry {
                    first_chunk: chunk_number,
                    samples_per_chunk: chunk.samples_per_chunk,
                    sample_desc_index: chunk.sample_desc_index,
                });
                prev_rule = Some(rule);
            }
            chunk_rel_offsets.push(rel_offset);
            max_rel_offset = rel_offset;
            rel_offset =
                rel_offset.checked_add(chunk.byte_len).ok_or_else(|| invalid("combined mdat size overflow"))?;
        }

        sample_base =
            sample_base.checked_add(seg.sample_count).ok_or_else(|| invalid("combined sample count overflow"))?;
    }

    let first = &segments[0];
    let movie_duration = scale_duration(media_duration, first.mdhd_timescale, first.mvhd_timescale)?;
    Ok(MergedTables {
        stts,
        ctts: any_ctts.then_some(CttsTable { version: ctts_version, entries: ctts_entries }),
        stss: any_stss.then_some(stss),
        stsc,
        sample_sizes,
        chunk_rel_offsets,
        media_duration,
        movie_duration,
        total_mdat_payload: rel_offset,
        max_rel_offset,
    })
}

fn scale_duration(media_duration: u64, media_timescale: u32, movie_timescale: u32) -> Result<u64, MediaError> {
    if media_timescale == movie_timescale {
        return Ok(media_duration);
    }
    let den = u128::from(media_timescale);
    let num = u128::from(media_duration) * u128::from(movie_timescale);
    let scaled = (num + den / 2) / den;
    u64::try_from(scaled).map_err(|_| invalid("scaled movie duration overflow"))
}

fn build_faststart_moov(
    template: &ParsedSegment,
    merged: &MergedTables,
    ftyp_len: u64,
    mdat_header_len: u64,
) -> Result<(Vec<u8>, bool), MediaError> {
    let mut use_co64 = ftyp_len
        .checked_add(mdat_header_len)
        .and_then(|n| n.checked_add(merged.max_rel_offset))
        .is_none_or(|n| n > u64::from(u32::MAX));
    let zeros = vec![0u64; merged.chunk_rel_offsets.len()];
    let mut moov = build_moov(template, merged, use_co64, &zeros)?;
    let mut data_start = ftyp_len
        .checked_add(moov.len() as u64)
        .and_then(|n| n.checked_add(mdat_header_len))
        .ok_or_else(|| invalid("output file offset overflow"))?;
    if !use_co64 && data_start.checked_add(merged.max_rel_offset).is_none_or(|n| n > u64::from(u32::MAX)) {
        use_co64 = true;
        moov = build_moov(template, merged, true, &zeros)?;
        data_start = ftyp_len
            .checked_add(moov.len() as u64)
            .and_then(|n| n.checked_add(mdat_header_len))
            .ok_or_else(|| invalid("output file offset overflow"))?;
    }
    let expected_len = moov.len();
    let abs_offsets = merged
        .chunk_rel_offsets
        .iter()
        .map(|&rel| data_start.checked_add(rel).ok_or_else(|| invalid("chunk offset overflow")))
        .collect::<Result<Vec<_>, _>>()?;
    let final_moov = build_moov(template, merged, use_co64, &abs_offsets)?;
    if final_moov.len() != expected_len {
        return Err(invalid("moov size changed during chunk offset patching"));
    }
    Ok((final_moov, use_co64))
}

fn build_moov(
    template: &ParsedSegment,
    merged: &MergedTables,
    use_co64: bool,
    chunk_offsets: &[u64],
) -> Result<Vec<u8>, MediaError> {
    let mut stbl = Vec::new();
    write_box(&mut stbl, b"stsd", &template.format.stsd_body)?;
    write_box(&mut stbl, b"stts", &build_stts(&merged.stts)?)?;
    if let Some(stss) = &merged.stss {
        write_box(&mut stbl, b"stss", &build_stss(stss)?)?;
    }
    if let Some(ctts) = &merged.ctts {
        write_box(&mut stbl, b"ctts", &build_ctts(ctts.version, &ctts.entries)?)?;
    }
    write_box(&mut stbl, b"stsc", &build_stsc(&merged.stsc)?)?;
    write_box(&mut stbl, b"stsz", &build_stsz(&merged.sample_sizes)?)?;
    let (offset_kind, offset_body) = build_chunk_offsets(use_co64, chunk_offsets)?;
    write_box(&mut stbl, &offset_kind, &offset_body)?;

    let mut minf = Vec::new();
    if let Some(vmhd) = &template.vmhd {
        write_box(&mut minf, b"vmhd", vmhd)?;
    }
    if let Some(dinf) = &template.dinf {
        write_box(&mut minf, b"dinf", dinf)?;
    }
    write_box(&mut minf, b"stbl", &stbl)?;

    let mut mdia = Vec::new();
    write_box(&mut mdia, b"mdhd", &build_mdhd(&template.mdhd, merged.media_duration)?)?;
    write_box(&mut mdia, b"hdlr", &template.hdlr)?;
    write_box(&mut mdia, b"minf", &minf)?;

    let mut trak = Vec::new();
    write_box(&mut trak, b"tkhd", &build_tkhd(&template.tkhd, merged.movie_duration)?)?;
    if let Some(elst) = &template.elst
        && let Some(updated) = build_elst(elst, merged.movie_duration)
    {
        let mut edts = Vec::new();
        write_box(&mut edts, b"elst", &updated)?;
        write_box(&mut trak, b"edts", &edts)?;
    }
    write_box(&mut trak, b"mdia", &mdia)?;

    let mut moov_body = Vec::new();
    write_box(&mut moov_body, b"mvhd", &build_mvhd(&template.mvhd, merged.movie_duration)?)?;
    write_box(&mut moov_body, b"trak", &trak)?;

    let mut moov = Vec::new();
    write_box(&mut moov, b"moov", &moov_body)?;
    Ok(moov)
}

fn build_mvhd(original: &[u8], duration: u64) -> Result<Vec<u8>, MediaError> {
    let version = original[0];
    if version == 1 {
        let mut out = original.to_vec();
        out[24..32].copy_from_slice(&duration.to_be_bytes());
        return Ok(out);
    }
    if let Ok(dur32) = u32::try_from(duration) {
        let mut out = original.to_vec();
        out[16..20].copy_from_slice(&dur32.to_be_bytes());
        return Ok(out);
    }
    let mut out = Vec::with_capacity(original.len() + 12);
    out.extend_from_slice(&[1, original[1], original[2], original[3]]);
    out.extend_from_slice(&u64::from(be_u32(original, 4).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&u64::from(be_u32(original, 8).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&original[12..16]);
    out.extend_from_slice(&duration.to_be_bytes());
    out.extend_from_slice(&original[20..]);
    Ok(out)
}

fn build_tkhd(original: &[u8], duration: u64) -> Result<Vec<u8>, MediaError> {
    let version = original[0];
    if version == 1 {
        let mut out = original.to_vec();
        out[28..36].copy_from_slice(&duration.to_be_bytes());
        return Ok(out);
    }
    if let Ok(dur32) = u32::try_from(duration) {
        let mut out = original.to_vec();
        out[20..24].copy_from_slice(&dur32.to_be_bytes());
        return Ok(out);
    }
    let mut out = Vec::with_capacity(original.len() + 12);
    out.extend_from_slice(&[1, original[1], original[2], original[3]]);
    out.extend_from_slice(&u64::from(be_u32(original, 4).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&u64::from(be_u32(original, 8).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&original[12..20]);
    out.extend_from_slice(&duration.to_be_bytes());
    out.extend_from_slice(&original[24..]);
    Ok(out)
}

fn build_mdhd(original: &[u8], duration: u64) -> Result<Vec<u8>, MediaError> {
    let version = original[0];
    if version == 1 {
        let mut out = original.to_vec();
        out[24..32].copy_from_slice(&duration.to_be_bytes());
        return Ok(out);
    }
    if let Ok(dur32) = u32::try_from(duration) {
        let mut out = original.to_vec();
        out[16..20].copy_from_slice(&dur32.to_be_bytes());
        return Ok(out);
    }
    let mut out = Vec::with_capacity(original.len() + 12);
    out.extend_from_slice(&[1, original[1], original[2], original[3]]);
    out.extend_from_slice(&u64::from(be_u32(original, 4).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&u64::from(be_u32(original, 8).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&original[12..16]);
    out.extend_from_slice(&duration.to_be_bytes());
    out.extend_from_slice(&original[20..]);
    Ok(out)
}

fn build_elst(original: &[u8], movie_duration: u64) -> Option<Vec<u8>> {
    let version = *original.first()?;
    let count = be_u32(original, 4)?;
    if count != 1 {
        return None;
    }
    let (media_time, rate_bytes) = match version {
        1 => {
            if original.len() < 28 {
                return None;
            }
            (be_u64(original, 16)? as i64, &original[24..28])
        }
        0 => {
            if original.len() < 20 {
                return None;
            }
            (i64::from(be_i32(original, 12)?), &original[16..20])
        }
        _ => return None,
    };
    if media_time < 0 {
        return None;
    }
    if version == 0
        && let Ok(dur32) = u32::try_from(movie_duration)
    {
        let mut out = original.to_vec();
        out[8..12].copy_from_slice(&dur32.to_be_bytes());
        return Some(out);
    }
    let mut out = Vec::with_capacity(28);
    out.extend_from_slice(&[1, original[1], original[2], original[3]]);
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&movie_duration.to_be_bytes());
    out.extend_from_slice(&media_time.to_be_bytes());
    out.extend_from_slice(rate_bytes);
    Some(out)
}

fn build_stts(entries: &[(u32, u32)]) -> Result<Vec<u8>, MediaError> {
    let count = u32::try_from(entries.len()).map_err(|_| invalid("stts entry count overflow"))?;
    let mut out = Vec::with_capacity(8 + entries.len() * 8);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for &(sample_count, sample_delta) in entries {
        out.extend_from_slice(&sample_count.to_be_bytes());
        out.extend_from_slice(&sample_delta.to_be_bytes());
    }
    Ok(out)
}

fn build_stss(samples: &[u32]) -> Result<Vec<u8>, MediaError> {
    let count = u32::try_from(samples.len()).map_err(|_| invalid("stss entry count overflow"))?;
    let mut out = Vec::with_capacity(8 + samples.len() * 4);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for &sample in samples {
        out.extend_from_slice(&sample.to_be_bytes());
    }
    Ok(out)
}

fn build_ctts(version: u8, entries: &[(u32, i64)]) -> Result<Vec<u8>, MediaError> {
    let count = u32::try_from(entries.len()).map_err(|_| invalid("ctts entry count overflow"))?;
    let mut out = Vec::with_capacity(8 + entries.len() * 8);
    out.extend_from_slice(&[version, 0, 0, 0]);
    out.extend_from_slice(&count.to_be_bytes());
    for &(sample_count, offset) in entries {
        out.extend_from_slice(&sample_count.to_be_bytes());
        if version == 0 {
            let value = u32::try_from(offset).map_err(|_| invalid("ctts v0 offset out of range"))?;
            out.extend_from_slice(&value.to_be_bytes());
        } else {
            let value = i32::try_from(offset).map_err(|_| invalid("ctts v1 offset out of range"))?;
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
    Ok(out)
}

fn build_stsc(entries: &[StscEntry]) -> Result<Vec<u8>, MediaError> {
    let count = u32::try_from(entries.len()).map_err(|_| invalid("stsc entry count overflow"))?;
    let mut out = Vec::with_capacity(8 + entries.len() * 12);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for entry in entries {
        out.extend_from_slice(&entry.first_chunk.to_be_bytes());
        out.extend_from_slice(&entry.samples_per_chunk.to_be_bytes());
        out.extend_from_slice(&entry.sample_desc_index.to_be_bytes());
    }
    Ok(out)
}

fn build_stsz(sizes: &[u32]) -> Result<Vec<u8>, MediaError> {
    let count = u32::try_from(sizes.len()).map_err(|_| invalid("stsz sample count overflow"))?;
    if let Some(&first) = sizes.first()
        && first != 0
        && sizes.iter().all(|&s| s == first)
    {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&first.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        return Ok(out);
    }
    let mut out = Vec::with_capacity(12 + sizes.len() * 4);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for &size in sizes {
        out.extend_from_slice(&size.to_be_bytes());
    }
    Ok(out)
}

fn build_chunk_offsets(use_co64: bool, offsets: &[u64]) -> Result<([u8; 4], Vec<u8>), MediaError> {
    let count = u32::try_from(offsets.len()).map_err(|_| invalid("chunk offset count overflow"))?;
    let width = if use_co64 { 8 } else { 4 };
    let mut out = Vec::with_capacity(8 + offsets.len() * width);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for &offset in offsets {
        if use_co64 {
            out.extend_from_slice(&offset.to_be_bytes());
        } else {
            let value = u32::try_from(offset).map_err(|_| invalid("stco offset exceeds u32"))?;
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
    Ok((if use_co64 { *b"co64" } else { *b"stco" }, out))
}

fn write_box(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) -> Result<(), MediaError> {
    let total = u64::try_from(body.len())
        .ok()
        .and_then(|len| len.checked_add(8))
        .ok_or_else(|| invalid("MP4 box size overflow"))?;
    if let Ok(size) = u32::try_from(total) {
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(kind);
    } else {
        let extended = total.checked_add(8).ok_or_else(|| invalid("MP4 extended box size overflow"))?;
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(&extended.to_be_bytes());
    }
    out.extend_from_slice(body);
    Ok(())
}

fn write_spliced_file<P: AsRef<Path>>(
    segments: &[P],
    parsed: &[ParsedSegment],
    ftyp: &[u8],
    moov: &[u8],
    total_mdat_payload: u64,
    output: &Path,
) -> Result<(), MediaError> {
    let mut beside = output.as_os_str().to_owned();
    beside.push(format!(".{}.splicing", std::process::id()));
    let mut out =
        File::create_new(&beside).map_err(|err| MediaError::io(format!("create {}", output.display()), err))?;
    let result = (|| -> io::Result<()> {
        out.write_all(ftyp)?;
        out.write_all(moov)?;
        if let Some(size) = total_mdat_payload.checked_add(8).and_then(|n| u32::try_from(n).ok()) {
            out.write_all(&size.to_be_bytes())?;
            out.write_all(b"mdat")?;
        } else {
            let extended = total_mdat_payload + 16;
            out.write_all(&1u32.to_be_bytes())?;
            out.write_all(b"mdat")?;
            out.write_all(&extended.to_be_bytes())?;
        }
        let mut buf = vec![0u8; COPY_BUF_LEN];
        for (path, seg) in segments.iter().zip(parsed.iter()) {
            let mut input = File::open(path.as_ref())?;
            copy_chunks(&mut input, &mut out, &seg.chunks, &mut buf)?;
        }
        out.flush()?;
        Ok(())
    })();
    drop(out);
    let done = result.and_then(|()| fs::rename(&beside, output));
    if done.is_err() {
        let _ = fs::remove_file(&beside);
    }
    done.map_err(|err| MediaError::io(format!("write spliced MP4 {}", output.display()), err))
}

fn copy_chunks(input: &mut File, out: &mut File, chunks: &[ChunkSpan], buf: &mut [u8]) -> io::Result<()> {
    let mut run: Option<(u64, u64)> = None;
    for chunk in chunks {
        match run {
            Some((start, len)) if start + len == chunk.file_offset => {
                run = Some((start, len + chunk.byte_len));
            }
            Some((start, len)) => {
                copy_range(input, out, start, len, buf)?;
                run = Some((chunk.file_offset, chunk.byte_len));
            }
            None => {
                run = Some((chunk.file_offset, chunk.byte_len));
            }
        }
    }
    if let Some((start, len)) = run {
        copy_range(input, out, start, len, buf)?;
    }
    Ok(())
}

fn copy_range(input: &mut File, out: &mut File, start: u64, mut remaining: u64, buf: &mut [u8]) -> io::Result<()> {
    input.seek(SeekFrom::Start(start))?;
    while remaining > 0 {
        let want = (remaining.min(buf.len() as u64)) as usize;
        let read = input.read(&mut buf[..want])?;
        if read == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated segment mdat"));
        }
        out.write_all(&buf[..read])?;
        remaining -= read as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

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

    fn make_mvhd_v0(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 100];
        body[12..16].copy_from_slice(&timescale.to_be_bytes());
        body[16..20].copy_from_slice(&duration.to_be_bytes());
        body
    }

    fn make_tkhd_v0(track_id: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 84];
        body[12..16].copy_from_slice(&track_id.to_be_bytes());
        body[20..24].copy_from_slice(&duration.to_be_bytes());
        body
    }

    fn make_mdhd_v0(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 24];
        body[12..16].copy_from_slice(&timescale.to_be_bytes());
        body[16..20].copy_from_slice(&duration.to_be_bytes());
        body
    }

    fn make_hdlr(handler: &[u8; 4]) -> Vec<u8> {
        let mut body = vec![0u8; 24];
        body[8..12].copy_from_slice(handler);
        body
    }

    fn make_avcc(sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let mut out = vec![1, 100, 0, 31, 0xff, 0xe1];
        out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        out.extend_from_slice(sps);
        out.push(1);
        out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        out.extend_from_slice(pps);
        out
    }

    fn make_hvcc(vps: &[u8], sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 23];
        out[0] = 1;
        out[22] = 3;
        for (nal_type, nal) in [(32u8, vps), (33u8, sps), (34u8, pps)] {
            out.push(nal_type);
            out.extend_from_slice(&1u16.to_be_bytes());
            out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
            out.extend_from_slice(nal);
        }
        out
    }

    fn make_video_stsd(codec: &[u8; 4], width: u16, height: u16, config_kind: &[u8; 4], config: &[u8]) -> Vec<u8> {
        let mut entry = vec![0u8; VISUAL_SAMPLE_ENTRY_HEADER_LEN];
        entry[24..26].copy_from_slice(&width.to_be_bytes());
        entry[26..28].copy_from_slice(&height.to_be_bytes());
        entry.extend_from_slice(&boxed(config_kind, config));
        let mut body = vec![0, 0, 0, 0, 0, 0, 0, 1];
        body.extend_from_slice(&boxed(codec, &entry));
        body
    }

    struct SegmentSpec<'a> {
        mvhd_timescale: u32,
        mdhd_timescale: u32,
        codec: [u8; 4],
        width: u16,
        height: u16,
        config_kind: [u8; 4],
        config: Vec<u8>,
        samples: &'a [&'a [u8]],
        stts: &'a [(u32, u32)],
        stss: Option<&'a [u32]>,
        ctts: Option<(u8, &'a [(u32, i64)])>,
        stsc: &'a [(u32, u32, u32)],
        use_co64: bool,
        elst: Option<Vec<u8>>,
        extra_trak: Option<Vec<u8>>,
        extra_moov_box: Option<Vec<u8>>,
    }

    fn build_segment_bytes(spec: &SegmentSpec<'_>) -> Vec<u8> {
        let ftyp = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41");
        let mut mdat_payload = Vec::new();
        let mut chunk_rel = Vec::new();
        let mut cursor = 0usize;
        let mut chunk_idx = 1u32;
        let mut stsc_idx = 0usize;
        while cursor < spec.samples.len() {
            while stsc_idx + 1 < spec.stsc.len() && spec.stsc[stsc_idx + 1].0 <= chunk_idx {
                stsc_idx += 1;
            }
            let per_chunk = spec.stsc[stsc_idx].1 as usize;
            chunk_rel.push(mdat_payload.len() as u64);
            for sample in &spec.samples[cursor..cursor + per_chunk] {
                mdat_payload.extend_from_slice(sample);
            }
            cursor += per_chunk;
            chunk_idx += 1;
        }
        let mdat_data_start = (ftyp.len() + 8) as u64;
        let mdat = boxed(b"mdat", &mdat_payload);

        let sizes: Vec<u32> = spec.samples.iter().map(|s| s.len() as u32).collect();
        let offsets: Vec<u64> = chunk_rel.into_iter().map(|rel| mdat_data_start + rel).collect();
        let media_duration: u64 = spec.stts.iter().map(|&(c, d)| u64::from(c) * u64::from(d)).sum();
        let movie_duration = scale_duration(media_duration, spec.mdhd_timescale, spec.mvhd_timescale).unwrap();

        let stsc_entries: Vec<StscEntry> = spec
            .stsc
            .iter()
            .map(|&(first_chunk, samples_per_chunk, sample_desc_index)| StscEntry {
                first_chunk,
                samples_per_chunk,
                sample_desc_index,
            })
            .collect();

        let mut stbl = Vec::new();
        stbl.extend_from_slice(&boxed(
            b"stsd",
            &make_video_stsd(&spec.codec, spec.width, spec.height, &spec.config_kind, &spec.config),
        ));
        stbl.extend_from_slice(&boxed(b"stts", &build_stts(spec.stts).unwrap()));
        if let Some(stss) = spec.stss {
            stbl.extend_from_slice(&boxed(b"stss", &build_stss(stss).unwrap()));
        }
        if let Some((ver, entries)) = spec.ctts {
            stbl.extend_from_slice(&boxed(b"ctts", &build_ctts(ver, entries).unwrap()));
        }
        stbl.extend_from_slice(&boxed(b"stsc", &build_stsc(&stsc_entries).unwrap()));
        stbl.extend_from_slice(&boxed(b"stsz", &build_stsz(&sizes).unwrap()));
        let (off_kind, off_body) = build_chunk_offsets(spec.use_co64, &offsets).unwrap();
        stbl.extend_from_slice(&boxed(&off_kind, &off_body));

        let minf = [boxed(b"vmhd", &[0u8; 12]), boxed(b"stbl", &stbl)].concat();
        let mdia = [
            boxed(b"mdhd", &make_mdhd_v0(spec.mdhd_timescale, media_duration as u32)),
            boxed(b"hdlr", &make_hdlr(b"vide")),
            boxed(b"minf", &minf),
        ]
        .concat();
        let mut trak_body = boxed(b"tkhd", &make_tkhd_v0(1, movie_duration as u32));
        if let Some(elst) = &spec.elst {
            trak_body.extend_from_slice(&boxed(b"edts", &boxed(b"elst", elst)));
        }
        trak_body.extend_from_slice(&boxed(b"mdia", &mdia));

        let mut moov_body = boxed(b"mvhd", &make_mvhd_v0(spec.mvhd_timescale, movie_duration as u32));
        moov_body.extend_from_slice(&boxed(b"trak", &trak_body));
        if let Some(extra) = &spec.extra_trak {
            moov_body.extend_from_slice(extra);
        }
        if let Some(extra) = &spec.extra_moov_box {
            moov_body.extend_from_slice(extra);
        }
        [ftyp, mdat, boxed(b"moov", &moov_body)].concat()
    }

    fn read_samples_from_file(path: &Path, seg: &ParsedSegment) -> Vec<Vec<u8>> {
        let mut file = File::open(path).unwrap();
        let mut out = Vec::with_capacity(seg.sample_sizes.len());
        let mut sample_idx = 0usize;
        for chunk in &seg.chunks {
            let mut at = chunk.file_offset;
            for _ in 0..chunk.samples_per_chunk {
                let len = seg.sample_sizes[sample_idx] as usize;
                let mut buf = vec![0u8; len];
                file.seek(SeekFrom::Start(at)).unwrap();
                file.read_exact(&mut buf).unwrap();
                out.push(buf);
                at += len as u64;
                sample_idx += 1;
            }
        }
        out
    }

    fn default_avcc() -> Vec<u8> {
        make_avcc(&[0x67, 0x64, 0x00, 0x1f], &[0x68, 0xee, 0x3c, 0x80])
    }

    fn default_hvcc() -> Vec<u8> {
        make_hvcc(&[0x40, 0x01, 0x0c], &[0x42, 0x01, 0x01], &[0x44, 0x01, 0xc1])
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
        let mdia_len = u32::from_be_bytes(trak[..4].try_into().unwrap()) as usize;
        trak.drain(mdia_len..);
        let edit = audio_trak_edit(&trak).unwrap();
        assert_eq!(edit.media_time, None);
        assert_eq!(edit.timescale, 48_000);
    }

    #[test]
    fn an_empty_first_edit_is_skipped() {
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

    #[test]
    fn splices_h264_segments_with_stts_stss_ctts_stsc_stsz_stco_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let seg1_path = dir.path().join("seg1.mp4");
        let seg2_path = dir.path().join("seg2.mp4");
        let out_path = dir.path().join("out.mp4");

        let s1: &[&[u8]] = &[b"s1f0-idr", b"s1f1-b", b"s1f2-p"];
        let s2: &[&[u8]] = &[b"s2f0-idr-long", b"s2f1-p", b"s2f2-b", b"s2f3-p"];

        let bytes1 = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: s1,
            stts: &[(3, 1000)],
            stss: Some(&[1]),
            ctts: Some((1, &[(1, 1000), (1, -1000), (1, 0)])),
            stsc: &[(1, 2, 1), (2, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        let bytes2 = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: s2,
            stts: &[(4, 1000)],
            stss: Some(&[1, 3]),
            ctts: Some((1, &[(1, 0), (1, 1000), (1, -1000), (1, 0)])),
            stsc: &[(1, 2, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&seg1_path, bytes1).unwrap();
        fs::write(&seg2_path, bytes2).unwrap();

        splice_mp4(&[&seg1_path, &seg2_path], &out_path).unwrap();

        let out_bytes = fs::read(&out_path).unwrap();
        let top_kinds: Vec<[u8; 4]> = boxes(&out_bytes).into_iter().map(|(k, _)| k).collect();
        assert_eq!(top_kinds, vec![*b"ftyp", *b"moov", *b"mdat"]);

        let parsed = parse_segment(&out_path, 0).unwrap();
        assert_eq!(parsed.sample_count, 7);
        assert_eq!(parsed.stts, vec![(7, 1000)]);
        assert_eq!(parsed.media_duration, 7000);
        assert_eq!(be_u32(&parsed.mdhd, 16), Some(7000));
        assert_eq!(be_u32(&parsed.mvhd, 16), Some(233));
        assert_eq!(be_u32(&parsed.tkhd, 20), Some(233));
        assert_eq!(parsed.stss, Some(vec![1, 4, 6]));
        assert_eq!(parsed.ctts.as_ref().unwrap().version, 1);
        assert_eq!(
            parsed.ctts.as_ref().unwrap().entries,
            vec![(1, 1000), (1, -1000), (2, 0), (1, 1000), (1, -1000), (1, 0)]
        );
        let recovered = read_samples_from_file(&out_path, &parsed);
        let expected: Vec<Vec<u8>> = s1.iter().chain(s2.iter()).map(|s| s.to_vec()).collect();
        assert_eq!(recovered, expected);
    }

    #[test]
    fn splices_hevc_segments_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let seg1_path = dir.path().join("h1.mp4");
        let seg2_path = dir.path().join("h2.mp4");
        let out_path = dir.path().join("h_out.mp4");

        let s1: &[&[u8]] = &[b"hevc-1", b"hevc-2"];
        let s2: &[&[u8]] = &[b"hevc-3", b"hevc-4"];
        let make = |samples: &[&[u8]], use_co64: bool| {
            build_segment_bytes(&SegmentSpec {
                mvhd_timescale: 60_000,
                mdhd_timescale: 60_000,
                codec: *b"hvc1",
                width: 1920,
                height: 1080,
                config_kind: *b"hvcC",
                config: default_hvcc(),
                samples,
                stts: &[(2, 1000)],
                stss: None,
                ctts: None,
                stsc: &[(1, 1, 1)],
                use_co64,
                elst: None,
                extra_trak: None,
                extra_moov_box: None,
            })
        };
        fs::write(&seg1_path, make(s1, false)).unwrap();
        fs::write(&seg2_path, make(s2, true)).unwrap();

        splice_mp4(&[&seg1_path, &seg2_path], &out_path).unwrap();

        let parsed = parse_segment(&out_path, 0).unwrap();
        assert_eq!(parsed.format.codec, *b"hvc1");
        assert_eq!(parsed.media_duration, 4000);
        assert_eq!(parsed.stss, None);
        assert!(parsed.ctts.is_none());
        assert_eq!(
            read_samples_from_file(&out_path, &parsed),
            vec![b"hevc-1".to_vec(), b"hevc-2".to_vec(), b"hevc-3".to_vec(), b"hevc-4".to_vec()]
        );
    }

    #[test]
    fn merges_optional_ctts_and_stss_when_only_one_segment_has_them() {
        let dir = tempfile::tempdir().unwrap();
        let seg1_path = dir.path().join("a.mp4");
        let seg2_path = dir.path().join("b.mp4");
        let out_path = dir.path().join("ab.mp4");

        let s1: &[&[u8]] = &[b"aa", b"bb"];
        let s2: &[&[u8]] = &[b"cc", b"dd"];
        fs::write(
            &seg1_path,
            build_segment_bytes(&SegmentSpec {
                mvhd_timescale: 30_000,
                mdhd_timescale: 30_000,
                codec: *b"avc1",
                width: 640,
                height: 360,
                config_kind: *b"avcC",
                config: default_avcc(),
                samples: s1,
                stts: &[(2, 1000)],
                stss: None,
                ctts: None,
                stsc: &[(1, 2, 1)],
                use_co64: false,
                elst: None,
                extra_trak: None,
                extra_moov_box: None,
            }),
        )
        .unwrap();
        fs::write(
            &seg2_path,
            build_segment_bytes(&SegmentSpec {
                mvhd_timescale: 30_000,
                mdhd_timescale: 30_000,
                codec: *b"avc1",
                width: 640,
                height: 360,
                config_kind: *b"avcC",
                config: default_avcc(),
                samples: s2,
                stts: &[(2, 1000)],
                stss: Some(&[1]),
                ctts: Some((0, &[(1, 1000), (1, 0)])),
                stsc: &[(1, 2, 1)],
                use_co64: false,
                elst: None,
                extra_trak: None,
                extra_moov_box: None,
            }),
        )
        .unwrap();

        splice_mp4(&[&seg1_path, &seg2_path], &out_path).unwrap();
        let parsed = parse_segment(&out_path, 0).unwrap();
        assert_eq!(parsed.stss, Some(vec![1, 2, 3]));
        let ctts = parsed.ctts.unwrap();
        assert_eq!(ctts.version, 0);
        assert_eq!(ctts.entries, vec![(2, 0), (1, 1000), (1, 0)]);
    }

    #[test]
    fn updates_single_entry_elst_duration() {
        let dir = tempfile::tempdir().unwrap();
        let seg1_path = dir.path().join("e1.mp4");
        let seg2_path = dir.path().join("e2.mp4");
        let out_path = dir.path().join("e_out.mp4");
        let elst = [0u32, 1, 2000, 1000, 0x0001_0000].map(u32::to_be_bytes).concat();
        let make = |elst: Option<Vec<u8>>| {
            build_segment_bytes(&SegmentSpec {
                mvhd_timescale: 30_000,
                mdhd_timescale: 30_000,
                codec: *b"avc1",
                width: 320,
                height: 240,
                config_kind: *b"avcC",
                config: default_avcc(),
                samples: &[b"x", b"y"],
                stts: &[(2, 1000)],
                stss: None,
                ctts: None,
                stsc: &[(1, 2, 1)],
                use_co64: false,
                elst,
                extra_trak: None,
                extra_moov_box: None,
            })
        };
        fs::write(&seg1_path, make(Some(elst))).unwrap();
        fs::write(&seg2_path, make(None)).unwrap();

        splice_mp4(&[&seg1_path, &seg2_path], &out_path).unwrap();
        let parsed = parse_segment(&out_path, 0).unwrap();
        let out_elst = parsed.elst.unwrap();
        assert_eq!(be_u32(&out_elst, 8), Some(4000));
        assert_eq!(be_i32(&out_elst, 12), Some(1000));
    }

    #[test]
    fn upgrades_v0_duration_headers_to_v1_when_overflowing_u32() {
        let large = u64::from(u32::MAX) + 42;
        let mvhd = build_mvhd(&make_mvhd_v0(1000, 10), large).unwrap();
        assert_eq!(mvhd[0], 1);
        assert_eq!(be_u32(&mvhd, 20), Some(1000));
        assert_eq!(be_u64(&mvhd, 24), Some(large));

        let tkhd = build_tkhd(&make_tkhd_v0(7, 10), large).unwrap();
        assert_eq!(tkhd[0], 1);
        assert_eq!(be_u32(&tkhd, 20), Some(7));
        assert_eq!(be_u64(&tkhd, 28), Some(large));

        let mdhd = build_mdhd(&make_mdhd_v0(30_000, 10), large).unwrap();
        assert_eq!(mdhd[0], 1);
        assert_eq!(be_u32(&mdhd, 20), Some(30_000));
        assert_eq!(be_u64(&mdhd, 24), Some(large));
    }

    #[test]
    fn co64_offset_table_round_trips_above_u32_max() {
        let big = u64::from(u32::MAX) + 128;
        let (kind, body) = build_chunk_offsets(true, &[big]).unwrap();
        assert_eq!(&kind, b"co64");
        assert_eq!(parse_chunk_offsets(&body, 8, "test").unwrap(), vec![big]);
    }

    #[test]
    fn rejects_mismatched_codecs_timescales_dimensions_and_parameter_sets() {
        let dir = tempfile::tempdir().unwrap();
        let base_path = dir.path().join("base.mp4");
        let bad_path = dir.path().join("bad.mp4");
        let out_path = dir.path().join("out.mp4");

        let base = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&base_path, base).unwrap();

        let bad_codec = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"hvc1",
            width: 1280,
            height: 720,
            config_kind: *b"hvcC",
            config: default_hvcc(),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_codec).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("codec"));

        let bad_mvhd_scale = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 2000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_mvhd_scale).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("movie timescale"));

        let bad_mdhd_scale = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 90_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_mdhd_scale).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("video timescale"));

        let bad_dim = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 640,
            height: 360,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_dim).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("dimensions"));

        let bad_sps = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: make_avcc(&[0x67, 0x42, 0x00, 0x1e], &[0x68, 0xee, 0x3c, 0x80]),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_sps).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("SPS"));

        let bad_pps = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1280,
            height: 720,
            config_kind: *b"avcC",
            config: make_avcc(&[0x67, 0x64, 0x00, 0x1f], &[0x68, 0xce, 0x06, 0xe2]),
            samples: &[b"frame"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&bad_path, bad_pps).unwrap();
        assert!(splice_mp4(&[&base_path, &bad_path], &out_path).unwrap_err().to_string().contains("PPS"));
    }

    #[test]
    fn rejects_mismatched_hevc_parameter_sets() {
        let dir = tempfile::tempdir().unwrap();
        let a_path = dir.path().join("ha.mp4");
        let b_path = dir.path().join("hb.mp4");
        let out_path = dir.path().join("hout.mp4");

        let make = |pps: &[u8]| {
            build_segment_bytes(&SegmentSpec {
                mvhd_timescale: 30_000,
                mdhd_timescale: 30_000,
                codec: *b"hvc1",
                width: 1280,
                height: 720,
                config_kind: *b"hvcC",
                config: make_hvcc(&[0x40, 0x01, 0x0c], &[0x42, 0x01, 0x01], pps),
                samples: &[b"frame"],
                stts: &[(1, 1000)],
                stss: None,
                ctts: None,
                stsc: &[(1, 1, 1)],
                use_co64: false,
                elst: None,
                extra_trak: None,
                extra_moov_box: None,
            })
        };
        fs::write(&a_path, make(&[0x44, 0x01, 0xc1])).unwrap();
        fs::write(&b_path, make(&[0x44, 0x01, 0xc2])).unwrap();
        assert!(splice_mp4(&[&a_path, &b_path], &out_path).unwrap_err().to_string().contains("HEVC parameter sets"));
    }

    #[test]
    fn rejects_fragmented_audio_and_out_of_bounds_chunk_offsets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.mp4");
        let out_path = dir.path().join("out.mp4");

        let frag = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 320,
            height: 240,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"f"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: Some(boxed(b"mvex", &[0; 8])),
        });
        fs::write(&path, frag).unwrap();
        assert!(splice_mp4(&[&path], &out_path).unwrap_err().to_string().contains("fragmented"));

        let with_audio = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 320,
            height: 240,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"f"],
            stts: &[(1, 1000)],
            stss: None,
            ctts: None,
            stsc: &[(1, 1, 1)],
            use_co64: false,
            elst: None,
            extra_trak: Some(boxed(b"trak", &audio_trak(0))),
            extra_moov_box: None,
        });
        fs::write(&path, with_audio).unwrap();
        assert!(splice_mp4(&[&path], &out_path).unwrap_err().to_string().contains("audio track"));

        let err = expand_chunks(
            &[StscEntry { first_chunk: 1, samples_per_chunk: 1, sample_desc_index: 1 }],
            &[500],
            &[10],
            &[(40, 100)],
            "segment 1",
        )
        .unwrap_err();
        assert!(err.to_string().contains("outside mdat"));
    }

    #[test]
    fn injects_sv3d_and_st3d_into_faststart_and_tail_moov_and_updates_stco() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("spherical.mp4");

        let tail_bytes = build_segment_bytes(&SegmentSpec {
            mvhd_timescale: 1000,
            mdhd_timescale: 30_000,
            codec: *b"avc1",
            width: 1920,
            height: 960,
            config_kind: *b"avcC",
            config: default_avcc(),
            samples: &[b"frame-0", b"frame-1"],
            stts: &[(2, 1000)],
            stss: Some(&[1]),
            ctts: None,
            stsc: &[(1, 2, 1)],
            use_co64: false,
            elst: None,
            extra_trak: None,
            extra_moov_box: None,
        });
        fs::write(&path, &tail_bytes).unwrap();
        inject_spherical_metadata(&path, SphericalProjection::TopBottom).unwrap();

        let parsed_tail = parse_segment(&path, 0).unwrap();
        let stsd = boxes(&parsed_tail.format.stsd_body[8..]);
        let entry_children = boxes(&stsd[0].1[VISUAL_SAMPLE_ENTRY_HEADER_LEN..]);
        let st3d = body_of(&entry_children, b"st3d").expect("st3d present");
        assert_eq!(st3d, &[0, 0, 0, 0, 1]);
        let sv3d = body_of(&entry_children, b"sv3d").expect("sv3d present");
        let sv3d_children = boxes(sv3d);
        assert!(body_of(&sv3d_children, b"svhd").is_some());
        let proj = body_of(&sv3d_children, b"proj").expect("proj present");
        let proj_children = boxes(proj);
        assert!(body_of(&proj_children, b"prhd").is_some());
        assert!(body_of(&proj_children, b"equi").is_some());
        assert_eq!(read_samples_from_file(&path, &parsed_tail), vec![b"frame-0".to_vec(), b"frame-1".to_vec()]);

        let fast_path = dir.path().join("spherical-faststart.mp4");
        let ftyp = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41");
        let top = scan_top_level(&path, 0).unwrap();
        let mdat_payload = b"fast-0fast-1";
        let moov_placeholder = boxed(b"moov", &top.moov_body);
        let first_offset = (ftyp.len() + moov_placeholder.len() + 8) as u64;
        let mut stbl = Vec::new();
        stbl.extend_from_slice(&boxed(b"stsd", &make_video_stsd(b"avc1", 1920, 960, b"avcC", &default_avcc())));
        stbl.extend_from_slice(&boxed(b"stts", &build_stts(&[(2, 1000)]).unwrap()));
        stbl.extend_from_slice(&boxed(
            b"stsc",
            &build_stsc(&[StscEntry { first_chunk: 1, samples_per_chunk: 2, sample_desc_index: 1 }]).unwrap(),
        ));
        stbl.extend_from_slice(&boxed(b"stsz", &build_stsz(&[6, 6]).unwrap()));
        let (_, stco_body) = build_chunk_offsets(false, &[first_offset]).unwrap();
        stbl.extend_from_slice(&boxed(b"stco", &stco_body));
        let minf = [boxed(b"vmhd", &[0u8; 12]), boxed(b"stbl", &stbl)].concat();
        let mdia =
            [boxed(b"mdhd", &make_mdhd_v0(30_000, 2000)), boxed(b"hdlr", &make_hdlr(b"vide")), boxed(b"minf", &minf)]
                .concat();
        let trak = boxed(b"trak", &[boxed(b"tkhd", &make_tkhd_v0(1, 2000)), boxed(b"mdia", &mdia)].concat());
        let moov = boxed(b"moov", &[boxed(b"mvhd", &make_mvhd_v0(30_000, 2000)), trak].concat());
        let actual_first = (ftyp.len() + moov.len() + 8) as u64;
        let mut fast_moov_stbl = Vec::new();
        fast_moov_stbl
            .extend_from_slice(&boxed(b"stsd", &make_video_stsd(b"avc1", 1920, 960, b"avcC", &default_avcc())));
        fast_moov_stbl.extend_from_slice(&boxed(b"stts", &build_stts(&[(2, 1000)]).unwrap()));
        fast_moov_stbl.extend_from_slice(&boxed(
            b"stsc",
            &build_stsc(&[StscEntry { first_chunk: 1, samples_per_chunk: 2, sample_desc_index: 1 }]).unwrap(),
        ));
        fast_moov_stbl.extend_from_slice(&boxed(b"stsz", &build_stsz(&[6, 6]).unwrap()));
        let (_, actual_stco) = build_chunk_offsets(false, &[actual_first]).unwrap();
        fast_moov_stbl.extend_from_slice(&boxed(b"stco", &actual_stco));
        let fast_minf = [boxed(b"vmhd", &[0u8; 12]), boxed(b"stbl", &fast_moov_stbl)].concat();
        let fast_mdia = [
            boxed(b"mdhd", &make_mdhd_v0(30_000, 2000)),
            boxed(b"hdlr", &make_hdlr(b"vide")),
            boxed(b"minf", &fast_minf),
        ]
        .concat();
        let fast_trak = boxed(b"trak", &[boxed(b"tkhd", &make_tkhd_v0(1, 2000)), boxed(b"mdia", &fast_mdia)].concat());
        let fast_moov = boxed(b"moov", &[boxed(b"mvhd", &make_mvhd_v0(30_000, 2000)), fast_trak].concat());
        let mdat = boxed(b"mdat", mdat_payload);
        fs::write(&fast_path, [&ftyp[..], &fast_moov, &mdat].concat()).unwrap();

        inject_spherical_metadata(&fast_path, SphericalProjection::LeftRight).unwrap();
        let parsed_fast = parse_segment(&fast_path, 0).unwrap();
        let fast_stsd = boxes(&parsed_fast.format.stsd_body[8..]);
        let fast_children = boxes(&fast_stsd[0].1[VISUAL_SAMPLE_ENTRY_HEADER_LEN..]);
        assert_eq!(body_of(&fast_children, b"st3d").unwrap(), &[0, 0, 0, 0, 2]);
        assert_eq!(read_samples_from_file(&fast_path, &parsed_fast), vec![b"fast-0".to_vec(), b"fast-1".to_vec()]);
    }

    #[test]
    fn spherical_injection_preserves_trailing_non_box_padding_in_avc1_and_hvc1() {
        let dir = tempfile::tempdir().unwrap();
        for (codec, cfg_kind, cfg_body, trailer) in [
            (b"avc1", b"avcC", default_avcc(), &[0u8, 0, 0, 0][..]),
            (b"hvc1", b"hvcC", default_hvcc(), &[0u8; 8][..]),
            (b"avc1", b"avcC", default_avcc(), &[0xde, 0xad, 0xbe][..]),
        ] {
            let mut stsd_body = vec![0u8; 8];
            stsd_body[7] = 1;
            let mut entry_body = vec![0u8; VISUAL_SAMPLE_ENTRY_HEADER_LEN];
            entry_body[24..26].copy_from_slice(&1920u16.to_be_bytes());
            entry_body[26..28].copy_from_slice(&960u16.to_be_bytes());
            entry_body.extend_from_slice(&boxed(cfg_kind, &cfg_body));
            entry_body.extend_from_slice(trailer);
            stsd_body.extend_from_slice(&boxed(codec, &entry_body));

            let ftyp = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41");
            let mdat = boxed(b"mdat", b"frame0");
            let mut stbl = Vec::new();
            stbl.extend_from_slice(&boxed(b"stsd", &stsd_body));
            stbl.extend_from_slice(&boxed(b"stts", &build_stts(&[(1, 1000)]).unwrap()));
            stbl.extend_from_slice(&boxed(
                b"stsc",
                &build_stsc(&[StscEntry { first_chunk: 1, samples_per_chunk: 1, sample_desc_index: 1 }]).unwrap(),
            ));
            stbl.extend_from_slice(&boxed(b"stsz", &build_stsz(&[6]).unwrap()));
            let (_, stco_body) = build_chunk_offsets(false, &[(ftyp.len() + 8) as u64]).unwrap();
            stbl.extend_from_slice(&boxed(b"stco", &stco_body));
            let minf = [boxed(b"vmhd", &[0u8; 12]), boxed(b"stbl", &stbl)].concat();
            let mdia = [
                boxed(b"mdhd", &make_mdhd_v0(30_000, 1000)),
                boxed(b"hdlr", &make_hdlr(b"vide")),
                boxed(b"minf", &minf),
            ]
            .concat();
            let trak = boxed(b"trak", &[boxed(b"tkhd", &make_tkhd_v0(1, 1000)), boxed(b"mdia", &mdia)].concat());
            let moov = boxed(b"moov", &[boxed(b"mvhd", &make_mvhd_v0(30_000, 1000)), trak].concat());

            let path = dir.path().join(format!("pad-{}-{}.mp4", std::str::from_utf8(codec).unwrap(), trailer.len()));
            fs::write(&path, [&ftyp[..], &mdat, &moov].concat()).unwrap();

            inject_spherical_metadata(&path, SphericalProjection::Mono).unwrap();
            inject_spherical_metadata(&path, SphericalProjection::TopBottom).unwrap();

            let parsed = parse_segment(&path, 0).unwrap();
            let stsd = boxes(&parsed.format.stsd_body[8..]);
            assert_eq!(&stsd[0].0, codec);
            let (children, kept_trailer) = boxes_with_trailer(&stsd[0].1[VISUAL_SAMPLE_ENTRY_HEADER_LEN..]);
            assert_eq!(kept_trailer, trailer);
            assert_eq!(body_of(&children, b"st3d").unwrap(), &[0, 0, 0, 0, 1]);
            assert!(body_of(&children, b"sv3d").is_some());
            assert!(body_of(&children, cfg_kind).is_some());
        }
    }
}
