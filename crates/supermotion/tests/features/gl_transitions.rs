use std::path::{Path, PathBuf};

use supermotion::{Error, FrameRange, FramesJob, render_frames};

const WIDTH: usize = 320;
const HEIGHT: usize = 180;
const PAGE: [u8; 3] = [0, 255, 0];

struct Shader {
    name: String,
    author: String,
    licence: String,
    params: Vec<String>,
    source: String,
}

fn repository(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn shaders() -> Vec<Shader> {
    let table = repository("tsx/gl-transitions.ts");
    let found: Vec<Shader> = table
        .split("\n  },\n")
        .filter_map(|entry| {
            let (head, source) = entry.split_once("    source: `")?;
            let field = |key: &str| {
                let line = head.lines().find_map(|line| line.strip_prefix(&format!("    {key}: \"")));
                line.unwrap_or_else(|| panic!("no {key} in {head}")).trim_end_matches("\",").to_owned()
            };
            let name = head.lines().find_map(|line| line.strip_prefix("  ")?.strip_suffix(": {")).expect("a name");
            Some(Shader {
                name: name.trim().to_owned(),
                author: field("author"),
                licence: field("licence"),
                params: head
                    .lines()
                    .filter_map(|line| Some(line.strip_prefix("      ")?.split_once(": ")?.0.to_owned()))
                    .collect(),
                source: source.to_owned(),
            })
        })
        .collect();
    assert!(found.len() >= 35, "{} shaders", found.len());
    found
}

fn frames(id: &str, first: u32, last: u32, concurrency: usize) -> Result<Vec<Vec<u8>>, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = dir.path().join("frames");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transitions/gl.tsx");
    let mut job = FramesJob::new(entry, &output);
    job.composition = Some(id.to_owned());
    job.frames = Some(FrameRange::new(first, last).expect("an ordered frame range").into());
    job.concurrency = Some(concurrency);
    render_frames(&job, |_| {})?;
    Ok((first..=last).map(|frame| pixels(&output.join(format!("frame-{frame:05}.png")))).collect())
}

fn pixels(path: &Path) -> Vec<u8> {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).expect("a frame file")));
    let mut reader = decoder.read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    reader.next_frame(&mut pixels).expect("PNG pixels");
    pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
}

fn run(id: &str, first: u32, last: u32) -> Vec<Vec<u8>> {
    frames(id, first, last, 4).unwrap_or_else(|error| panic!("{id}: {error}"))
}

fn worst(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().expect("pixels")
}

fn mean(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let offset = (y * WIDTH + x) * 3;
    [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
}

fn none(problems: Vec<String>) {
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

const EACH: usize = 30;

fn every(id: &str, workers: usize) -> Vec<Vec<u8>> {
    let last = (shaders().len() * EACH - 1) as u32;
    frames(id, 0, last, workers).unwrap_or_else(|error| panic!("{id}: {error}"))
}

#[test]
fn every_gl_transition_starts_and_ends_exactly_on_its_scenes() {
    let (edges, plain) = (every("edges", 4), every("plain", 4));
    let mut problems = Vec::new();
    for (index, Shader { name, .. }) in shaders().iter().enumerate() {
        let edges = &edges[index * EACH..][..EACH];
        for (frame, scene) in [(5, 0), (14, 0), (15, 29), (24, 29)] {
            let off = worst(&edges[frame], &edges[scene]);
            if off > 1 {
                problems.push(format!("{name}: frame {frame} is off its scene by {off}"));
            }
        }
        let plain = &plain[index * EACH..][..EACH];
        let between = |now: &&Vec<u8>| mean(now, &plain[0]).min(mean(now, &plain[29])) > 2.0;
        if plain[8..22].iter().filter(between).count() < 5 {
            problems.push(format!("{name}: it shows one scene or the other nearly all the way"));
        }
    }
    none(problems);
}

#[test]
fn every_gl_transition_is_the_same_on_one_and_four_workers_and_alone() {
    let (one, four) = (every("plain", 1), every("plain", 4));
    let mut problems = Vec::new();
    for (index, Shader { name, .. }) in shaders().iter().enumerate() {
        let span = index * EACH..(index + 1) * EACH;
        if one[span.clone()] != four[span.clone()] {
            problems.push(format!("{name}: 1 and 4 workers differ"));
        }
        let middle = span.start + 13;
        if run("plain", middle as u32, middle as u32)[0] != one[middle] {
            problems.push(format!("{name}: frame {middle} alone differs"));
        }
    }
    none(problems);
}

#[test]
fn every_gl_transition_keeps_its_picture_in_a_turned_or_faded_parent() {
    let (plain, turned, faded) = (every("plain", 4), every("turned", 4), every("faded", 4));
    let mut problems = Vec::new();
    for (index, Shader { name, .. }) in shaders().iter().enumerate() {
        for frame in [9, 14, 19].map(|frame| index * EACH + frame) {
            let points = plain[frame].as_chunks::<3>().0;
            let upside_down: Vec<u8> = points.iter().rev().flatten().copied().collect();
            let through: Vec<u8> = points
                .iter()
                .flat_map(|c| [0, 1, 2].map(|i| (f32::from(c[i]) * 0.8 + f32::from(PAGE[i]) * 0.2).round() as u8))
                .collect();
            let (turned, faded) = (mean(&turned[frame], &upside_down), mean(&faded[frame], &through));
            if turned > 0.6 || faded > 1.0 {
                problems.push(format!("{name}: off by {turned:.2} when turned and {faded:.2} when faded"));
            }
        }
    }
    none(problems);
}

#[test]
fn every_gl_transition_stays_inside_a_scaled_parent_and_covers_it() {
    let scaled = every("scaled", 4);
    let mut problems = Vec::new();
    for (index, Shader { name, .. }) in shaders().iter().enumerate() {
        let picture = &scaled[index * EACH + 14];
        let page = |x: usize, y: usize| at(picture, x, y) == PAGE;
        let (mut outside, mut inside) = (0, 0);
        for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
            if !(78..242).contains(&x) || !(43..137).contains(&y) {
                outside += usize::from(!page(x, y));
            } else if (82..238).contains(&x) && (47..133).contains(&y) {
                inside += usize::from(page(x, y));
            }
        }
        if outside + inside > 0 {
            problems.push(format!("{name}: {outside} pixels drawn outside, {inside} show the page"));
        }
    }
    none(problems);
}

fn shot(name: &str, frame: usize) -> Vec<u8> {
    let index = shaders().iter().position(|shader| shader.name == name).expect("a shipped transition");
    let frame = (index * EACH + frame) as u32;
    run("plain", frame, frame).remove(0)
}

#[test]
fn a_gl_transition_is_the_right_way_up() {
    let filling = shot("LiquidFill", 15);
    assert!(at(&filling, 150, 170)[2] > 200, "the next scene fills from the bottom: {:?}", at(&filling, 150, 170));
    assert!(at(&filling, 150, 5)[0] > 200, "the top is still the first scene: {:?}", at(&filling, 150, 5));
}

#[test]
fn an_empty_part_of_a_gl_transition_is_black() {
    let open = shot("Doorway", 15);
    assert_eq!(at(&open, 160, 4), [0, 0, 0], "above the scene that comes forward");
}

#[test]
fn a_gl_transition_leaves_the_page_around_transparent_scenes_alone() {
    let cards = run("cards", 0, 15);
    for (x, y) in [(20, 20), (300, 20), (20, 160), (300, 160)] {
        assert_eq!((at(&cards[0], x, y), at(&cards[15], x, y)), (PAGE, PAGE), "({x}, {y})");
    }
    let shown = at(&cards[15], 160, 90);
    assert!(worst(&shown, &[0, 51, 204]) <= 1, "the incoming card shows inside the heart: {shown:?}");
}

#[test]
fn a_gl_transition_takes_its_params() {
    let half = run("params", 15, 15).remove(0);
    assert_eq!(at(&half, 10, 10), [255, 255, 0], "the colour of the switched-off screen");
}

#[test]
fn a_gl_transition_that_cannot_run_says_why() {
    for (id, needle) in [
        ("wrong-name", "there is no \"PageCurl\"; the nearest name is \"InvertedPageCurl\""),
        ("wrong-param", "\"Shatter\" has no param \"shard\"; the nearest is \"shards\""),
        ("no-params", "\"InvertedPageCurl\" has no param \"curl\"; it takes none"),
        ("out-of-range", "param \"shards\" must be a number from 3 to 8, not 40"),
        ("not-whole", "param \"pleats\" must be a whole number from 1 to 12, not 2.5"),
        ("short-vector", "param \"center\" must be a list of 2 numbers, not 0.5"),
        ("bad-color", "param \"color\""),
        ("not-boolean", "param \"downward\" must be true or false, not 1"),
        ("zero-cells", "param \"size\" must be a list of 2 whole numbers above 0, not 0,6"),
    ] {
        let error = frames(id, 15, 15, 1).err().unwrap_or_else(|| panic!("{id} rendered")).to_string();
        assert!(error.contains(needle), "{id}: {error}");
    }
}

#[test]
fn every_gl_transition_is_credited_and_documented() {
    let notice = repository("NOTICE.md");
    let section = notice.split("\n## gl-transitions\n").nth(1).expect("the notice has a section");
    let section = section.split("\n## ").next().expect("a section");
    let guide = repository("skills/supermotion/reference/media-fx.md");
    let mut problems = Vec::new();
    for Shader { name, author, licence, params, source } in shaders() {
        let upstream = match licence.as_str() {
            "MIT" => "MIT",
            "BSD-3-Clause" => "BSD 3 Clause",
            "BSD-2-Clause" => "BSD 2 Clause",
            other => panic!("{name}: the licence {other} is not one this project ships"),
        };
        let shader = format!(
            "generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/{name}.glsl"
        );
        for line in [shader, format!("// Author: {author}\n"), format!("// License: {upstream}\n")] {
            if !source.contains(&line) {
                problems.push(format!("{name}: the source does not say {line}"));
            }
        }
        if !section.contains(&format!("\n| {name} | {author} | {licence} |\n")) {
            problems.push(format!("{name}: no row in NOTICE.md"));
        }
        if licence != "MIT" {
            let own =
                source.split("/*\n").nth(1).and_then(|rest| rest.split("\n*/").next()).expect("a notice in the source");
            if !section.contains(own) {
                problems.push(format!("{name}: its licence text is not in NOTICE.md"));
            }
        }
        let row = guide.lines().find(|line| line.starts_with(&format!("| `{name}` | "))).unwrap_or_default();
        if row.is_empty() || !params.iter().all(|param| row.contains(&format!("`{param}`"))) {
            problems.push(format!("{name}: media-fx.md does not list it with its params"));
        }
    }
    assert!(section.contains("Copyright (c) 2017-present gl-transitions contributors"));
    none(problems);
}
