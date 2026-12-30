use std::path::{Path, PathBuf};

use supermotion::{FrameRange, FramesJob, Renderer, render_frames};

type Image = (usize, Vec<u8>);

fn decode(path: &Path) -> Image {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("a frame"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut rgba).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    rgba.truncate(info.buffer_size());
    (info.width as usize, rgba)
}

fn render_first(id: &str) -> Image {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stage = tempfile::tempdir().expect("a temp dir");
    let fixture = stage.path().join("portal_line.tsx");
    std::fs::copy(crate_dir.join("tests/fixtures/three/portal_line.tsx"), &fixture).expect("copies the fixture");
    let out = tempfile::tempdir().expect("an output dir");
    let mut job = FramesJob::new(fixture, out.path());
    job.composition = Some(id.to_owned());
    job.renderer = Renderer::Cpu;
    job.frames = Some(FrameRange { start: 0, end: 0 }.into());
    render_frames(&job, |_| {}).expect("renders");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
    files.sort();
    assert_eq!(files.len(), 1);
    decode(&files[0])
}

fn pixel_rgba((width, rgba): &Image, x: usize, y: usize) -> [u8; 4] {
    let at = (y * width + x) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn blueness(pixel: [u8; 4]) -> i32 {
    i32::from(pixel[2]) - i32::from(pixel[0])
}

#[test]
fn portal_sill_has_no_background_bleed_with_antialias_or_dof() {
    let floor_bands = [(20..195, 395..410), (345..520, 395..410), (40..175, 330..345), (365..500, 330..345)];
    let sill_bands = [(20..195, 360..390), (345..520, 360..390)];
    for id in ["aa4", "dof"] {
        let image = render_first(id);
        let floor_blueness = floor_bands
            .iter()
            .flat_map(|(xs, ys)| xs.clone().flat_map(move |x| ys.clone().map(move |y| (x, y))))
            .map(|(x, y)| blueness(pixel_rgba(&image, x, y)))
            .max()
            .expect("floor pixels");
        assert!(floor_blueness < 0, "{id}: expected warm floor, got blueness {floor_blueness}");
        let (worst, x, y, pixel) = sill_bands
            .iter()
            .flat_map(|(xs, ys)| xs.clone().flat_map(move |x| ys.clone().map(move |y| (x, y))))
            .map(|(x, y)| {
                let pixel = pixel_rgba(&image, x, y);
                (blueness(pixel), x, y, pixel)
            })
            .max_by_key(|entry| entry.0)
            .expect("sill pixels");
        assert!(
            worst <= floor_blueness + 6,
            "{id}: sill pixel ({x}, {y}) {pixel:?} has blueness {worst}, floor max is {floor_blueness}"
        );
    }
}

#[test]
fn portal_clear_background_hides_geometry_behind_the_door() {
    let image = render_first("clear");
    let red_in_left_door = (20..190)
        .flat_map(|x| (100..360).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let p = pixel_rgba(&image, x, y);
            p[3] > 0 && p[0] > 128 && p[1] < 64 && p[2] < 64
        })
        .count();
    assert_eq!(red_in_left_door, 0, "red ball behind the left door must not show through");
    assert_eq!(pixel_rgba(&image, 148, 235)[3], 0, "empty sky behind the door must stay transparent");
    let floor = pixel_rgba(&image, 100, 420);
    assert!(floor[3] == 255 && floor[0] > floor[2], "near floor must stay opaque and warm: {floor:?}");
}

#[test]
fn portal_carry_keeps_one_millimeter_overlap_on_both_sides() {
    let image = render_first("carry");
    let here = pixel_rgba(&image, 125, 270);
    assert!(here[0] > 200 && here[1] < 64 && here[2] < 64, "expected red here half, got {here:?}");
    let there = pixel_rgba(&image, 415, 270);
    assert!(there[1] > 200 && there[0] < 64 && there[2] < 64, "expected green there half, got {there:?}");
    let through = pixel_rgba(&image, 82, 270);
    assert!(
        through[1] > 200 && through[0] < 64 && through[2] < 64,
        "expected green there half through door a, got {through:?}"
    );
    for x in [60, 480] {
        let outside = pixel_rgba(&image, x, 270);
        assert!(
            outside[0] < 16 && outside[1] < 16 && outside[2] < 16,
            "expected black outside doors at x={x}, got {outside:?}"
        );
    }
}
