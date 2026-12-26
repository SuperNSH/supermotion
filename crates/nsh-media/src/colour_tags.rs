// why: NVIDIA's and Microsoft's Media Foundation encoders write wrong or no colour tags into the SPS, where ffmpeg reads them.
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAX_MOOV: u64 = 64 * 1024 * 1024;

struct Sps {
    header: usize,
    to_vui: fn(&mut Bits) -> Option<()>,
    flags_after_signal: usize,
}

const H264: Sps = Sps { header: 1, to_vui: h264_to_vui, flags_after_signal: 6 };
const HEVC: Sps = Sps { header: 2, to_vui: hevc_to_vui, flags_after_signal: 7 };

pub(crate) fn tag_bt709(path: &Path) -> io::Result<()> {
    let mut file = File::open(path)?;
    let Some((at, old)) = find_moov(&mut file)? else {
        return Ok(());
    };
    let Some(new) = retag_moov(&old, at) else {
        return Ok(());
    };
    if new.len() == old.len() {
        drop(file);
        let mut writable = fs::OpenOptions::new().write(true).open(path)?;
        writable.seek(SeekFrom::Start(at))?;
        return writable.write_all(&new);
    }
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.tagging", std::process::id()));
    let out = File::create_new(&beside)?;
    let done = splice(file, out, at, old.len() as u64, &new).and_then(|()| fs::rename(&beside, path));
    if done.is_err() {
        let _ = fs::remove_file(&beside);
    }
    done
}

fn splice(mut file: File, mut out: File, at: u64, old: u64, new: &[u8]) -> io::Result<()> {
    file.rewind()?;
    io::copy(&mut (&mut file).take(at), &mut out)?;
    out.write_all(new)?;
    file.seek(SeekFrom::Start(at + old))?;
    io::copy(&mut file, &mut out)?;
    Ok(())
}

fn find_moov(file: &mut File) -> io::Result<Option<(u64, Vec<u8>)>> {
    let length = file.metadata()?.len();
    let mut at = 0;
    while length - at >= 8 {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head[..8])?;
        let mut size = be(&head[..4]);
        if size == 1 && length - at >= 16 {
            file.read_exact(&mut head[8..])?;
            size = be(&head[8..]);
        }
        if size < 8 || size > length - at {
            break;
        }
        if &head[4..8] == b"moov" {
            if size > MAX_MOOV {
                break;
            }
            let mut moov = vec![0; size as usize];
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut moov)?;
            return Ok(Some((at, moov)));
        }
        at += size;
    }
    Ok(None)
}

fn retag_moov(moov: &[u8], at: u64) -> Option<Vec<u8>> {
    let first = rebuild(moov, 0, at)?;
    let grown = first.len() as i64 - moov.len() as i64;
    let result = if grown == 0 { first } else { rebuild(moov, grown, at)? };
    (result != moov).then_some(result)
}

fn rebuild(mut boxes: &[u8], grown: i64, moov_at: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !boxes.is_empty() {
        let size = be(boxes.get(..4)?) as usize;
        let (one, rest) = boxes.split_at_checked(size)?;
        let (kind, body) = (one.get(4..8)?, one.get(8..)?);
        let children = |skip: usize| -> Option<Vec<u8>> {
            let (fields, inner) = body.split_at_checked(skip)?;
            Some([fields, &rebuild(inner, grown, moov_at)?].concat())
        };
        let body = match kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => children(0)?,
            b"stsd" => children(8)?,
            b"avc1" | b"avc3" | b"hvc1" | b"hev1" => children(78)?,
            b"avcC" => avcc(body)?,
            b"hvcC" => hvcc(body)?,
            b"stco" => chunk_offsets(body, 4, grown, moov_at)?,
            b"co64" => chunk_offsets(body, 8, grown, moov_at)?,
            b"mvex" => return None,
            _ => body.to_vec(),
        };
        out.extend(u32::try_from(body.len() + 8).ok()?.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend(body);
        boxes = rest;
    }
    Some(out)
}

fn chunk_offsets(body: &[u8], width: usize, grown: i64, moov_at: u64) -> Option<Vec<u8>> {
    let mut out = body.to_vec();
    let count = be(body.get(4..8)?) as usize;
    let table = out.get_mut(8..)?.get_mut(..count.checked_mul(width)?)?;
    for entry in table.chunks_exact_mut(width) {
        let offset = be(entry);
        if offset > moov_at {
            let moved = offset.checked_add_signed(grown)?;
            if width == 4 && moved > u64::from(u32::MAX) {
                return None;
            }
            entry.copy_from_slice(&moved.to_be_bytes()[8 - width..]);
        }
    }
    Some(out)
}

fn avcc(config: &[u8]) -> Option<Vec<u8>> {
    let (head, mut rest) = config.split_at_checked(6)?;
    let mut out = head.to_vec();
    for _ in 0..head[5] & 0x1f {
        rest = unit(&mut out, rest, Some(&H264))?;
    }
    out.extend_from_slice(rest);
    Some(out)
}

fn hvcc(config: &[u8]) -> Option<Vec<u8>> {
    let (head, mut rest) = config.split_at_checked(23)?;
    let mut out = head.to_vec();
    for _ in 0..head[22] {
        let (array, units) = rest.split_at_checked(3)?;
        out.extend_from_slice(array);
        rest = units;
        for _ in 0..be(&array[1..]) {
            rest = unit(&mut out, rest, (array[0] & 0x3f == 33).then_some(&HEVC))?;
        }
    }
    out.extend_from_slice(rest);
    Some(out)
}

fn unit<'a>(out: &mut Vec<u8>, data: &'a [u8], sps: Option<&Sps>) -> Option<&'a [u8]> {
    let (length, data) = data.split_at_checked(2)?;
    let (nal, rest) = data.split_at_checked(be(length) as usize)?;
    let nal = match sps {
        Some(sps) => retag_sps(nal, sps)?,
        None => nal.to_vec(),
    };
    out.extend(u16::try_from(nal.len()).ok()?.to_be_bytes());
    out.extend(nal);
    Some(rest)
}

fn retag_sps(nal: &[u8], sps: &Sps) -> Option<Vec<u8>> {
    let (header, payload) = nal.split_at_checked(sps.header)?;
    let mut bits = Bits::new(payload)?;
    (sps.to_vui)(&mut bits)?;
    let mut start = bits.at;
    let mut signal = [1, 1, 0, 1, 0, 1].to_vec();
    signal.extend([0, 0, 0, 0, 0, 0, 0, 1].repeat(3));
    if bits.flag()? {
        if bits.flag()? && bits.read(8)? == 255 {
            bits.read(32)?;
        }
        if bits.flag()? {
            bits.flag()?;
        }
        start = bits.at;
        if bits.flag()? {
            signal[1..4].copy_from_slice(bits.bits.get(bits.at..bits.at + 3)?);
            bits.read(4)?;
            if bits.flag()? {
                bits.read(24)?;
            }
        }
    } else {
        signal.splice(0..0, [1, 0, 0]);
        signal.resize(signal.len() + sps.flags_after_signal, 0);
    }
    bits.bits.splice(start..bits.at, signal);
    Some([header, &bits.payload()].concat())
}

struct Bits {
    bits: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(payload: &[u8]) -> Option<Self> {
        let mut bits = Vec::with_capacity(payload.len() * 8);
        let mut zeros = 0;
        for &byte in payload {
            if zeros >= 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            bits.extend((0..8).rev().map(|shift| byte >> shift & 1));
        }
        bits.truncate(bits.iter().rposition(|&bit| bit == 1)?);
        Some(Self { bits, at: 0 })
    }

    fn payload(mut self) -> Vec<u8> {
        self.bits.push(1);
        let mut out = Vec::new();
        let mut zeros = 0;
        for chunk in self.bits.chunks(8) {
            let byte = chunk.iter().enumerate().fold(0, |byte, (i, &bit)| byte | bit << (7 - i));
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            out.push(byte);
        }
        out
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.read(1)? == 1)
    }

    fn read(&mut self, count: usize) -> Option<u64> {
        let field = self.bits.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(field.iter().fold(0, |value, &bit| value << 1 | u64::from(bit)))
    }

    fn ue(&mut self) -> Option<u64> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 32 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.read(zeros)?)
    }

    fn skip_ue(&mut self, count: u64) -> Option<()> {
        (0..count).try_for_each(|_| self.ue().map(drop))
    }
}

fn h264_to_vui(bits: &mut Bits) -> Option<()> {
    let profile = bits.read(8)?;
    bits.read(16)?;
    bits.ue()?;
    if [44, 83, 86, 100, 110, 118, 122, 128, 134, 135, 138, 139, 244].contains(&profile) {
        let chroma = bits.ue()?;
        if chroma == 3 {
            bits.flag()?;
        }
        bits.skip_ue(2)?;
        bits.flag()?;
        if bits.flag()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.flag()? {
                    h264_scaling_list(bits, if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    bits.ue()?;
    match bits.ue()? {
        0 => bits.skip_ue(1)?,
        1 => {
            bits.flag()?;
            bits.skip_ue(2)?;
            let cycle = bits.ue()?;
            bits.skip_ue(cycle)?;
        }
        _ => {}
    }
    bits.ue()?;
    bits.flag()?;
    bits.skip_ue(2)?;
    if !bits.flag()? {
        bits.flag()?;
    }
    bits.flag()?;
    if bits.flag()? {
        bits.skip_ue(4)?;
    }
    Some(())
}

fn h264_scaling_list(bits: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8, 8);
    for _ in 0..size {
        if next != 0 {
            let code = bits.ue()? as i64;
            let delta = if code % 2 == 0 { -(code / 2) } else { code / 2 + 1 };
            next = (last + delta).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn hevc_to_vui(bits: &mut Bits) -> Option<()> {
    bits.read(4)?;
    let sub_layers = bits.read(3)? as usize;
    bits.read(1)?;
    bits.read(48)?;
    bits.read(48)?;
    let present = (0..sub_layers).map(|_| Some((bits.flag()?, bits.flag()?))).collect::<Option<Vec<_>>>()?;
    if sub_layers > 0 {
        bits.read(2 * (8 - sub_layers))?;
    }
    for (profile, level) in present {
        if profile {
            bits.read(44)?;
            bits.read(44)?;
        }
        if level {
            bits.read(8)?;
        }
    }
    bits.ue()?;
    if bits.ue()? == 3 {
        bits.flag()?;
    }
    bits.skip_ue(2)?;
    if bits.flag()? {
        bits.skip_ue(4)?;
    }
    bits.skip_ue(2)?;
    let poc_bits = bits.ue()? as usize + 4;
    let ordered = if bits.flag()? { sub_layers + 1 } else { 1 };
    bits.skip_ue(3 * ordered as u64)?;
    bits.skip_ue(6)?;
    if bits.flag()? && bits.flag()? {
        hevc_scaling_lists(bits)?;
    }
    bits.read(2)?;
    if bits.flag()? {
        bits.read(8)?;
        bits.skip_ue(2)?;
        bits.flag()?;
    }
    let mut deltas = 0;
    for set in 0..bits.ue()? {
        deltas = hevc_reference_set(bits, set, deltas)?;
    }
    if bits.flag()? {
        for _ in 0..bits.ue()? {
            bits.read(poc_bits)?;
            bits.flag()?;
        }
    }
    bits.read(2)?;
    Some(())
}

fn hevc_scaling_lists(bits: &mut Bits) -> Option<()> {
    for size in 0..4 {
        for _ in 0..if size == 3 { 2 } else { 6 } {
            if !bits.flag()? {
                bits.ue()?;
            } else {
                let coefficients = 64.min(1 << (4 + 2 * size));
                bits.skip_ue(coefficients + u64::from(size > 1))?;
            }
        }
    }
    Some(())
}

fn hevc_reference_set(bits: &mut Bits, set: u64, previous: u64) -> Option<u64> {
    if set != 0 && bits.flag()? {
        bits.flag()?;
        bits.ue()?;
        let mut deltas = 0;
        for _ in 0..=previous {
            if bits.flag()? || bits.flag()? {
                deltas += 1;
            }
        }
        return Some(deltas);
    }
    let deltas = bits.ue()?.checked_add(bits.ue()?)?;
    for _ in 0..deltas {
        bits.ue()?;
        bits.flag()?;
    }
    Some(deltas)
}

fn be(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |value, &byte| value << 8 | u64::from(byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect()
    }

    fn retags(sps: &Sps, input: &str, expected: &str) {
        assert_eq!(retag_sps(&bytes(input), sps), Some(bytes(expected)));
        assert_eq!(retag_sps(&bytes(expected), sps), Some(bytes(expected)));
    }

    fn boxed(kind: &str, body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind.as_bytes(), body].concat()
    }

    fn moov(sps: &str, offsets: &str, offset: u64) -> Vec<u8> {
        let sps = bytes(sps);
        let config = [&[1, 100, 0, 31, 255, 0xe1][..], &(sps.len() as u16).to_be_bytes(), &sps, &[0]].concat();
        let entry = boxed("avc1", &[&[0; 78][..], &boxed("avcC", &config)].concat());
        let stsd = boxed("stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &entry].concat());
        let width = if offsets == "stco" { 4 } else { 8 };
        let table = [&[0, 0, 0, 0, 0, 0, 0, 1][..], &offset.to_be_bytes()[8 - width..]].concat();
        let stbl = boxed("stbl", &[stsd, boxed(offsets, &table)].concat());
        boxed("moov", &boxed("trak", &boxed("mdia", &boxed("minf", &stbl))))
    }

    const WRONG: &str = "6764041facd205067e7ffc0004000508000012000003000200000300791e1108d4";
    const RIGHT: &str = "6764041facd205067e7ffc000400050808080a000003000200000300791e1108d4";

    #[test]
    fn replaces_a_wrong_h264_colour_description() {
        retags(&H264, WRONG, RIGHT);
    }

    #[test]
    fn inserts_the_colour_description_before_timing_and_bitstream_restriction() {
        retags(
            &H264,
            "6764001fac2cac1419f9f0110000030001000003003c0da0884538",
            "6764001fac2cac1419f9f016a0202028000003000800000301e06d044229c0",
        );
    }

    #[test]
    fn inserts_the_colour_description_into_hevc() {
        retags(
            &HEVC,
            "420101014000000300b00000030000030006a00a080c1f3f2a4edcb9808080000032000005dc04",
            "420101014000000300b00000030000030006a00a080c1f3f2a4edcb980b501010104000003019000002ee020",
        );
    }

    #[test]
    fn replaces_a_wrong_hevc_colour_description() {
        retags(
            &HEVC,
            "420101016000000300b0000003000003003ca00a080c1f3f2e490a564b8ffc00040005a800081020000003002000000303d880",
            "420101016000000300b0000003000003003ca00a080c1f3f2e490a564b8ffc00040005a808080820000003002000000303d880",
        );
    }

    #[test]
    fn adds_a_vui_to_an_sps_without_one() {
        retags(&H264, "6742001eda0507e8404040404f0f0f0f21", "6742001eda0507e9a808080a020202027878787908");
    }

    #[test]
    fn drops_an_emulation_byte_that_is_no_longer_needed() {
        retags(&H264, "6742001eda0507e9a800000302020202027878787908", "6742001eda0507e9a808080a020202027878787908");
    }

    #[test]
    fn adds_an_emulation_byte_that_becomes_needed() {
        retags(&H264, "6742001eda0507e8400000040f0f0f0f21", "6742001eda0507e9a808080a00000300207878787908");
    }

    #[test]
    fn moves_the_chunk_offsets_of_data_that_follows_moov() {
        for offsets in ["stco", "co64"] {
            let old = moov("6742001eda0507e8404040404f0f0f0f21", offsets, 5000);
            let grown = 4;
            let new = retag_moov(&old, 32).unwrap();
            assert_eq!(new, moov("6742001eda0507e9a808080a020202027878787908", offsets, 5000 + grown), "{offsets}");
            let before = retag_moov(&old, 9000).unwrap();
            assert_eq!(before, moov("6742001eda0507e9a808080a020202027878787908", offsets, 5000), "{offsets}");
        }
    }

    fn tagged(name: &str, content: &[u8]) -> Vec<u8> {
        let folder = std::env::temp_dir().join(format!("nsh-colour-tags-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("video.mp4");
        fs::write(&file, content).unwrap();
        tag_bt709(&file).unwrap();
        let result = fs::read(&file).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "nothing is left beside the file");
        fs::remove_dir_all(&folder).unwrap();
        result
    }

    #[test]
    fn rewrites_a_file_and_keeps_what_surrounds_moov() {
        let (head, tail) = (boxed("ftyp", b"isom"), boxed("mdat", &[7; 32]));
        let old = [head.clone(), moov(WRONG, "stco", 200), tail.clone()].concat();
        assert_eq!(tagged("whole", &old), [head, moov(RIGHT, "stco", 200), tail].concat());
    }

    #[test]
    fn leaves_a_malformed_file_as_it_was() {
        let cut_sps = [boxed("ftyp", b"isom"), moov(&WRONG[..12], "stco", 200)].concat();
        assert_eq!(tagged("sps", &cut_sps), cut_sps);
        let whole = [boxed("ftyp", b"isom"), moov(WRONG, "stco", 200)].concat();
        let cut_file = &whole[..whole.len() - 3];
        assert_eq!(tagged("file", cut_file), cut_file);
    }
}
