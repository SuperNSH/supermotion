use std::path::PathBuf;

use supermotion::{StillJob, render_still};

#[derive(Debug)]
struct Still {
    width: usize,
    pixels: Vec<u8>,
}

impl Still {
    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let start = (y * self.width + x) * 4;
        [self.pixels[start], self.pixels[start + 1], self.pixels[start + 2], self.pixels[start + 3]]
    }

    fn painted(&self) -> bool {
        self.pixels.chunks(4).any(|pixel| pixel[3] > 0)
    }
}

fn red(pixel: [u8; 4]) -> bool {
    pixel[3] > 200 && pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40
}

fn green(pixel: [u8; 4]) -> bool {
    pixel[3] > 200 && pixel[0] < 40 && pixel[1] > 200 && pixel[2] < 40
}

fn blue(pixel: [u8; 4]) -> bool {
    pixel[3] > 200 && pixel[0] < 40 && pixel[1] < 40 && pixel[2] > 200
}

fn still(entry: &str, props: Option<serde_json::Value>, frame: u32) -> Result<Still, supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("shape.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/shapes").join(entry);
    let mut job = StillJob::new(entry, &out);
    job.props = props;
    job.frame = frame;
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba, "stills keep their alpha");
    Ok(Still { width: info.width as usize, pixels })
}

#[test]
fn geometry_matches_its_known_answers() {
    still("geometry.tsx", None, 0).expect("every known answer holds");
}

#[test]
fn a_wrong_answer_fails_the_render() {
    let error = still("geometry-fails.tsx", None, 0).expect_err("the fixture cancels its render");
    assert!(error.to_string().contains("the deliberate failure reached the render"), "{error}");
}

#[test]
fn a_zero_draw_paints_nothing_even_with_round_caps() {
    let frame = still("paint.tsx", Some(serde_json::json!({ "kind": "zero", "draw": 0 })), 0).expect("renders");
    assert!(!frame.painted(), "draw 0 leaves every pixel transparent");
}

#[test]
fn a_half_drawn_line_paints_its_first_half_only() {
    let frame = still("paint.tsx", Some(serde_json::json!({ "kind": "half", "draw": 0.5 })), 0).expect("renders");
    assert!(red(frame.at(100, 50)), "the first half is painted");
    assert!(red(frame.at(150, 50)), "the drawn part reaches x 160");
    assert_eq!(frame.at(170, 50)[3], 0, "the undrawn part is not painted");
    assert_eq!(frame.at(250, 50)[3], 0, "the undrawn part is not painted");
}

#[test]
fn the_canvas_is_padded_by_the_stroke() {
    let frame = still("paint.tsx", Some(serde_json::json!({ "kind": "padded", "draw": 1 })), 0).expect("renders");
    assert!(red(frame.at(82, 50)), "the round cap past the left end is not clipped");
    assert!(red(frame.at(218, 50)), "the round cap past the right end is not clipped");
    assert_eq!(frame.at(77, 50)[3], 0, "nothing is painted beyond the cap");
    assert!(red(frame.at(150, 31)), "the stroke is 40 points wide around the line");
}

#[test]
fn an_accessor_draw_paints_what_the_number_does() {
    let accessor = still("paint.tsx", Some(serde_json::json!({ "kind": "accessor" })), 37).expect("renders");
    let number = still("paint.tsx", Some(serde_json::json!({ "kind": "number", "draw": 0.37 })), 0).expect("renders");
    assert!(accessor.painted(), "the accessor at frame 37 draws 0.37 of the line");
    assert!(accessor.pixels == number.pixels, "the accessor and the number paint equal pixels");
}

#[test]
fn an_svg_fills_only_after_it_is_drawn() {
    let half = still("paint.tsx", Some(serde_json::json!({ "kind": "svg", "draw": 0.5 })), 0).expect("renders");
    assert_eq!(half.at(160, 50)[3], 0, "the fill waits for the outline to finish");
    assert!(half.painted(), "the outline is drawn part way");
    let whole = still("paint.tsx", Some(serde_json::json!({ "kind": "svg", "draw": 1 })), 0).expect("renders");
    assert!(red(whole.at(160, 50)), "the completed svg is filled");
}

#[test]
fn a_stroke_stays_whole_on_a_filled_path() {
    let frame = still("paint.tsx", Some(serde_json::json!({ "kind": "filled", "draw": 1 })), 0).expect("renders");
    assert!(red(frame.at(85, 50)), "the inner half of the 20 point stroke is not covered by the fill");
    assert!(red(frame.at(75, 50)), "the outer half of the stroke is painted");
    assert!(blue(frame.at(150, 50)), "the interior is filled");
}

#[test]
fn a_fill_only_svg_is_not_outlined_at_rest() {
    let rest = still("paint.tsx", Some(serde_json::json!({ "kind": "fillOnly", "draw": 1 })), 0).expect("renders");
    assert_eq!(rest.at(133, 50)[3], 0, "nothing is painted outside the fill");
    assert!(red(rest.at(150, 50)), "the completed svg is filled");
    let half = still("paint.tsx", Some(serde_json::json!({ "kind": "fillOnly", "draw": 0.5 })), 0).expect("renders");
    let alpha = half.at(150, 50)[3];
    assert!(alpha > 0 && alpha < 255, "the fill fades in while the svg draws on, got alpha {alpha}");
}

#[test]
fn an_svg_stroke_keeps_its_round_caps_while_drawn() {
    let frame = still("paint.tsx", Some(serde_json::json!({ "kind": "linecap", "draw": 0.5 })), 0).expect("renders");
    assert!(green(frame.at(124, 50)), "the drawn line starts at x 128");
    assert!(green(frame.at(165, 50)), "the round cap reaches past the drawn end at x 160");
    assert_eq!(frame.at(175, 50)[3], 0, "the undrawn part is not painted");
}

#[test]
fn draw_on_an_svg_that_cannot_be_drawn_is_an_error() {
    let error = still("paint.tsx", Some(serde_json::json!({ "kind": "unsupported", "draw": 0.5 })), 0)
        .expect_err("draw cannot apply to this svg");
    assert!(error.to_string().contains("Svg: draw needs SVG that can be drawn on"), "{error}");
}

#[test]
fn svg_follows_reactive_src_accessor() {
    let first = still("reactive-svg.tsx", None, 0).expect("frame 0 renders");
    let second = still("reactive-svg.tsx", None, 1).expect("frame 1 renders");
    assert!(red(first.at(50, 50)), "frame 0 paints the red svg: {:?}", first.at(50, 50));
    assert!(blue(second.at(50, 50)), "frame 1 paints the blue svg: {:?}", second.at(50, 50));
}

#[test]
fn sources_read_once_do_not_fill_the_js_heap() {
    for kind in ["svg", "path"] {
        let still = still("many-sources.tsx", Some(serde_json::json!({ "kind": kind })), 0)
            .unwrap_or_else(|error| panic!("330 MB of {kind} sources pass through a 256 MB heap: {error}"));
        assert!(red(still.at(8, 8)));
    }
}

#[test]
fn an_svg_drawn_as_an_image_keeps_its_percent_signs() {
    let still = still("svg-as-image.tsx", None, 0).expect("the SVG draws");
    assert!(red(still.at(25, 50)), "the left half: {:?}", still.at(25, 50));
    assert!(blue(still.at(75, 50)), "the right half: {:?}", still.at(75, 50));
}

#[test]
fn a_path_reads_its_shape_once_a_frame() {
    let still = still("path-read-once.tsx", None, 2).expect("the path draws");
    assert!(red(still.at(50, 50)), "the first reading is the one drawn: {:?}", still.at(50, 50));
}

type Probe = (usize, usize, fn([u8; 4]) -> bool);

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 24)
}

#[test]
fn svg_drawn_shape_by_shape_matches_the_svg_drawn_as_an_image() {
    let still = still("svg-features.tsx", None, 0).expect("every SVG draws");
    for tile in 0..7 {
        let apart = (0..100 * 100)
            .map(|at| (tile * 100 + at % 100, at / 100))
            .filter(|(x, y)| !close(still.at(*x, *y), still.at(*x, y + 100)))
            .count();
        assert!(apart <= 60, "SVG {tile} differs from its image in {apart} pixels");
    }
    let stripes = |y: usize| (0..100).filter(|x| still.at(700 + x, y)[1] > 200).count();
    assert!(stripes(120) > 20, "a reflected gradient turns white again and again: {}", stripes(120));
    assert!(stripes(175) > 10, "a repeated gradient does too: {}", stripes(175));
}

#[test]
fn an_animated_svg_follows_the_composition_time() {
    let lit = |frame: u32, points: &[Probe]| {
        let still = still("moving-svg.tsx", None, frame).expect("the frame renders");
        for (x, y, is) in points {
            assert!(is(still.at(*x, *y)), "frame {frame} at {x},{y}: {:?}", still.at(*x, *y));
        }
    };
    let yellow = |pixel: [u8; 4]| pixel[0] > 200 && pixel[1] > 200 && pixel[2] < 40;
    let dark = |pixel: [u8; 4]| pixel[..3] == [0, 0, 0];
    lit(0, &[(10, 50, red), (120, 50, green), (210, 50, blue), (350, 15, yellow), (350, 50, red)]);
    lit(5, &[(10, 50, dark), (50, 50, red), (165, 50, green), (250, 50, blue), (385, 50, yellow), (350, 15, dark)]);
    lit(10, &[(90, 50, red), (120, 50, green), (290, 50, blue), (350, 85, yellow), (350, 50, blue)]);
    lit(15, &[(90, 50, red), (290, 50, blue), (315, 50, yellow), (350, 85, dark)]);
}

#[test]
fn path_tools_offset_round_and_combine_shapes() {
    let frame = still("path-tools.tsx", None, 5).expect("renders");
    for (index, name) in
        ["offset", "moving offset", "offset hole", "difference", "rounded", "text halo"].iter().enumerate()
    {
        assert!(green(frame.at(index * 20 + 10, 10)), "{name} is wrong");
    }
    assert_eq!(frame.at(22, 42)[..3], [255, 255, 255], "the offset ring is painted");
    assert_eq!(frame.at(50, 70)[..3], [0, 0, 0], "the hole is not painted");
}

#[test]
fn path_tools_name_the_argument_they_refuse() {
    for (bad, message) in [
        ("amount", "usePathOffset: amount must be a finite number, got NaN"),
        ("radius", "useRoundedPath: radius must be a finite number of at least 0, got -1"),
        ("operation", "usePathBoolean: operation must be union, difference, intersect or exclude, got minus"),
    ] {
        let error = still("path-tools.tsx", Some(serde_json::json!({ "bad": bad })), 0).expect_err("is refused");
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn layered_text_shows_every_stroke_and_shadow_around_the_fill() {
    let frame = still("layered.tsx", None, 0).expect("renders");
    let count = |is: fn([u8; 4]) -> bool| {
        frame.pixels.chunks(4).take(320 * 165).filter(|p| is([p[0], p[1], p[2], p[3]])).count()
    };
    let yellow = |p: [u8; 4]| p[3] > 200 && p[0] > 200 && p[1] > 200 && p[2] < 40;
    for (name, lit) in [("fill", count(blue)), ("inner stroke", count(green)), ("outer stroke", count(red))] {
        assert!(lit > 200, "the {name} is visible: {lit} pixels");
    }
    assert!(count(yellow) > 200, "the shadow is visible: {} pixels", count(yellow));
}

#[test]
fn layered_text_shadows_do_not_thicken_a_translucent_colour() {
    for stroked in [false, true] {
        let shot = |shadowed| {
            let props = serde_json::json!({ "shadowed": shadowed, "stroked": stroked });
            still("translucent.tsx", Some(props), 0).expect("renders")
        };
        let (plain, shadowed) = (shot(false), shot(true));
        let mut inked = 0;
        for y in 0..180 {
            for x in 0..130 {
                let was = plain.at(x, y);
                if was[..3] != [0, 0, 0] {
                    inked += 1;
                    assert_eq!(shadowed.at(x, y), was, "stroked {stroked} at {x},{y}");
                }
            }
        }
        assert!(inked > 500, "the letter is there: {inked} pixels");
        assert!(shadowed.pixels.chunks(4).any(|p| p[0] > 200 && p[1] > 200 && p[2] < 40), "the shadow is there");
    }
}

#[test]
fn oklab_stops_keep_a_gradient_midpoint_bright() {
    let frame = still("layered.tsx", None, 0).expect("renders");
    let light = |y: usize| {
        let [r, g, b, _] = frame.at(160, y);
        u32::from(r) + u32::from(g) + u32::from(b)
    };
    assert!(light(180) > light(220) + 40, "oklab {} against sRGB {}", light(180), light(220));
}

fn marked(kind: &str, draw: f64) -> Still {
    still("markers.tsx", Some(serde_json::json!({ "kind": kind, "draw": draw })), 0).expect("markers draw on")
}

#[test]
fn an_svg_marker_appears_once_the_stroke_reaches_its_vertex() {
    for (draw, shown) in
        [(0.0, [false, false, false]), (0.25, [true, false, false]), (0.75, [true, true, false]), (1.0, [true; 3])]
    {
        let frame = marked("line", draw);
        let found = [30, 150, 270].map(|x| blue(frame.at(x, 35)));
        assert_eq!(found, shown, "the markers at draw {draw}");
    }
}

#[test]
fn an_svg_marker_turns_with_the_line_and_takes_its_stroke_colour() {
    let frame = marked("turned", 1.0);
    assert!(green(frame.at(150, 70)), "the head points down past the end: {:?}", frame.at(150, 70));
    assert_eq!(frame.at(175, 40)[3], 0, "the head does not point right");
}

#[test]
fn the_pieces_of_an_arc_are_not_marker_vertices() {
    let frame = marked("arc", 1.0);
    assert!(blue(frame.at(210, 75)), "the corner after the arc is marked: {:?}", frame.at(210, 75));
    assert!(!blue(frame.at(130, 10)), "the top of the arc is not marked: {:?}", frame.at(130, 10));
}

fn stroked(kind: &str) -> Still {
    still("strokes.tsx", Some(serde_json::json!({ "kind": kind })), 0).expect("renders")
}

#[test]
fn a_tapered_line_is_thinner_at_its_ends_than_in_its_middle() {
    let frame = stroked("taper");
    let height = |x: usize| (0..100).filter(|y| frame.at(x, *y)[3] > 128).count();
    assert!(height(160).abs_diff(30) <= 1, "the middle keeps the stroke width, got {}", height(160));
    assert!(height(290).abs_diff(3) <= 2, "the end thins out, got {}", height(290));
    assert!(height(30).abs_diff(3) <= 2, "the start thins out, got {}", height(30));
}

#[test]
fn a_width_profile_scales_the_stroke_without_clipping_it() {
    let frame = stroked("profile");
    assert!(red(frame.at(160, 32)) && red(frame.at(160, 68)), "twice the width is painted");
    assert_eq!(frame.at(160, 27)[3], 0);
    assert_eq!(frame.at(55, 50)[3], 0, "a butt cap stops at the end");
    let corner = stroked("corner");
    assert!(red(corner.at(160, 12)), "the outside of a corner is filled round");
}

#[test]
fn a_closed_ribbon_has_a_round_join_where_it_starts_and_ends() {
    for kind in ["loop butt", "loop square"] {
        let frame = stroked(kind);
        assert!(red(frame.at(15, 15)), "{kind}: the corner at the seam is filled");
        assert_eq!(frame.at(11, 11)[3], 0, "{kind}: and it is round");
        assert_eq!(frame.at(100, 50)[3], 0, "{kind}: the inside stays empty");
    }
    assert_eq!(stroked("loop drawn").at(15, 15)[3], 0, "a half drawn loop keeps its butt caps");
}

#[test]
fn arrow_tips_sit_on_the_ends_of_a_curve() {
    let frame = stroked("arrows");
    assert!(red(frame.at(197, 20)), "the head reaches the end point");
    assert_eq!(frame.at(202, 20)[3], 0, "nothing passes the end point");
    assert!(red(frame.at(178, 29)) && red(frame.at(178, 11)), "the end head follows the tangent");
    assert!(red(frame.at(40, 87)), "the head reaches the start point");
    assert_eq!(frame.at(40, 92)[3], 0, "nothing passes the start point");
    assert!(red(frame.at(48, 69)), "the start head points back along the curve");
}

#[test]
fn an_arrow_end_rides_the_drawn_part() {
    let frame = stroked("drawn");
    assert!(red(frame.at(157, 50)), "the tip is at half way");
    assert!(red(frame.at(138, 59)), "the head is behind the tip");
    assert_eq!(frame.at(162, 50)[3], 0);
}

#[test]
fn a_gradient_stroke_runs_from_the_first_point_to_the_last() {
    for kind in ["gradient", "ribbon gradient", "loop gradient"] {
        let frame = stroked(kind);
        let y = if kind == "loop gradient" { 20 } else { 50 };
        let (left, right) = (frame.at(30, y), frame.at(270, y));
        assert!(left[0] > 200 && left[2] < 60, "{kind}: the start is red, got {left:?}");
        assert!(right[2] > 200 && right[0] < 60, "{kind}: the end is blue, got {right:?}");
    }
}

#[test]
fn hatching_stamps_and_roughening_stay_seeded_and_inside_the_shape() {
    let frame = still("hatch.tsx", None, 0).expect("renders");
    assert!(red(frame.at(15, 5)) && red(frame.at(85, 5)), "both arms are hatched");
    assert!((0..55).all(|y| !red(frame.at(50, y))), "the notch stays empty");
    assert!(red(frame.at(130, 5)), "a moving shape is hatched too");
    assert!(red(frame.at(50, 75)), "the base is hatched across");
}

#[test]
fn stroke_options_name_what_they_refuse() {
    for (kind, message) in [
        ("dash", "Path: dash cannot be used with taper or widthProfile"),
        ("colours", "Path: stroke.gradient needs 2 or more colours, got 1"),
        ("profile value", "Path: widthProfile must return a finite number of at least 0, got -1"),
        ("length", "Path: taper.end must be at least 0, got -5"),
        ("head", "Path: arrowEnd must be triangle, got dot"),
    ] {
        let error = still("strokes.tsx", Some(serde_json::json!({ "kind": kind })), 0).expect_err("is refused");
        assert!(error.to_string().contains(message), "{kind}: {error}");
    }
}
