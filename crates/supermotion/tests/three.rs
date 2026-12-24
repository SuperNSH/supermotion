use std::path::{Path, PathBuf};

use base64::Engine as _;
use supermotion::{FramesJob, Renderer, compositions, render_frames};
use tempfile::TempDir;

const TILE: (usize, usize) = (48, 36);
const FORMS: [&str; 4] = ["inline", "function", "spread", "conditional"];

type Image = (usize, Vec<u8>);

struct Stage {
    dir: TempDir,
    font: String,
}

impl Stage {
    fn new() -> Self {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = tempfile::tempdir().expect("a temp dir");
        for file in std::fs::read_dir(crate_dir.join("tests/fixtures/three")).expect("the fixtures") {
            let path = file.expect("a fixture").path();
            std::fs::copy(&path, dir.path().join(path.file_name().expect("a name"))).expect("copies the fixture");
        }
        let font = std::fs::read(crate_dir.join("../nsh-render/fonts/Oswald-700.ttf")).expect("the font");
        std::fs::write(dir.path().join("Oswald.ttf"), &font).expect("writes the font");
        Self { dir, font: base64::engine::general_purpose::STANDARD.encode(&font) }
    }

    fn entry(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn render(&self, name: &str, id: &str, set: impl FnOnce(&mut FramesJob)) -> Result<Vec<Image>, String> {
        let out = tempfile::tempdir().expect("an output dir");
        let mut job = FramesJob::new(self.entry(name), out.path());
        job.composition = Some(id.to_owned());
        job.renderer = Renderer::Cpu;
        job.props = Some(serde_json::json!({ "fontData": self.font }));
        set(&mut job);
        render_frames(&job, |_| {}).map_err(|error| error.to_string())?;
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(out.path()).expect("the frames").map(|entry| entry.expect("a frame").path()).collect();
        files.sort();
        Ok(files.iter().map(|path| decode(path)).collect())
    }
}

fn have_gpu() -> bool {
    // why: the GPU renderer needs Metal or Vulkan, and a Windows runner has only a Dx12 adapter.
    let ready = nsh_render::SharedGpuContext::get().and_then(|shared| shared.ganesh_available());
    let required = std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(ready.is_ok() || !required, "NSH_REQUIRE_GPU is set, and this machine has no GPU renderer: {ready:?}");
    ready.is_ok()
}

fn decode(path: &Path) -> Image {
    let file = std::io::BufReader::new(std::fs::File::open(path).expect("a frame"));
    let mut reader = png::Decoder::new(file).read_info().expect("a PNG header");
    let mut rgba = vec![0; reader.output_buffer_size().expect("a buffer size")];
    let info = reader.next_frame(&mut rgba).expect("PNG pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    rgba.truncate(info.buffer_size());
    (info.width as usize, rgba)
}

fn tile((width, rgba): &Image, row: usize, column: usize) -> Vec<u8> {
    (row * TILE.1..(row + 1) * TILE.1)
        .flat_map(|y| {
            let start = (y * width + column * TILE.0) * 4;
            rgba[start..start + TILE.0 * 4].iter().copied()
        })
        .collect()
}

fn pixel((width, rgba): &Image, x: usize, y: usize) -> [u8; 3] {
    let at = (y * width + x) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn red_pixels((width, rgba): &Image, left: usize, size: usize) -> usize {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(at, p)| (left..left + size).contains(&(at % width)) && p[0] > 128 && p[1] < 64 && p[2] < 64)
        .count()
}

#[test]
fn every_3d_prop_animates_the_same_inline_spread_conditional_and_as_a_function() {
    let stage = Stage::new();
    let pages = compositions(&stage.entry("reactive.tsx")).expect("lists the pages");
    assert_eq!(pages.len(), 23);
    let mut wrong = Vec::new();
    for page in &pages {
        let frames = match stage.render("reactive.tsx", &page.id, |job| job.every = 10) {
            Ok(frames) => frames,
            Err(error) => {
                wrong.push(format!("{}: {error}", page.id));
                continue;
            }
        };
        let [first, last] = frames.as_slice() else { panic!("{}: {} frames, not 2", page.id, frames.len()) };
        for row in 0..page.height as usize / TILE.1 {
            let changed = tile(last, row, 1);
            if tile(first, row, 1) == changed {
                wrong.push(format!("{} row {row}: the function form does not move", page.id));
            }
            for (column, form) in FORMS.iter().enumerate() {
                if tile(last, row, column) != changed {
                    wrong.push(format!("{} row {row}: {form} differs from the function form", page.id));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} tiles are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn inline_3d_props_render_the_same_frames_at_any_worker_count() {
    let stage = Stage::new();
    for id in ["Literal", "Blurred"] {
        let frames =
            |workers| stage.render("reactive.tsx", id, |job| job.concurrency = Some(workers)).expect("renders");
        assert!(frames(1) == frames(4), "{id} depends on the worker count");
    }
}

#[test]
fn every_scene_description_kind_renders_raw_and_already_normalized() {
    const SIZE: usize = 48;
    let kinds = [
        "mesh",
        "model",
        "custom",
        "lathe",
        "ring",
        "polygon",
        "tube",
        "extrude",
        "surface",
        "line",
        "lineSegments",
        "points",
        "sprite",
        "reflector",
        "edges",
        "text",
    ];
    let stage = Stage::new();
    let draw = |kind: &str, normalized: bool| {
        stage.render("scene_desc.tsx", "kinds", |job| {
            job.props = Some(serde_json::json!({ "kind": kind, "normalized": normalized }));
        })
    };
    let mut wrong = Vec::new();
    for kind in kinds {
        match (draw(kind, false), draw(kind, true)) {
            (Ok(raw), Ok(again)) => {
                let red = red_pixels(&raw[0], 0, SIZE);
                if red < 60 {
                    wrong.push(format!("{kind}: only {red} red pixels"));
                }
                if raw != again {
                    wrong.push(format!("{kind}: a normalized description renders differently"));
                }
            }
            (raw, again) => {
                wrong.extend(raw.err().map(|error| format!("{kind}: {error}")));
                wrong.extend(again.err().map(|error| format!("{kind}, normalized: {error}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_focal_length_camera_frames_like_its_field_of_view_and_f_stop_blurs() {
    let stage = Stage::new();
    let draw = |id: &str, workers: usize| {
        stage.render("lens.tsx", id, |job| job.concurrency = Some(workers)).expect("renders")
    };
    let lens = draw("lens", 1);
    assert!(lens == draw("fov", 1), "50 mm on a 36 mm sensor is that field of view");
    let blurred = draw("fstop", 1);
    assert!(blurred != lens, "a wide aperture blurs what is out of focus");
    assert!(blurred == draw("fstop", 4), "the worker count changes nothing");
}

#[test]
fn a_side_output_reaches_a_2d_effect_byte_for_byte_and_a_matte_puts_text_behind_an_object() {
    let stage = Stage::new();
    let draw = |id: &str, renderer, workers| {
        let frames = stage.render("outputs.tsx", id, |job| {
            job.renderer = renderer;
            job.concurrency = Some(workers);
        });
        frames.expect("renders").into_iter().next().expect("a frame")
    };
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        let ids = draw("ids", renderer, 1);
        assert!(ids == draw("ids", renderer, 4), "{renderer:?}");
        assert_eq!(pixel(&ids, 32, 32), [37, 37, 37], "{renderer:?}: the group's id");
        assert_eq!(pixel(&ids, 58, 32), [200, 200, 200], "{renderer:?}: the mesh's own id");
        assert_eq!(pixel(&ids, 2, 2), [0, 0, 0], "{renderer:?}");
        let behind = draw("behind", renderer, 1);
        assert_eq!(pixel(&behind, 32, 32), [255, 0, 0], "{renderer:?}: the box hides the bar");
        assert_eq!(pixel(&behind, 8, 32), [0, 255, 0], "{renderer:?}: the bar shows beside it");
    }
}

#[test]
fn a_surface_material_animates_the_same_at_any_worker_count_and_start_frame_and_needs_the_gpu() {
    let stage = Stage::new();
    let error = stage.render("materials3d.tsx", "dissolve", |_| {}).expect_err("the CPU cannot run WGSL");
    assert!(error.contains("surfaceMaterial requires the GPU renderer (--renderer gpu)"), "{error}");
    if !have_gpu() {
        return;
    }
    let draw = |workers, span: Option<&str>| {
        let frames = stage.render("materials3d.tsx", "dissolve", |job| {
            job.renderer = Renderer::Gpu;
            job.concurrency = Some(workers);
            job.frames = span.map(|span| span.parse().expect("a span"));
        });
        frames.expect("renders")
    };
    let all = draw(1, None);
    assert!(all[0] != all[1] && all[1] != all[2], "time and uniforms animate");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(all[2] == draw(1, Some("2..2"))[0], "a frame alone is the frame in the range");
}

#[test]
fn a_matcap_paints_the_ball_image_on_both_renderers() {
    let stage = Stage::new();
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        let frames = stage.render("materials3d.tsx", "matcap", |job| job.renderer = renderer).expect("renders");
        assert_eq!(pixel(&frames[0], 48, 32), [255, 0, 0], "{renderer:?}: the top of the ball is red");
        assert_eq!(pixel(&frames[0], 48, 64), [0, 0, 255], "{renderer:?}: the bottom of the ball is blue");
    }
}

#[test]
fn grid_helper_paints_its_centre_lines_in_color_center() {
    let stage = Stage::new();
    let frames = stage.render("grid.tsx", "grid", |_| {}).expect("renders");
    let grid = &frames[0];
    assert_eq!(pixel(grid, 50, 30), [255, 0, 0], "the centre line along z");
    assert_eq!(pixel(grid, 30, 50), [255, 0, 0], "the centre line along x");
    assert_eq!(pixel(grid, 50, 50), [255, 0, 0], "the crossing");
    assert_eq!(pixel(grid, 70, 40), [0, 0, 255], "another line along z");
    assert_eq!(pixel(grid, 40, 70), [0, 0, 255], "another line along x");
    assert_eq!(red_pixels(grid, 100, 100), 0, "an odd number of divisions has no centre line");
}

#[test]
fn the_glass_preset_refracts_on_both_renderers() {
    const SIZE: usize = 120;
    let stage = Stage::new();
    let draw = |renderer| {
        let frames = stage.render("glass_preset.tsx", "glass", |job| job.renderer = renderer).expect("renders");
        frames.into_iter().next().expect("a frame")
    };
    let moved = |image: &Image| {
        (0..SIZE * SIZE)
            .filter(|at| {
                let (x, y) = (at % SIZE, at / SIZE);
                let (bent, straight) = (pixel(image, x, y), pixel(image, x + SIZE, y));
                (0..3).any(|channel| bent[channel].abs_diff(straight[channel]) > 40)
            })
            .count()
    };
    let cpu = draw(Renderer::Cpu);
    assert!(moved(&cpu) > 300, "CPU: only {} pixels are displaced", moved(&cpu));
    if !have_gpu() {
        return;
    }
    let gpu = draw(Renderer::Gpu);
    assert!(moved(&gpu) > 300, "GPU: only {} pixels are displaced", moved(&gpu));
    let squares: f64 = cpu.1.iter().zip(&gpu.1).map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2)).sum();
    let psnr = 10.0 * (255.0_f64.powi(2) * cpu.1.len() as f64 / squares.max(1.0)).log10();
    assert!(psnr > 40.0, "the renderers agree to only {psnr:.1} dB");
}

#[test]
fn sdf3d_builders_morph_and_emissive_from_color_render_identically_across_workers_and_backends() {
    let stage = Stage::new();
    let cpu1 = stage.render("sdf.tsx", "sdf", |job| job.concurrency = Some(1)).expect("renders 1T CPU");
    let cpu4 = stage.render("sdf.tsx", "sdf", |job| job.concurrency = Some(4)).expect("renders 4T CPU");
    assert_eq!(cpu1, cpu4, "Sdf3D CPU renders must be bit-identical across worker counts");
    assert_eq!(cpu1.len(), 3);
    assert_ne!(cpu1[0], cpu1[1], "Sdf3D morph must animate between frames");
    assert_ne!(cpu1[1], cpu1[2], "Sdf3D morph must reach target shape");
    let final_frame = &cpu1[2];
    let left = pixel(final_frame, 44, 60);
    let right = pixel(final_frame, 76, 60);
    assert!(left[0] > 140 && left[0] > left[2] + 60, "left immiscible lobe must stay red: {left:?}");
    assert!(right[2] > 140 && right[2] > right[0] + 60, "right immiscible lobe must stay blue: {right:?}");
    if !have_gpu() {
        return;
    }
    let gpu = stage.render("sdf.tsx", "sdf", |job| job.renderer = Renderer::Gpu).expect("renders GPU");
    for (idx, (c, g)) in cpu1.iter().zip(&gpu).enumerate() {
        let squares: f64 = c.1.iter().zip(&g.1).map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2)).sum();
        let psnr = 10.0 * (255.0_f64.powi(2) * c.1.len() as f64 / squares.max(1.0)).log10();
        assert!(psnr > 36.0, "Sdf3D frame {idx} CPU vs GPU PSNR too low: {psnr:.1} dB");
    }
}
