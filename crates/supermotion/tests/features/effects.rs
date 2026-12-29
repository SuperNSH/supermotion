use std::{path::PathBuf, process::Command};

use nsh_media::{Hardware, ffmpeg_binary};
use nsh_render::Gpu;
use supermotion::{RenderJob, StillJob, render, render_audio, render_still};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/effects").join(name)
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("supermotion-effects-{name}-")).tempdir().expect("a temp dir")
}

fn require_gpu() -> bool {
    std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty())
}

fn have_gpu() -> bool {
    if Gpu::lazy().available() {
        return true;
    }
    assert!(!require_gpu(), "NSH_REQUIRE_GPU is set, and this machine has no GPU adapter");
    eprintln!("skipping: no GPU adapter on this machine");
    false
}

fn have_ffmpeg() -> bool {
    if Command::new(ffmpeg_binary()).arg("-version").output().map(|output| output.status.success()).unwrap_or(false) {
        true
    } else {
        eprintln!("skipping: ffmpeg is not available");
        false
    }
}

#[derive(Debug)]
struct Still {
    width: u32,
    pixels: Vec<u8>,
}

impl Still {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * self.width + x) * 4) as usize;
        self.pixels[offset..offset + 4].try_into().expect("four bytes")
    }
}

fn still(entry: &str, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = scratch("still");
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture(entry), &output);
    job.frame = frame;
    render_still(&job)?;
    Ok(decoded(&output))
}

fn decoded(output: &std::path::Path) -> Still {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(output).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    Still { width: info.width, pixels }
}

fn near(actual: [u8; 4], expected: [u8; 4], tolerance: i32) -> bool {
    actual.iter().zip(expected).all(|(a, e)| (i32::from(*a) - i32::from(e)).abs() <= tolerance)
}

fn hashes(entry: &str, workers: usize) -> Vec<String> {
    hashes_comp(entry, None, workers)
}

fn hashes_comp(entry: &str, composition: Option<&str>, workers: usize) -> Vec<String> {
    let dir = scratch("hashes");
    let output = dir.path().join("out.mp4");
    let hashes = dir.path().join("hashes.txt");
    let mut job = RenderJob::new(fixture(entry), &output);
    job.composition = composition.map(str::to_owned);
    job.concurrency = Some(workers);
    job.frame_hashes = Some(hashes.clone());
    job.hardware = Hardware::Software;
    render(&job, |_| {}).expect("renders");
    std::fs::read_to_string(&hashes).expect("the hash file").lines().map(str::to_owned).collect()
}

#[test]
fn css_filters_apply_in_chain_order_and_leave_the_next_child_alone() {
    let frame = still("css.tsx", 0).expect("renders");
    assert!(near(frame.at(20, 20), [128, 255, 255, 255], 2), "brightness then invert: {:?}", frame.at(20, 20));
    assert!(near(frame.at(70, 20), [0, 255, 0, 255], 2), "an empty chain: {:?}", frame.at(70, 20));
}

#[test]
fn an_empty_chain_draws_its_children_exactly_as_no_wrapper_does() {
    let plain = still("plain.tsx", 0).expect("renders");
    let wrapped = still("empty_chain.tsx", 0).expect("renders");
    assert_eq!(plain.pixels, wrapped.pixels);
}

#[test]
fn a_bad_argument_fails_the_render_and_names_the_builder_and_value() {
    match still("bad_blur.tsx", 0) {
        Ok(_) => panic!("Fx.blur(-1) must fail the render"),
        Err(error) => {
            let text = error.to_string();
            assert!(text.contains("Fx.blur") && text.contains("-1"), "{text}");
        }
    }
}

#[test]
fn a_half_transparent_pixel_keeps_its_alpha_through_a_fused_pass() {
    if !have_gpu() {
        return;
    }
    let frame = still("premultiplied.tsx", 0).expect("renders");
    assert!(near(frame.at(100, 100), [64, 14, 0, 255], 2), "red at alpha 0.5: {:?}", frame.at(100, 100));
    assert!(near(frame.at(500, 100), [6, 54, 13, 255], 2), "green at alpha 0.3: {:?}", frame.at(500, 100));
}

#[test]
fn a_fused_pass_matches_the_same_colour_effects_run_as_separate_passes() {
    if !have_gpu() {
        return;
    }
    let fused = still("fused.tsx", 2).expect("renders");
    let unfused = still("unfused.tsx", 2).expect("renders");
    let worst = fused
        .pixels
        .iter()
        .zip(&unfused.pixels)
        .enumerate()
        .filter(|(index, _)| index % 4 != 3)
        .map(|(_, (a, b))| (i32::from(*a) - i32::from(*b)).abs())
        .max()
        .unwrap_or(0);
    assert!(worst <= 2, "the 8-bit intermediates of the separate passes differ by at most two levels, got {worst}");
}

#[test]
fn a_reveal_shows_its_child_only_behind_the_moving_edge() {
    let frame = still("reveal.tsx", 15).expect("renders");
    assert!(near(frame.at(20, 50), [255, 0, 0, 255], 2), "behind the edge: {:?}", frame.at(20, 50));
    assert!(near(frame.at(180, 50), [0, 0, 0, 255], 2), "ahead of the edge: {:?}", frame.at(180, 50));
}

#[test]
fn clip_to_a_circle_and_a_rounded_box_masks_the_corners() {
    let frame = still("clip.tsx", 0).expect("renders");
    assert!(near(frame.at(100, 100), [255, 0, 0, 255], 2), "circle centre: {:?}", frame.at(100, 100));
    assert!(near(frame.at(5, 5), [0, 0, 0, 255], 2), "circle corner: {:?}", frame.at(5, 5));
    assert!(near(frame.at(300, 100), [255, 0, 0, 255], 2), "rounded centre: {:?}", frame.at(300, 100));
    assert!(near(frame.at(203, 3), [0, 0, 0, 255], 2), "rounded corner: {:?}", frame.at(203, 3));
}

#[test]
fn clip_to_a_path_keeps_the_inside_of_the_outline() {
    if !have_gpu() {
        return;
    }
    let frame = still("clip_path.tsx", 0).expect("renders");
    assert!(near(frame.at(500, 150), [255, 0, 0, 255], 2), "inside the triangle: {:?}", frame.at(500, 150));
    assert!(near(frame.at(410, 150), [0, 0, 0, 255], 2), "outside the triangle: {:?}", frame.at(410, 150));
}

#[test]
fn particles_move_with_the_frame_and_repeat_exactly() {
    let first = still("particles.tsx", 0).expect("renders");
    let later = still("particles.tsx", 20).expect("renders");
    let again = still("particles.tsx", 20).expect("renders");
    assert_ne!(first.pixels, later.pixels, "the confetti moves between frames");
    assert_eq!(later.pixels, again.pixels, "a frame is a pure function of its number");
}

#[test]
fn a_fill_moves_with_the_frame_clock_and_is_the_same_for_any_worker_count() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    assert_ne!(still("plasma.tsx", 0).expect("renders").pixels, still("plasma.tsx", 5).expect("renders").pixels);
    let one = hashes("plasma.tsx", 1);
    assert_eq!(one.len(), 12);
    assert_eq!(one, hashes("plasma.tsx", 4));
}

#[test]
fn fire_smoke_and_clouds_move_repeat_exactly_and_layer_over_what_is_behind() {
    if !have_gpu() {
        return;
    }
    let ground = [16, 32, 64, 255];
    let shot = |name: &str, frame| still_comp("volumes.tsx", name, frame).expect("renders");
    for name in ["fire", "smoke", "clouds"] {
        let (start, later) = (shot(name, 0), shot(name, 30));
        assert_ne!(start.pixels, later.pixels, "{name} moves between frames");
        assert_eq!(later.pixels, shot(name, 30).pixels, "{name} repeats");
        let pixels = || (0..72).flat_map(|y| (0..128).map(move |x| (x, y)));
        assert!(pixels().any(|(x, y)| !near(later.at(x, y), ground, 8)), "{name} paints something");
        assert!(pixels().any(|(x, y)| near(later.at(x, y), ground, 8)), "{name} lets the ground show");
    }
    let fire = shot("fire", 30);
    assert!((0..128).all(|x| near(fire.at(x, 0), ground, 1)), "the top of a fire box is transparent");
    let refused = still_comp("volumes.tsx", "dense", 0).expect_err("a density over 1 is refused");
    assert!(refused.to_string().contains("<Fire>: density"), "{refused}");
    if have_ffmpeg() {
        let one = hashes_comp("volumes.tsx", Some("fire"), 1);
        assert_eq!(one.len(), 31);
        assert_eq!(one, hashes_comp("volumes.tsx", Some("fire"), 4));
    }
}

#[test]
fn an_effect_parameter_read_from_the_frame_changes_between_frames() {
    let start = still("animated.tsx", 0).expect("renders");
    let end = still("animated.tsx", 30).expect("renders");
    assert!(near(start.at(10, 10), [255, 0, 0, 255], 2), "invert(0) keeps the red: {:?}", start.at(10, 10));
    assert!(near(end.at(10, 10), [0, 255, 255, 255], 2), "invert(1) makes it cyan: {:?}", end.at(10, 10));
    assert!(near(start.at(80, 24), [0, 0, 0, 255], 2), "a circle of 0.1 leaves the spot dark: {:?}", start.at(80, 24));
    let grown = still("animated.tsx", 60).expect("renders");
    assert!(near(grown.at(80, 24), [0, 255, 0, 255], 2), "a circle of 0.4 covers it: {:?}", grown.at(80, 24));
}

#[test]
fn a_mesh_warp_with_zero_offsets_draws_its_child_unchanged() {
    if !have_gpu() {
        return;
    }
    let plain = still_comp("mesh_warp.tsx", "plain", 0).expect("renders");
    let zero = still_comp("mesh_warp.tsx", "zero", 0).expect("renders");
    assert_eq!(plain.pixels, zero.pixels);
}

#[test]
fn a_moved_mesh_point_carries_its_pixels_and_leaves_far_ones_alone() {
    if !have_gpu() {
        return;
    }
    let plain = still_comp("mesh_warp.tsx", "plain", 0).expect("renders");
    let moved = still_comp("mesh_warp.tsx", "moved", 0).expect("renders");
    assert!(
        near(moved.at(220, 200), [255, 255, 255, 255], 2),
        "the point landed 20 to the right: {:?}",
        moved.at(220, 200)
    );
    assert!(near(moved.at(200, 200), [0, 0, 255, 255], 2), "and left its old place: {:?}", moved.at(200, 200));
    for y in 0..400 {
        for x in 0..400 {
            if !(100..300).contains(&x) || !(100..300).contains(&y) {
                assert_eq!(moved.at(x, y), plain.at(x, y), "({x}, {y}) is two cells or more from the moved point");
            }
        }
    }
}

#[test]
fn a_mesh_warp_read_from_the_frame_is_the_same_for_any_worker_count() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes_comp("mesh_warp.tsx", Some("moving"), 1);
    assert_eq!(one.len(), 6);
    assert_ne!(one[0], one[5]);
    assert_eq!(one, hashes_comp("mesh_warp.tsx", Some("moving"), 4));
}

#[test]
fn a_mesh_warp_with_the_wrong_number_of_offsets_names_what_it_needs() {
    let error = still_comp("mesh_warp.tsx", "short", 0).expect_err("one offset is not 81").to_string();
    assert!(error.contains("Fx.meshWarp") && error.contains("81") && error.contains("got 1"), "{error}");
}

#[test]
fn clip_to_reads_smooth_curves_compact_arcs_and_an_inner_outline() {
    if !have_gpu() {
        return;
    }
    let frame = still("path_grammar.tsx", 0).expect("renders");
    let shown = |x, y| near(frame.at(x, y), [255, 0, 0, 255], 2);
    let hidden = |x, y| near(frame.at(x, y), [0, 0, 0, 255], 2);
    assert!(shown(92, 50) && hidden(98, 50), "S bulges to the right: {:?} {:?}", frame.at(92, 50), frame.at(98, 50));
    assert!(shown(150, 13) && shown(187, 50) && hidden(115, 15), "two half circles close a disc");
    assert!(
        [200, 300].iter().all(|left| shown(left + 15, 50) && hidden(left + 50, 50)),
        "an inner outline cuts a hole"
    );
    assert!(hidden(430, 25) && shown(430, 40) && hidden(470, 60) && shown(470, 80), "T mirrors the hump of Q");
}

#[test]
fn a_resample_effect_takes_the_edge_pixel_at_the_border() {
    if !have_gpu() {
        return;
    }
    let frame = still("edge.tsx", 0).expect("renders");
    assert!(near(frame.at(0, 48), [255, 0, 0, 255], 2), "left edge: {:?}", frame.at(0, 48));
    assert!(near(frame.at(95, 48), [255, 0, 0, 255], 2), "right edge: {:?}", frame.at(95, 48));
}

#[test]
fn a_chain_longer_than_one_uniform_block_splits_into_passes_and_keeps_its_order() {
    if !have_gpu() {
        return;
    }
    let frame = still("long_chain.tsx", 0).expect("renders");
    assert!(
        near(frame.at(10, 10), [0, 0, 54, 255], 2),
        "the last tint runs after 200 identity tints: {:?}",
        frame.at(10, 10)
    );
}

#[test]
fn a_zero_radius_circle_hides_its_child() {
    let frame = still("circle_zero.tsx", 0).expect("renders");
    assert!(near(frame.at(48, 48), [0, 0, 0, 255], 2), "a radius of 0 shows nothing: {:?}", frame.at(48, 48));
}

#[test]
fn a_path_with_exponent_numbers_clips_to_its_outline() {
    if !have_gpu() {
        return;
    }
    let frame = still("path_exponent.tsx", 0).expect("renders");
    assert!(near(frame.at(50, 50), [255, 0, 0, 255], 2), "inside the square: {:?}", frame.at(50, 50));
    assert!(near(frame.at(5, 5), [0, 0, 0, 255], 2), "outside the square: {:?}", frame.at(5, 5));
}

#[test]
fn a_path_must_start_with_a_move() {
    match still("path_no_move.tsx", 0) {
        Ok(_) => panic!("a path without M must fail the render"),
        Err(error) => {
            let text = error.to_string();
            assert!(text.contains("the path must start with M"), "{text}");
        }
    }
}

#[test]
fn a_chain_that_gains_a_step_after_mount_fails_the_render() {
    match still("chain_changes.tsx", 7) {
        Ok(_) => panic!("a chain that changes shape must fail the render"),
        Err(error) => {
            let text = error.to_string();
            assert!(text.contains("the chain changed from 1 to 2 steps"), "{text}");
        }
    }
}

#[test]
fn a_bloom_lights_the_transparent_pixels_around_a_white_square() {
    if !have_gpu() {
        return;
    }
    let frame = still("bloom_halo.tsx", 0).expect("renders");
    let halo = frame.at(74, 100);
    assert!(halo[0] > 30 && halo[0] == halo[2], "the glow spills past the square's edge: {halo:?}");
    assert!(near(frame.at(5, 5), [0, 0, 0, 255], 2), "far from the square stays dark: {:?}", frame.at(5, 5));
}

#[test]
fn a_chromatic_aberration_draws_its_fringe_past_the_edge_of_the_alpha() {
    if !have_gpu() {
        return;
    }
    let frame = still("chromatic_alpha.tsx", 0).expect("renders");
    assert!(near(frame.at(34, 60), [0, 0, 255, 255], 2), "the blue fringe left of the square: {:?}", frame.at(34, 60));
}

#[test]
fn an_edge_weighs_a_nearly_transparent_neighbour_by_its_alpha() {
    if !have_gpu() {
        return;
    }
    let frame = still("edge_alpha.tsx", 0).expect("renders");
    let border = frame.at(100, 50);
    assert!(border[0] < 80, "a 4% white neighbour draws no strong edge on the black square: {border:?}");
}

#[test]
fn an_emboss_weighs_a_nearly_transparent_neighbour_by_its_alpha() {
    if !have_gpu() {
        return;
    }
    let frame = still("emboss_alpha.tsx", 0).expect("renders");
    let border = frame.at(100, 50);
    assert!(border[0] < 170, "a 4% white neighbour barely lifts the relief: {border:?}");
}

#[test]
fn a_cube_lut_maps_colours_through_its_3d_and_1d_tables() {
    if !have_gpu() {
        return;
    }
    let frame = still("lut.tsx", 0).expect("renders");
    assert!(near(frame.at(50, 50), [0, 255, 255, 255], 2), "the invert cube turns red cyan: {:?}", frame.at(50, 50));
    assert!(
        near(frame.at(150, 50), [128, 128, 128, 255], 2),
        "half intensity mixes white and black: {:?}",
        frame.at(150, 50)
    );
    assert!(near(frame.at(250, 50), [255, 255, 0, 255], 2), "the 1D table drops blue: {:?}", frame.at(250, 50));
    let plain = still("lut_plain.tsx", 0).expect("renders");
    let mut worst = 0;
    for y in 0..100 {
        for x in 300..400 {
            let (graded, source) = (frame.at(x, y), plain.at(x, y));
            for channel in 0..3 {
                worst = worst.max((i32::from(graded[channel]) - (255 - i32::from(source[channel]))).abs());
            }
        }
    }
    assert!(worst <= 3, "a 33-point invert cube, resampled to fit the shader, inverts the gradient: off by {worst}");
}

#[test]
fn a_sharp_cube_above_fifteen_points_keeps_every_point_at_any_render_scale() {
    if !have_gpu() {
        return;
    }
    let dir = scratch("lut-sharp");
    for scale in [1.0_f32, 2.0, 0.5] {
        let output = dir.path().join(format!("{scale}.png"));
        let mut job = StillJob::new(fixture("lut_sharp.tsx"), &output);
        job.scale = scale;
        render_still(&job).expect("renders");
        let frame = decoded(&output);
        let at = |x: u32, y: u32| frame.at((x as f32 * scale) as u32, (y as f32 * scale) as u32);
        let cases = [(100, [251, 251, 246]), (350, [247, 247, 242]), (1000, [238, 238, 229])];
        for (x, [r, g, b]) in cases {
            let expected = [r, g, b, 255];
            let got = at(x, 50);
            assert!(near(got, expected, 3), "scale {scale}, x {x}: {got:?} instead of {expected:?}");
            assert!(near(at(x, 150), [0, 0, 0, 255], 0), "scale {scale}: the table shows below the layer at {x}");
        }
    }
}

fn fit(composition: &str, scale: f32, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = scratch("lut-fit");
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture("lut_fit.tsx"), &output);
    job.composition = Some(composition.to_owned());
    job.scale = scale;
    job.frame = frame;
    render_still(&job)?;
    Ok(decoded(&output))
}

#[test]
fn a_large_cube_keeps_its_colours_at_any_render_scale_and_frame_size() {
    if !have_gpu() {
        return;
    }
    let cases = [("wide-65", "wide-plain", 1.0), ("wide-65", "wide-plain", 0.5), ("wide-65", "wide-plain", 0.25)];
    let more = [("wide-33", "wide-plain", 0.25), ("wide-65", "wide-plain", 2.0), ("tall-65", "tall-plain", 1.0)];
    let mut wrong = Vec::new();
    for (graded, plain, scale) in cases.into_iter().chain(more) {
        let got = fit(graded, scale, 0).expect("renders");
        let want = fit(plain, scale, 0).expect("renders");
        let inverted = want.pixels.iter().enumerate().map(|(i, v)| if i % 4 == 3 { *v } else { 255 - v });
        let worst = got.pixels.iter().zip(inverted).map(|(g, w)| g.abs_diff(w)).max();
        if worst > Some(4) {
            wrong.push(format!("{graded} at {scale}: off by {worst:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_sharp_cube_keeps_every_point_at_odd_scales_and_layer_heights() {
    if !have_gpu() {
        return;
    }
    let layers = [(50, [247, 247, 242]), (169, [238, 238, 229]), (264, [247, 247, 242]), (395, [238, 238, 229])];
    for scale in [0.25_f32, 0.3, 0.75, 1.25, 1.5] {
        let frame = fit("sharp", scale, 0).expect("renders");
        for (y, [r, g, b]) in layers {
            let got = frame.at((900.0 * scale) as u32, (y as f32 * scale) as u32);
            assert!(near(got, [r, g, b, 255], 3), "scale {scale}, y {y}: {got:?}");
        }
    }
}

#[test]
fn a_large_cube_leaves_the_layout_and_split_of_a_narrow_layer_alone() {
    if !have_gpu() {
        return;
    }
    let frame = fit("narrow", 1.0, 0).expect("renders");
    for (x, expected) in [(18, 0), (22, 255), (58, 255), (62, 0)] {
        assert!(near(frame.at(x, 40), [expected, expected, expected, 255], 2), "x {x}: {:?}", frame.at(x, 40));
    }
    for (x, expected) in [(148, [255, 0, 0, 255]), (152, [0, 255, 255, 255])] {
        assert!(near(frame.at(x, 40), expected, 2), "x {x}: {:?}", frame.at(x, 40));
    }
}

#[test]
fn a_cube_that_changes_only_its_domain_fails_the_render() {
    if !have_gpu() {
        return;
    }
    match fit("domain", 1.0, 6) {
        Ok(frame) => panic!("the second cube must not draw with the first one's shader: {:?}", frame.at(50, 50)),
        Err(error) => assert!(error.to_string().contains("chain step 0 changed between frames"), "{error}"),
    }
}

#[test]
fn a_large_cube_draws_the_same_frames_for_any_worker_count() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes("lut_sharp.tsx", 1);
    assert_eq!(one.len(), 4);
    assert_eq!(one, hashes("lut_sharp.tsx", 4));
}

#[test]
fn a_malformed_cube_fails_the_render_and_names_the_builder() {
    match still("lut_bad.tsx", 0) {
        Ok(_) => panic!("a cube with too few rows must fail"),
        Err(error) => {
            let text = error.to_string();
            assert!(text.contains("Fx.lut") && text.contains("8 rows"), "{text}");
        }
    }
}

#[test]
fn levels_remap_the_input_range_gamma_and_output_range() {
    if !have_gpu() {
        return;
    }
    let frame = still("levels.tsx", 0).expect("renders");
    assert!(near(frame.at(50, 50), [0, 0, 0, 255], 2), "a black point of 0.5 crushes mid grey: {:?}", frame.at(50, 50));
    assert!(
        near(frame.at(150, 50), [128, 128, 128, 255], 2),
        "a white point of 0.5 doubles 0.25: {:?}",
        frame.at(150, 50)
    );
    assert!(
        near(frame.at(250, 50), [128, 128, 128, 255], 2),
        "a gamma of 2 lifts 0.25 to 0.5: {:?}",
        frame.at(250, 50)
    );
    assert!(near(frame.at(325, 50), [51, 51, 51, 255], 2), "black maps to the output black: {:?}", frame.at(325, 50));
    assert!(
        near(frame.at(375, 50), [153, 153, 153, 255], 2),
        "white maps to the output white: {:?}",
        frame.at(375, 50)
    );
}

#[test]
fn vibrance_saturates_muted_colours_more_than_grey_or_vivid_ones() {
    if !have_gpu() {
        return;
    }
    let frame = still("vibrance.tsx", 0).expect("renders");
    assert!(near(frame.at(50, 50), [128, 128, 128, 255], 2), "grey stays grey: {:?}", frame.at(50, 50));
    let muted = frame.at(150, 50);
    assert!(i32::from(muted[0]) - i32::from(muted[1]) > 48, "the muted red gains saturation: {muted:?}");
    assert!(near(frame.at(250, 50), [255, 0, 0, 255], 2), "pure red stays put: {:?}", frame.at(250, 50));
}

#[test]
fn a_tilt_shift_keeps_its_focus_band_sharp_and_blurs_away_from_it() {
    if !have_gpu() {
        return;
    }
    let frame = still("tilt_shift.tsx", 0).expect("renders");
    let sharp = frame.at(101, 100);
    assert!(sharp[0] < 8 || sharp[0] > 247, "inside the focus band the stripes stay crisp: {sharp:?}");
    let soft = frame.at(101, 5);
    assert!(soft[0] > 60 && soft[0] < 200, "far from the band the stripes blur to grey: {soft:?}");
    let lens = frame.at(301, 100);
    assert!(lens[0] > 60 && lens[0] < 200, "a lens blur blurs everywhere: {lens:?}");
}

#[test]
fn halftone_options_change_the_dots_and_the_defaults_draw_as_before() {
    if !have_gpu() {
        return;
    }
    let frame = still("halftone.tsx", 0).expect("renders");
    let shifted = |x0: u32| (0..120).flat_map(|y| (0..120).map(move |x| (x, y))).map(move |(x, y)| (x0 + x, y));
    let region = |x0: u32| shifted(x0).map(|(x, y)| frame.at(x, y)).collect::<Vec<_>>();
    assert_eq!(region(0), region(120), "spelling out the defaults draws the same dots");
    assert_ne!(region(0), region(240), "square dots differ from round ones");
    let solid = region(360);
    assert!(solid.iter().any(|p| p[0] > 200 && p[1] < 60 && p[2] < 60), "solid ink draws in its own colour");
}

#[test]
fn film_grain_follows_the_frame_and_spares_pure_black() {
    if !have_gpu() {
        return;
    }
    let first = still("film_grain.tsx", 0).expect("renders");
    let again = still("film_grain.tsx", 0).expect("renders");
    let later = still("film_grain.tsx", 1).expect("renders");
    assert_eq!(first.pixels, again.pixels, "a frame is a pure function of its number");
    assert_ne!(first.pixels, later.pixels, "the grain moves between frames");
    assert!((0..100).all(|x| near(first.at(x, 50), [0, 0, 0, 255], 1)), "black has no grain");
    assert!((100..200).any(|x| !near(first.at(x, 50), [128, 128, 128, 255], 4)), "mid grey has grain");
}

#[test]
fn an_anamorphic_flare_streaks_sideways_into_transparent_pixels() {
    if !have_gpu() {
        return;
    }
    let frame = still("anamorphic.tsx", 0).expect("renders");
    let side = frame.at(140, 50);
    assert!(side[2] > 30, "the streak reaches 35 points to the right: {side:?}");
    assert!(near(frame.at(100, 10), [0, 0, 0, 255], 4), "nothing streaks upward: {:?}", frame.at(100, 10));
}

#[test]
fn a_cube_domain_narrower_than_the_shader_can_print_fails_the_render() {
    match still("lut_narrow.tsx", 0) {
        Ok(_) => panic!("a domain of 4e-7 must fail rather than divide by zero"),
        Err(error) => {
            let text = error.to_string();
            assert!(text.contains("Fx.lut") && text.contains("DOMAIN_MAX"), "{text}");
        }
    }
}

#[test]
fn a_lut_followed_by_a_long_colour_chain_stays_under_the_shader_size_limit() {
    if !have_gpu() {
        return;
    }
    let frame = still("lut_long.tsx", 0).expect("renders");
    assert!(near(frame.at(50, 50), [0, 255, 255, 255], 3), "the LUT still inverts red: {:?}", frame.at(50, 50));
}

fn still_with_props(entry: &str, props: serde_json::Value, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = scratch("still-props");
    let out = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture(entry), &out);
    job.frame = frame;
    job.props = Some(props);
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("pixels");
    pixels.truncate(info.buffer_size());
    Ok(Still { width: info.width, pixels })
}

#[test]
fn effects_split_applies_chain_only_on_the_chosen_side_and_animates() {
    if !have_gpu() {
        return;
    }
    let right =
        still_with_props("split.tsx", serde_json::json!({ "mode": "wgsl", "split": 0.5 }), 0).expect("wgsl split");
    assert!(near(right.at(30, 50), [255, 0, 0, 255], 4), "left side stays raw red: {:?}", right.at(30, 50));
    assert!(
        right.at(170, 50)[1] > 40 && right.at(170, 50)[0] < 10,
        "right side gets green tint: {:?}",
        right.at(170, 50)
    );

    let left =
        still_with_props("split.tsx", serde_json::json!({ "mode": "wgsl", "split": 0.5, "splitSide": "left" }), 0)
            .expect("left split");
    assert!(left.at(30, 50)[1] > 40 && left.at(30, 50)[0] < 10, "left side gets green tint: {:?}", left.at(30, 50));
    assert!(near(left.at(170, 50), [255, 0, 0, 255], 4), "right side stays raw red: {:?}", left.at(170, 50));

    let css = still_with_props("split.tsx", serde_json::json!({ "mode": "css", "split": 0.5 }), 0).expect("css split");
    assert!(near(css.at(30, 50), [255, 0, 0, 255], 4), "css split left stays red: {:?}", css.at(30, 50));
    assert!(near(css.at(170, 50), [0, 255, 255, 255], 4), "css split right inverts to cyan: {:?}", css.at(170, 50));

    let early = still_with_props("split.tsx", serde_json::json!({ "mode": "animated" }), 2).expect("frame 2");
    let late = still_with_props("split.tsx", serde_json::json!({ "mode": "animated" }), 8).expect("frame 8");
    assert!(early.at(100, 50)[0] < 10, "at split=0.2, x=100 is tinted: {:?}", early.at(100, 50));
    assert!(near(late.at(100, 50), [255, 0, 0, 255], 4), "at split=0.8, x=100 is raw: {:?}", late.at(100, 50));

    let dyn_full = still_with_props("split.tsx", serde_json::json!({ "mode": "dynamic-undef" }), 1)
        .expect("dynamic split returning undefined applies full effect");
    assert!(
        dyn_full.at(30, 50)[1] > 40 && dyn_full.at(30, 50)[0] < 10,
        "undefined split applies effect everywhere: {:?}",
        dyn_full.at(30, 50)
    );

    let seam = still_with_props("split.tsx", serde_json::json!({ "mode": "multipass-seam", "split": 0.5 }), 0)
        .expect("multipass split renders");
    assert!(near(seam.at(98, 50), [255, 0, 0, 255], 4), "raw side stays pure red up to seam: {:?}", seam.at(98, 50));
    assert!(
        near(seam.at(102, 50), [0, 255, 255, 255], 6),
        "blur right of seam does not bleed raw red across seam: {:?}",
        seam.at(102, 50)
    );

    let bad_split =
        still_with_props("split.tsx", serde_json::json!({ "mode": "bad-split" }), 0).expect_err("split > 1 is refused");
    assert!(bad_split.to_string().contains("split"), "{bad_split}");
    let bad_side = still_with_props("split.tsx", serde_json::json!({ "mode": "bad-side" }), 0)
        .expect_err("invalid splitSide is refused");
    assert!(bad_side.to_string().contains("splitSide"), "{bad_side}");
}

fn still_comp(entry: &str, composition: &str, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = scratch("still-comp");
    let out = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture(entry), &out);
    job.composition = Some(composition.to_owned());
    job.frame = frame;
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("pixels");
    pixels.truncate(info.buffer_size());
    Ok(Still { width: info.width, pixels })
}

fn write_tone_wav(path: &std::path::Path, seconds: f32) {
    let rate = 48_000u32;
    let count = (rate as f32 * seconds) as usize;
    let data_bytes = (count * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&rate.to_le_bytes());
    buf.extend_from_slice(&(rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..count {
        let t = i as f32 / rate as f32;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 0.25 * i16::MAX as f32) as i16;
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, buf).expect("writes tone wav");
}

#[test]
fn glass_paints_crisp_specular_rim_on_dark_and_light_grounds() {
    let dark = still_comp("glass.tsx", "dark", 0).expect("dark glass renders");
    let ground = dark.at(20, 20);
    let top_rim = dark.at(200, 90);
    let interior = dark.at(200, 150);
    assert!(
        top_rim[0] > interior[0] + 15 && top_rim[0] > ground[0] + 20 && top_rim[0] < 165,
        "dark Glass paints a refined luminous top specular rim: ground={ground:?} interior={interior:?} rim={top_rim:?}"
    );
    assert!(interior[0] < 42, "dark Glass uses a subtle frost tint instead of milky washout: interior={interior:?}");

    let light = still_comp("glass.tsx", "light", 0).expect("light glass renders");
    let light_ground = light.at(20, 20);
    let light_rim = light.at(200, 90);
    assert!(
        light_rim[0] < light_ground[0],
        "light Glass paints a crisp darker rim on light paper instead of white-on-paper: ground={light_ground:?} rim={light_rim:?}"
    );
}

#[test]
fn loupe_magnifies_exact_focus_region_and_skips_audio_pass() {
    let frame = still_comp("loupe.tsx", "static", 0).expect("static Loupe renders");
    assert!(near(frame.at(300, 120), [0, 255, 0, 255], 4), "lens center shows target green: {:?}", frame.at(300, 120));
    assert!(
        near(frame.at(316, 120), [0, 255, 0, 255], 4),
        "2x magnification expands 20px target to 40px: {:?}",
        frame.at(316, 120)
    );
    assert!(
        near(frame.at(330, 120), [0, 0, 255, 255], 4),
        "surrounding content inside lens is blue: {:?}",
        frame.at(330, 120)
    );
    assert!(
        near(frame.at(224, 44), [0, 0, 0, 255], 4),
        "corners outside circular lens are clipped: {:?}",
        frame.at(224, 44)
    );

    let early = still_comp("loupe.tsx", "dynamic", 0).expect("dynamic Loupe early renders");
    let late = still_comp("loupe.tsx", "dynamic", 5).expect("dynamic Loupe late renders");
    let late_again = still_comp("loupe.tsx", "dynamic", 5).expect("dynamic Loupe late repeats");
    assert!(near(early.at(300, 120), [0, 255, 0, 255], 4), "early focus hits green: {:?}", early.at(300, 120));
    assert!(near(late.at(300, 120), [255, 0, 0, 255], 4), "late focus hits red: {:?}", late.at(300, 120));
    assert_eq!(late.pixels, late_again.pixels, "Loupe rendering is deterministic");

    let bad = still_comp("loupe.tsx", "bad-zoom", 0).expect_err("zoom <= 1 is refused");
    assert!(bad.to_string().contains("<Loupe>") && bad.to_string().contains("zoom"), "{bad}");

    if !have_ffmpeg() {
        return;
    }
    let dir = scratch("loupe-audio");
    write_tone_wav(&dir.path().join("tone.wav"), 0.5);
    let source = r##"import { mount, View } from "nsh";
import { AbsoluteFill, Audio, Composition, Loupe } from "supermotion";

const SIZE = { width: 320, height: 240, fps: 30, durationInFrames: 15 };

mount(() => [
  <Composition
    id="base"
    {...SIZE}
    component={() => (
      <AbsoluteFill>
        <Audio src="tone.wav" />
      </AbsoluteFill>
    )}
  />,
  <Composition
    id="with-loupe"
    {...SIZE}
    component={() => (
      <AbsoluteFill>
        <Audio src="tone.wav" />
        <Loupe size={120} zoom={2} focusX={50} focusY={50} contentWidth={100} contentHeight={100}>
          <View style={{ width: 100, height: 100 }}>
            <Audio src="tone.wav" />
          </View>
        </Loupe>
      </AbsoluteFill>
    )}
  />,
]);
"##;
    let entry = dir.path().join("video.tsx");
    std::fs::write(&entry, source).expect("writes loupe audio test");
    let base_out = dir.path().join("base.wav");
    let loupe_out = dir.path().join("loupe.wav");
    let mut base_job = RenderJob::new(&entry, &base_out);
    base_job.composition = Some("base".to_owned());
    render_audio(&base_job).expect("renders base audio");
    let mut loupe_job = RenderJob::new(&entry, &loupe_out);
    loupe_job.composition = Some("with-loupe".to_owned());
    render_audio(&loupe_job).expect("renders loupe audio");
    let base_bytes = std::fs::read(&base_out).expect("reads base wav");
    let loupe_bytes = std::fs::read(&loupe_out).expect("reads loupe wav");
    assert_eq!(base_bytes, loupe_bytes, "Loupe must not duplicate child Audio during isAudioPass()");
}

#[test]
fn a_custom_program_inverts_its_content() {
    if !have_gpu() {
        return;
    }
    let frame = custom_still(custom_job("invert", 0));
    assert!(near(frame.at(40, 90), [0, 255, 255, 255], 2), "red inverts: {:?}", frame.at(40, 90));
    assert!(near(frame.at(280, 90), [255, 255, 0, 255], 2), "blue inverts: {:?}", frame.at(280, 90));
}

#[test]
fn a_custom_program_chains_with_other_effects_and_reads_frame_driven_uniforms() {
    if !have_gpu() {
        return;
    }
    let chained = custom_still(custom_job("chained", 0));
    let edge = chained.at(160, 90);
    assert!((40..=90).contains(&edge[0]) && (40..=90).contains(&edge[2]), "blurred, inverted, then dimmed: {edge:?}");
    assert!(near(chained.at(40, 90), [0, 128, 128, 255], 3), "away from the edge: {:?}", chained.at(40, 90));
    let half = custom_still(custom_job("animated", 5));
    assert!(near(half.at(40, 90), [128, 0, 0, 255], 3), "amount 0.5 at frame 5: {:?}", half.at(40, 90));
    let split = custom_still(custom_job("split", 0));
    assert!(near(split.at(40, 90), [255, 0, 0, 255], 3), "left of the split is untouched: {:?}", split.at(40, 90));
    assert!(near(split.at(280, 90), [0, 128, 128, 255], 3), "right of it runs both programs: {:?}", split.at(280, 90));
}

#[test]
fn a_custom_program_with_comments_still_runs_under_a_split() {
    if !have_gpu() {
        return;
    }
    let frame = custom_still(custom_job("split-commented", 0));
    assert!(near(frame.at(40, 90), [255, 0, 0, 255], 3), "left of the split is untouched: {:?}", frame.at(40, 90));
    assert!(near(frame.at(280, 90), [0, 255, 255, 255], 3), "right of it inverts: {:?}", frame.at(280, 90));
}

#[test]
fn a_custom_program_that_only_breaks_under_a_split_fails_the_render() {
    if !have_gpu() {
        return;
    }
    let dir = scratch("custom-split");
    let mut job = custom_job("split-clashing", 0);
    job.output = dir.path().join("frame.png");
    let error = render_still(&job).expect_err("the split program redefines fx_custom").to_string();
    assert!(error.contains("Fx.custom: the shader does not compile"), "{error}");
}

#[test]
fn a_uniform_that_would_be_left_out_fails_the_render() {
    for (id, needle) in [
        ("wrong-type", "uniform `amount` is a `f32`"),
        ("misspelled", "uniform `amuont`"),
        ("missing", "uniform `amount` has no value"),
        ("null-uniform", "uniform \"amount\" must be"),
    ] {
        let dir = scratch("custom-uniform");
        let mut job = custom_job(id, 0);
        job.output = dir.path().join("frame.png");
        let error = render_still(&job).expect_err(id).to_string();
        assert!(error.contains("Fx.custom") && error.contains(needle), "{id}: {error}");
    }
}

#[test]
fn a_custom_program_that_cannot_render_fails_by_name() {
    for (id, needle) in
        [("broken", "does not compile"), ("timed", "nsh.time counts from when the frame was first drawn")]
    {
        let dir = scratch("custom-error");
        let mut job = custom_job(id, 0);
        job.output = dir.path().join("frame.png");
        let error = render_still(&job).expect_err(id).to_string();
        assert!(error.contains("Fx.custom") && error.contains(needle), "{id}: {error}");
    }
}

fn custom_job(id: &str, frame: u32) -> StillJob {
    let mut job = StillJob::new(fixture("custom.tsx"), "frame.png");
    job.composition = Some(id.to_owned());
    job.frame = frame;
    job
}

fn custom_still(mut job: StillJob) -> Still {
    let dir = scratch("custom");
    job.output = dir.path().join("frame.png");
    render_still(&job).expect("renders");
    decoded(&job.output)
}

#[test]
fn a_custom_program_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes("custom.tsx", 1);
    assert_eq!(one.len(), 20, "one hash a frame");
    assert_eq!(one, hashes("custom.tsx", 4));
}

fn map_shot(id: &str) -> Still {
    let mut job = StillJob::new(fixture("map.tsx"), "frame.png");
    job.composition = Some(id.to_owned());
    custom_still(job)
}

#[test]
fn a_custom_program_reads_its_map_over_the_same_box() {
    if !have_gpu() {
        return;
    }
    let plain = map_shot("plain");
    let halves = map_shot("halves");
    for (x, y) in [(8, 8), (90, 60), (159, 170)] {
        assert_eq!(halves.at(x, y), plain.at(x, y), "black map leaves ({x}, {y}) alone");
    }
    assert!(near(halves.at(280, 8), [0, 255, 255, 255], 2), "white map inverts red: {:?}", halves.at(280, 8));
    assert!(near(halves.at(280, 172), [0, 255, 255, 255], 2), "down to the bottom: {:?}", halves.at(280, 172));
    assert!(map_shot("pass").pixels == map_shot("pass-plain").pixels, "a map the program does not use changes nothing");
    assert!(map_shot("size").pixels == map_shot("size-plain").pixels, "nsh.size is the layer's box with a map");
    let split = map_shot("split");
    assert_eq!(split.at(200, 8), plain.at(200, 8), "left of the split is untouched");
    assert!(near(split.at(280, 8), [0, 255, 255, 255], 2), "right of it inverts: {:?}", split.at(280, 8));
}

#[test]
fn a_custom_program_names_a_missing_or_wrong_map() {
    for (id, needle) in [("no-map", "Fx.custom: sample_map needs a map"), ("map-element", "Fx.custom: map must be")] {
        let dir = scratch("map-error");
        let mut job = StillJob::new(fixture("map.tsx"), dir.path().join("frame.png"));
        job.composition = Some(id.to_owned());
        let error = render_still(&job).expect_err(id).to_string();
        assert!(error.contains(needle), "{id}: {error}");
    }
}

#[test]
fn a_custom_program_with_a_map_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes("map.tsx", 1);
    assert_eq!(one.len(), 20, "one hash a frame");
    assert_eq!(one, hashes("map.tsx", 4));
}

fn displaced(id: &str, frame: u32) -> Still {
    let mut job = StillJob::new(fixture("displace.tsx"), "frame.png");
    job.composition = Some(id.to_owned());
    job.frame = frame;
    custom_still(job)
}

#[test]
fn displace_pushes_pixels_by_the_red_and_green_of_its_map() {
    if !have_gpu() {
        return;
    }
    let same = displaced("same", 0);
    assert!(displaced("grey", 0).pixels == same.pixels, "a grey map is identity");
    assert!(displaced("clear", 0).pixels == same.pixels, "a transparent map is identity");
    for (id, x, y) in [("right", 160, 80), ("left", 80, 80), ("down", 120, 120)] {
        let moved = displaced(id, 0);
        assert!(
            near(moved.at(x, y), [255, 255, 255, 255], 2),
            "{id} moves the square to ({x}, {y}): {:?}",
            moved.at(x, y)
        );
        assert!(near(moved.at(120, 80), [0, 0, 0, 255], 2), "{id} leaves black behind: {:?}", moved.at(120, 80));
    }
    let moving = displaced("moving", 10);
    assert!(moving.pixels == displaced("right", 0).pixels, "x read from the frame animates");
    let mut job = StillJob::new(fixture("displace.tsx"), "frame.png");
    job.composition = Some("no-map".to_owned());
    let error = render_still(&job).expect_err("displace needs a map").to_string();
    assert!(error.contains("Fx.displace: map must be"), "{error}");
}

#[test]
fn displace_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes("displace.tsx", 1);
    assert_eq!(one.len(), 20, "one hash a frame");
    assert_eq!(one, hashes("displace.tsx", 4));
}

fn shot(entry: &str, id: &str, frame: u32) -> Still {
    let mut job = StillJob::new(fixture(entry), "frame.png");
    job.composition = Some(id.to_owned());
    job.frame = frame;
    custom_still(job)
}

fn refused(entry: &str, id: &str, needle: &str) {
    let dir = scratch("refused");
    let mut job = StillJob::new(fixture(entry), dir.path().join("frame.png"));
    job.composition = Some(id.to_owned());
    let error = render_still(&job).expect_err(id).to_string();
    assert!(error.contains(needle), "{id}: {error}");
}

#[test]
fn turbulent_displace_is_seeded_and_moves_with_the_frame() {
    if !have_gpu() {
        return;
    }
    let turbulent = |id: &str, frame: u32| shot("turbulence.tsx", id, frame).pixels;
    let now = turbulent("turbulent", 10);
    assert!(now != turbulent("plain", 10), "the square bends");
    assert!(now == turbulent("turbulent", 10), "the same frame is equal");
    assert!(now != turbulent("turbulent", 11), "the next frame differs");
    assert!(now != turbulent("turbulent-seed", 10), "another seed differs");
    assert!(turbulent("turbulent-none", 10) == turbulent("plain", 10), "amount 0 is identity");
    assert!(turbulent("turbulent-still", 10) == turbulent("turbulent-still", 11), "speed 0 holds");
    refused("turbulence.tsx", "bad-size", "Fx.turbulentDisplace: size");
    refused("turbulence.tsx", "bad-seed", "Fx.turbulentDisplace: seed");
}

#[test]
fn roughen_edges_breaks_up_the_outline_and_leaves_the_inside_alone() {
    if !have_gpu() {
        return;
    }
    let plain = shot("turbulence.tsx", "plain", 10);
    let rough = shot("turbulence.tsx", "rough", 10);
    for y in 0..180 {
        for x in 0..320 {
            let inside = (109..191).contains(&x) && (49..131).contains(&y);
            let outside = !(91..209).contains(&x) || !(31..149).contains(&y);
            if inside || outside {
                assert_eq!(rough.at(x, y), plain.at(x, y), "({x}, {y}) is away from the edge");
            }
        }
    }
    let ragged = (108..192).filter(|x| (32..48).any(|y| rough.at(*x, y) != plain.at(*x, y))).count();
    assert!(ragged > 42, "over half of the top edge breaks up: {ragged} of 84 columns");
    assert!(rough.pixels == shot("turbulence.tsx", "rough", 10).pixels, "the same frame is equal");
    assert!(rough.pixels != shot("turbulence.tsx", "rough", 11).pixels, "the next frame differs");
    assert!(rough.pixels != shot("turbulence.tsx", "rough-seed", 10).pixels, "another seed differs");
    refused("turbulence.tsx", "bad-amount", "Fx.roughenEdges: amount");
}

#[test]
fn turbulence_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    for id in ["turbulent", "rough"] {
        let one = hashes_comp("turbulence.tsx", Some(id), 1);
        assert_eq!(one.len(), 20, "one hash a frame");
        assert_eq!(one, hashes_comp("turbulence.tsx", Some(id), 4), "{id}");
    }
}

#[test]
fn grow_and_shrink_move_the_edge_by_their_radius() {
    if !have_gpu() {
        return;
    }
    let lit = |id: &str| {
        let still = shot("outline.tsx", id, 0);
        let across: Vec<u32> = (80..140).filter(|x| still.at(*x, 85) == [255, 0, 0, 255]).collect();
        let down: Vec<u32> = (60..120).filter(|y| still.at(105, *y) == [255, 0, 0, 255]).collect();
        let partial = still.pixels.chunks(4).filter(|p| p[0] != 0 && p[0] != 255).count();
        assert_eq!(partial, 0, "{id} has hard edges");
        (across, down)
    };
    assert_eq!(lit("plain"), ((100..110).collect(), (80..90).collect()));
    assert_eq!(lit("grow"), ((96..114).collect(), (76..94).collect()), "10 grown by 4 is 18");
    assert_eq!(lit("shrink"), ((102..108).collect(), (82..88).collect()), "10 shrunk by 2 is 6");
    refused("outline.tsx", "wide-grow", "Fx.grow: radius");
}

#[test]
fn an_outline_is_round_and_leaves_the_fill_alone() {
    if !have_gpu() {
        return;
    }
    let plain = shot("outline.tsx", "plain", 0);
    let outline = shot("outline.tsx", "outline", 0);
    for y in 80..90 {
        for x in 100..110 {
            assert_eq!(outline.at(x, y), plain.at(x, y), "the fill at ({x}, {y})");
        }
    }
    for (x, y) in [(92, 85), (117, 85), (105, 72), (105, 97), (96, 76)] {
        assert_eq!(outline.at(x, y), [0, 255, 0, 255], "outline at ({x}, {y})");
    }
    for (x, y) in [(91, 85), (118, 85), (105, 71), (105, 98), (93, 73), (116, 96)] {
        assert_eq!(outline.at(x, y), [0, 0, 0, 255], "nothing at ({x}, {y})");
    }
    refused("outline.tsx", "wide-outline", "Fx.outline: width");
    refused("outline.tsx", "bad-color", "Fx.outline: color");
}

#[test]
fn an_edge_glow_fades_out_from_the_shape() {
    if !have_gpu() {
        return;
    }
    let plain = shot("outline.tsx", "plain", 0);
    let glow = shot("outline.tsx", "glow", 0);
    assert_eq!(glow.at(105, 85), plain.at(105, 85), "the fill");
    let fall: Vec<u8> = [111, 115, 120, 126].iter().map(|x| glow.at(*x, 85)[2]).collect();
    assert!(fall.windows(2).all(|pair| pair[0] > pair[1]) && fall[0] > 40, "fades: {fall:?}");
    assert_eq!(glow.at(136, 85), [0, 0, 0, 255], "gone past its width");
    refused("outline.tsx", "wide-glow", "Fx.edgeGlow: width");
}

#[test]
fn an_outline_of_thin_content_has_no_holes() {
    if !have_gpu() {
        return;
    }
    let outline = shot("outline.tsx", "thin-outline", 0);
    for y in 25..110_u32 {
        for x in 25..220_u32 {
            let dot = f64::from(x.abs_diff(40)).hypot(f64::from(y.abs_diff(40)));
            let line = f64::from(x.saturating_sub(199) + 100_u32.saturating_sub(x)).hypot(f64::from(y.abs_diff(90)));
            let away = dot.min(line);
            if away == 0.0 {
                assert_eq!(outline.at(x, y), [255, 0, 0, 255], "the content at ({x}, {y})");
            } else if away <= 8.0 {
                assert_eq!(outline.at(x, y), [0, 255, 0, 255], "a hole at ({x}, {y})");
            } else if away >= 9.0 {
                assert_eq!(outline.at(x, y), [0, 0, 0, 255], "outline past its width at ({x}, {y})");
            }
        }
    }
}

#[test]
fn an_edge_glow_of_thin_content_fades_without_bands() {
    if !have_gpu() {
        return;
    }
    let glow = shot("outline.tsx", "thin-glow", 0);
    for (x, y, dx, dy) in [(40, 40, 1, 0), (40, 40, 0, -1), (150, 90, 0, 1), (150, 90, 0, -1), (199, 90, 1, 0)] {
        let out: Vec<u8> = (1..=24).map(|step| glow.at((x + dx * step) as u32, (y + dy * step) as u32)[2]).collect();
        assert!(out.windows(2).all(|pair| pair[0] >= pair[1]), "from ({x}, {y}) by ({dx}, {dy}): {out:?}");
        assert!(out[0] > 200 && out[23] == 0, "from ({x}, {y}) by ({dx}, {dy}): {out:?}");
    }
}

#[test]
fn outlines_and_growth_are_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    for id in ["grow", "outline", "glow"] {
        let one = hashes_comp("outline.tsx", Some(id), 1);
        assert_eq!(one.len(), 20, "one hash a frame");
        assert_eq!(one, hashes_comp("outline.tsx", Some(id), 4), "{id}");
    }
}

#[test]
fn a_directional_blur_smears_along_its_angle_only() {
    if !have_gpu() {
        return;
    }
    let shot = |id: &str| {
        let mut job = StillJob::new(fixture("directional.tsx"), "frame.png");
        job.composition = Some(id.to_owned());
        custom_still(job)
    };
    let across = shot("angle-0");
    assert!((40..=215).contains(&across.at(80, 90)[0]), "the vertical edge smears: {:?}", across.at(80, 90));
    assert!(near(across.at(160, 43), [0, 0, 0, 255], 2), "above the top edge stays black: {:?}", across.at(160, 43));
    assert!(near(across.at(160, 47), [255, 255, 255, 255], 2), "below it stays white: {:?}", across.at(160, 47));
    let down = shot("angle-90");
    assert!((40..=215).contains(&down.at(160, 45)[0]), "the horizontal edge smears: {:?}", down.at(160, 45));
    assert!(near(down.at(78, 90), [0, 0, 0, 255], 2), "left of the left edge stays black: {:?}", down.at(78, 90));
    assert!(near(down.at(82, 90), [255, 255, 255, 255], 2), "right of it stays white: {:?}", down.at(82, 90));
    let long = shot("long");
    let step = (40..120).map(|x| long.at(x + 1, 90)[0].abs_diff(long.at(x, 90)[0])).max();
    assert!(step <= Some(4), "a long smear is a smooth ramp, not ghost copies: a step of {step:?}");
}

#[test]
fn a_lens_moves_the_corners_by_the_sign_of_its_distortion() {
    if !have_gpu() {
        return;
    }
    let lens = |id: &str| shot("lens.tsx", id, 0);
    assert!(lens("lens-none").pixels == lens("framed").pixels, "distortion 0 is identity");
    let barrel = lens("barrel");
    assert_eq!(barrel.at(2, 2), [0, 0, 0, 255], "barrel pulls the corner in");
    assert_eq!(barrel.at(317, 177), [0, 0, 0, 255], "and the far one");
    assert_eq!(barrel.at(160, 90), [255, 255, 255, 255], "the centre stays");
    let (framed, pincushion) = (lens("framed"), lens("pincushion"));
    assert_eq!(framed.at(16, 16), [0, 0, 0, 255]);
    assert_eq!(pincushion.at(16, 16), [255, 255, 255, 255], "pincushion pushes the corner out");
    assert_eq!(pincushion.at(160, 90), [255, 255, 255, 255], "the centre stays");
    refused("lens.tsx", "bad-distortion", "Fx.lens: distortion");
}

#[test]
fn a_pinch_draws_in_and_a_negative_one_bulges() {
    if !have_gpu() {
        return;
    }
    let pinch = |id: &str| shot("lens.tsx", id, 0);
    let plain = pinch("square");
    assert!(pinch("pinch-none").pixels == plain.pixels, "strength 0 is identity");
    assert_eq!(plain.at(187, 90), [255, 255, 255, 255]);
    assert_eq!(pinch("pinch").at(187, 90), [0, 0, 0, 255], "the edge is drawn towards the centre");
    assert_eq!(plain.at(195, 90), [0, 0, 0, 255]);
    let bulge = pinch("bulge");
    assert_eq!(bulge.at(195, 90), [255, 255, 255, 255], "the edge swells outward");
    assert_eq!(bulge.at(10, 10), plain.at(10, 10), "outside the circle");
    refused("lens.tsx", "bad-strength", "Fx.pinch: strength");
}

#[test]
fn a_shockwave_bends_only_the_ring_it_has_reached() {
    if !have_gpu() {
        return;
    }
    let wave = |id: &str| shot("lens.tsx", id, 0);
    let plain = wave("stripes");
    assert!(wave("wave-start").pixels == plain.pixels, "progress 0 is identity");
    assert!(wave("wave-end").pixels == plain.pixels, "progress 1 is identity");
    let middle = wave("wave");
    let mut moved = 0;
    for y in 0..180 {
        for x in 0..320 {
            let radius = (f64::from(x) + 0.5 - 160.0).hypot(f64::from(y) + 0.5 - 90.0);
            if (radius - 91.8).abs() > 28.0 {
                assert_eq!(middle.at(x, y), plain.at(x, y), "({x}, {y}) is off the ring");
            } else if middle.at(x, y) != plain.at(x, y) {
                moved += 1;
            }
        }
    }
    assert!(moved > 1000, "the ring bends the stripes: {moved} pixels");
    assert!(wave("wave-corner").pixels != middle.pixels, "at moves the middle of the ring");
    refused("lens.tsx", "bad-progress", "Fx.shockwave: progress");
    refused("lens.tsx", "bad-at", "Fx.shockwave: at");
}

#[test]
fn lens_warps_are_the_same_on_one_and_four_workers_and_from_any_start() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes_comp("lens.tsx", Some("moving"), 1);
    assert_eq!(one.len(), 20, "one hash a frame");
    assert_eq!(one, hashes_comp("lens.tsx", Some("moving"), 4));
    let moving = |frame: u32| shot("lens.tsx", "moving", frame).pixels;
    assert!(moving(7) != moving(8), "the warp follows the frame");
    assert!(moving(7) == moving(7), "a frame alone repeats");
}

fn graded(composition: &str) -> Still {
    still_comp("grading.tsx", composition, 0).expect("renders")
}

#[test]
fn grading_left_at_its_defaults_changes_no_pixel() {
    if !have_gpu() {
        return;
    }
    let (identity, plain) = (graded("identity"), graded("passed"));
    let differing: Vec<_> =
        identity.pixels.iter().zip(&plain.pixels).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
    assert!(
        identity.pixels.len() == plain.pixels.len() && differing.is_empty(),
        "{} bytes differ, first {:?}",
        differing.len(),
        differing.first()
    );
}

#[test]
fn cdl_curves_and_hsl_move_the_colours_they_name_and_leave_the_others() {
    if !have_gpu() {
        return;
    }
    let frame = graded("grade");
    let expected: [(&str, [u8; 3]); 14] = [
        ("hsl greys a blue inside its range", [144, 144, 144]),
        ("hsl leaves a red outside its range", [255, 0, 0]),
        ("cdl slope multiplies one channel", [128, 64, 64]),
        ("cdl offset lifts one channel", [64, 128, 64]),
        ("cdl power bends the middle", [64, 64, 64]),
        ("cdl saturation 0 leaves the luma", [54, 54, 54]),
        ("the master curve passes through its point", [192, 192, 192]),
        ("a red curve inverts red only", [0, 128, 0]),
        ("a flat stretch of a curve does not overshoot", [128, 128, 128]),
        ("hsl turns red to green", [0, 255, 0]),
        ("hsl lightens a red in its range", [255, 64, 64]),
        ("hsl range leaves grey, which has no hue", [128, 128, 128]),
        ("hsl with no range reaches grey", [255, 255, 255]),
        ("a curve is flat before its first point", [128, 128, 128]),
    ];
    for (index, (name, [r, g, b])) in expected.into_iter().enumerate() {
        let index = index as u32;
        let actual = frame.at(index % 5 * 100 + 50, index / 5 * 100 + 50);
        assert!(near(actual, [r, g, b, 255], 2), "{name}: {actual:?}");
    }
    let both = frame.at(450, 250);
    assert!(near(both, [255, 0, 0, 255], 2), "the master curve runs before the red curve: {both:?}");
}

#[test]
fn a_bad_grading_argument_names_the_builder() {
    for (composition, needle) in
        [("order", "Fx.curves"), ("short", "Fx.curves"), ("slope", "Fx.cdl"), ("hue", "Fx.hsl")]
    {
        let error = still_comp("grading_bad.tsx", composition, 0).expect_err("a bad argument must fail").to_string();
        assert!(error.contains(needle), "{composition}: {error}");
    }
}

#[test]
fn grading_that_moves_with_the_frame_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes_comp("grading.tsx", Some("moving"), 1);
    assert_eq!(one.len(), 8, "one hash a frame");
    assert_ne!(one[0][6..], one[7][6..], "the grade moves");
    assert_eq!(one, hashes_comp("grading.tsx", Some("moving"), 4));
}

#[test]
fn key_and_luma_key_remove_what_they_name_and_despill_takes_the_green_fringe() {
    if !have_gpu() {
        return;
    }
    let frame = still_comp("keying.tsx", "key", 0).expect("renders");
    let expected: [(&str, [u8; 3]); 10] = [
        ("a darker screen green is removed", [255, 0, 255]),
        ("a red subject stays", [255, 0, 0]),
        ("a green fringe loses its green", [64, 64, 64]),
        ("despill 0 keeps the fringe", [64, 192, 64]),
        ("grey is left alone", [128, 128, 128]),
        ("a blue screen despills blue", [64, 64, 64]),
        ("luma key removes black", [255, 0, 255]),
        ("luma key keeps grey", [128, 128, 128]),
        ("an inverted luma key removes grey", [255, 0, 255]),
        ("grey between low and high is half there", [190, 62, 190]),
    ];
    for (index, (name, [r, g, b])) in expected.into_iter().enumerate() {
        let index = index as u32;
        let actual = frame.at(index % 5 * 100 + 50, index / 5 * 100 + 50);
        assert!(near(actual, [r, g, b, 255], 4), "{name}: {actual:?}");
    }
}

#[test]
fn matte_choke_shrinks_grows_and_feathers_the_edge() {
    if !have_gpu() {
        return;
    }
    let frame = still_comp("keying.tsx", "choke", 0).expect("renders");
    let across = |tile: u32, x: u32| frame.at(tile * 100 + x, 50);
    let white = [255, 255, 255, 255];
    let black = [0, 0, 0, 255];
    for (name, tile, first, last, color) in [
        ("the default changes nothing", 0, 40, 59, white),
        ("shrink 1 removes one pixel", 1, 41, 58, white),
        ("shrink -1 adds one pixel of the edge colour", 2, 39, 60, [255, 0, 0, 255]),
    ] {
        for (x, expected) in [(first - 1, black), (first, color), (last, color), (last + 1, black)] {
            assert!(near(across(tile, x), expected, 2), "{name} at {x}: {:?}", across(tile, x));
        }
        let column = frame.at(tile * 100 + 50, first);
        assert!(near(column, color, 2), "{name} from the top: {column:?}");
        let above = frame.at(tile * 100 + 50, first - 1);
        assert!(near(above, black, 2), "{name} above the top: {above:?}");
    }
    let soft = [36, 39, 42, 50].map(|x| across(3, x)[0]);
    assert!(soft[0] < soft[1] && soft[1] < soft[2] && soft[2] < soft[3], "a ramp: {soft:?}");
    assert!(soft[1] > 20 && soft[2] < 235 && soft[3] > 250, "soft only near the edge: {soft:?}");
    assert!(near(across(4, 41), [128, 128, 128, 255], 3), "shrink 1.5 is halfway: {:?}", across(4, 41));
}

#[test]
fn matte_choke_grows_a_keyed_soft_edge_in_the_subject_colour() {
    if !have_gpu() {
        return;
    }
    let frame = still_comp("keying.tsx", "grow", 0).expect("renders");
    let [subject, ground] = [[216.0, 160.0, 112.0], [255.0, 0.0, 255.0]];
    let stray: Vec<_> = (0..200 * 200)
        .map(|at| (at % 200, at / 200, frame.at(at % 200, at / 200)))
        .filter(|(_, _, pixel)| {
            let part = f64::from(pixel[1]) / subject[1];
            [0, 2].into_iter().any(|channel: usize| {
                let due = ground[channel] + (subject[channel] - ground[channel]) * part;
                (f64::from(pixel[channel]) - due).abs() > 4.0
            })
        })
        .collect();
    assert!(
        stray.is_empty(),
        "{} pixels are neither the subject nor the ground, first {:?}",
        stray.len(),
        stray.first()
    );
    assert!(near(frame.at(26, 100), [216, 160, 112, 255], 3), "the edge moved out: {:?}", frame.at(26, 100));
}

#[test]
fn matte_choke_grows_a_thin_keyed_part_in_its_own_colour() {
    if !have_gpu() {
        return;
    }
    let frame = still_comp("keying.tsx", "grow-thin", 0).expect("renders");
    let dark: Vec<_> =
        (20..80).map(|y| (y, frame.at(49, y))).filter(|(_, pixel)| pixel[1] < 140 && pixel[0] < 200).collect();
    assert!(dark.is_empty(), "the grown band carries the fringe colour: {dark:?}");
}

#[test]
fn matte_choke_counts_composition_pixels_at_any_scale() {
    if !have_gpu() {
        return;
    }
    let dir = scratch("choke-scale");
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture("keying.tsx"), &output);
    job.composition = Some("choke".to_owned());
    job.scale = 2.0;
    render_still(&job).expect("renders");
    let frame = decoded(&output);
    let row = [80, 81, 82, 117, 118, 119].map(|x| frame.at(200 + x, 100)[0]);
    assert!(row[0] < 3 && row[1] < 3 && row[2] > 252 && row[3] > 252 && row[4] < 3 && row[5] < 3, "{row:?}");
}

#[test]
fn a_bad_keying_argument_names_the_builder() {
    for (composition, needle) in [
        ("despill", "Fx.key"),
        ("color", "Fx.key"),
        ("luma", "Fx.lumaKey"),
        ("choke", "Fx.matteChoke"),
        ("feather", "Fx.matteChoke"),
    ] {
        let error = still_comp("keying_bad.tsx", composition, 0).expect_err("a bad argument must fail").to_string();
        assert!(error.contains(needle), "{composition}: {error}");
    }
}

#[test]
fn keying_that_moves_with_the_frame_is_the_same_on_one_and_four_workers() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes_comp("keying.tsx", Some("moving"), 1);
    assert_eq!(one.len(), 8, "one hash a frame");
    assert_ne!(one[0][6..], one[7][6..], "the key moves");
    assert_eq!(one, hashes_comp("keying.tsx", Some("moving"), 4));
}

#[test]
fn a_gradient_map_recolours_by_brightness() {
    if !have_gpu() {
        return;
    }
    let mapped = shot("looks.tsx", "gradient-map", 0);
    assert!(near(mapped.at(50, 90), [0, 0, 128, 255], 2), "black takes the first stop: {:?}", mapped.at(50, 90));
    assert!(
        near(mapped.at(150, 90), [255, 1, 103, 255], 3),
        "mid grey takes the middle stop: {:?}",
        mapped.at(150, 90)
    );
    assert!(near(mapped.at(260, 90), [255, 255, 255, 255], 2), "white takes the last stop: {:?}", mapped.at(260, 90));
    refused("looks.tsx", "one-stop", "Fx.gradientMap: colors");
    refused("looks.tsx", "nine-stops", "Fx.gradientMap: colors");
    refused("looks.tsx", "bad-stop", "Fx.gradientMap: colors");
}

#[test]
fn a_colour_replace_moves_near_colours_and_keeps_their_shade() {
    if !have_gpu() {
        return;
    }
    let replaced = shot("looks.tsx", "replace", 0);
    assert!(near(replaced.at(50, 90), [64, 64, 192, 255], 2), "the colour itself: {:?}", replaced.at(50, 90));
    assert!(
        near(replaced.at(150, 90), [48, 48, 176, 255], 2),
        "a darker copy stays darker: {:?}",
        replaced.at(150, 90)
    );
    assert!(near(replaced.at(260, 90), [0, 255, 0, 255], 2), "another colour stays: {:?}", replaced.at(260, 90));
    let exact = shot("looks.tsx", "replace-exact", 0);
    assert!(near(exact.at(150, 90), [176, 48, 48, 255], 2), "past the tolerance: {:?}", exact.at(150, 90));
    refused("looks.tsx", "wide-tolerance", "Fx.colorReplace: tolerance");
    refused("looks.tsx", "no-target", "Fx.colorReplace: to");
}

#[test]
fn a_crosshatch_draws_more_lines_where_it_is_darker() {
    if !have_gpu() {
        return;
    }
    let hatched = shot("looks.tsx", "hatch", 0);
    let ink = |left: u32| {
        (left..left + 80)
            .flat_map(|x| (50..130).map(move |y| (x, y)))
            .filter(|(x, y)| hatched.at(*x, *y)[0] < 128)
            .count()
    };
    let (black, grey, white) = (ink(10), ink(110), ink(210));
    assert_eq!(white, 0, "white stays paper");
    assert!(grey > 1000 && black > grey * 3 / 2 && black < 6400, "black {black}, grey {grey}");
    refused("looks.tsx", "tight-hatch", "Fx.crosshatch: spacing");
}

#[test]
fn a_kuwahara_flattens_a_speck_and_keeps_a_hard_edge() {
    if !have_gpu() {
        return;
    }
    let oil = shot("looks.tsx", "oil", 0);
    for x in [150, 158, 159] {
        assert_eq!(oil.at(x, 40), [0, 0, 0, 255], "black up to the edge at {x}");
    }
    for x in [160, 161, 170] {
        assert_eq!(oil.at(x, 40), [255, 255, 255, 255], "white from the edge at {x}");
    }
    for (x, y) in [(60, 90), (61, 91)] {
        assert!(oil.at(x, y)[0] < 40, "the speck is gone at ({x}, {y}): {:?}", oil.at(x, y));
    }
    refused("looks.tsx", "wide-oil", "Fx.kuwahara: radius");
}

#[test]
fn ascii_art_picks_denser_characters_for_brighter_cells() {
    if !have_gpu() {
        return;
    }
    let text = shot("looks.tsx", "text", 0);
    let lit = |left: u32| {
        (left..left + 80).flat_map(|x| (50..130).map(move |y| (x, y))).filter(|(x, y)| text.at(*x, *y)[0] > 100).count()
    };
    let (black, grey, white) = (lit(10), lit(110), lit(210));
    assert_eq!(black, 0, "black is a space");
    assert!(grey > 500 && white > grey * 2 && white < 6400, "white {white}, grey {grey}");
    for y in 50..60 {
        for x in 210..220 {
            assert_eq!(text.at(x, y), text.at(x + 10, y + 10), "one character per 10 pixel cell, at ({x}, {y})");
        }
    }
    let green = shot("looks.tsx", "text-green", 0);
    let cell: Vec<[u8; 4]> =
        (210..220).flat_map(|x| (50..60).map(move |y| (x, y))).map(|(x, y)| green.at(x, y)).collect();
    assert!(
        cell.contains(&[0, 255, 0, 255]) && cell.iter().all(|p| p[0] == 0 && p[2] == 0),
        "drawn in the cell's own colour"
    );
    refused("looks.tsx", "tiny-text", "Fx.ascii: cell");
}

#[test]
fn linear_averages_real_light_in_every_blur() {
    if !have_gpu() {
        return;
    }
    let pair = |id: &str| (shot("linear.tsx", id, 0), shot("linear.tsx", &format!("{id}-linear"), 0));
    let decoded = |v: u8| ((f32::from(v) / 255.0 + 0.055) / 1.055).powf(2.4) * 255.0;
    let (plain, lit) = pair("blur");
    for x in [140, 160, 180] {
        let (was, now) = (plain.at(x, 90), lit.at(x, 90));
        assert!(now[0] > was[0] && now[1] > was[1], "brighter at {x}: {was:?} {now:?}");
        for channel in 0..2 {
            let share = decoded(now[channel]);
            assert!((share - f32::from(was[channel])).abs() < 8.0, "the same width at {x}: {was:?} {now:?}");
        }
    }
    for (id, x) in [("smear", 160), ("zoom", 180)] {
        let (was, now) = pair(id);
        let (was, now) = (was.at(x, 90), now.at(x, 90));
        assert!(now[0] > was[0] + 20 && now[1] > was[1] + 20, "{id}: {was:?} {now:?}");
    }
    let (was, now) = pair("bloom");
    assert!(now.at(195, 90)[0] > was.at(195, 90)[0] + 20, "bloom: {:?} {:?}", was.at(195, 90), now.at(195, 90));
    let (_, dim) = pair("dim-bloom");
    assert!(dim.at(194, 90)[0] > 20, "a colour above the threshold still glows: {:?}", dim.at(194, 90));
    let (_, inverted) = pair("then-invert");
    let middle = lit.at(160, 90);
    assert!(near(inverted.at(160, 90), [255 - middle[0], 255 - middle[1], 255, 255], 2), "{:?}", inverted.at(160, 90));
    let (_, half) = pair("half");
    assert_eq!(half.at(40, 90), [255, 0, 0, 255], "the other side is untouched");
    assert!(near(half.at(170, 90), lit.at(170, 90), 2), "{:?} {:?}", half.at(170, 90), lit.at(170, 90));
    let (was, now) = pair("no-average");
    assert_eq!(was.pixels, now.pixels, "nothing to average");
    refused("linear.tsx", "bad-linear", "<Effects>: linear");
}

#[test]
fn a_linear_blur_before_a_large_cube_averages_light_and_then_grades_it() {
    if !have_gpu() {
        return;
    }
    let edge = |id: &str| (99..=100).map(|x| i32::from(shot("lut_layer.tsx", id, 0).at(x, 50)[0])).sum::<i32>() / 2;
    let (plain, lit) = (edge("blur-lut"), edge("blur-lut-linear"));
    assert!((plain - 127).abs() <= 6, "the inverted middle of the stored values: {plain}");
    assert!((lit - 67).abs() <= 10, "the inverted middle of the light: {lit}");
}

#[test]
fn a_large_cube_leaves_nothing_below_a_turned_or_scaled_layer() {
    if !have_gpu() {
        return;
    }
    for (id, below) in [("rotated", 64), ("scaled", 50), ("split", 64)] {
        let frame = shot("lut_layer.tsx", id, 0);
        assert!(near(frame.at(100, 30), [128, 128, 128, 255], 2), "{id}: the box is drawn: {:?}", frame.at(100, 30));
        let stray = (0..200).flat_map(|x| (below..100).map(move |y| (x, y))).find(|&(x, y)| frame.at(x, y) != [255; 4]);
        assert_eq!(stray.map(|(x, y)| (x, y, frame.at(x, y))), None, "{id}: only the page is below the box");
    }
}

#[test]
fn a_wide_linear_blur_of_a_thin_line_fades_without_stripes() {
    if !have_gpu() {
        return;
    }
    for radius in [60, 100, 200, 400] {
        for (name, centre, upright) in [("upright", 160, true), ("level", 90, false)] {
            let still = shot("linear.tsx", &format!("{name}-{radius}-linear"), 0);
            let profile: Vec<u8> =
                (0..centre).map(|at| if upright { still.at(at, 90) } else { still.at(160, at) }[0]).collect();
            assert!(profile[centre as usize - 1] > 5, "{name} {radius}: the line is drawn: {profile:?}");
            assert!(
                profile
                    .iter()
                    .scan(0, |peak, &v| Some(std::mem::replace(peak, v.max(*peak)).saturating_sub(v)))
                    .all(|drop| drop <= 1),
                "{name} {radius}: brighter towards the line all the way: {profile:?}"
            );
        }
    }
}

#[test]
fn looks_and_linear_blurs_are_the_same_on_one_and_four_workers_and_alone() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let one = hashes_comp("linear.tsx", Some("moving"), 1);
    assert_eq!(one.len(), 12);
    assert_eq!(one, hashes_comp("linear.tsx", Some("moving"), 4));
    let dir = scratch("alone");
    let hash = dir.path().join("hash.txt");
    let mut job = RenderJob::new(fixture("linear.tsx"), dir.path().join("out.mp4"));
    job.composition = Some("moving".to_owned());
    job.frames = Some(supermotion::FrameRange { start: 7, end: 7 }.into());
    job.frame_hashes = Some(hash.clone());
    job.hardware = Hardware::Software;
    render(&job, |_| {}).expect("renders");
    assert_eq!(std::fs::read_to_string(&hash).expect("the hash").trim(), one[7]);
}

#[test]
fn a_beam_has_a_white_core_a_coloured_glow_and_tapered_ends() {
    let frame = still_comp("beam.tsx", "steady", 0).expect("renders");
    let core = frame.at(160, 100);
    assert!(core[0] > 220 && core[1] > 220 && core[2] > 220, "the core is white: {core:?}");
    let glow = frame.at(160, 116);
    assert!(glow[2] > 30 && glow[2] > glow[0], "the glow is blue: {glow:?}");
    let white = |x: u32| (0..200).filter(|y| frame.at(x, *y)[0] > 220).count();
    assert!(white(44) < white(160), "the core thins at its end: {} against {}", white(44), white(160));
}

#[test]
fn a_beam_flickers_by_frame_and_seed_and_repeats_exactly() {
    let shot = |name: &str, frame| still_comp("beam.tsx", name, frame).expect("renders").pixels;
    assert_eq!(shot("plain", 3), shot("plain", 3), "a frame is a pure function of its number");
    assert_ne!(shot("plain", 3), shot("plain", 4), "the glow flickers");
    assert_ne!(shot("plain", 3), shot("seeded", 3), "the seed picks the flicker");
    assert_eq!(shot("steady", 3), shot("steady", 4), "flicker 0 holds still");
}

#[test]
fn a_wide_beam_blooms_close_to_its_core_without_ghost_copies() {
    if !have_gpu() {
        return;
    }
    let shot = |name: &str| still_comp("beam.tsx", name, 0).expect("renders");
    let (plain, bloomed) = (shot("wide"), shot("wide-bloom"));
    assert!(plain.at(160, 100)[0] > 220, "the core is there: {:?}", plain.at(160, 100));
    for y in [55, 60, 65] {
        let (without, with) = (plain.at(160, y)[0], bloomed.at(160, y)[0]);
        assert!(with.abs_diff(without) <= 3, "bloom repeats the core at y={y}: {without} to {with}");
    }
}

#[test]
fn a_bloomed_beam_is_the_same_for_any_worker_count() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let shot = |name: &str| still_comp("beam.tsx", name, 3).expect("renders").pixels;
    assert_ne!(shot("bloom"), shot("plain"), "bloom adds light");
    let one = hashes_comp("beam.tsx", Some("bloom"), 1);
    assert_eq!(one.len(), 8);
    assert_eq!(one, hashes_comp("beam.tsx", Some("bloom"), 4));
}

const CUSTOM_MAPS_TSX: &str = r##"import { Image, mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame } from "supermotion";

function stripeUri(width: number, period: number, rgb: readonly [number, number, number]): string {
  const size = width * 3;
  const file = new Uint8Array(54 + size);
  const view = new DataView(file.buffer);
  file.set([66, 77]);
  view.setUint32(2, 54 + size, true);
  view.setUint32(10, 54, true);
  view.setUint32(14, 40, true);
  view.setUint32(18, width, true);
  view.setUint32(22, 1, true);
  view.setUint16(26, 1, true);
  view.setUint16(28, 24, true);
  view.setUint32(34, size, true);
  let to = 54;
  for (let x = 0; x < width; x++) {
    const on = x % period === 0 ? 1 : 0;
    file[to++] = rgb[2] * on;
    file[to++] = rgb[1] * on;
    file[to++] = rgb[0] * on;
  }
  return `data:image/bmp;base64,${(file as Uint8Array & { toBase64(): string }).toBase64()}`;
}

const STRIPES_WGSL = `fn shade(uv: vec2f) -> vec4f {
  let c = sample_content(uv).r;
  let a = sample_alpha(uv).g;
  let b = sample_beta(uv).b;
  let g = sample_gamma(uv).r;
  return vec4f(c * (170.0 / 255.0) + a * (85.0 / 255.0), b, g, 1.0);
}`;

const SPLIT_WGSL = `fn shade(uv: vec2f) -> vec4f {
  return vec4f(sample_a(uv).r, sample_b(uv).g, 0.0, 1.0);
}`;

const ANIM_WGSL = `struct Uniforms { t: f32 }
fn shade(uv: vec2f) -> vec4f {
  let base = sample_content(uv);
  let mixed = mix(sample_a(uv), sample_b(uv), uniforms.t);
  return vec4f(mix(base.rgb, mixed.rgb, 0.5), 1.0);
}`;

const INNER_CHAIN_WGSL = `fn shade(uv: vec2f) -> vec4f {
  return vec4f(sample_content(uv).r, sample_a(uv).g, sample_b(uv).b, 1.0);
}`;

const OUTER_CHAIN_WGSL = `fn shade(uv: vec2f) -> vec4f {
  let base = sample_content(uv);
  return vec4f(base.r, max(base.g, sample_c(uv).g), max(base.b, sample_d(uv).b), 1.0);
}`;

const SINGLE_MAP_WGSL = `fn shade(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  return vec4f(mix(c.rgb, 1.0 - c.rgb, sample_mask(uv).r), c.a);
}`;

const BAD_SAMPLE_MAP_WGSL = `fn shade(uv: vec2f) -> vec4f {
  return sample_content(uv) + 0.0 * sample_map(uv);
}`;

function Stripes() {
  const cUri = stripeUri(1920, 2, [255, 0, 0]);
  const aUri = stripeUri(1920, 3, [0, 255, 0]);
  const bUri = stripeUri(1920, 5, [0, 0, 255]);
  const gUri = stripeUri(1920, 7, [255, 0, 0]);
  return (
    <Effects
      chain={[
        Fx.custom({
          source: STRIPES_WGSL,
          maps: {
            gamma: () => <Image src={gUri} style={{ width: "100%", height: "100%", objectFit: "fill", imageRendering: "pixelated" }} />,
            alpha: () => <Image src={aUri} style={{ width: "100%", height: "100%", objectFit: "fill", imageRendering: "pixelated" }} />,
            beta: () => <Image src={bUri} style={{ width: "100%", height: "100%", objectFit: "fill", imageRendering: "pixelated" }} />,
          },
        }),
      ]}
    >
      <Image src={cUri} style={{ width: "100%", height: "100%", objectFit: "fill", imageRendering: "pixelated" }} />
    </Effects>
  );
}

function SplitMaps() {
  return (
    <Effects
      split={0.5}
      chain={[
        Fx.custom({
          source: SPLIT_WGSL,
          maps: {
            a: () => <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />,
            b: () => <AbsoluteFill style={{ backgroundColor: "#00ff00" }} />,
          },
        }),
      ]}
    >
      <AbsoluteFill style={{ backgroundColor: "#0000ff" }} />
    </Effects>
  );
}

function AnimatedMaps() {
  const frame = useCurrentFrame();
  return (
    <Effects
      chain={[
        Fx.custom({
          source: ANIM_WGSL,
          uniforms: { t: Math.min(1, frame() / 5) },
          maps: {
            a: () => <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />,
            b: () => <AbsoluteFill style={{ backgroundColor: "#00ff00" }} />,
          },
        }),
      ]}
    >
      <AbsoluteFill style={{ backgroundColor: "#000000" }} />
    </Effects>
  );
}

function ChainedMaps() {
  return (
    <Effects
      chain={[
        Fx.custom({
          source: INNER_CHAIN_WGSL,
          maps: {
            a: () => <AbsoluteFill style={{ backgroundColor: "#00ff00" }} />,
            b: () => <AbsoluteFill style={{ backgroundColor: "#000000" }} />,
          },
        }),
        Fx.custom({
          source: OUTER_CHAIN_WGSL,
          maps: {
            c: () => <AbsoluteFill style={{ backgroundColor: "#000000" }} />,
            d: () => <AbsoluteFill style={{ backgroundColor: "#0000ff" }} />,
          },
        }),
      ]}
    >
      <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />
    </Effects>
  );
}

function SingleNamedMap() {
  return (
    <Effects
      chain={[
        Fx.custom({
          source: SINGLE_MAP_WGSL,
          maps: {
            mask: () => (
              <AbsoluteFill style={{ backgroundColor: "#000000" }}>
                <View style={{ position: "absolute", left: 160, top: 0, width: 160, height: 180, backgroundColor: "#ffffff" }} />
              </AbsoluteFill>
            ),
          },
        }),
      ]}
    >
      <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />
    </Effects>
  );
}

const REFUSED: Record<string, () => unknown> = {
  "non-fn": () => Fx.custom({ source: SINGLE_MAP_WGSL, maps: { mask: "nope" as unknown as () => never } }),
  "bad-name": () => Fx.custom({ source: SPLIT_WGSL, maps: { "bad-name": () => <View /> } }),
  "reserved-content": () => Fx.custom({ source: SPLIT_WGSL, maps: { content: () => <View /> } }),
  "reserved-map": () => Fx.custom({ source: SPLIT_WGSL, maps: { map: () => <View /> } }),
  empty: () => Fx.custom({ source: SPLIT_WGSL, maps: {} }),
  four: () =>
    Fx.custom({
      source: SPLIT_WGSL,
      maps: { a: () => <View />, b: () => <View />, c: () => <View />, d: () => <View /> },
    }),
  both: () =>
    Fx.custom({
      source: SPLIT_WGSL,
      map: () => <View />,
      maps: { a: () => <View /> },
    }),
  "sample-map": () =>
    Fx.custom({
      source: BAD_SAMPLE_MAP_WGSL,
      maps: { a: () => <View /> },
    }),
};

mount(() => [
  <Composition id="stripes-1080" width={1920} height={1080} fps={30} durationInFrames={1} component={Stripes} />,
  <Composition id="split" width={320} height={180} fps={30} durationInFrames={1} component={SplitMaps} />,
  <Composition id="animated" width={320} height={180} fps={30} durationInFrames={6} component={AnimatedMaps} />,
  <Composition id="chain" width={320} height={180} fps={30} durationInFrames={1} component={ChainedMaps} />,
  <Composition id="single" width={320} height={180} fps={30} durationInFrames={1} component={SingleNamedMap} />,
  <Composition
    id="too-big"
    width={2049}
    height={1080}
    fps={30}
    durationInFrames={1}
    component={() => (
      <Effects
        chain={[
          Fx.custom({
            source: SPLIT_WGSL,
            maps: {
              a: () => <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />,
              b: () => <AbsoluteFill style={{ backgroundColor: "#00ff00" }} />,
            },
          }),
        ]}
      >
        <AbsoluteFill style={{ backgroundColor: "#0000ff" }} />
      </Effects>
    )}
  />,
  ...Object.entries(REFUSED).map(([id, build]) => (
    <Composition
      key={id}
      id={`err-${id}`}
      width={320}
      height={180}
      fps={30}
      durationInFrames={1}
      component={() => {
        build();
        return <View />;
      }}
    />
  )),
]);
"##;

fn custom_maps_entry(dir: &tempfile::TempDir) -> PathBuf {
    let entry = dir.path().join("custom_maps.tsx");
    std::fs::write(&entry, CUSTOM_MAPS_TSX).expect("writes custom_maps.tsx");
    entry
}

fn custom_maps_still(composition: &str, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = scratch("custom-maps");
    let entry = custom_maps_entry(&dir);
    let output = dir.path().join("frame.png");
    let mut job = StillJob::new(entry, &output);
    job.composition = Some(composition.to_owned());
    job.frame = frame;
    render_still(&job)?;
    Ok(decoded(&output))
}

#[test]
fn custom_maps_keeps_four_one_pixel_stripe_inputs_exact_at_1080p() {
    if !have_gpu() {
        return;
    }
    let frame = custom_maps_still("stripes-1080", 0).expect("renders");
    for x in 0..1920u32 {
        let c = u8::from(x % 2 == 0);
        let a = u8::from(x % 3 == 0);
        let b = u8::from(x % 5 == 0);
        let g = u8::from(x % 7 == 0);
        let expected = [c * 170 + a * 85, b * 255, g * 255, 255];
        let got = frame.at(x, 540);
        assert!(near(got, expected, 2), "x={x}: got {got:?}, expected {expected:?}");
    }
}

#[test]
fn custom_maps_supports_split_animated_uniforms_chaining_and_single_map() {
    if !have_gpu() {
        return;
    }
    let split = custom_maps_still("split", 0).expect("split renders");
    assert!(near(split.at(40, 90), [0, 0, 255, 255], 2), "left side stays blue: {:?}", split.at(40, 90));
    assert!(near(split.at(280, 90), [255, 255, 0, 255], 2), "right side combines maps: {:?}", split.at(280, 90));

    let early = custom_maps_still("animated", 0).expect("frame 0 renders");
    let late = custom_maps_still("animated", 5).expect("frame 5 renders");
    assert!(near(early.at(160, 90), [128, 0, 0, 255], 2), "t=0 samples map a: {:?}", early.at(160, 90));
    assert!(near(late.at(160, 90), [0, 128, 0, 255], 2), "t=1 samples map b: {:?}", late.at(160, 90));

    let chain = custom_maps_still("chain", 0).expect("chain renders");
    assert!(near(chain.at(160, 90), [255, 255, 255, 255], 2), "both multi-map passes combine: {:?}", chain.at(160, 90));

    let single = custom_maps_still("single", 0).expect("single named map renders");
    assert!(near(single.at(40, 90), [255, 0, 0, 255], 2), "unmasked left stays red: {:?}", single.at(40, 90));
    assert!(near(single.at(280, 90), [0, 255, 255, 255], 2), "masked right inverts to cyan: {:?}", single.at(280, 90));
}

#[test]
fn custom_maps_rejects_invalid_configs_and_oversized_grids() {
    let cases = [
        ("err-non-fn", &["maps", "mask"][..]),
        ("err-bad-name", &["maps", "bad-name"][..]),
        ("err-reserved-content", &["maps", "content"][..]),
        ("err-reserved-map", &["maps", "map"][..]),
        ("err-empty", &["maps", "0"][..]),
        ("err-four", &["maps", "4"][..]),
        ("err-both", &["map", "maps"][..]),
        ("err-sample-map", &["maps", "sample_map"][..]),
        ("too-big", &["2049x1080", "4098x2160", "4096"][..]),
    ];
    for (id, needles) in cases {
        let error = custom_maps_still(id, 0).expect_err(&format!("{id} must fail")).to_string();
        for needle in needles {
            assert!(error.contains(needle), "{id}: expected {needle:?} in {error:?}");
        }
    }
}

#[test]
fn custom_maps_hashes_match_across_worker_counts() {
    if !have_gpu() || !have_ffmpeg() {
        return;
    }
    let dir = scratch("custom-maps-hashes");
    let entry = custom_maps_entry(&dir);
    let run = |workers: usize| {
        let output = dir.path().join(format!("out-{workers}.mp4"));
        let hashes = dir.path().join(format!("hashes-{workers}.txt"));
        let mut job = RenderJob::new(entry.clone(), &output);
        job.composition = Some("animated".to_owned());
        job.concurrency = Some(workers);
        job.frame_hashes = Some(hashes.clone());
        job.hardware = Hardware::Software;
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(&hashes).expect("the hash file").lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let one = run(1);
    assert_eq!(one.len(), 6);
    assert_eq!(one, run(4));
}
