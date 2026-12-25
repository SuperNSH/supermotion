use std::path::PathBuf;

use supermotion::{Error, FrameRange, FramesJob, StillJob, render_frames, render_still};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const YELLOW: [u8; 3] = [255, 255, 0];
const WIDTH: u32 = 320;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transitions").join(name)
}

fn still(entry: &str, id: &str, frame: u32) -> Result<Vec<u8>, Error> {
    still_at_rate(entry, id, frame, None)
}

fn still_at_rate(entry: &str, id: &str, frame: u32, fps: Option<f64>) -> Result<Vec<u8>, Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture(entry), &output);
    job.composition = Some(id.to_owned());
    job.frame = frame;
    job.fps = fps;
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&output).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.width, WIDTH, "the composition is 320 points wide");
    pixels.truncate(info.buffer_size());
    Ok(pixels)
}

fn colour_at(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let offset = ((y * WIDTH + x) * 4) as usize;
    [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
}

fn assert_colour(pixels: &[u8], x: u32, y: u32, expected: [u8; 3], what: &str) {
    let actual = colour_at(pixels, x, y);
    let near = actual.iter().zip(expected).all(|(a, e)| (i32::from(*a) - i32::from(e)).abs() <= 4);
    assert!(near, "{what}: pixel ({x}, {y}) is {actual:?}, expected {expected:?}");
}

fn still_at(entry: &str, id: &str, frame: u32) -> Vec<u8> {
    still(entry, id, frame).expect("the composition renders")
}

fn still_at_fps(entry: &str, id: &str, frame: u32, fps: f64) -> Vec<u8> {
    still_at_rate(entry, id, frame, Some(fps)).expect("the composition renders at the given rate")
}

fn frames_at_concurrency(entry: &str, id: &str, first: u32, last: u32, concurrency: usize) -> Vec<Vec<u8>> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = dir.path().join("frames");
    let mut job = FramesJob::new(fixture(entry), &output);
    job.composition = Some(id.to_owned());
    job.frames = Some(FrameRange::new(first, last).expect("an ordered frame range").into());
    job.concurrency = Some(concurrency);
    render_frames(&job, |_| {}).expect("the frames render");
    (first..=last)
        .map(|frame| std::fs::read(output.join(format!("frame-{frame:05}.png"))).expect("a frame file"))
        .collect()
}

const CUSTOM: &str = "custom.tsx";

#[test]
fn a_custom_step_wipe_shows_both_scenes_half_way() {
    let mid = still_at(CUSTOM, "wipe", 20);
    assert_colour(&mid, 80, 90, BLUE, "left of the edge is the incoming scene");
    assert_colour(&mid, 240, 90, RED, "right of the edge is the outgoing scene");
    assert_colour(&still_at(CUSTOM, "wipe", 10), 160, 90, RED, "the transition starts on the outgoing scene");
    assert_colour(&still_at(CUSTOM, "wipe", 30), 160, 90, BLUE, "and settles on the incoming scene");
}

#[test]
fn a_custom_transition_reads_its_params() {
    let mid = still_at(CUSTOM, "params", 20);
    assert_colour(&mid, 160, 10, GREEN, "the colour param");
    assert_colour(&mid, 40, 90, BLUE, "left of the edge param");
    assert_colour(&mid, 120, 90, RED, "right of the edge param");
}

#[test]
fn a_custom_transition_is_the_same_on_one_and_four_workers_and_alone() {
    let one = frames_at_concurrency(CUSTOM, "wipe", 8, 32, 1);
    let four = frames_at_concurrency(CUSTOM, "wipe", 8, 32, 4);
    assert!(one == four, "1 and 4 workers draw the same frames");
    let alone = frames_at_concurrency(CUSTOM, "wipe", 20, 20, 1);
    assert!(alone[0] == one[12], "frame 20 alone equals frame 20 in a run");
}

#[test]
fn a_custom_transition_that_cannot_render_fails_by_name() {
    for (id, needles) in [
        ("timed", ["item 1's transition", "nsh.time counts from when the frame was first drawn"]),
        ("broken", ["item 1's transition", "does not compile"]),
        ("bad-param", ["item 1's transition", "\"turns\" must be"]),
        ("with-direction", ["\"step-wipe\"", "takes no direction"]),
        ("wrong-type", ["item 1's transition", "uniform `edge` is a `f32`"]),
        ("misspelled", ["item 1's transition", "uniform `egde`"]),
        ("missing", ["item 1's transition", "uniform `edge` has no value"]),
    ] {
        let error = still(CUSTOM, id, 20).expect_err(id).to_string();
        assert!(needles.iter().all(|needle| error.contains(needle)), "{id}: {error}");
    }
}

const TYPES: &str = "types.tsx";
const CAMERA: &str = "camera.tsx";

#[test]
fn every_transition_starts_on_the_outgoing_scene_and_settles_on_the_incoming_one() {
    let types = [
        "iris",
        "clock-wipe",
        "blinds",
        "barn-door",
        "circle-reveal",
        "diagonal-default",
        "diagonal-wipe",
        "flip",
        "cube",
        "push",
        "slide-fade",
        "blur",
        "blur-slide",
        "glitch",
        "slide-corner",
        "wipe-corner",
        "wipe-diagonal",
        "linear-eased",
        "dip",
        "dissolve",
        "ripple",
        "swirl",
        "burn",
        "pixelate",
        "whip",
        "light-leak",
        "matte",
    ];
    for id in types {
        let start = still_at(TYPES, id, 10);
        assert_colour(&start, 160, 90, RED, &format!("{id} starts on the outgoing scene"));
        let settled = still_at(TYPES, id, 30);
        assert_colour(&settled, 160, 90, BLUE, &format!("{id} settles on the incoming scene"));
        assert_colour(&settled, 2, 2, BLUE, &format!("{id} covers the whole frame when settled"));
    }
}

#[test]
fn a_whip_and_a_light_leak_start_and_end_exactly_on_the_scenes() {
    for id in ["whip", "light-leak"] {
        for (edge, scene) in [(10, 0), (30, 35)] {
            let pixels = still_at(TYPES, id, edge);
            let plain = still_at(TYPES, id, scene);
            let worst = pixels.iter().zip(&plain).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(worst <= Some(1), "{id} at frame {edge} is the plain scene, off by {worst:?}");
        }
    }
}

const WHIP: &str = "whip.tsx";

fn stripe_contrast(pixels: &[u8], channel: usize, columns: std::ops::Range<u32>) -> u8 {
    let values: Vec<u8> = columns.map(|x| colour_at(pixels, x, 90)[channel]).collect();
    values.iter().max().expect("a column") - values.iter().min().expect("a column")
}

#[test]
fn a_whip_smears_the_two_scenes_across_the_cut() {
    let slide = still_at(WHIP, "slide", 20);
    let whip = still_at(WHIP, "whip", 20);
    for (channel, columns, scene) in [(2, 60..100, "incoming"), (0, 220..260, "outgoing")] {
        let sharp = stripe_contrast(&slide, channel, columns.clone());
        assert!(sharp > 250, "a slide keeps the {scene} stripes sharp: {sharp}");
        let smeared = stripe_contrast(&whip, channel, columns);
        assert!(smeared < 100, "a whip smears the {scene} stripes: {smeared}");
    }
    let edge = still_at(WHIP, "whip", 10);
    assert!(stripe_contrast(&edge, 0, 60..100) > 250, "the stripes are sharp before the whip moves");
}

#[test]
fn a_whip_and_a_light_leak_are_the_same_on_one_and_four_workers() {
    for (entry, id) in [(WHIP, "whip"), (TYPES, "light-leak")] {
        assert!(frames_at_concurrency(entry, id, 12, 28, 1) == frames_at_concurrency(entry, id, 12, 28, 4), "{id}");
    }
}

#[test]
fn a_light_leak_adds_its_colour_over_the_cut() {
    let [_, green, _] = colour_at(&still_at(TYPES, "light-leak-green", 20), 160, 60);
    assert!(green > 120, "the leak peaks half way: {green}");
    let error = still(TYPES, "light-leak-direction", 20).expect_err("a light leak has no direction");
    assert!(error.to_string().contains("takes no direction"), "{error}");
}

const MATTE: &str = "matte.tsx";

#[test]
fn a_matte_wipes_from_its_dark_parts_to_its_light_parts() {
    for (id, red_at_both_ends) in [("gradient", true), ("hard", true), ("element", true), ("image", false)] {
        assert_colour(&still_at(MATTE, id, 10), 8, 90, RED, &format!("{id} starts on the outgoing scene"));
        assert_colour(&still_at(MATTE, id, 10), 312, 90, RED, &format!("{id} starts on the outgoing scene"));
        assert_colour(&still_at(MATTE, id, 30), 312, 90, BLUE, &format!("{id} settles on the incoming scene"));
        let mid = still_at(MATTE, id, 20);
        let (first, last) = if red_at_both_ends { (40, 280) } else { (280, 40) };
        assert_colour(&mid, first, 90, BLUE, &format!("{id} reveals the dark side first"));
        assert_colour(&mid, last, 90, RED, &format!("{id} reveals the light side last"));
    }
    let hard = still_at(MATTE, "hard", 20);
    assert_colour(&hard, 150, 90, BLUE, "a hard edge sits half way");
    assert_colour(&hard, 170, 90, RED, "a hard edge sits half way");
    let [red, _, blue] = colour_at(&still_at(MATTE, "gradient", 20), 160, 90);
    assert!((60..=195).contains(&red) && (60..=195).contains(&blue), "softness blends the edge: {red} {blue}");
}

#[test]
fn a_matte_is_the_same_on_one_and_four_workers() {
    for id in ["gradient", "image"] {
        assert!(frames_at_concurrency(MATTE, id, 12, 28, 1) == frames_at_concurrency(MATTE, id, 12, 28, 4), "{id}");
        assert!(
            frames_at_concurrency(MATTE, id, 20, 20, 1)[0] == frames_at_concurrency(MATTE, id, 12, 28, 4)[8],
            "{id} alone"
        );
    }
}

#[test]
fn a_matte_option_that_does_not_fit_is_named() {
    for (id, needle) in [
        ("missing", "\"matte\" needs a matte"),
        ("number", "\"matte\" needs a matte"),
        ("object", "\"matte\" needs a matte"),
        ("soft", "softness must be a number from 0 to 1"),
        ("direction", "takes no direction"),
        ("elsewhere", "only \"matte\" takes a matte"),
        ("soft-elsewhere", "only \"matte\" takes a softness"),
    ] {
        let error = still(MATTE, id, 20).expect_err(id).to_string();
        assert!(error.contains(needle), "{id}: {error}");
    }
}

#[test]
fn a_cut_shows_the_incoming_scene_at_once_and_hides_the_outgoing_one() {
    assert_colour(&still_at(TYPES, "none", 9), 160, 90, RED, "before the cut");
    assert_colour(&still_at(TYPES, "none", 10), 160, 90, BLUE, "at the cut");
}

#[test]
fn a_spring_timed_transition_settles_within_the_series() {
    assert_colour(&still_at(TYPES, "spring-slide", 0), 160, 90, RED, "before the spring starts");
    assert_colour(&still_at(TYPES, "spring-slide", 60), 160, 90, BLUE, "after the spring settles");
}

#[test]
fn a_spring_transition_is_timed_at_the_fps_override() {
    assert_colour(&still_at(TYPES, "spring-fps", 60), 160, 90, RED, "at 30 fps the incoming scene has not started");
    assert_colour(&still_at_fps(TYPES, "spring-fps", 60, 60.0), 160, 90, BLUE, "at 60 fps the spring has more frames");
}

#[test]
fn an_iris_opens_from_the_centre() {
    assert_colour(&still_at(TYPES, "iris", 10), 160, 90, RED, "the iris has not opened");
    let mid = still_at(TYPES, "iris", 20);
    assert_colour(&mid, 160, 90, BLUE, "the centre is inside the iris");
    assert_colour(&mid, 2, 2, RED, "the corner is outside the iris");
}

#[test]
fn a_clock_wipe_sweeps_clockwise_from_its_direction() {
    let mid = still_at(TYPES, "clock-wipe", 20);
    assert_colour(&mid, 250, 90, BLUE, "the sweep covers the right half from the top");
    assert_colour(&mid, 70, 90, RED, "the sweep has not reached the left half");
}

#[test]
fn blinds_open_each_slat_from_its_leading_edge() {
    let mid = still_at(TYPES, "blinds", 20);
    assert_colour(&mid, 8, 90, BLUE, "the leading edge of the first slat is open");
    assert_colour(&mid, 24, 90, RED, "the far edge of the first slat is shut");
}

#[test]
fn a_barn_door_opens_from_the_centre_line() {
    let mid = still_at(TYPES, "barn-door", 20);
    assert_colour(&mid, 160, 90, BLUE, "the middle of the opening");
    assert_colour(&mid, 20, 90, RED, "left of the opening");
    assert_colour(&mid, 300, 90, RED, "right of the opening");
}

#[test]
fn a_circle_reveal_grows_from_the_corner_of_its_direction() {
    let mid = still_at(TYPES, "circle-reveal", 20);
    assert_colour(&mid, 10, 10, BLUE, "near the top-left origin");
    assert_colour(&mid, 300, 170, RED, "far from the top-left origin");
}

#[test]
fn a_diagonal_wipe_starts_from_the_top_left_corner_by_default() {
    let mid = still_at(TYPES, "diagonal-default", 20);
    assert_colour(&mid, 10, 10, BLUE, "the top-left corner is revealed first");
    assert_colour(&mid, 310, 170, RED, "the bottom-right corner is revealed last");
}

#[test]
fn a_slide_takes_a_diagonal_direction_from_its_corner() {
    let mid = still_at(TYPES, "slide-corner", 20);
    assert_colour(&mid, 240, 45, BLUE, "the top-right quadrant is the incoming scene");
    assert_colour(&mid, 80, 135, RED, "the bottom-left quadrant is still the outgoing scene");
}

#[test]
fn a_corner_wipe_grows_from_its_corner() {
    let mid = still_at(TYPES, "wipe-corner", 20);
    assert_colour(&mid, 60, 135, BLUE, "the bottom-left corner is revealed");
    assert_colour(&mid, 250, 20, RED, "the top-right corner is not yet revealed");
}

#[test]
fn a_push_dims_the_outgoing_scene_as_it_leaves() {
    let mid = still_at(TYPES, "push", 20);
    assert_colour(&mid, 80, 90, BLUE, "the incoming scene pushes in from the left");
    let outgoing = colour_at(&mid, 240, 90);
    assert!(outgoing[0] > 150 && outgoing[0] < 250 && outgoing[2] == 0, "dimmed red, got {outgoing:?}");
}

#[test]
fn a_blur_fades_the_incoming_scene_over_the_outgoing_one_at_the_midpoint() {
    assert_colour(
        &still_at(TYPES, "blur", 20),
        160,
        90,
        [127, 0, 127],
        "the incoming scene is half way over the outgoing one",
    );
}

#[test]
fn a_dip_passes_through_its_colour_between_the_scenes() {
    assert_colour(&still_at(TYPES, "dip", 20), 160, 90, GREEN, "the dip colour is under both scenes");
}

#[test]
fn an_overlay_shows_only_while_its_transition_runs() {
    assert_colour(&still_at(TYPES, "overlay", 5), 160, 5, RED, "before the transition");
    assert_colour(&still_at(TYPES, "overlay", 20), 160, 5, YELLOW, "during the transition");
    assert_colour(&still_at(TYPES, "overlay", 35), 160, 5, BLUE, "after the transition");
}

#[test]
fn use_transition_progress_follows_linear_timing_and_easing() {
    let linear = still_at(TYPES, "gauge", 20);
    assert_colour(&linear, 100, 90, GREEN, "the progress is half way at the midpoint");
    assert_colour(&linear, 250, 90, BLUE, "the progress has not reached the right side");
    let eased = still_at(TYPES, "gauge-eased", 20);
    assert_colour(&eased, 60, 90, GREEN, "the eased progress is a quarter at the midpoint");
    assert_colour(&eased, 120, 90, BLUE, "the eased progress has not reached 120 points");
}

#[test]
fn a_glitch_renders_the_same_frame_every_time() {
    assert_eq!(still_at(TYPES, "glitch", 15), still_at(TYPES, "glitch", 15));
}

#[test]
fn a_glitch_wraps_its_bands_so_no_edge_goes_black() {
    for id in ["glitch", "glitch-seed-1"] {
        let pixels = still_at(TYPES, id, 15);
        for y in (0..180).step_by(10) {
            for x in (0..WIDTH).step_by(8) {
                let colour = colour_at(&pixels, x, y);
                assert!(colour.iter().any(|value| *value > 12), "{id}: pixel ({x}, {y}) is black");
            }
        }
    }
}

#[test]
fn a_glitch_seed_changes_the_bands() {
    assert_ne!(still_at(TYPES, "glitch-seed-1", 15), still_at(TYPES, "glitch-seed-2", 15));
}

#[test]
fn a_glitch_splits_the_channels_of_its_shifted_bands() {
    let split = [12, 15, 18, 22].iter().any(|&frame| {
        let pixels = still_at(TYPES, "glitch", frame);
        (0..180).flat_map(|y| (0..WIDTH).map(move |x| (x, y))).any(|(x, y)| {
            let [r, g, b] = colour_at(&pixels, x, y);
            r > 200 && g < 80 && b > 200
        })
    });
    assert!(split, "the white marker's red and blue are pulled apart into magenta somewhere");
}

#[test]
fn a_glitch_frame_range_is_the_same_at_any_painter_count() {
    let one = frames_at_concurrency(TYPES, "glitch", 10, 30, 1);
    let eight = frames_at_concurrency(TYPES, "glitch", 10, 30, 8);
    assert_eq!(one.len(), eight.len());
    for (offset, (single, many)) in one.iter().zip(&eight).enumerate() {
        assert!(single == many, "frame {} differs between one and eight painters", 10 + offset);
    }
}

#[test]
fn a_blur_keeps_the_frame_edges_as_bright_as_its_middle() {
    let mid = still_at(TYPES, "blur", 20);
    let centre = colour_at(&mid, 160, 90);
    for (x, y) in [(0, 0), (1, 90), (318, 90), (319, 179)] {
        assert_colour(&mid, x, y, centre, "the blurred edge falls outside the frame");
    }
}

#[test]
fn a_flip_passes_through_edge_on_at_the_swap() {
    let before = still_at(TYPES, "flip", 19);
    assert_colour(&before, 160, 90, RED, "the outgoing card is still turning at the centre");
    assert_colour(&before, 5, 90, BLACK, "the outgoing card is too narrow to reach the edge");
    let after = still_at(TYPES, "flip", 21);
    assert_colour(&after, 160, 90, BLUE, "the incoming card is turning in at the centre");
    assert_colour(&after, 5, 90, BLACK, "the incoming card is too narrow to reach the edge");
}

#[test]
fn a_wipe_beside_a_glitch_stays_pinned_to_its_edge() {
    let right = still_at(TYPES, "wipe-glitch-right", 25);
    assert_colour(&right, 100, 90, RED, "the outgoing scene is left of the reveal");
    assert_colour(&right, 220, 90, WHITE, "the marker is where the scene puts it, inside the reveal");
    let bottom = still_at(TYPES, "wipe-glitch-bottom", 25);
    assert_colour(&bottom, 220, 85, RED, "the outgoing scene is above the reveal");
    assert_colour(&bottom, 220, 115, WHITE, "the marker is where the scene puts it, inside the reveal");
}

#[test]
fn a_dip_takes_an_rgb_colour() {
    assert_colour(&still_at(TYPES, "dip-rgb", 20), 160, 90, GREEN, "the rgb dip colour is under both scenes");
}

#[test]
fn a_dissolve_mixes_the_two_scenes_grain_by_grain() {
    let mid = still_at(TYPES, "dissolve", 20);
    let row: Vec<[u8; 3]> = (0..WIDTH).map(|x| colour_at(&mid, x, 90)).collect();
    assert!(row.iter().any(|c| c[0] > 200 && c[2] < 60), "some grains are still the outgoing scene");
    assert!(row.iter().any(|c| c[2] > 200 && c[0] < 60), "some grains are already the incoming scene");
}

#[test]
fn a_camera_without_props_leaves_the_frame_as_it_is() {
    let pixels = still_at(CAMERA, "identity", 0);
    assert_colour(&pixels, 40, 40, WHITE, "the box stays where it is");
    assert_colour(&pixels, 100, 100, BLACK, "nothing else is drawn");
}

#[test]
fn a_zoom_scales_the_frame_about_its_centre() {
    assert_colour(&still_at(CAMERA, "zoom", 0), 100, 40, WHITE, "the box grows towards the top-left");
}

#[test]
fn a_far_layer_moves_half_as_far_as_the_camera() {
    let far = still_at(CAMERA, "parallax-far", 0);
    assert_colour(&far, 90, 50, WHITE, "the depth-2 box moves 20 points");
    assert_colour(&far, 110, 50, BLACK, "its old place is empty");
    let near = still_at(CAMERA, "parallax-near", 0);
    assert_colour(&near, 70, 50, WHITE, "the depth-1 box moves 40 points");
    assert_colour(&near, 90, 50, BLACK, "its old place is empty");
}

#[test]
fn a_camera_path_moves_the_camera_between_its_keys() {
    assert_colour(&still_at(CAMERA, "path", 0), 110, 50, WHITE, "the first key");
    let mid = still_at(CAMERA, "path", 20);
    assert_colour(&mid, 70, 50, WHITE, "the camera is half way along the path");
    assert_colour(&mid, 110, 50, BLACK, "the box has moved");
}

#[test]
fn ken_burns_starts_on_the_plain_frame_and_zooms_in() {
    assert_colour(&still_at(CAMERA, "kenburns", 0), 40, 40, WHITE, "the first frame is not zoomed");
    assert_colour(&still_at(CAMERA, "kenburns", 60), 40, 40, BLACK, "the last frame is zoomed past the box");
}

#[test]
fn shake_is_deterministic_and_moves_the_frame() {
    let five = still_at(CAMERA, "shake", 5);
    assert_eq!(five, still_at(CAMERA, "shake", 5));
    assert_ne!(five, still_at(CAMERA, "shake", 6));
}

#[test]
fn a_trail_draws_fading_copies_behind_the_moving_content() {
    let pixels = still_at(CAMERA, "trail", 20);
    assert_colour(&pixels, 120, 70, WHITE, "the current copy");
    let near = colour_at(&pixels, 100, 70)[0];
    assert!((140..=200).contains(&near), "the first copy is two thirds bright, got {near}");
    let far = colour_at(&pixels, 80, 70)[0];
    assert!((60..=110).contains(&far), "the second copy is a third bright, got {far}");
    assert_colour(&pixels, 50, 70, BLACK, "beyond the last copy");
}

#[test]
fn an_echo_tunnel_nests_each_earlier_frame_inside_the_later_one() {
    let pixels = still_at(CAMERA, "tunnel", 20);
    assert_colour(&pixels, 10, 10, [200, 0, 0], "the current frame fills the outside");
    assert_colour(&pixels, 90, 50, [160, 0, 0], "five frames ago at half size");
    assert_colour(&pixels, 160, 90, [120, 0, 0], "ten frames ago at a quarter");
}

#[test]
fn an_echo_tunnel_turns_each_copy_about_the_centre() {
    let pixels = still_at(CAMERA, "tunnel-turn", 20);
    assert_colour(&pixels, 160, 10, WHITE, "the current bar stays at the top");
    assert_colour(&pixels, 200, 90, WHITE, "the echo is turned a quarter and half as big");
    assert_colour(&pixels, 120, 90, BLACK, "nothing on the other side");
}

#[test]
fn an_echo_tunnel_that_grows_keeps_the_current_frame_on_top() {
    let pixels = still_at(CAMERA, "tunnel-out", 20);
    assert_colour(&pixels, 160, 90, [200, 0, 0], "the current frame");
    assert_colour(&pixels, 130, 90, [160, 0, 0], "the older, larger echo behind it");
}

#[test]
fn an_echo_tunnel_frame_is_the_same_alone_and_on_four_workers() {
    for id in ["tunnel", "tunnel-moving"] {
        let one = frames_at_concurrency(CAMERA, id, 0, 23, 1);
        assert!(one == frames_at_concurrency(CAMERA, id, 0, 23, 4), "{id}: 1 and 4 workers");
        assert!(frames_at_concurrency(CAMERA, id, 20, 20, 1)[0] == one[20], "{id}: frame 20 alone");
    }
}

#[test]
fn an_echo_tunnel_that_cannot_be_drawn_fails_by_name() {
    for (id, needle) in
        [("tunnel-many", "copies must be a whole number from 1 to 32"), ("tunnel-flat", "scale must be")]
    {
        let error = still(CAMERA, id, 20).expect_err(id).to_string();
        assert!(error.contains("EchoTunnel") && error.contains(needle), "{id}: {error}");
    }
}

#[test]
fn a_trail_draws_its_content_in_every_copy_however_it_is_written() {
    for id in ["tunnel", "trail", "motion-blur"] {
        let expected = frames_at_concurrency(CAMERA, &format!("{id}-function"), 0, 23, 1);
        for form in ["element", "sequence"] {
            let id = format!("{id}-{form}");
            assert!(frames_at_concurrency(CAMERA, &id, 0, 23, 1) == expected, "{id}: differs from the function form");
            assert!(frames_at_concurrency(CAMERA, &id, 0, 23, 4) == expected, "{id}: 4 workers");
            assert!(frames_at_concurrency(CAMERA, &id, 20, 20, 1)[0] == expected[20], "{id}: frame 20 alone");
        }
    }
    let pixels = still_at(CAMERA, "trail-sequence", 20);
    assert_colour(&pixels, 125, 70, WHITE, "the current copy");
    let near = colour_at(&pixels, 95, 70)[0];
    assert!((140..=200).contains(&near), "the first copy is two thirds bright, got {near}");
}

#[test]
fn a_trail_that_would_draw_one_element_in_every_copy_fails_by_name() {
    for (id, name) in
        [("tunnel-shared", "EchoTunnel"), ("trail-shared", "Trail"), ("motion-blur-shared", "MotionBlurTrail")]
    {
        let error = still(CAMERA, id, 20).expect_err(id).to_string();
        let needle = format!("Error: {name}: one element cannot be drawn in every copy");
        assert!(error.contains(&needle), "{id}: {error}");
    }
}

#[test]
fn a_motion_blur_trail_centres_its_copies_on_the_frame() {
    let pixels = still_at(CAMERA, "motion-blur", 0);
    assert_colour(&pixels, 10, 70, WHITE, "the current position is fully covered");
    let trailing = colour_at(&pixels, 2, 70)[0];
    assert!((70..=100).contains(&trailing), "the trailing edge is covered by one copy, got {trailing}");
    let leading = colour_at(&pixels, 40, 70)[0];
    assert!((50..=80).contains(&leading), "the leading edge is covered by one copy, got {leading}");
    assert_colour(&pixels, 50, 70, BLACK, "beyond the leading edge");
}

#[test]
fn ken_burns_at_the_root_spans_the_composition() {
    assert_colour(&still_at(CAMERA, "kenburns-root", 0), 40, 40, WHITE, "the first frame is not zoomed");
    assert_colour(&still_at(CAMERA, "kenburns-root", 20), 46, 40, WHITE, "a quarter of the way the zoom is 1.125");
    assert_colour(&still_at(CAMERA, "kenburns-root", 79), 40, 40, BLACK, "the last frame is zoomed past the box");
}

#[test]
fn a_kenburns_in_a_series_item_zooms_over_its_own_length() {
    assert_colour(&still_at(CAMERA, "kenburns-series", 0), 6, 30, BLACK, "the box is not zoomed on its first frame");
    assert_colour(&still_at(CAMERA, "kenburns-series", 29), 6, 30, WHITE, "the box is zoomed on the item's last frame");
}

#[test]
fn bad_transition_input_fails_the_composition_and_names_the_mistake() {
    let cases = [
        ("bad-type", "has the unknown type \"sideways\""),
        (
            "bad-direction",
            "has the unknown direction \"up\"; use left, right, top, bottom, top-left, top-right, bottom-left, bottom-right",
        ),
        ("bad-axis", "\"flip\" takes left, right, top or bottom"),
        ("bad-timing", "takes either timing or durationInFrames and easing, not both"),
        ("bad-duration", "needs a positive integer durationInFrames"),
        ("bad-linear", "linearTiming: durationInFrames must be a positive integer, not 1.5"),
        ("bad-color", "has the unsupported color \"red-ish\""),
        ("direction-on-iris", "\"iris\" takes no direction"),
        ("seed-on-slide", "only \"glitch\" takes a seed"),
        ("bad-seed", "seed must be an integer, not 1.5"),
        ("bad-rgb", "has the unsupported color \"rgb(banana)\""),
        ("color-on-slide", "only \"dip-to-color\" takes a color"),
        ("bad-zoom", "Camera: zoom must be above 0, not 0"),
        ("bad-shake", "shake: seed must be an integer, not 1.5"),
    ];
    for (id, message) in cases {
        let error = still("invalid.tsx", id, 0).expect_err(id);
        assert!(error.to_string().contains(message), "{id}: {error}");
    }
}

const PARENTS: &str = "parents.tsx";

fn beyond(pixels: &[u8], others: &[u8], tolerance: i32, counted: impl Fn(u32, u32) -> bool) -> Option<String> {
    (0..180).flat_map(|y| (0..WIDTH).map(move |x| (x, y))).filter(|&(x, y)| counted(x, y)).find_map(|(x, y)| {
        let (a, b) = (colour_at(pixels, x, y), colour_at(others, x, y));
        let far = a.iter().zip(b).any(|(a, b)| (i32::from(*a) - i32::from(b)).abs() > tolerance);
        far.then(|| format!("({x}, {y}) is {a:?}, not {b:?}"))
    })
}

#[test]
fn a_shader_transition_in_a_scaled_or_turned_parent_shows_only_its_two_scenes() {
    let within = |x: u32, y: u32| (82..238).contains(&x) && (47..133).contains(&y);
    let outside = |x: u32, y: u32| !(78..242).contains(&x) || !(43..137).contains(&y);
    for name in ["dissolve", "ripple", "swirl", "burn", "glitch", "pixelate", "light-leak", "wipe"] {
        for parent in ["scaled", "turned"] {
            let frame = still_at(PARENTS, &format!("{name}-{parent}"), 18);
            let page = GREEN.into_iter().chain([255]).cycle().take(frame.len()).collect::<Vec<_>>();
            assert_eq!(beyond(&frame, &page, 0, outside), None, "{name}, {parent}: the page around the scenes");
            if name == "light-leak" {
                continue;
            }
            let seen = (0..180).flat_map(|y| (0..WIDTH).map(move |x| (x, y))).filter(|&(x, y)| within(x, y));
            let most = seen.map(|(x, y)| colour_at(&frame, x, y)[1]).max();
            let ember = if name == "burn" { 160 } else { 4 };
            assert!(most <= Some(ember), "{name}, {parent}: the page shows through the scenes: {most:?}");
        }
    }
    let leak = |parent: &str| still_at(PARENTS, &format!("light-leak-{parent}"), 18);
    let (plain, scaled, turned) = (leak("plain"), leak("scaled"), leak("turned"));
    for (x, y) in [(20, 20), (160, 90), (300, 160)] {
        assert_colour(&scaled, 80 + x / 2, 45 + y / 2, colour_at(&plain, x, y), "the leak at half the size");
        assert_colour(&turned, 239 - x / 2, 134 - y / 2, colour_at(&plain, x, y), "the leak upside down");
    }
}

#[test]
fn a_shader_transition_in_a_faded_filtered_or_clipped_parent_keeps_the_outgoing_scene() {
    let faded = |c: [u8; 3]| [0, 1, 2].map(|i| (f32::from(c[i]) * 0.8 + f32::from(GREEN[i]) * 0.2).round() as u8);
    let inside = |x: u32, y: u32| (x * 9).abs_diff(1440).pow(2) + (y * 9).abs_diff(810).pow(2) < 780_u32.pow(2);
    for name in ["dissolve", "ripple", "swirl", "burn", "glitch", "pixelate", "light-leak", "wipe"] {
        let shot = |parent: &str| still_at(PARENTS, &format!("{name}-{parent}"), 18);
        let plain = shot("plain");
        let under = |change: &dyn Fn([u8; 3]) -> [u8; 3]| -> Vec<u8> {
            plain
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [change([p[0], p[1], p[2]]).as_slice(), &[255]].concat())
                .collect()
        };
        for (parent, expected) in [
            ("opacity", under(&faded)),
            ("brightness", under(&|c| c.map(|v| v / 2))),
            ("multiply", plain.clone()),
            ("clip", plain.clone()),
        ] {
            assert_eq!(beyond(&shot(parent), &expected, 3, inside), None, "{name}, {parent}");
        }
    }
    let blurred = still_at(PARENTS, "wipe-blur", 18);
    assert_colour(&blurred, 60, 90, BLUE, "the incoming scene under a blur");
    assert_colour(&blurred, 200, 90, RED, "the outgoing scene under a blur");
}

#[test]
fn a_shader_transition_in_a_parent_is_the_same_on_one_and_four_workers_and_alone() {
    for id in ["dissolve-scaled", "wipe-turned-cards", "dissolve-scaled-opacity"] {
        let one = frames_at_concurrency(PARENTS, id, 8, 22, 1);
        assert!(one == frames_at_concurrency(PARENTS, id, 8, 22, 4), "{id}: 1 and 4 workers");
        assert!(frames_at_concurrency(PARENTS, id, 18, 18, 1)[0] == one[10], "{id}: frame 18 alone");
    }
}

#[test]
fn a_dissolve_or_a_wipe_leaves_the_page_around_its_scenes_alone() {
    let around = |left: u32, top: u32, right: u32, bottom: u32| {
        move |x: u32, y: u32| !(left..right).contains(&x) || !(top..bottom).contains(&y)
    };
    for (id, around, tolerance) in [
        ("dissolve-plain-cards", around(80, 40, 240, 140), 0),
        ("wipe-plain-cards", around(80, 40, 240, 140), 0),
        ("dissolve-scaled-cards", around(118, 63, 202, 117), 0),
    ] {
        let (before, mid) = (still_at(PARENTS, id, 5), still_at(PARENTS, id, 20));
        assert_eq!(beyond(&mid, &before, tolerance, around), None, "{id}: the page during the transition");
    }
}

const SHADERS: &str = "shaders.tsx";

fn shader_layers(entry: &str, id: &str, frame: u32) -> usize {
    use nsh_core::{ApproxTextEngine, MountItem, Points, Size};
    let bundle = supermotion::compile(&fixture(entry)).expect("compiles");
    let mut driver =
        supermotion::Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine)
            .expect("starts");
    driver.select(Some(id)).expect("selects");
    let mut layers = std::collections::BTreeMap::new();
    for step in 0..=frame {
        let output = driver.step(step).expect("steps");
        for item in output.batches.iter().flat_map(|batch| batch.items.iter()) {
            match item {
                MountItem::Shader { id, layer } => {
                    layers.insert(format!("{id:?}"), layer.is_some());
                }
                MountItem::Delete { id } => {
                    layers.remove(&format!("{id:?}"));
                }
                _ => {}
            }
        }
    }
    layers.values().filter(|on| **on).count()
}

#[test]
fn a_shader_transition_mounts_its_program_only_while_it_runs() {
    assert_eq!(shader_layers(TYPES, "dissolve", 5), 0, "before the transition");
    assert_eq!(shader_layers(TYPES, "dissolve", 20), 2, "the outgoing and the incoming scene each run it");
    assert_eq!(shader_layers(TYPES, "dissolve", 35), 0, "a settled scene draws without a shader pass");
}

#[test]
fn a_glitch_mounts_the_incoming_scene_once() {
    let pixels = still_at(SHADERS, "glitch-counted", 29);
    assert_colour(&pixels, 10, 5, YELLOW, "the bar of the mount count");
    assert_colour(&pixels, 30, 5, BLUE, "one mount draws a bar 20 points wide, so 30 points in is the scene");
}

#[test]
fn a_dissolve_dissolves_the_outgoing_scene_under_a_transparent_one() {
    let mid = still_at(SHADERS, "dissolve-onto-transparent", 20);
    let row: Vec<[u8; 3]> = (0..WIDTH).map(|x| colour_at(&mid, x, 90)).collect();
    assert!(row.iter().any(|c| c[0] > 200), "some grains are still the outgoing scene");
    assert!(row.iter().any(|c| c[0] < 20), "some grains have dissolved to the background");
    let late = still_at(SHADERS, "dissolve-onto-transparent", 28);
    assert!((0..WIDTH).all(|x| colour_at(&late, x, 90)[0] < 20), "the outgoing scene has dissolved by the end");
}

#[test]
fn a_burn_burns_the_outgoing_scene_away_under_a_transparent_one() {
    let late = still_at(SHADERS, "burn-onto-transparent", 29);
    let red = (0..WIDTH).filter(|&x| colour_at(&late, x, 170)[0] > 200 && colour_at(&late, x, 170)[1] < 60).count();
    assert!(red < WIDTH as usize / 4, "most of the outgoing scene has burnt away, {red} red pixels remain");
}

fn blended(pixels: &[u8], points: impl Iterator<Item = (u32, u32)>) -> usize {
    points
        .filter(|&(x, y)| {
            let [r, _, b] = colour_at(pixels, x, y);
            r > 40 && b > 40
        })
        .count()
}

#[test]
fn a_feathered_wipe_blends_across_its_edge() {
    let mid = still_at(SHADERS, "wipe-feather", 20);
    assert!(blended(&mid, (0..WIDTH).map(|x| (x, 90))) >= 20, "a quarter feather spreads the edge over many pixels");
    assert_colour(&mid, 2, 90, BLUE, "the leading side is the incoming scene");
    assert_colour(&mid, 317, 90, RED, "the far side is the outgoing scene");
}

#[test]
fn a_feathered_clock_wipe_blinds_and_barn_door_blend_their_edges() {
    let clock = still_at(SHADERS, "clock-feather", 20);
    assert!(blended(&clock, (0..WIDTH).map(|x| (x, 170))) >= 40, "the clock hand is soft along the bottom row");
    let blinds = still_at(SHADERS, "blinds-feather", 20);
    assert!(blended(&blinds, (0..WIDTH).map(|x| (x, 90))) >= 40, "every slat has a soft edge");
    let barn = still_at(SHADERS, "barn-feather", 20);
    assert!(blended(&barn, (0..WIDTH).map(|x| (x, 90))) >= 20, "both doors have a soft edge");
    assert_colour(&barn, 160, 90, BLUE, "the middle is open");
}

#[test]
fn a_feather_on_a_transition_without_an_edge_fails() {
    let error = still(SHADERS, "feather-on-fade", 15).expect_err("a fade has no edge to feather");
    assert!(error.to_string().contains("takes no feather"), "{error}");
}
