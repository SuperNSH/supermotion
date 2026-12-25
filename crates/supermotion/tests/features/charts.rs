use std::path::PathBuf;

use serde_json::{Value, json};
use supermotion::{FrameRange, FramesJob, StillJob, render_frames, render_still};

struct Image {
    width: usize,
    pixels: Vec<u8>,
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/charts").join(name)
}

fn still(name: &str, props: Option<Value>, frame: u32) -> Result<Image, supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("chart.png");
    let mut job = StillJob::new(fixture(name), &out);
    job.props = props;
    job.frame = frame;
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("pixels");
    pixels.truncate(info.buffer_size());
    Ok(Image { width: info.width as usize, pixels })
}

#[test]
fn a_plotted_function_that_reads_the_frame_is_sampled_again_each_frame() {
    let first = still("live-fn.tsx", None, 0).expect("renders");
    let later = still("live-fn.tsx", None, 30).expect("renders");
    assert!(first.pixels != later.pixels, "the cached layout follows the frame the function reads");
    let again = still("live-fn.tsx", None, 30).expect("renders");
    assert!(later.pixels == again.pixels, "the same frame paints the same pixels");
}

fn ink_pixels(image: &Image) -> usize {
    let background = &image.pixels[..4];
    image.pixels.chunks(4).filter(|pixel| *pixel != background).count()
}

fn red(pixel: &[u8]) -> bool {
    pixel[3] > 200 && pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60
}

fn red_count(image: &Image) -> usize {
    image.pixels.chunks(4).filter(|pixel| red(pixel)).count()
}

fn red_mean_y(image: &Image, left: bool) -> f64 {
    let mut total = 0.0;
    let mut count = 0.0;
    for (index, pixel) in image.pixels.chunks(4).enumerate() {
        let x = index % image.width;
        let y = index / image.width;
        if red(pixel) && (x < image.width / 2) == left {
            total += y as f64;
            count += 1.0;
        }
    }
    assert!(count > 0.0, "red pixels on the {} half", if left { "left" } else { "right" });
    total / count
}

fn surface_inside_red(image: &Image) -> usize {
    let places: Vec<(usize, usize)> = image
        .pixels
        .chunks(4)
        .enumerate()
        .filter(|(_, pixel)| red(pixel))
        .map(|(index, _)| (index % image.width, index / image.width))
        .collect();
    let left = places.iter().map(|place| place.0).min().expect("red pixels");
    let right = places.iter().map(|place| place.0).max().expect("red pixels");
    let top = places.iter().map(|place| place.1).min().expect("red pixels");
    let bottom = places.iter().map(|place| place.1).max().expect("red pixels");
    let mut count = 0;
    for y in top..=bottom {
        for x in left..=right {
            let at = (y * image.width + x) * 4;
            if image.pixels[at..at + 3] == [25, 25, 25] {
                count += 1;
            }
        }
    }
    count
}

fn error_of(result: Result<Image, supermotion::Error>) -> String {
    match result {
        Ok(_) => panic!("the chart should have been refused"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn default_progress_starts_empty_and_settles_in_45_frames() {
    let props = Some(json!({ "values": [10], "progress": null }));
    let start = still("bars.tsx", props.clone(), 0).expect("renders");
    assert_eq!(red_count(&start), 0, "nothing is drawn at frame 0");
    let middle = still("bars.tsx", props.clone(), 20).expect("renders");
    let settled = still("bars.tsx", props.clone(), 45).expect("renders");
    let full = still("bars.tsx", Some(json!({ "values": [10], "progress": 1 })), 0).expect("renders");
    assert!(
        red_count(&middle) > 0 && red_count(&middle) < red_count(&settled),
        "the bar grows between frames 0 and 45"
    );
    assert!(settled.pixels == full.pixels, "frame 45 is the finished chart");
}

#[test]
fn progress_scales_the_bar_height() {
    let full = still("bars.tsx", Some(json!({ "values": [10], "progress": 1 })), 0).expect("renders");
    let half = still("bars.tsx", Some(json!({ "values": [10], "progress": 0.5 })), 0).expect("renders");
    let ratio = red_count(&half) as f64 / red_count(&full) as f64;
    assert!(red_count(&full) > 500, "a finished bar has pixels");
    assert!((0.4..0.6).contains(&ratio), "half progress is about half the bar, got {ratio}");
}

#[test]
fn progress_one_is_the_static_chart_for_every_kind() {
    let finished = still("every.tsx", Some(json!({ "progress": 1, "accessor": false })), 120).expect("renders");
    let by_default = still("every.tsx", Some(json!({ "progress": null, "accessor": false })), 120).expect("renders");
    let by_accessor = still("every.tsx", Some(json!({ "progress": 1, "accessor": true })), 120).expect("renders");
    assert!(finished.pixels == by_default.pixels, "the default entrance has finished by frame 120");
    assert!(finished.pixels == by_accessor.pixels, "an accessor returning 1 draws the finished chart");
}

#[test]
fn nan_gap_breaks_the_line() {
    let with_gap = still("lines.tsx", Some(json!({ "values": [1, null, 3] })), 0).expect("renders");
    let joined = still("lines.tsx", Some(json!({ "values": [1, 2, 3] })), 0).expect("renders");
    assert!(red_count(&with_gap) > 0, "the points are drawn");
    assert!(red_count(&with_gap) < red_count(&joined), "the segments across the gap are not drawn");
}

#[test]
fn negative_values_hang_below_the_baseline() {
    let image = still("bars.tsx", Some(json!({ "values": [10, -10], "progress": 1 })), 0).expect("renders");
    let up = red_mean_y(&image, true);
    let down = red_mean_y(&image, false);
    assert!(up < down - 40.0, "the positive bar sits above the negative one: means {up} and {down}");
}

#[test]
fn a_zero_value_draws_nothing_and_one_row_draws_its_bar() {
    let zero = still("bars.tsx", Some(json!({ "values": [0], "progress": 1 })), 0).expect("renders");
    assert_eq!(red_count(&zero), 0, "a zero bar has no height");
    let one = still("bars.tsx", Some(json!({ "values": [5], "progress": 1 })), 0).expect("renders");
    assert!(red_count(&one) > 500, "a single row still draws its bar");
}

#[test]
fn a_pie_with_one_slice_fills_the_circle() {
    let image = still("pie.tsx", Some(json!({ "values": [3, 0] })), 0).expect("renders");
    assert!(red_count(&image) > 100_000, "the one slice with a value is the whole circle, got {}", red_count(&image));
}

#[test]
fn a_single_slice_pie_has_no_seam() {
    let single = still("pie.tsx", Some(json!({ "values": [3, 0] })), 0).expect("renders");
    assert_eq!(surface_inside_red(&single), 0, "a full circle has no seam line in the surface color");
    let split = still("pie.tsx", Some(json!({ "values": [3, 2] })), 0).expect("renders");
    assert!(surface_inside_red(&split) > 0, "two slices are divided by the seam in the surface color");
}

#[test]
fn a_function_plot_is_split_at_its_pole() {
    let image = still("reciprocal.tsx", None, 0).expect("renders");
    assert!(red_count(&image) > 0, "the curve is drawn");
    let mut per_column = vec![0usize; image.width];
    for (index, pixel) in image.pixels.chunks(4).enumerate() {
        if red(pixel) {
            per_column[index % image.width] += 1;
        }
    }
    let tallest = per_column.iter().copied().max().unwrap_or(0);
    assert!(tallest < 100, "no line joins the two sides of the pole, the tallest column has {tallest} red pixels");
}

#[test]
fn the_same_chart_gives_the_same_pixels() {
    let props = Some(json!({ "values": [4, -2, 7], "progress": 0.7 }));
    let first = still("bars.tsx", props.clone(), 0).expect("renders");
    let second = still("bars.tsx", props, 0).expect("renders");
    assert!(first.pixels == second.pixels, "two renders of one input differ");
}

#[test]
fn a_negative_pie_slice_is_refused_with_its_value() {
    let message = error_of(still("pie.tsx", Some(json!({ "values": [-1, 2] })), 0));
    assert!(message.contains("PieChart") && message.contains("-1"), "{message}");
}

#[test]
fn a_series_with_the_wrong_count_is_refused() {
    let message = error_of(still("bars.tsx", Some(json!({ "values": [1, 2, 3], "categories": ["a", "b"] })), 0));
    assert!(message.contains("BarChart") && message.contains("3 values for 2 categories"), "{message}");
}

#[test]
fn a_ninth_series_needs_its_own_color() {
    let message = error_of(still("nine.tsx", None, 0));
    assert!(message.contains("BarChart") && message.contains("series 9 has no color"), "{message}");
}

#[test]
fn a_ninth_pie_slice_and_treemap_item_need_their_own_color() {
    let pie = error_of(still("variants.tsx", Some(json!({ "kind": "pie-nine" })), 0));
    assert!(pie.contains("PieChart: slice 9 has no color"), "{pie}");
    let treemap = error_of(still("variants.tsx", Some(json!({ "kind": "treemap-nine" })), 0));
    assert!(treemap.contains("Treemap: item 9 has no color"), "{treemap}");
}

#[test]
fn a_flow_too_narrow_for_its_layers_names_the_width_it_needs() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "flow-wide" })), 0));
    assert!(message.contains("FlowDiagram: 5 layers need a width of 1176 points"), "{message}");
}

#[test]
fn a_non_array_category_list_is_refused_by_name() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "categories-text" })), 0));
    assert!(message.contains("BarChart: needs at least one category"), "{message}");
}

#[test]
fn a_small_pie_keeps_its_legend_beside_it() {
    still("variants.tsx", Some(json!({ "kind": "pie-three" })), 0).expect("a 560x300 pie with three slices renders");
}

#[test]
fn a_race_of_forty_entities_renders_its_top_eight() {
    let image = still("variants.tsx", Some(json!({ "kind": "race-forty" })), 30).expect("renders");
    assert!(ink_pixels(&image) > 50_000, "the top rows are drawn, got {} ink pixels", ink_pixels(&image));
}

#[test]
fn a_flow_edge_to_an_unknown_node_is_refused() {
    let message = error_of(still("flow-unknown.tsx", None, 0));
    assert!(message.contains("FlowDiagram") && message.contains("unknown node zz"), "{message}");
}

#[test]
fn a_value_read_from_the_frame_redraws_each_frame() {
    let props = Some(json!({ "kind": "live-gauge" }));
    let early = still("variants.tsx", props.clone(), 0).expect("renders");
    let later = still("variants.tsx", props, 40).expect("renders");
    assert!(early.pixels != later.pixels, "a gauge reading the frame moves between frames 0 and 40");
}

#[test]
fn the_light_theme_changes_the_chart() {
    let dark = still("bars.tsx", Some(json!({ "values": [10], "progress": 1, "theme": "dark" })), 0).expect("renders");
    let light =
        still("bars.tsx", Some(json!({ "values": [10], "progress": 1, "theme": "light" })), 0).expect("renders");
    assert!(dark.pixels != light.pixels, "the light theme draws its own ink");
    assert!(red_count(&light) > 500, "the series keeps its own color in the light theme");
}

#[test]
fn every_chart_draws_its_cell() {
    let image = still("every.tsx", Some(json!({ "progress": 1, "accessor": false })), 120).expect("renders");
    assert!(ink_pixels(&image) > 200_000, "the cells hold their charts, got {} ink pixels", ink_pixels(&image));
}

#[test]
fn the_frames_are_the_same_at_any_painter_count() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut sequences = Vec::new();
    for painters in [1, 8] {
        let output = dir.path().join(format!("painters-{painters}"));
        let mut job = FramesJob::new(fixture("bars.tsx"), &output);
        job.props = Some(json!({ "values": [4, -2, 7], "progress": null }));
        job.frames = Some(FrameRange::new(0, 5).expect("a range").into());
        job.concurrency = Some(painters);
        render_frames(&job, |_| {}).expect("renders");
        let mut paths: Vec<PathBuf> =
            std::fs::read_dir(&output).expect("the frames").map(|entry| entry.expect("an entry").path()).collect();
        paths.sort();
        sequences.push(paths.iter().map(|path| std::fs::read(path).expect("a frame")).collect::<Vec<_>>());
    }
    assert_eq!(sequences[0].len(), 6, "frames 0 to 5 are written");
    assert!(sequences[0] == sequences[1], "one painter and eight painters write the same frames");
}

struct Bounds {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

fn bounds_of(image: &Image, color: [u8; 3]) -> Option<Bounds> {
    let mut found: Option<Bounds> = None;
    for (index, pixel) in image.pixels.chunks(4).enumerate() {
        if pixel[..3] != color {
            continue;
        }
        let (x, y) = (index % image.width, index / image.width);
        let bounds = found.get_or_insert(Bounds { left: x, top: y, right: x, bottom: y });
        bounds.left = bounds.left.min(x);
        bounds.right = bounds.right.max(x);
        bounds.bottom = bounds.bottom.max(y);
    }
    found
}

fn full_colors() -> Vec<[u8; 3]> {
    let levels = [0, 128, 255];
    let mut colors = Vec::new();
    for r in levels {
        for g in levels {
            for b in levels {
                if r.max(g).max(b) == 255 {
                    colors.push([r, g, b]);
                }
            }
        }
    }
    colors
}

#[test]
fn no_two_words_of_a_word_cloud_overlap() {
    for seed in [1, 2, 3] {
        let image = still("cloud.tsx", Some(json!({ "seed": seed })), 0).expect("renders");
        let words: Vec<Bounds> = full_colors().into_iter().filter_map(|color| bounds_of(&image, color)).collect();
        assert_eq!(words.len(), 19, "every word is drawn with seed {seed}");
        for (at, a) in words.iter().enumerate() {
            for (other, b) in words.iter().enumerate().skip(at + 1) {
                let apart = a.right < b.left || b.right < a.left || a.bottom < b.top || b.bottom < a.top;
                assert!(apart, "words {at} and {other} overlap with seed {seed}");
            }
        }
    }
}

#[test]
fn a_word_cloud_seed_fixes_its_layout() {
    let first = still("cloud.tsx", Some(json!({ "seed": 1 })), 0).expect("renders");
    let again = still("cloud.tsx", Some(json!({ "seed": 1 })), 0).expect("renders");
    let other = still("cloud.tsx", Some(json!({ "seed": 2 })), 0).expect("renders");
    assert!(first.pixels == again.pixels, "one seed gives one layout");
    assert!(first.pixels != other.pixels, "another seed gives another layout");
}

fn frame_files(name: &str, props: Value, workers: usize, from: u32, to: u32) -> Vec<Vec<u8>> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = FramesJob::new(fixture(name), dir.path().join("frames"));
    job.props = Some(props);
    job.frames = Some(FrameRange::new(from, to).expect("a range").into());
    job.concurrency = Some(workers);
    render_frames(&job, |_| {}).expect("renders");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.path().join("frames"))
        .expect("the frames")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    paths.sort();
    paths.iter().map(|path| std::fs::read(path).expect("a frame")).collect()
}

fn same_frames_at_any_start(name: &str, props: Value) {
    let one = frame_files(name, props.clone(), 1, 0, 11);
    let four = frame_files(name, props.clone(), 4, 0, 11);
    let late = frame_files(name, props, 4, 6, 11);
    assert_eq!(one.len(), 12, "frames 0 to 11 are written");
    assert!(one[0] != one[11], "the entrance moves");
    assert!(one == four, "one and four workers write the same frames");
    assert!(one[6..] == late[..], "a render that starts in the middle matches");
}

#[test]
fn a_word_cloud_is_the_same_at_any_worker_count() {
    same_frames_at_any_start("cloud.tsx", json!({ "progress": null }));
}

#[test]
fn words_that_do_not_fit_a_word_cloud_are_reported() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .arg("still")
        .arg(fixture("cloud.tsx"))
        .arg("-o")
        .arg(dir.path().join("cloud.png"))
        .args(["--props", r#"{"count":200}"#])
        .output()
        .expect("the supermotion binary runs");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    assert!(log.contains("WordCloud: left out ") && log.contains("MOTION199"), "{log}");
}

#[test]
fn a_bubble_chart_takes_200_equal_values() {
    let image = still("bubbles.tsx", Some(json!({ "values": vec![5; 200] })), 0).expect("renders");
    assert!(red_count(&image) > 500, "the bubbles are drawn");
}

#[test]
fn a_word_cloud_takes_200_words_that_mostly_do_not_fit() {
    for props in [
        json!({ "count": 200, "text": "extraordinarily long phrase ", "size": [960, 540] }),
        json!({ "count": 200, "text": "productivity", "equal": true, "size": [1920, 1080] }),
        json!({ "count": 200, "text": "productivity", "equal": true, "size": [3840, 2160] }),
    ] {
        still("cloud.tsx", Some(props), 0).expect("renders");
    }
}

#[test]
fn a_bubble_chart_takes_values_of_very_different_sizes() {
    for values in [json!([59799775506_u64, 116, 5]), json!([1e18, 1e18, 1, 1, 1]), json!([1e308, 1e308, 1e308])] {
        let image = still("bubbles.tsx", Some(json!({ "values": values })), 0).expect("renders");
        assert!(red_count(&image) > 500, "the largest bubble is drawn for {values}");
    }
}

#[test]
fn a_word_cloud_takes_200_words_at_most() {
    let message = error_of(still("cloud.tsx", Some(json!({ "count": 201 })), 0));
    assert!(message.contains("WordCloud") && message.contains("200"), "{message}");
}

#[test]
fn bubbles_do_not_overlap_and_their_areas_follow_the_values() {
    let values = [100.0_f64, 81.0, 64.0, 49.0, 49.0, 36.0, 25.0, 25.0, 16.0, 16.0, 9.0, 9.0];
    let image = still("bubbles.tsx", None, 0).expect("renders");
    let hex = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [255, 0, 255],
        [0, 255, 255],
        [255, 128, 0],
        [128, 0, 255],
        [0, 255, 128],
        [255, 0, 128],
        [128, 255, 0],
        [0, 128, 255],
    ];
    let circles: Vec<(f64, f64, f64)> = hex
        .into_iter()
        .map(|color| {
            let b = bounds_of(&image, color).expect("every bubble is drawn");
            let (wide, tall) = ((b.right - b.left + 1) as f64, (b.bottom - b.top + 1) as f64);
            assert!((wide - tall).abs() <= 2.0, "a bubble is round, got {wide}x{tall}");
            (b.left as f64 + wide / 2.0, b.top as f64 + tall / 2.0, (wide + tall) / 4.0)
        })
        .collect();
    for (at, a) in circles.iter().enumerate() {
        let expected = circles[0].2 * (values[at] / values[0]).sqrt();
        assert!((a.2 - expected).abs() <= 1.5, "bubble {at} has radius {} instead of {expected}", a.2);
        for (other, b) in circles.iter().enumerate().skip(at + 1) {
            let distance = (a.0 - b.0).hypot(a.1 - b.1);
            assert!(distance >= a.2 + b.2 - 2.0, "bubbles {at} and {other} overlap");
        }
    }
}

#[test]
fn a_bubble_chart_is_the_same_at_any_worker_count() {
    same_frames_at_any_start("bubbles.tsx", json!({ "progress": null }));
}

#[test]
fn a_bubble_chart_refuses_a_negative_value() {
    let message = error_of(still("bubbles.tsx", Some(json!({ "values": [3, -1] })), 0));
    assert!(message.contains("BubbleChart") && message.contains("-1"), "{message}");
}

#[test]
fn a_pie_under_its_minimum_diameter_is_refused() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "small-pie" })), 0));
    assert!(message.contains("PieChart") && message.contains("minimum is 120"), "{message}");
}

#[test]
fn a_color_that_is_not_hex_is_refused() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "bad-color" })), 0));
    assert!(message.contains("BarChart") && message.contains("notacolor"), "{message}");
}

#[test]
fn a_value_outside_an_explicit_domain_is_refused() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "domain" })), 0));
    assert!(message.contains("BarChart") && message.contains("value 5 is outside the domain 0..1"), "{message}");
}

#[test]
fn a_negative_radar_value_is_refused() {
    let message = error_of(still("variants.tsx", Some(json!({ "kind": "radar" })), 0));
    assert!(message.contains("RadarChart") && message.contains("not -2"), "{message}");
}

#[test]
fn compact_line_and_bar_charts_with_title_and_legend_fit_their_plot() {
    let line = still("compact.tsx", Some(json!({ "kind": "line" })), 0)
        .expect("418x272 LineChart with title and legend renders");
    assert!(ink_pixels(&line) > 500, "compact LineChart draws its plot");
    let bar = still("compact.tsx", Some(json!({ "kind": "bar" })), 0)
        .expect("418x272 BarChart with title and legend renders");
    assert!(ink_pixels(&bar) > 500, "compact BarChart draws its plot");
    let bg = &bar.pixels[..4];
    let height = bar.pixels.len() / 4 / bar.width;
    let bottom_row_ink = (0..bar.width)
        .filter(|&x| {
            let offset = ((height - 1) * bar.width + x) * 4;
            &bar.pixels[offset..offset + 4] != bg
        })
        .count();
    assert_eq!(bottom_row_ink, 0, "compact BarChart category labels must stay inside the bottom margin");
}

#[test]
fn a_funnel_keeps_its_bars_clear_of_its_widest_value() {
    let image = still("widths.tsx", None, 0).expect("renders");
    let height = image.pixels.len() / 4 / image.width;
    let background = image.pixels[..4].to_vec();
    let row = |y: usize| -> Vec<bool> {
        (0..image.width).map(|x| image.pixels[(y * image.width + x) * 4..][..4] != background[..]).collect()
    };
    let inked: Vec<bool> = (0..image.width).map(|x| (height / 4..height * 3 / 4).any(|y| row(y)[x])).collect();
    let bar_row = (height / 4..height * 3 / 4).map(row).max_by_key(|row| longest_run(row).1).expect("rows");
    let (start, length) = longest_run(&bar_row);
    let gap = inked[start + length..].iter().take_while(|ink| !**ink).count();
    assert!(gap >= 18, "the bar ends at {} and the value starts {gap} pixels later", start + length);
}

fn longest_run(row: &[bool]) -> (usize, usize) {
    let mut best = (0, 0);
    let mut start = 0;
    for (x, ink) in row.iter().enumerate() {
        if !ink {
            start = x + 1;
        } else if x + 1 - start > best.1 {
            best = (start, x + 1 - start);
        }
    }
    best
}

#[test]
fn a_chart_title_is_cut_between_emoji_never_inside_one() {
    let title = format!("ii{}", "1\u{FE0F}\u{20E3}".repeat(60));
    let image = still("widths.tsx", Some(json!({ "title": title })), 0).expect("renders");
    let pixel = |x: usize, y: usize| &image.pixels[(y * image.width + x) * 4..][..3];
    let blue = |x: usize| (0..70).any(|y| pixel(x, y)[2] > pixel(x, y)[0].saturating_add(40));
    let Some(last_emoji) = (0..image.width).rev().find(|&x| blue(x)) else {
        eprintln!("skipped: no installed font draws a blue keycap");
        return;
    };
    let background = pixel(0, 0);
    let inked_rows =
        (0..70).filter(|&y| (last_emoji + 2..image.width).any(|x| pixel(x, y)[0].abs_diff(background[0]) > 60)).count();
    assert!((1..=8).contains(&inked_rows), "only the dots of the ellipsis follow the last keycap: {inked_rows} rows");
}

fn maths(props: Value) -> Image {
    still("maths.tsx", Some(props), 0).expect("renders")
}

fn reddish(pixel: &[u8]) -> bool {
    pixel[0] > pixel[1].saturating_add(30) && pixel[0] > pixel[2].saturating_add(30)
}

fn reddish_at(image: &Image, x: usize, y: usize) -> bool {
    reddish(&image.pixels[(y * image.width + x) * 4..][..4])
}

fn reddish_count(image: &Image) -> usize {
    image.pixels.chunks(4).filter(|pixel| reddish(pixel)).count()
}

#[test]
fn an_implicit_circle_is_traced_on_the_circle() {
    let image = maths(json!({ "kind": "circle" }));
    let ring = bounds_of(&image, [255, 0, 0]).expect("the curve is drawn");
    let (rx, ry) = ((ring.right - ring.left) as f64 / 2.0, (ring.bottom - ring.top) as f64 / 2.0);
    let (cx, cy) = (ring.left as f64 + rx, ring.top as f64 + ry);
    assert!(rx > 100.0 && ry > 60.0, "the circle of radius 3 fills the middle of the plot: {rx} by {ry}");
    let mut drawn = 0;
    for (index, pixel) in image.pixels.chunks(4).enumerate() {
        if pixel[..3] != [255, 0, 0] {
            continue;
        }
        let (x, y) = ((index % image.width) as f64, (index / image.width) as f64);
        let off = (((x - cx) / rx).hypot((y - cy) / ry) - 1.0).abs() * ry;
        assert!(off <= 2.5, "pixel {x},{y} is {off} pixels off the circle");
        drawn += 1;
    }
    assert!(drawn > 500, "the whole circle is traced, got {drawn} pixels");
}

#[test]
fn a_sign_change_across_a_pole_is_not_drawn_as_a_curve() {
    assert_eq!(red_count(&maths(json!({ "kind": "pole" }))), 0);
}

#[test]
fn an_implicit_plot_takes_its_most_cells_and_levels_together() {
    assert!(ink_pixels(&maths(json!({ "kind": "dense" }))) > 0);
}

#[test]
fn an_area_is_not_shaded_across_a_pole() {
    for kind in ["asymptote", "asymptote-below"] {
        let image = maths(json!({ "kind": kind }));
        let red: Vec<(usize, usize)> = (0..image.pixels.len() / 4 / image.width)
            .flat_map(|y| (0..image.width).map(move |x| (x, y)))
            .filter(|&(x, y)| reddish_at(&image, x, y))
            .collect();
        let left = red.iter().map(|&(x, _)| x).min().expect("shading");
        let right = red.iter().map(|&(x, _)| x).max().expect("shading");
        let pole = left as f64 + (right - left) as f64 * 4.013 / 9.0;
        let top = red.iter().map(|&(_, y)| y).min().expect("shading");
        let bottom = red.iter().map(|&(_, y)| y).max().expect("shading");
        let zero = (top + bottom) / 2;
        let above_left = red.iter().filter(|&&(x, y)| (x as f64) < pole - 3.0 && y + 6 < zero).count();
        let below_right = red.iter().filter(|&&(x, y)| (x as f64) > pole + 3.0 && y > zero + 6).count();
        assert_eq!((above_left, below_right), (0, 0), "{kind}");
    }
}

#[test]
fn contour_levels_each_get_a_curve() {
    let image = maths(json!({ "kind": "levels" }));
    let width = |color| bounds_of(&image, color).map(|b| b.right - b.left).expect("a curve per level");
    let (inner, middle, outer) = (width([255, 0, 0]), width([0, 255, 0]), width([0, 0, 255]));
    assert!(inner < middle && middle < outer, "{inner} {middle} {outer}");
}

#[test]
fn the_area_between_two_curves_is_shaded_only_over_the_interval() {
    let image = maths(json!({ "kind": "between" }));
    let lines = bounds_of(&image, [255, 0, 0]).expect("both curves are drawn");
    let middle = (lines.top + lines.bottom) / 2;
    let across = |tenths: usize| lines.left + (lines.right - lines.left) * tenths / 10;
    assert!(reddish_at(&image, across(5), middle), "x = 0 is shaded");
    assert!(!reddish_at(&image, across(1), middle), "x = -1.6 is outside the interval");
    assert!(!reddish_at(&image, across(9), middle), "x = 1.6 is outside the interval");
}

#[test]
fn riemann_bars_take_their_height_from_the_chosen_side() {
    let left = reddish_count(&maths(json!({ "kind": "bars", "rule": "left" })));
    let right = reddish_count(&maths(json!({ "kind": "bars", "rule": "right" })));
    assert!(right > left + 10_000, "right-hand bars under a rising line are taller: {left} then {right}");
}

#[test]
fn a_right_angle_is_marked_with_a_square_and_others_with_an_arc() {
    let square = maths(json!({ "kind": "angle", "angle": 90, "rays": false }));
    assert!(reddish_at(&square, 136, 264), "the corner of the square");
    assert!(reddish_at(&square, 136, 282), "a side of the square");
    assert!(!reddish_at(&square, 142, 258), "no arc");
    let arc = maths(json!({ "kind": "angle", "angle": 60, "rays": false }));
    assert!(reddish_at(&arc, 152, 270), "the arc at 30 degrees");
    assert!(!reddish_at(&arc, 136, 264), "no square");
}

#[test]
fn a_quarter_turn_matrix_moves_the_first_basis_vector_upwards() {
    let size = |progress: u32| {
        let image = maths(json!({ "kind": "plane", "progress": progress }));
        let arrow = bounds_of(&image, [255, 0, 0]).expect("the first basis vector");
        (arrow.right - arrow.left, arrow.bottom - arrow.top, arrow.bottom)
    };
    let (flat_wide, flat_tall, _) = size(0);
    let (turned_wide, turned_tall, turned_bottom) = size(1);
    assert!(flat_wide > flat_tall * 2, "before: along x, {flat_wide} by {flat_tall}");
    assert!(turned_tall > turned_wide * 2, "after: along y, {turned_wide} by {turned_tall}");
    assert!(turned_bottom <= 185, "it points up from the middle");
}

#[test]
fn the_maths_plots_are_the_same_at_any_worker_count() {
    same_frames_at_any_start("maths.tsx", json!({ "kind": "all", "progress": null }));
}

#[test]
fn the_maths_plots_refuse_bad_input() {
    for (kind, wanted) in [
        ("bad-levels", "ImplicitPlot: levels"),
        ("bad-interval", "AreaBetween: interval"),
        ("bad-angle", "AngleMarker: from"),
        ("bad-matrix", "PlaneTransform: matrix"),
    ] {
        let message = error_of(still("maths.tsx", Some(json!({ "kind": kind })), 0));
        assert!(message.contains(wanted), "{kind}: {message}");
    }
}
