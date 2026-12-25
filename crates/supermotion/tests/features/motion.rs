use std::{fs::File, io::BufReader, path::PathBuf, process::Command};

use nsh_media::ffmpeg_binary;
use serde_json::{Value, json};
use supermotion::{FrameRange, RenderJob, StillJob, render, render_still};
use supermotion_3d::noise::{FbmOptions, FieldSpec, Seed, curl2d, curl3d, fbm, field, mulberry32, noise2d, noise3d};

fn still(fixture: &str, props: Option<serde_json::Value>) -> Result<(), supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion").join(fixture);
    let mut job = StillJob::new(entry, dir.path().join("still.png"));
    job.props = props;
    render_still(&job).map(drop)
}

type Layout = (&'static str, &'static [(usize, usize)], &'static [(usize, usize)]);

struct Picture {
    width: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn lit(&self, x: usize, y: usize) -> bool {
        self.pixels[(y * self.width + x) * self.pixels.len() / (self.width * self.width)] > 128
    }
}

fn picture(fixture: &str, frame: u32, props: Value) -> Picture {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("still.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion").join(fixture);
    let mut job = StillJob::new(entry, &out);
    job.frame = frame;
    job.props = Some(props);
    render_still(&job).expect("renders");
    let mut reader =
        png::Decoder::new(BufReader::new(File::open(&out).expect("the still"))).read_info().expect("a PNG");
    let width = reader.info().width as usize;
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    Picture { width, pixels }
}

#[test]
fn each_layout_puts_its_dots_where_it_says() {
    let expected: [Layout; 4] = [
        ("grid", &[(25, 75), (175, 75), (25, 125), (175, 125)], &[(100, 100), (25, 100)]),
        ("circle", &[(180, 100), (100, 180), (20, 100), (100, 20)], &[(100, 100)]),
        ("path", &[(20, 100), (60, 100), (100, 100), (140, 100), (180, 100)], &[(40, 100), (100, 60)]),
        ("phyllotaxis", &[(100, 100), (91, 108)], &[(106, 100), (190, 190)]),
    ];
    for (layout, lit, dark) in expected {
        let shown = picture("places.tsx", 0, json!({ "layout": layout }));
        for &(x, y) in lit {
            assert!(shown.lit(x, y), "{layout}: no dot at {x}, {y}");
        }
        for &(x, y) in dark {
            assert!(!shown.lit(x, y), "{layout}: a dot at {x}, {y}");
        }
    }
}

#[test]
fn a_scatter_repeats_with_its_seed_and_changes_with_another() {
    let scatter = |seed: &str| picture("places.tsx", 0, json!({ "layout": "scatter", "seed": seed })).pixels;
    let first = scatter("a");
    assert!(first == scatter("a"), "the same seed gives the same picture");
    assert!(first != scatter("b"), "another seed gives another picture");
}

#[test]
fn a_wave_from_the_middle_lights_the_middle_first_and_the_corners_together() {
    let cells = [10, 30, 50, 70, 90];
    let corners = [(10, 10), (90, 10), (10, 90), (90, 90)];
    let start = picture("stagger.tsx", 1, json!({ "kind": "wave" }));
    for y in cells {
        for x in cells {
            assert_eq!(start.lit(x, y), (x, y) == (50, 50), "frame 1 at {x}, {y}");
        }
    }
    let late = picture("stagger.tsx", 47, json!({ "kind": "wave" }));
    assert!(late.lit(10, 30), "the cells beside a corner are lit before it");
    assert!(corners.iter().all(|&(x, y)| !late.lit(x, y)), "no corner is lit before the last delay");
    let end = picture("stagger.tsx", 49, json!({ "kind": "wave" }));
    assert!(corners.iter().all(|&(x, y)| end.lit(x, y)), "the corners light together");
}

#[test]
fn stagger_takes_one_delay_for_each_child_in_mount_order() {
    let shown = |frame| {
        let picture = picture("stagger.tsx", frame, json!({ "kind": "order" }));
        [20, 50, 80].map(|x| picture.lit(x, 50))
    };
    assert_eq!(shown(3), [false, true, false]);
    assert_eq!(shown(8), [false, true, true]);
    assert_eq!(shown(12), [true, true, true]);
    for (kind, message) in [
        ("short", "Stagger: delays has 2 entries, too few for child 3"),
        ("both", "Stagger: exactly one of each and delays must be given"),
        ("neither", "Stagger: exactly one of each and delays must be given"),
    ] {
        let error = still("stagger.tsx", Some(json!({ "kind": kind }))).expect_err("refused").to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

#[test]
fn line_art_generators_give_the_shapes_they_name() {
    still("lines.tsx", None).expect("renders");
}

#[test]
fn a_script_call_may_take_longer_than_an_embedded_app_gets() {
    still("slow-call.tsx", Some(json!({ "steps": 50_000_000 }))).expect("renders");
}

#[test]
fn the_largest_inputs_finish_inside_one_call() {
    let run = |kind: &str, call: &str| {
        still("limits.tsx", Some(json!({ "kind": kind, "call": call })))
            .unwrap_or_else(|error| panic!("{kind} {call}: {error}"));
    };
    for kind in ["scattered", "row", "column", "ring"] {
        run(kind, "cells");
        run(kind, "edges");
    }
    run("levels", "cells");
}

#[test]
fn growth_generators_give_the_shapes_they_name() {
    still("growth.tsx", None).expect("renders");
}

#[test]
fn formations_and_eases_land_where_they_should() {
    still("formations.tsx", None).expect("renders");
}

#[test]
fn a_streamline_follows_its_field() {
    let shown = picture("stagger.tsx", 0, json!({ "kind": "line" }));
    for (x, y) in [(80, 50), (71, 71), (50, 80), (29, 71)] {
        assert!(shown.lit(x, y), "no line at {x}, {y}");
    }
    assert!(!shown.lit(50, 20) && !shown.lit(50, 50), "the line stops after half a turn");
}

#[test]
fn curl_noise_cell_noise_and_fields_behave() {
    still("noise.tsx", None).expect("renders");
}

#[test]
fn a_moving_origin_leaves_a_trail_as_long_as_the_particles_live() {
    let trail = picture("emitter.tsx", 40, json!({ "kind": "trail" }));
    for x in [24, 100, 180] {
        assert!(trail.lit(x, 50), "no particle left at {x}");
    }
    assert!(!trail.lit(100, 20) && !trail.lit(195, 50), "a particle away from the path");
    let short = picture("emitter.tsx", 40, json!({ "kind": "short" }));
    assert!(short.lit(180, 50) && short.lit(128, 50), "the young particles stay");
    assert!(!short.lit(100, 50), "the old particles are gone");
}

#[test]
fn gravity_drag_and_toward_move_an_emitted_particle() {
    for (kind, there, not_there) in
        [("fall", (100, 90), (100, 40)), ("drag", (63, 100), (120, 100)), ("toward", (70, 70), (40, 40))]
    {
        let shown = picture("emitter.tsx", 30, json!({ "kind": kind }));
        assert!(shown.lit(there.0, there.1), "{kind}: no particle at {there:?}");
        assert!(!shown.lit(not_there.0, not_there.1), "{kind}: a particle at {not_there:?}");
    }
}

#[test]
fn turbulence_offsets_a_particle_by_the_curl_noise_at_its_path() {
    let swirl = curl2d(100.0 * 0.021, 100.0 * 0.021, 1.0, &Seed::Number(1));
    let [x, y] = [swirl[0], swirl[1]].map(|push| (100.0 + push * 60.0 * 0.5).round() as usize);
    assert!(x.abs_diff(100).max(y.abs_diff(100)) > 8, "the push is too small to see: {x}, {y}");
    let shown = picture("emitter.tsx", 30, json!({ "kind": "swirl" }));
    assert!(shown.lit(x, y), "no particle at {x}, {y}");
    assert!(!shown.lit(100, 100), "the particle stayed on its path");
}

#[test]
fn a_streak_reaches_back_along_its_path() {
    let shown = picture("emitter.tsx", 6, json!({ "kind": "streak" }));
    assert!(shown.lit(139, 100) && shown.lit(112, 100), "no tail behind the head");
    assert!(!shown.lit(95, 100) && !shown.lit(155, 100), "the streak is too long");
}

#[test]
fn an_emitter_draws_squares_and_images() {
    let square = picture("emitter.tsx", 3, json!({ "kind": "square" }));
    assert!(square.lit(91, 41) && square.lit(108, 58), "the corners of a square");
    let image = picture("emitter.tsx", 3, json!({ "kind": "image" }));
    assert!(image.lit(81, 31) && image.lit(118, 68) && !image.lit(75, 50), "the image fills its square");
}

#[test]
fn an_emitter_refuses_bad_settings() {
    for (kind, message) in [
        ("crowded", "<Emitter>: rate x life must be at most 5000 particles, got 5001"),
        ("dead", "<Emitter>: life must be a number from 0.01 to 600, got 0"),
        ("shape", "<Emitter>: shape must be circle, square or streak, got star"),
        ("still", "<Emitter>: colors takes from 1 to 16 colors, got 0"),
        ("lost", "<Emitter>: origin x must be a number from -1000000 to 1000000, got NaN"),
    ] {
        let error = still("emitter.tsx", Some(json!({ "kind": kind }))).expect_err("refused").to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

#[test]
fn every_emitter_frame_is_the_same_for_any_worker_count_and_start_frame() {
    if Command::new(ffmpeg_binary()).arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let hashes = |name: &str, frames: Option<FrameRange>, workers: usize| -> Vec<String> {
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion/emitter.tsx");
        let mut job = RenderJob::new(entry, dir.path().join(format!("{name}.mp4")));
        let list = dir.path().join(format!("{name}.txt"));
        job.props = Some(json!({ "kind": "spray" }));
        job.frames = Some(frames.unwrap_or_else(|| FrameRange::new(0, 40).expect("a range")).into());
        job.concurrency = Some(workers);
        job.frame_hashes = Some(list.clone());
        job.hardware = nsh_media::Hardware::Software;
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(list).expect("the hashes").lines().map(str::to_owned).collect()
    };
    let one = hashes("one", None, 1);
    assert_eq!(one.len(), 41);
    assert_eq!(one, hashes("four", None, 4));
    assert_eq!(hashes("alone", Some(FrameRange::new(40, 40).expect("a range")), 1), one[40..]);
    assert_ne!(one[20].split_whitespace().last(), one[40].split_whitespace().last(), "the spray moves");
}

fn seed_json(seed: &Seed) -> Value {
    match seed {
        Seed::Number(number) => json!(number),
        Seed::Text(text) => json!(text),
    }
}

fn point(at: usize) -> [f64; 3] {
    const EDGES: [f64; 10] = [0.0, -1.0, 1.0, 255.0, -256.0, 512.0, 1e9 + 0.5, -1e12 - 0.25, 4_294_967_301.0, 1e-9];
    if at < EDGES.len() * 3 {
        return [EDGES[at % 10], EDGES[(at + 3) % 10], EDGES[(at / 10 + at) % 10]];
    }
    let mut next = mulberry32(u32::try_from(at).expect("a small index"));
    let spread = if at.is_multiple_of(5) { 1e5 } else { 40.0 };
    let mut axis = || (next() - 0.5) * spread;
    let whole = at.is_multiple_of(7);
    [axis(), axis(), axis()].map(|value| if whole { value.floor() } else { value })
}

fn fields() -> Vec<(Value, Vec<FieldSpec>)> {
    let wind = (json!({ "type": "wind", "x": 3.5, "y": -0.1 }), FieldSpec::Wind { x: 3.5, y: -0.1, z: 0.0 });
    let gust = (json!({ "type": "wind", "x": 0.2, "y": 0.3, "z": 0.7 }), FieldSpec::Wind { x: 0.2, y: 0.3, z: 0.7 });
    let swirl = (
        json!({ "type": "noise", "scale": 0.013, "strength": 61.7, "speed": 0.37, "seed": "smoke" }),
        FieldSpec::Noise { scale: 0.013, strength: 61.7, speed: 0.37, seed: Seed::from("smoke") },
    );
    let still = (
        json!({ "type": "noise", "scale": 0.4, "strength": -2.0 }),
        FieldSpec::Noise { scale: 0.4, strength: -2.0, speed: 0.0, seed: Seed::default() },
    );
    let vortex = (
        json!({ "type": "vortex", "x": 3.0, "y": -4.0, "strength": 90.0, "radius": 55.0 }),
        FieldSpec::Vortex { x: 3.0, y: -4.0, strength: 90.0, radius: 55.0 },
    );
    let pull = (
        json!({ "type": "point", "x": -5.0, "y": 2.0, "z": 1.5, "strength": 33.3, "radius": 61.0 }),
        FieldSpec::Point { x: -5.0, y: 2.0, z: 1.5, strength: 33.3, radius: 61.0 },
    );
    let push = (
        json!({ "type": "point", "x": 0.0, "y": 0.0, "strength": -12.0, "radius": 30.0 }),
        FieldSpec::Point { x: 0.0, y: 0.0, z: 0.0, strength: -12.0, radius: 30.0 },
    );
    let all = [wind, gust, swirl, still, vortex, pull, push];
    let mut out: Vec<(Value, Vec<FieldSpec>)> =
        all.iter().map(|(data, spec)| (json!([data]), vec![spec.clone()])).collect();
    out.push((
        Value::Array(all.iter().map(|(data, _)| data.clone()).collect()),
        all.iter().map(|(_, spec)| spec.clone()).collect(),
    ));
    out
}

#[test]
fn the_rust_noise_has_the_same_bits_as_the_tsx_noise() {
    let seeds = [Seed::Number(0), Seed::Number(7), Seed::Number(u32::MAX), Seed::from("a"), Seed::from("s\u{1f30a}e")];
    let numbers = [0_u32, 7, 123_456, u32::MAX];
    let mut randoms = Vec::new();
    for seed in &seeds {
        let mut next = mulberry32(supermotion_3d::noise::hash_seed(seed));
        randoms.push(json!([seed_json(seed), [next(), next(), next(), next()]]));
    }
    let (mut flat, mut solid, mut layered, mut swirls, mut swirls3) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for at in 0..600 {
        let [x, y, z] = point(at);
        let number = numbers[at % numbers.len()];
        let seed = &seeds[at % seeds.len()];
        flat.push(json!([x, y, number, noise2d(x, y, number)]));
        solid.push(json!([x, y, z, number, noise3d(x, y, z, number)]));
        let options = FbmOptions {
            octaves: 1 + u32::try_from(at % 6).expect("small"),
            lacunarity: 2.1,
            gain: 0.55,
            seed: number,
        };
        layered.push(json!([
            x,
            y,
            { "octaves": options.octaves, "lacunarity": options.lacunarity, "gain": options.gain, "seed": number },
            fbm(x, y, &options),
        ]));
        swirls.push(json!([x, y, z, seed_json(seed), curl2d(x, y, z, seed)]));
        swirls3.push(json!([x, y, z, seed_json(seed), curl3d(x, y, z, seed)]));
    }
    layered.push(json!([0.3, 0.7, {}, fbm(0.3, 0.7, &FbmOptions::default())]));
    let forces: Vec<Value> = fields()
        .into_iter()
        .map(|(data, specs)| {
            let samples: Vec<Value> = (0..300)
                .map(|at| {
                    let [x, y, z] = if at < 2 { [0.0, 0.0, 0.0] } else { point(at).map(|value| value % 97.0) };
                    let time = at as f64 * 0.041;
                    json!([x, y, z, time, field(&specs, x, y, z, time)])
                })
                .collect();
            json!([data, samples])
        })
        .collect();
    let props = json!({
        "randoms": randoms,
        "noise2d": flat,
        "noise3d": solid,
        "fbm": layered,
        "curl2d": swirls,
        "curl3d": swirls3,
        "fields": forces,
    });
    still("parity.tsx", Some(props)).expect("the TSX noise equals the Rust noise");
}

fn grey(shown: &Picture, x: usize, y: usize) -> u8 {
    shown.pixels[(y * shown.width + x) * shown.pixels.len() / (shown.width * shown.width)]
}

fn water(kind: &str, frame: u32) -> Picture {
    picture("ripple.tsx", frame, json!({ "kind": kind }))
}

fn every(shown: &Picture) -> Vec<u8> {
    (0..shown.width * shown.width).map(|at| grey(shown, at % shown.width, at / shown.width)).collect()
}

#[test]
fn a_grid_track_shows_in_an_img_and_on_a_3d_map() {
    let flat = water("img", 3);
    assert!(grey(&flat, 45, 45) > 250, "the raised water is the high colour");
    assert_eq!(grey(&flat, 120, 45), 128, "still water is half way between the colours");
    assert_eq!(grey(&flat, 45, 120), 128);
    let solid = water("map", 3);
    let [mark, right, above] = [(45, 115), (115, 115), (45, 45)].map(|(x, y)| grey(&solid, x, y));
    assert!(mark > 180 && right.abs_diff(above) < 4 && mark - right > 60, "{mark} {right} {above}");
}

#[test]
fn a_moving_disc_leaves_a_wake_and_a_standing_one_does_not() {
    let calm = every(&water("calm", 30));
    assert!(calm.iter().all(|&value| value == calm[0]), "nothing disturbs the water");
    assert!(every(&water("standing", 30)) == calm, "a disc that stands still pushes nothing");
    let wake = water("wake", 30);
    let disturbed = (30..90).filter(|&x| grey(&wake, x, 80).abs_diff(calm[0]) > 8).count();
    assert!(disturbed > 10, "only {disturbed} pixels behind the disc moved");
}

#[test]
fn an_image_sets_the_first_height_of_the_water() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let image = dir.path().join("start.svg");
    std::fs::write(
        &image,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect x="8" width="8" height="16" fill="#ffffff"/></svg>"##,
    )
    .expect("writes the image");
    let shown = picture("ripple.tsx", 0, json!({ "kind": "picture", "image": image }));
    assert_eq!((grey(&shown, 40, 80), grey(&shown, 120, 80)), (128, 255));
}

#[test]
fn drops_repeat_with_their_seed_and_change_with_another() {
    let drops = |seed: &str| every(&picture("ripple.tsx", 20, json!({ "kind": "drops", "seed": seed })));
    let first = drops("a");
    assert!(first.iter().any(|&value| value != first[0]), "no drop fell");
    assert!(first == drops("a"), "the same seed gives the same water");
    assert!(first != drops("b"), "another seed gives other water");
}

#[test]
fn water_is_the_same_for_any_worker_count_and_start_frame() {
    if Command::new(ffmpeg_binary()).arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let hashes = |name: &str, frames: Option<FrameRange>, workers: usize| -> Vec<String> {
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion/ripple.tsx");
        let mut job = RenderJob::new(entry, dir.path().join(format!("{name}.mp4")));
        let list = dir.path().join(format!("{name}.txt"));
        job.props = Some(json!({ "kind": "wake" }));
        job.frames = frames.map(Into::into);
        job.concurrency = Some(workers);
        job.frame_hashes = Some(list.clone());
        job.hardware = nsh_media::Hardware::Software;
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(list).expect("the hashes").lines().map(str::to_owned).collect()
    };
    let one = hashes("one", None, 1);
    assert_eq!(one.len(), 40);
    assert_eq!(one, hashes("four", None, 4));
    assert_eq!(hashes("late", Some(FrameRange::new(30, 39).expect("a range")), 2), one[30..]);
    assert_ne!(one[10].split_whitespace().last(), one[30].split_whitespace().last(), "the water moves");
}

#[test]
fn water_refuses_bad_settings() {
    for (kind, message) in [
        ("crowded", "gridSim: width x height must be at most 262144 cells, got 480000"),
        ("narrow", "gridSim: width must be a whole number from 16 to 1024, got 8"),
        ("rule", r#"gridSim: rule must be one of "ripple", "life", "reaction-diffusion", "smoke", got "lenia""#),
        ("field", "gridSim: feed is not a field"),
        ("fast", "gridSim: speed must be a number from 0 to 0.7, got 0.9"),
        ("eager", "gridSim: stepsPerFrame must be a whole number from 1 to 64, got 65"),
        ("lost", "gridSim: obstacles[0].path is empty"),
        ("sizeless", "gridSim: obstacles[0].radius must be a number from 0.5 to 1024, got nothing"),
        ("rateless", "gridSim: drops.rate must be a number from 0 to 1000, got nothing"),
        ("weak", "gridSim: drops.strength must be a number from -10 to 10, got nothing"),
        ("colour", r#"gridSim: colors[1] is not a colour: "wet""#),
        ("poses", r#"bake "water": track "water" holds poses, not a grid"#),
        ("nan", r#"bake "water": image frame must be a finite number, got NaN"#),
    ] {
        let error = still("ripple.tsx", Some(json!({ "kind": kind }))).expect_err(kind).to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

fn cells(kind: &str, frame: u32) -> Picture {
    picture("cells.tsx", frame, json!({ "kind": kind }))
}

fn alive(shown: &Picture) -> Vec<(usize, usize)> {
    (0..16)
        .flat_map(|row| (0..16).map(move |column| (column, row)))
        .filter(|&(column, row)| grey(shown, column * 10 + 5, row * 10 + 5) > 128)
        .collect()
}

#[test]
fn a_blinker_has_period_two() {
    let flat = [(6, 7), (7, 7), (8, 7)];
    assert_eq!(alive(&cells("blinker", 0)), flat);
    assert_eq!(alive(&cells("blinker", 1)), [(7, 6), (7, 7), (7, 8)]);
    assert_eq!(alive(&cells("blinker", 2)), flat);
}

#[test]
fn life_follows_its_edges_and_its_rule_numbers() {
    assert_eq!(alive(&cells("across", 1)), [(0, 6), (0, 7), (0, 8)], "the edges join");
    assert_eq!(alive(&cells("fenced", 1)), [], "without wrap the two sides do not meet");
    assert_eq!(alive(&cells("barren", 1)), []);
}

#[test]
fn a_random_start_repeats_with_its_seed_and_a_disc_stamps_live_cells() {
    let soup = |seed: &str| alive(&picture("cells.tsx", 0, json!({ "kind": "soup", "seed": seed })));
    let first = soup("a");
    assert!((60..150).contains(&first.len()), "{} of 256 cells", first.len());
    assert_eq!(first, soup("a"));
    assert_ne!(first, soup("b"));
    assert_eq!(alive(&cells("stamped", 0)), []);
    assert!(alive(&cells("stamped", 10)).contains(&(12, 3)), "the disc has arrived");
}

#[test]
fn life_refuses_bad_settings() {
    for (kind, message) in [
        ("crowd", "gridSim: birth[0] must be a whole number from 0 to 8, got 9"),
        ("listless", "gridSim: survive must be a list, got 3"),
        ("round", r#"gridSim: wrap must be true or false, got "yes""#),
        ("water", "gridSim: damping is not a field of rule life"),
        ("thick", "gridSim: start.density must be a number from 0 to 1, got 2"),
        ("smoky", "gridSim: obstacles[0].emit is not a field"),
    ] {
        let error = still("cells.tsx", Some(json!({ "kind": kind }))).expect_err(kind).to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

fn lit_cells(kind: &str, frame: u32) -> Vec<(usize, usize)> {
    let shown = cells(kind, frame);
    (0..64)
        .flat_map(|row| (0..64).map(move |column| (column, row)))
        .filter(|&(column, row)| grey(&shown, (column * 5 + 2) / 2, (row * 5 + 2) / 2) > 128)
        .collect()
}

fn furthest(cells: &[(usize, usize)]) -> f64 {
    cells.iter().map(|&(x, y)| (x as f64 - 31.5).hypot(y as f64 - 31.5)).fold(0.0, f64::max)
}

#[test]
fn the_default_feed_and_kill_spread_from_a_seed_circle() {
    let start = furthest(&lit_cells("coral", 0));
    let grown = furthest(&lit_cells("coral", 19));
    assert!(start < 6.0 && grown > start + 6.0, "from {start} to {grown}");
    assert_eq!(lit_cells("starved", 19), [], "too little feed and too much kill");
    assert_eq!(lit_cells("sterile", 19), [], "nothing was seeded");
    assert!(lit_cells("trailed", 19).iter().any(|&(x, y)| x < 24 && y < 20), "the disc leaves chemical behind");
}

#[test]
fn reaction_diffusion_refuses_bad_settings() {
    for (kind, message) in [
        ("rich", "gridSim: feed must be a number from 0 to 0.1, got 0.2"),
        ("deadly", "gridSim: kill must be a number from 0 to 0.1, got -1"),
        ("born", "gridSim: birth is not a field of rule reaction-diffusion"),
    ] {
        let error = still("cells.tsx", Some(json!({ "kind": kind }))).expect_err(kind).to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

fn smoke(kind: &str, frame: u32) -> Vec<u8> {
    let shown = cells(kind, frame);
    (0..64 * 64).map(|at| grey(&shown, (at % 64 * 5 + 2) / 2, (at / 64 * 5 + 2) / 2)).collect()
}

fn amount(smoke: &[u8], columns: std::ops::Range<usize>, rows: std::ops::Range<usize>) -> u32 {
    rows.flat_map(|row| columns.clone().map(move |column| u32::from(smoke[row * 64 + column]))).sum()
}

#[test]
fn smoke_rises_and_is_deflected_by_a_disc() {
    let free = smoke("rising", 19);
    let (above, below) = (amount(&free, 0..64, 20..40), amount(&free, 0..64, 61..64));
    assert!(above > 2000 && above > below * 10, "{above} above, {below} below");
    let blocked = smoke("deflected", 19);
    assert_eq!(amount(&blocked, 29..36, 31..38), 0, "no smoke inside the disc");
    let beside = |smoke: &[u8]| amount(smoke, 0..23, 24..44) + amount(smoke, 42..64, 24..44);
    assert!(beside(&blocked) > beside(&free) * 2 + 500, "{} {}", beside(&blocked), beside(&free));
}

#[test]
fn smoke_stays_without_lift_fades_and_is_pushed_by_a_disc() {
    let puff = smoke("hanging", 0);
    assert!(amount(&puff, 26..39, 26..39) > 20_000);
    assert!(puff == smoke("hanging", 19), "nothing moves it");
    let faded = smoke("fading", 19);
    assert!(amount(&faded, 0..64, 0..64) * 4 < amount(&puff, 0..64, 0..64));
    let swept = smoke("swept", 19);
    assert!(amount(&swept, 39..64, 0..64) > amount(&puff, 39..64, 0..64) + 2000, "the disc carries smoke along");
}

#[test]
fn smoke_refuses_bad_settings() {
    for (kind, message) in [
        ("loud", "gridSim: obstacles[0].emit must be a number from 0 to 1, got 2"),
        ("hasty", "gridSim: iterations must be a whole number from 1 to 80, got 0"),
        ("eternal", "gridSim: dissipation must be a number from 0 to 1, got 1.5"),
        ("heavy", "gridSim: buoyancy must be a number from -10 to 10, got 50"),
        ("wrapped", "gridSim: wrap is not a field of rule smoke"),
    ] {
        let error = still("cells.tsx", Some(json!({ "kind": kind }))).expect_err(kind).to_string();
        assert!(error.contains(message), "{kind}: {error}");
    }
}

#[test]
fn every_grid_rule_is_the_same_for_any_worker_count_and_start_frame() {
    if Command::new(ffmpeg_binary()).arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    for kind in ["soup", "coral", "deflected"] {
        let hashes = |name: &str, frames: Option<FrameRange>, workers: usize| -> Vec<String> {
            let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion/cells.tsx");
            let mut job = RenderJob::new(entry, dir.path().join(format!("{kind}-{name}.mp4")));
            let list = dir.path().join(format!("{kind}-{name}.txt"));
            job.props = Some(json!({ "kind": kind }));
            job.frames = frames.map(Into::into);
            job.concurrency = Some(workers);
            job.frame_hashes = Some(list.clone());
            job.hardware = nsh_media::Hardware::Software;
            render(&job, |_| {}).expect("renders");
            std::fs::read_to_string(list).expect("the hashes").lines().map(str::to_owned).collect()
        };
        let one = hashes("one", None, 1);
        assert_eq!(one.len(), 20);
        assert_eq!(one, hashes("eight", None, 8), "{kind}");
        assert_eq!(hashes("late", Some(FrameRange::new(12, 19).expect("a range")), 2), one[12..], "{kind}");
        assert_ne!(one[2].split_whitespace().last(), one[19].split_whitespace().last(), "{kind} moves");
    }
}
