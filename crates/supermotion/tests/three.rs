use std::path::{Path, PathBuf};

use base64::Engine as _;
use supermotion::{FrameRange, FramesJob, Renderer, compositions, render_frames};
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
    assert_eq!(pages.len(), 24);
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
        "water",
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
fn a_physical_sky_follows_the_sun_at_any_worker_count_and_start_frame() {
    let stage = Stage::new();
    let draw = |workers, span: Option<&str>| {
        let frames = stage.render("sky.tsx", "sunset", |job| {
            job.concurrency = Some(workers);
            job.frames = span.map(|span| span.parse().expect("a span"));
        });
        frames.expect("renders")
    };
    let all = draw(1, None);
    assert!(all[0] != all[1] && all[1] != all[2], "the sun moves");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(all[2] == draw(1, Some("2..2"))[0], "a frame alone is the frame in the range");
}

#[test]
fn a_map_file_and_a_sky_together_are_refused_in_tsx() {
    let stage = Stage::new();
    let error = stage.render("sky.tsx", "both", |_| {}).expect_err("src would be dropped");
    assert!(error.contains("environment takes { src } or { sky }, not both"), "{error}");
}

#[test]
fn a_sweeping_panel_given_in_tsx_lights_a_chrome_ball() {
    let stage = Stage::new();
    let draw = |workers| stage.render("sky.tsx", "strips", |job| job.concurrency = Some(workers)).expect("renders");
    let all = draw(1);
    assert!(all[0] != all[1], "the panel moves");
    assert!(all == draw(4), "the worker count changes nothing");
    let centre = pixel(&all[1], 48, 32);
    assert!(centre[1] > 200 && centre[0] < 10, "the ball mirrors the green panel behind the camera: {centre:?}");
}

#[test]
fn a_triplanar_map_and_moving_caustics_given_in_tsx_render_on_both_renderers() {
    let stage = Stage::new();
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        let draw = |id: &str, workers| {
            let frames = stage.render("projection.tsx", id, |job| {
                job.renderer = renderer;
                job.concurrency = Some(workers);
            });
            frames.expect("renders")
        };
        let stripes = draw("stripes", 1);
        let reds = red_pixels(&stripes[0], 0, 96);
        let whites = stripes[0].1.as_chunks::<4>().0.iter().filter(|p| p[..3] == [255, 255, 255]).count();
        assert!(reds > 200 && whites > 200, "{renderer:?}: {reds} red and {whites} white pixels on the SDF box");
        let pool = draw("pool", 1);
        assert!(pool[0] != pool[1] && pool[1] != pool[2], "{renderer:?}: the caustics move");
        assert!(pool == draw("pool", 4), "{renderer:?}: the worker count changes nothing");
    }
}

#[test]
fn shadow_samples_given_in_tsx_turn_on_a_softbox_shadow() {
    let stage = Stage::new();
    let draw = |span: &str| {
        stage.render("area_shadows.tsx", "softbox", |job| job.frames = Some(span.parse().expect("a span")))
    };
    let frames = draw("0..1").expect("renders");
    assert!(frames[0] != frames[1], "9 samples add a shadow that 0 samples lack");
    let error = draw("2..2").expect_err("18 samples are too many");
    assert!(error.contains("shadowSamples must be a whole number from 0 to 16, got 18"), "{error}");
}

#[test]
fn moving_water_is_the_same_at_any_worker_count_and_from_any_start_frame() {
    let stage = Stage::new();
    let draw = |workers: usize, range: Option<(u32, u32)>| {
        stage
            .render("water.tsx", "sea", |job| {
                job.concurrency = Some(workers);
                job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
            })
            .expect("renders")
    };
    let all = draw(1, None);
    assert_eq!(all.len(), 6);
    assert!(all.windows(2).all(|pair| pair[0] != pair[1]), "the sea moves every frame");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(draw(1, Some((4, 4))) == all[4..5], "a frame alone is the frame inside the range");
}

#[test]
fn moving_god_rays_are_the_same_at_any_worker_count_and_from_any_start_frame() {
    let stage = Stage::new();
    let draw = |workers: usize, range: Option<(u32, u32)>| {
        stage
            .render("rays.tsx", "beams", |job| {
                job.concurrency = Some(workers);
                job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
            })
            .expect("renders")
    };
    let all = draw(1, None);
    assert_eq!(all.len(), 6);
    assert!(all.windows(2).all(|pair| pair[0] != pair[1]), "the light moves every frame");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(draw(1, Some((4, 4))) == all[4..5], "a frame alone is the frame inside the range");
}

#[test]
fn a_decal_on_a_bumped_mesh_reaches_the_frame_and_turns_with_it() {
    let stage = Stage::new();
    let draw = |workers: usize, range: Option<(u32, u32)>| {
        stage
            .render("decals.tsx", "badge", |job| {
                job.concurrency = Some(workers);
                job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
            })
            .expect("renders")
    };
    let all = draw(1, None);
    let [red, green, blue] = pixel(&all[0], 48, 32);
    assert!(red > 120 && green < 90 && blue < 120, "the badge covers the middle: {red} {green} {blue}");
    assert!(all.windows(2).all(|pair| pair[0] != pair[1]), "the badge turns every frame");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(draw(1, Some((3, 3))) == all[3..4], "a frame alone is the frame inside the range");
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
fn path_quality_traces_the_same_frames_under_every_renderer_worker_count_and_start_frame() {
    let stage = Stage::new();
    let draw = |id: &str, renderer, workers, span: Option<&str>| {
        let frames = stage.render("path.tsx", id, |job| {
            job.renderer = renderer;
            job.concurrency = Some(workers);
            job.frames = span.map(|span| span.parse().expect("a span"));
        });
        frames.expect("renders")
    };
    let traced = draw("path", Renderer::Cpu, 1, None);
    assert!(traced != draw("raster", Renderer::Cpu, 1, None), "path mode draws its own picture");
    assert!(traced != draw("seeded", Renderer::Cpu, 1, None), "the seed changes the grain");
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu, Renderer::Auto] } else { vec![Renderer::Cpu] };
    for id in ["path", "blurred"] {
        let first = draw(id, Renderer::Cpu, 1, None);
        for &renderer in &renderers {
            assert!(first == draw(id, renderer, 4, None), "{id} under {renderer:?}");
            assert!(first[2] == draw(id, renderer, 1, Some("2..2"))[0], "{id}: a frame alone under {renderer:?}");
        }
    }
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
fn a_text3d_letter_callback_moves_each_glyph_on_its_own() {
    let stage = Stage::new();
    let draw = |mode: &str, workers: usize, frames: Option<(u32, u32)>| {
        stage.render("letters.tsx", "letters", |job| {
            job.props = Some(serde_json::json!({ "mode": mode }));
            job.concurrency = Some(workers);
            job.frames = frames.map(|(start, end)| supermotion::FrameRange { start, end }.into());
        })
    };
    let plain = draw("none", 1, None).expect("renders");
    assert_eq!(draw("identity", 1, None).expect("renders"), plain, "an identity callback changes nothing");

    let columns_changed = |mode: &str| {
        let moved = draw(mode, 1, None).expect("renders");
        let (a, b) = (&plain[0], &moved[0]);
        (0..320 * 240)
            .filter(|at| pixel(a, at % 320, at / 320) != pixel(b, at % 320, at / 320))
            .map(|at| at % 320)
            .fold(None, |span: Option<(usize, usize)>, x| Some(span.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x)))))
    };
    for mode in ["lift", "hide"] {
        let (lo, hi) = columns_changed(mode).expect("the second letter moves");
        assert!(lo > 100 && hi < 220, "{mode}: only the middle glyph may change, got columns {lo}..{hi}");
    }

    let turned = draw("turn", 1, None).expect("renders");
    assert_ne!(turned[0], turned[3], "the callback follows the frame");
    assert!(draw("turn", 4, None).expect("renders") == turned, "the worker count changes the pixels");
    assert!(draw("turn", 1, Some((2, 3))).expect("renders") == turned[2..], "a later start changes the pixels");

    let Err(error) = draw("bad", 1, None) else { panic!("an unknown key fails the render") };
    assert!(error.contains("Text3D: letter must return { position?, rotation?, scale? }"), "{error}");
    let Err(report) = draw("report", 1, None) else { panic!("the fixture reports") };
    assert!(report.contains("seen 0/5/0/A 1/5/0/B 2/5/1/C 4/5/1/D"), "{report}");
}

#[test]
fn tube_and_line_draw_on_by_length() {
    let stage = Stage::new();
    let draw = |mode: &str, workers: usize, frames: Option<(u32, u32)>| {
        stage.render("draw.tsx", "draw", |job| {
            job.props = Some(serde_json::json!({ "mode": mode }));
            job.concurrency = Some(workers);
            job.frames = frames.map(|(start, end)| supermotion::FrameRange { start, end }.into());
        })
    };
    let columns = |mode: &str, frame: usize| {
        let image = &draw(mode, 1, None).expect("renders")[frame];
        let red: Vec<usize> = (0..320).filter(|&x| pixel(image, x, 120)[0] > 128).collect();
        red.first().zip(red.last()).map(|(&lo, &hi)| (lo, hi))
    };
    let near = |found: Option<(usize, usize)>, lo: usize, hi: usize, what: &str| {
        let (a, b) = found.unwrap_or_else(|| panic!("{what}: nothing drawn"));
        assert!(a.abs_diff(lo) <= 2 && b.abs_diff(hi) <= 2, "{what}: columns {a}..{b}, not {lo}..{hi}");
    };
    near(columns("full", 0), 0, 319, "full tube");
    near(columns("half", 0), 0, 159, "half tube");
    near(columns("window", 0), 80, 239, "middle of the tube");
    near(columns("line-full", 0), 0, 319, "full line");
    near(columns("line", 0), 0, 159, "half line");
    assert_eq!(columns("grow", 0), None, "an empty range draws nothing");
    let grown = draw("grow", 1, None).expect("renders");
    assert!(draw("grow", 4, None).expect("renders") == grown, "the worker count changes the pixels");
    assert!(draw("grow", 1, Some((2, 3))).expect("renders") == grown[2..], "a later start changes the pixels");
    let Err(error) = draw("bad", 1, None) else { panic!("draw above 1 fails the render") };
    assert!(error.contains("Tube3D: draw must be within 0..1"), "{error}");
}

#[test]
fn morph_weights_move_named_and_indexed_targets() {
    let stage = Stage::new();
    let source = std::fs::read(stage.entry("morph.gltf")).expect("the morph model");
    let mut model: serde_json::Value = serde_json::from_slice(&source).expect("JSON");
    model["meshes"][0]["extras"] = serde_json::json!({ "targetNames": ["Tall", "Wide"] });
    std::fs::write(stage.entry("named.gltf"), model.to_string()).expect("writes the model");
    let draw = |mode: &str, workers: usize, frames: Option<(u32, u32)>| {
        stage.render("morph_weights.tsx", "face", |job| {
            job.props = Some(serde_json::json!({ "mode": mode }));
            job.concurrency = Some(workers);
            job.frames = frames.map(|(start, end)| supermotion::FrameRange { start, end }.into());
        })
    };
    let plain = draw("none", 1, None).expect("renders");
    let named = draw("name", 1, None).expect("renders");
    assert!(named[0] != plain[0], "a weight changes the shape");
    assert!(draw("index", 1, None).expect("renders") == named, "an index and its name are the same target");
    let clip = draw("clip", 1, None).expect("renders");
    assert!(draw("clip", 4, None).expect("renders") == clip, "the worker count changes the pixels");
    assert!(draw("clip", 1, Some((2, 3))).expect("renders") == clip[2..], "a later start changes the pixels");
    let Err(error) = draw("bad", 1, None) else { panic!("an unknown target fails the render") };
    assert!(error.contains("Mesh: the model has no morph target \"smil\"; its targets are Tall, Wide"), "{error}");
    let Err(report) = draw("report", 1, None) else { panic!("the joined names are no target") };
    assert!(report.contains("no morph target \"Tall Wide\""), "{report}");
}

#[test]
fn sprite_frame_shows_one_cell_of_a_sheet() {
    let stage = Stage::new();
    let cells = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
    let sheet: Vec<u8> =
        (0..64 * 64).flat_map(|at| cells[usize::from(at % 64 >= 32) + 2 * usize::from(at / 64 >= 32)]).collect();
    let file = std::fs::File::create(stage.entry("sheet.png")).expect("the sheet");
    let mut encoder = png::Encoder::new(file, 64, 64);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&sheet)).expect("writes the sheet");
    let frames = stage.render("sprite_frame.tsx", "sheet", |_| {}).expect("renders");
    let colours: Vec<[u8; 3]> = frames.iter().map(|image| pixel(image, 32, 32)).collect();
    assert_eq!(colours[..4], cells, "cells run along the row, then down");
    assert_eq!(colours[4..], cells[..2], "the sheet loops");
    let later = stage
        .render("sprite_frame.tsx", "sheet", |job| {
            job.concurrency = Some(4);
            job.frames = Some(supermotion::FrameRange { start: 3, end: 5 }.into());
        })
        .expect("renders");
    assert!(later == frames[3..], "workers or a later start change the pixels");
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
