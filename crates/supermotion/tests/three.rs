use std::path::{Path, PathBuf};

use base64::Engine as _;
use nsh_scene::display::DisplayItem;
use supermotion::{Driver, FrameRange, FramesJob, MotionBlur, Renderer, compositions, render_frames};
use tempfile::TempDir;
use wgpu::naga;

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
    assert_eq!(pages.len(), 27);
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
        "volume",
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
fn a_grid_of_400_steps_renders_the_same_at_any_worker_count() {
    let stage = Stage::new();
    std::fs::write(
        stage.entry("grid.tsx"),
        r##"import { mount } from "nsh";
import { Composition, Scene3D, Surface3D, useCurrentFrame } from "supermotion";

const wave = (u: number, v: number, time: number): [number, number, number] => [
  u * 4 - 2,
  Math.sin(u * 9 + time) * Math.cos(v * 7) * 0.3,
  v * 4 - 2,
];

function Grid() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={54} background="#000000" camera={{ position: [0, 3, 4], target: [0, 0, 0] }}>
      <Surface3D steps={400} fn={(u, v) => wave(u, v, frame() * 0.4)} material={{ color: "#e07050" }} />
    </Scene3D>
  );
}

mount(() => <Composition id="grid" width={96} height={54} fps={10} durationInFrames={3} component={Grid} />);
"##,
    )
    .expect("writes the entry");
    let frames = |workers| stage.render("grid.tsx", "grid", |job| job.concurrency = Some(workers)).expect("renders");
    let one = frames(1);
    assert_eq!(one.len(), 3);
    assert!(one[0] != one[2], "the grid moves");
    assert!(one == frames(3), "the frames depend on the worker count");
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
fn moving_volumes_are_the_same_at_any_worker_count_and_from_any_start_frame() {
    let stage = Stage::new();
    let draw = |workers: usize, range: Option<(u32, u32)>| {
        stage
            .render("volumes.tsx", "fire", |job| {
                job.concurrency = Some(workers);
                job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
            })
            .expect("renders")
    };
    let all = draw(1, None);
    assert_eq!(all.len(), 6);
    assert!(all.windows(2).all(|pair| pair[0] != pair[1]), "the flames move every frame");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(draw(1, Some((4, 4))) == all[4..5], "a frame alone is the frame inside the range");
}

#[test]
fn an_emitter_with_a_moving_origin_leaves_a_trail_at_any_worker_count_and_start_frame() {
    let stage = Stage::new();
    let draw = |workers: usize, range: Option<(u32, u32)>| {
        stage
            .render("emitter.tsx", "comet", |job| {
                job.concurrency = Some(workers);
                job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
            })
            .expect("renders")
    };
    let all = draw(1, None);
    assert_eq!(all.len(), 11);
    let (passed, ahead) = ((38, 32), (76, 32));
    assert!(pixel(&all[0], passed.0, passed.1)[0] < 20, "nothing is there yet: {:?}", pixel(&all[0], 38, 32));
    let trail = pixel(&all[10], passed.0, passed.1);
    assert!(trail[0] > 128 && trail[1] < 40, "the trail stays where the source was: {trail:?}");
    assert!(pixel(&all[10], ahead.0, ahead.1)[0] < 20, "nothing is born ahead of the source");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(draw(1, Some((7, 7))) == all[7..8], "a frame alone is the frame inside the range");
    let error = stage.render("emitter.tsx", "long", |_| {}).expect_err("25 seconds of origins");
    assert!(error.contains("Emitter3D: life spans 750 frames of a moving origin, at most 600"), "{error}");
}

#[test]
fn a_soft_distance_below_zero_is_refused_in_tsx() {
    let stage = Stage::new();
    for (name, setting) in
        [("Points3D", "soft"), ("Sprite3D", "soft"), ("Emitter3D", "soft"), ("Mesh", "material soft")]
    {
        let error = stage
            .render("emitter.tsx", "bad", |job| job.props = Some(serde_json::json!({ "name": name })))
            .expect_err(name);
        assert!(error.contains(&format!("{name}: {setting} must be a finite number 0 or above, not -1")), "{error}");
    }
}

#[test]
fn an_equirect_camera_puts_the_right_hand_side_three_quarters_across() {
    let stage = Stage::new();
    let frames = stage.render("volumes.tsx", "around", |_| {}).expect("renders");
    let (width, rgba) = &frames[0];
    let at = |x: usize, y: usize| &rgba[(y * width + x) * 4..(y * width + x) * 4 + 3];
    assert!(at(96, 32)[0] > 200 && at(96, 32)[1] < 60, "{:?}", at(96, 32));
    assert!(at(32, 32)[0] < 60, "{:?}", at(32, 32));
}

#[test]
fn an_equirect_size_must_be_two_to_one_in_points_and_may_round_in_pixels() {
    let stage = Stage::new();
    let frames = stage.render("volumes.tsx", "around", |job| job.scale = 0.333).expect("renders");
    assert_eq!((frames[0].0, frames[0].1.len()), (43, 43 * 21 * 4));
    let error = stage.render("volumes.tsx", "lopsided", |_| {}).expect_err("129x64 is not 2:1");
    assert!(error.contains("width = 2 x height, not 129x64"), "{error}");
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
fn a_cut_a_group_deform_and_a_jelly_cage_reach_the_frame() {
    let stage = Stage::new();
    let draw = |id: &str, workers| {
        stage.render("shaped.tsx", id, |job| job.concurrency = Some(workers)).unwrap_or_else(|error| panic!("{error}"))
    };
    let is_red = |[red, green, _]: [u8; 3]| red > 128 && green < 64;
    let cut = &draw("cut", 1)[0];
    let [red, green, _] = pixel(cut, 40, 30);
    assert!(green > 128 && red < 64, "the cut face shows its inside: {red} {green}");

    let bent = &draw("bent", 1)[0];
    assert!(is_red(pixel(bent, 72, 36)) && !is_red(pixel(bent, 36, 36)), "the group pushed its child to the right");

    let caged = draw("caged", 1);
    assert!(is_red(pixel(&caged[0], 48, 24)), "the box stands in the jelly");
    let lowest = |image: &Image| (0..TILE.1 * 2).rev().find(|y| is_red(pixel(image, 48, *y))).expect("a box");
    assert!(lowest(&caged[9]) > lowest(&caged[0]), "the box falls with the jelly");
    assert!(caged == draw("caged", 4), "the worker count changes nothing");
}

#[test]
fn a_model_is_drawn_whole_until_its_first_piece_is_hit() {
    let stage = Stage::new();
    let draw = |id: &str, workers| {
        stage.render("broken.tsx", id, |job| job.concurrency = Some(workers)).unwrap_or_else(|error| panic!("{error}"))
    };
    let (whole, broken) = (draw("whole", 1), draw("broken", 1));
    assert!(broken[0] == whole[0], "the model is not whole before the hit");
    let green = |(_, rgba): &Image| rgba.as_chunks::<4>().0.iter().filter(|p| p[1] > 128 && p[0] < 64).count();
    assert_eq!(green(&broken[0]), 0);
    assert!(green(&broken[23]) > 10, "no cut face shows after the hit");
    assert!(broken == draw("broken", 4), "the worker count changes nothing");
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

fn likeness(a: &Image, b: &Image) -> f64 {
    assert_eq!(a.1.len(), b.1.len());
    let squares: f64 = a.1.iter().zip(&b.1).map(|(&a, &b)| f64::from(a.abs_diff(b)).powi(2)).sum();
    if squares == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 * a.1.len() as f64 / squares).log10() }
}

#[test]
fn the_shot_helpers_draw_the_same_at_any_worker_count_and_a_door_onto_itself_shows_the_plain_scene() {
    let stage = Stage::new();
    let draw = |id: &str, renderer, workers| {
        let frames = stage.render("helpers3d.tsx", id, |job| {
            job.renderer = renderer;
            job.concurrency = Some(workers);
        });
        frames.unwrap_or_else(|error| panic!("{id}: {error}"))
    };
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        let plain = draw("plain", renderer, 1);
        for id in ["group", "region", "ink", "apart", "shake", "trail"] {
            let frames = draw(id, renderer, 1);
            assert!(frames[1] != plain[1], "{id} changes the picture under {renderer:?}");
            assert!(frames == draw(id, renderer, 8), "{id} at 8 workers under {renderer:?}");
            let alike = likeness(&frames[1], &draw(id, Renderer::Cpu, 1)[1]);
            assert!(alike >= 28.0, "{id} under {renderer:?} is {alike:.1} dB from the CPU");
        }
        let same = draw("same-place", renderer, 1);
        let alike = likeness(&plain[0], &same[0]);
        assert!(alike >= 39.0, "a door onto itself is {alike:.1} dB from the plain scene under {renderer:?}");
    }
}

fn writes_a_vector_by_index(module: &naga::Module) -> bool {
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(module)
        .expect("a valid shader");
    let picks_lane = |function: &naga::Function, types: &naga::valid::FunctionInfo, pointer| {
        let naga::Expression::Access { base, .. } = function.expressions[pointer] else { return false };
        match types[base].ty.inner_with(&module.types) {
            naga::TypeInner::Pointer { base, .. } => {
                matches!(module.types[*base].inner, naga::TypeInner::Vector { .. })
            }
            naga::TypeInner::ValuePointer { size, .. } => size.is_some(),
            _ => false,
        }
    };
    fn stores(block: &naga::Block, found: &mut Vec<naga::Handle<naga::Expression>>) {
        for statement in block {
            match statement {
                naga::Statement::Store { pointer, .. } => found.push(*pointer),
                naga::Statement::Block(inner) => stores(inner, found),
                naga::Statement::If { accept, reject, .. } => {
                    stores(accept, found);
                    stores(reject, found);
                }
                naga::Statement::Switch { cases, .. } => cases.iter().for_each(|case| stores(&case.body, found)),
                naga::Statement::Loop { body, continuing, .. } => {
                    stores(body, found);
                    stores(continuing, found);
                }
                _ => {}
            }
        }
    }
    module.functions.iter().any(|(handle, function)| {
        let mut pointers = Vec::new();
        stores(&function.body, &mut pointers);
        pointers.into_iter().any(|pointer| picks_lane(function, &info[handle], pointer))
    })
}

// why: DX12's FXC compiler refuses a loop that writes a vector's lane by index (X3500, X3511).
#[test]
fn the_ink_shader_writes_no_vector_lane_by_index() {
    let sample = "fn lanes() -> f32 { var v = vec4f(0.0); for (var i = 0; i < 4; i++) { v[i] = 1.0; } return v.x; }";
    assert!(writes_a_vector_by_index(&naga::front::wgsl::parse_str(sample).expect("the sample parses")));

    let stage = Stage::new();
    let size = nsh_core::Size::new(nsh_core::Points(128.0), nsh_core::Points(96.0));
    let bundle = supermotion::compile(&stage.entry("helpers3d.tsx")).expect("bundles");
    let mut driver = Driver::start(&bundle, size, 1.0, nsh_core::ApproxTextEngine).expect("starts");
    driver.select(Some("ink")).expect("selects ink");
    let mut scene = nsh_scene::Scene::new(size, 1.0);
    let mut batches = driver.take_pending();
    batches.extend(driver.step(0).expect("steps").batches);
    batches.iter().for_each(|batch| {
        scene.apply(batch);
    });
    let list = scene.display_list();
    let sources: Vec<&str> = list
        .items()
        .iter()
        .filter_map(|item| match item {
            DisplayItem::ShaderFill { item, .. }
            | DisplayItem::ShaderBackdrop { item }
            | DisplayItem::SaveLayerShader { item } => Some(item.shader.wgsl()),
            _ => None,
        })
        .collect();
    assert!(sources.iter().any(|wgsl| wgsl.contains("fn ink_other_id")), "{} shaders, none of them ink", sources.len());
    for wgsl in sources {
        let module = naga::front::wgsl::parse_str(wgsl).expect("the shader parses");
        assert!(!writes_a_vector_by_index(&module), "{wgsl}");
    }
}

#[test]
fn a_named_output_is_the_picture_of_its_own_scene_at_any_worker_count_and_start_frame() {
    let stage = Stage::new();
    let draw = |id: &str, props: serde_json::Value, renderer, workers, range: Option<(u32, u32)>| {
        let frames = stage.render("outputs.tsx", id, |job| {
            job.renderer = renderer;
            job.concurrency = Some(workers);
            job.props = Some(props);
            job.frames = range.map(|(start, end)| FrameRange::new(start, end).expect("a range").into());
        });
        frames.expect("renders")
    };
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for renderer in renderers {
        for show in ["ink", "ids", "hero"] {
            let props = serde_json::json!({ "show": show });
            let named = draw("named", props.clone(), renderer, 1, None);
            assert!(named[0] != named[2] || show == "ids", "{renderer:?} {show}: the box turns");
            assert!(named == draw("named", props.clone(), renderer, 4, None), "{renderer:?} {show}: worker count");
            assert!(draw("named", props.clone(), renderer, 1, Some((2, 2))) == named[2..], "{renderer:?} {show}");
            if renderer == Renderer::Cpu || show == "ids" {
                assert!(named == draw("alone", props, renderer, 1, None), "{renderer:?} {show}: drawn alone");
            }
        }
        let plain = draw("picture", serde_json::json!({}), renderer, 1, None);
        assert!(plain == draw("picture", serde_json::json!({ "outputs": true }), renderer, 1, None), "{renderer:?}");
        let layered = &draw("layered", serde_json::json!({}), renderer, 1, None)[0];
        assert_eq!(pixel(layered, 32, 32), [255, 0, 0], "{renderer:?}: the box covers the bar");
        assert_eq!(pixel(layered, 4, 32), [0, 255, 0], "{renderer:?}: the bar shows beside it");
    }
}

#[test]
fn a_scene_output_without_its_picture_is_refused() {
    let stage = Stage::new();
    for (id, wanted) in [
        ("unknown", "SceneOutput: the Scene3D has no output \"pencil\", only ink, ids, hero"),
        ("unnamed", "SceneOutput: the Scene3D has no output \"ink\", it names none in outputs"),
        ("outside", "SceneOutput must be placed inside a Scene3D"),
        ("taken", "Scene3D: outputs name \"color\" must start with a letter"),
    ] {
        let error = stage.render("outputs.tsx", id, |_| {}).expect_err(id);
        assert!(error.contains(wanted), "{id}: {error}");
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
            job.allow_slow_cpu = true;
            job.concurrency = Some(workers);
            job.frames = span.map(|span| span.parse().expect("a span"));
        });
        frames.expect("renders")
    };
    let traced = draw("path", Renderer::Cpu, 1, None);
    assert!(traced != draw("raster", Renderer::Cpu, 1, None), "path mode draws its own picture");
    assert!(traced != draw("seeded", Renderer::Cpu, 1, None), "the seed changes the grain");
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu, Renderer::Auto] } else { vec![Renderer::Cpu] };
    assert!(traced != draw("denoised", Renderer::Cpu, 1, None), "denoise reaches the tracer from TSX");
    for id in ["path", "blurred", "denoised"] {
        let cpu = draw(id, Renderer::Cpu, 1, None);
        for &renderer in &renderers {
            let base = if renderer == Renderer::Cpu { cpu.clone() } else { draw(id, renderer, 1, None) };
            assert!(base == draw(id, renderer, 4, None), "{id} under {renderer:?}");
            assert!(base[2] == draw(id, renderer, 1, Some("2..2"))[0], "{id}: a frame alone under {renderer:?}");
            if renderer != Renderer::Cpu {
                for (frame, (cpu_frame, gpu_frame)) in cpu.iter().zip(&base).enumerate() {
                    assert_eq!(cpu_frame.0, gpu_frame.0, "{id} frame {frame} width under {renderer:?}");
                    let (mut sq, mut abs) = (0.0f64, 0u64);
                    for (&a, &b) in cpu_frame.1.iter().zip(&gpu_frame.1) {
                        let d = a.abs_diff(b);
                        sq += f64::from(d).powi(2);
                        abs += u64::from(d);
                    }
                    let len = cpu_frame.1.len() as f64;
                    let mse = sq / len;
                    let psnr = if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() };
                    let mean_diff = abs as f64 / len;
                    assert!(
                        psnr >= 35.0 && mean_diff <= 2.0,
                        "{id} frame {frame} under {renderer:?} diverged from CPU: PSNR {psnr:.2} dB, mean diff {mean_diff:.3}"
                    );
                }
            }
        }
    }
}

fn blurred(
    stage: &Stage,
    id: &str,
    option: bool,
    props: &serde_json::Value,
    frames: Option<(u32, u32)>,
    workers: usize,
) -> Result<Vec<Image>, String> {
    stage.render("blur_edges.tsx", id, |job| {
        let mut props = props.clone();
        props["blur"] = (!option).into();
        job.allow_slow_cpu = props.get("path").and_then(serde_json::Value::as_bool).unwrap_or(false);
        job.props = Some(props);
        job.motion_blur = option.then(|| MotionBlur::new(4, 360.0).expect("a blur"));
        job.frames = frames.map(|(start, end)| FrameRange { start, end }.into());
        job.concurrency = Some(workers);
    })
}

#[test]
fn a_seed_that_follows_the_frame_is_the_whole_frames_number_under_motion_blur() {
    let stage = Stage::new();
    for option in [false, true] {
        for path in [false, true] {
            for frame in [0, 3, 5] {
                let draw = |props| blurred(&stage, "seeds", option, &props, Some((frame, frame)), 1);
                let given = draw(serde_json::json!({ "path": path, "seed": frame })).expect("a whole seed renders");
                let followed = draw(serde_json::json!({ "path": path }));
                assert!(
                    followed.as_ref() == Ok(&given),
                    "option {option}, path {path}, frame {frame}: {:?}",
                    followed.err()
                );
            }
            let floored =
                blurred(&stage, "seeds", option, &serde_json::json!({ "path": path, "floor": true }), None, 1);
            assert!(floored.is_ok(), "option {option}, path {path}: {:?}", floored.err());
        }
    }
}

#[test]
fn whole_number_props_that_follow_the_frame_render_under_motion_blur() {
    let stage = Stage::new();
    let none = serde_json::json!({});
    for option in [false, true] {
        let all = blurred(&stage, "counts", option, &none, None, 1);
        assert!(all.is_ok(), "option {option}: {:?}", all.err());
        assert!(blurred(&stage, "counts", option, &none, None, 4) == all, "option {option}: 4 workers");
        let alone = blurred(&stage, "counts", option, &none, Some((3, 3)), 1).expect("renders");
        assert!(alone[0] == all.expect("renders")[3], "option {option}: a frame alone");
    }
}

#[test]
fn motion_blur_holds_the_first_and_last_frame_of_a_clip() {
    let stage = Stage::new();
    let none = serde_json::json!({});
    let still = |id: &str| stage.render("blur_edges.tsx", id, |_| {}).expect("renders");
    let (edges, fade, one) = (still("edges"), still("fade"), still("one"));
    for option in [false, true] {
        let held = blurred(&stage, "edges", option, &none, None, 1);
        assert!(held.as_ref() == Ok(&edges), "option {option}: a time outside the clip was drawn: {:?}", held.err());
        let faded = blurred(&stage, "fade", option, &none, None, 1).expect("a fade over the whole clip renders");
        assert!(faded[2] != fade[2], "option {option}: the frames between are blurred");
        assert!(!option || faded[5] == fade[5], "the option's shutter opens at the frame, so the last one is still");
        assert!(blurred(&stage, "fade", option, &none, None, 4).as_ref() == Ok(&faded), "option {option}: 4 workers");
        let late = blurred(&stage, "fade", option, &none, Some((5, 5)), 1).expect("renders");
        assert!(late[..] == faded[5..], "option {option}: the last frame alone");
        let lone = blurred(&stage, "one", option, &none, None, 1).expect("renders");
        assert!(lone != one, "option {option}: a one-frame composition keeps its blur");
    }
}

#[test]
fn a_fade_over_the_frames_of_a_sequence_renders_under_motion_blur() {
    let stage = Stage::new();
    let none = serde_json::json!({});
    let still = stage.render("blur_edges.tsx", "clip", |_| {}).expect("renders");
    let renderers = if have_gpu() { vec![Renderer::Cpu, Renderer::Gpu] } else { vec![Renderer::Cpu] };
    for option in [false, true] {
        let all = blurred(&stage, "clip", option, &none, None, 1).unwrap_or_else(|error| panic!("{option}: {error}"));
        assert!(all[2] != still[2] && all[2] != all[1], "option {option}: the first frame keeps the blur it can have");
        assert!(!option || all[3] == still[3], "every time after the last frame is past the fade, so it is still");
        assert!(blurred(&stage, "clip", option, &none, None, 4).as_ref() == Ok(&all), "option {option}: 4 workers");
        for frame in [2, 3] {
            let alone = blurred(&stage, "clip", option, &none, Some((frame, frame)), 1).expect("renders");
            assert!(alone[0] == all[frame as usize], "option {option}: frame {frame} alone");
        }
        for &renderer in &renderers {
            let drawn = stage.render("blur_edges.tsx", "clip", |job| {
                job.renderer = renderer;
                job.props = Some(serde_json::json!({ "blur": !option }));
                job.motion_blur = option.then(|| MotionBlur::new(4, 360.0).expect("a blur"));
            });
            assert!(drawn.is_ok(), "option {option}, {renderer:?}: {:?}", drawn.err());
        }
    }
}

#[test]
fn a_floored_frame_is_a_seed_in_a_sequence_under_motion_blur() {
    let stage = Stage::new();
    for option in [false, true] {
        for path in [false, true] {
            let props = serde_json::json!({ "path": path });
            let all = blurred(&stage, "clip-seeds", option, &props, None, 1);
            assert!(all.is_ok(), "option {option}, path {path}: {:?}", all.err());
            assert!(blurred(&stage, "clip-seeds", option, &props, None, 4) == all, "option {option}: 4 workers");
        }
    }
}

#[test]
fn a_time_between_frames_that_cannot_be_drawn_shows_the_whole_frame() {
    let stage = Stage::new();
    let none = serde_json::json!({});
    for (id, options) in [("lookup", &[false, true][..]), ("pictures", &[true][..])] {
        let still = stage.render("blur_edges.tsx", id, |_| {}).expect("renders");
        for &option in options {
            let all = blurred(&stage, id, option, &none, None, 1);
            assert!(all.as_ref() == Ok(&still), "{id}, option {option}: {:?}", all.err());
        }
    }
}

#[test]
fn a_whole_frame_that_cannot_be_drawn_still_fails_under_motion_blur() {
    let stage = Stage::new();
    for option in [false, true] {
        let error = blurred(&stage, "clip", option, &serde_json::json!({ "strength": 2 }), None, 1)
            .expect_err("the fade leaves 0 to 1 at a whole frame");
        assert!(error.contains("opacity must be from 0 to 1, not 2"), "option {option}: {error}");
    }
}

#[test]
fn a_model_camera_refuses_the_equirect_projection() {
    let stage = Stage::new();
    let corners = [-1.0f32, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_le_bytes).concat();
    let buffer = base64::engine::general_purpose::STANDARD.encode(corners);
    let model = serde_json::json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [{"name": "Shot", "camera": 0, "translation": [0, 0, 4]}, {"mesh": 0}],
        "cameras": [{"name": "Shot", "type": "perspective", "perspective": {"yfov": 0.7, "znear": 0.1}}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": 36}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [-1, -1, 0], "max": [1, 1, 0]}],
    });
    std::fs::write(stage.entry("shot.gltf"), model.to_string()).expect("writes the model");
    let Err(error) = stage.render("model_panorama.tsx", "panorama", |_| {}) else {
        panic!("the projection of a model camera is ignored")
    };
    assert!(error.contains("camera: projection does not work with a camera from a model file"), "{error}");
}

#[test]
fn a_path_traced_scene_takes_a_nested_shader_scene_from_the_gpu() {
    let stage = Stage::new();
    let error =
        stage.render("path.tsx", "nested", |job| job.allow_slow_cpu = true).expect_err("the CPU cannot run WGSL");
    assert!(error.contains("shader material requires the GPU renderer (--renderer gpu)"), "{error}");
    if !have_gpu() {
        return;
    }
    let draw = |workers, span: Option<&str>| {
        let frames = stage.render("path.tsx", "nested", |job| {
            job.renderer = Renderer::Gpu;
            job.concurrency = Some(workers);
            job.frames = span.map(|span| span.parse().expect("a span"));
        });
        frames.expect("renders")
    };
    let all = draw(1, None);
    let ([left, _, blue], [right, ..]) = (pixel(&all[0], 8, 24), pixel(&all[0], 56, 24));
    assert!(blue == 255 && left.abs_diff(160) < 4 && right.abs_diff(210) < 4, "the ramp shows: {left} to {right}");
    assert!(all[0] != all[2], "the plane moves");
    assert!(all == draw(4, None), "the worker count changes nothing");
    assert!(all[2] == draw(1, Some("2..2"))[0], "a frame alone is the frame in the range");
}

#[test]
fn path_mode_names_the_component_it_cannot_draw() {
    let stage = Stage::new();
    let undrawn = [
        "Edges3D",
        "Emitter3D",
        "GridHelper3D",
        "AxesHelper3D",
        "LensFlare3D",
        "Line3D",
        "LineSegments3D",
        "Points3D",
        "Sprite3D",
    ];
    for name in undrawn {
        let error = stage
            .render("path.tsx", "undrawn", |job| {
                job.allow_slow_cpu = true;
                job.props = Some(serde_json::json!({ "name": name }));
            })
            .expect_err(name);
        assert!(error.contains(&format!("path mode does not draw {name}")), "{name}: {error}");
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
fn path_instances_space_evenly_and_never_flip() {
    Stage::new().render("path_tools.tsx", "paths", |_| {}).expect("renders");
}

#[test]
fn text3d_letters_sit_on_a_path() {
    let stage = Stage::new();
    let draw = |props: serde_json::Value, workers: usize, frames: Option<(u32, u32)>| {
        stage
            .render("path_text.tsx", "ring", |job| {
                job.props = Some(props);
                job.concurrency = Some(workers);
                job.frames = frames.map(|(start, end)| supermotion::FrameRange { start, end }.into());
            })
            .expect("renders")
    };
    let centre = |props: serde_json::Value| {
        let image = &draw(props, 1, None)[0];
        let red: Vec<(f64, f64)> = (0..240 * 240)
            .filter(|at| pixel(image, at % 240, at / 240)[0] > 128)
            .map(|at| ((at % 240) as f64 - 119.5, 119.5 - (at / 240) as f64))
            .collect();
        let count = red.len() as f64;
        assert!(count > 20.0, "the letter is drawn");
        let (x, y) = red.iter().fold((0.0, 0.0), |(x, y), at| (x + at.0, y + at.1));
        (x / count, y / count)
    };
    let mut radii = Vec::new();
    let angles: Vec<f64> = (0..8)
        .map(|index| {
            let (x, y) = centre(serde_json::json!({ "only": index }));
            radii.push(x.hypot(y));
            y.atan2(x).to_degrees()
        })
        .collect();
    assert!(
        radii.iter().all(|r| (88.0..96.0).contains(r)),
        "a baseline on the circle puts centres just outside: {radii:?}"
    );
    assert!(angles.windows(2).all(|pair| pair[0] - pair[1] > 4.0), "letters run clockwise: {angles:?}");
    let (x, y) = centre(serde_json::json!({ "only": 0, "offset": 0.25 }));
    let turned = y.atan2(x).to_degrees();
    assert!((angles[0] - turned - 90.0).abs() < 2.0, "a quarter offset turns a quarter: {} {turned}", angles[0]);

    let spin = serde_json::json!({ "spin": true });
    let frames = draw(spin.clone(), 1, None);
    assert!(frames[0] != frames[1], "the offset follows the frame");
    assert!(draw(spin.clone(), 4, None) == frames, "the worker count changes the pixels");
    assert!(draw(spin, 1, Some((2, 3))) == frames[2..], "a later start changes the pixels");
}

#[test]
fn use_scatter_places_copies_alike_for_any_worker_count_and_start_frame() {
    let stage = Stage::new();
    let draw = |workers, start| {
        stage
            .render("scatter.tsx", "scatter", |job| {
                job.concurrency = Some(workers);
                job.frames = start;
            })
            .expect("renders")
    };
    let frames = draw(1, None);
    let lit = |channel: usize| frames[0].1.chunks(4).filter(|pixel| pixel[channel] > 128).count();
    assert!(lit(0) > 300, "only {} floor pixels", lit(0));
    assert!(lit(1) > 40, "only {} sphere pixels", lit(1));
    assert!(lit(2) > 20, "only {} model pixels", lit(2));
    assert!(frames[0] != frames[1], "the floor turns");
    assert!(draw(4, None) == frames, "the worker count changes the pixels");
    let later = draw(1, Some(supermotion::FrameRange { start: 2, end: 2 }.into()));
    assert!(later == frames[2..], "a later start changes the pixels");
}

#[test]
fn a_limb_bends_between_its_root_and_target() {
    let stage = Stage::new();
    let draw = |workers, frames| {
        stage
            .render("limb.tsx", "limb", |job| {
                job.concurrency = Some(workers);
                job.frames = frames;
            })
            .expect("renders")
    };
    let frames = draw(1, None);
    let red = |x, y| pixel(&frames[0], x, y)[0] > 128;
    let lit = |x| (0..200).filter(|&y| red(x, y)).count();
    assert!(red(100, 153), "the elbow hangs below the line to the target");
    assert!(!red(100, 100), "a bent limb does not run straight");
    assert!(lit(45) > lit(155) && lit(155) > 0, "the hose narrows: {} {}", lit(45), lit(155));
    assert!(frames[0] != frames[1], "the hand follows the target");
    assert!(draw(4, None) == frames, "the worker count changes the pixels");
    assert!(draw(1, Some(supermotion::FrameRange { start: 2, end: 2 }.into())) == frames[2..], "a later start");
}

#[test]
fn an_image_becomes_a_grid_of_blocks_and_heights() {
    let stage = Stage::new();
    let save = |name: &str, width: u32, rows: &[[[u8; 4]; 4]]| {
        let file = std::fs::File::create(stage.entry(name)).expect("an image file");
        let mut encoder = png::Encoder::new(file, width, rows.len() as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().expect("a header").write_image_data(rows.as_flattened().as_flattened()).expect("pixels");
    };
    let [red, black, green, blue, white] =
        [[255, 0, 0, 255], [0, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]];
    let top = [red, black, green, green];
    let low = [blue, blue, white, white];
    save("quarters.png", 4, &[top, top, low, low]);
    save("clear.png", 4, &[[white, white, [255, 0, 0, 0], [0, 255, 0, 0]]]);
    let draw = |id: &str, workers, frames| {
        stage
            .render("image_grid.tsx", id, |job| {
                job.concurrency = Some(workers);
                job.frames = frames;
            })
            .expect("renders")
    };
    let blocks = draw("blocks", 1, None);
    let lead = |x, y| pixel(&blocks[0], x, y).map(|channel| channel > 60);
    assert_eq!(lead(24, 24), [true, false, false]);
    assert_eq!(lead(72, 24), [false, true, false]);
    assert_eq!(lead(24, 72), [false, false, true]);
    assert_eq!(lead(72, 72), [true, true, true]);
    assert!(draw("blocks", 4, None) == blocks, "the worker count changes the pixels");
    assert!(
        draw("blocks", 1, Some(supermotion::FrameRange { start: 2, end: 2 }.into())) == blocks[2..],
        "a later start"
    );

    let terrain = draw("terrain", 1, None);
    let lit = |x| (0..96).filter(|&y| pixel(&terrain[0], x, y)[0] > 128).count();
    assert!(
        lit(16).abs_diff(13) <= 1 && lit(80).abs_diff(37) <= 1,
        "the land follows the picture: {} {}",
        lit(16),
        lit(80)
    );
}

#[test]
fn an_image_grid_is_turned_as_img_shows_the_file() {
    use skia_safe::{AlphaType, ColorType, Data, EncodedImageFormat, ImageInfo, images};

    let stage = Stage::new();
    let colours = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]];
    let rgba: Vec<u8> =
        (0..64 * 32).flat_map(|at| colours[usize::from(at % 64 >= 32) + 2 * usize::from(at / 64 >= 16)]).collect();
    let info = ImageInfo::new((64, 32), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let source = images::raster_from_data(&info, Data::new_copy(&rgba), 64 * 4).expect("an image");
    let encoded = |format| source.encode(None, format, 100).expect("encodes").as_bytes().to_vec();
    let exif =
        |turn: u8| [b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".as_slice(), &[turn, 0, 0, 0, 0, 0, 0, 0]].concat();
    let save = |name: &str, bytes: Vec<u8>| std::fs::write(stage.entry(name), bytes).expect("an image file");

    let jpeg = encoded(EncodedImageFormat::JPEG);
    for turn in 1..=8 {
        let body = [b"Exif\0\0".as_slice(), &exif(turn)].concat();
        let length = (body.len() as u16 + 2).to_be_bytes();
        save(&format!("turn{turn}.jpg"), [&jpeg[..2], &[0xff, 0xe1], &length, &body, &jpeg[2..]].concat());
    }

    let mut png_bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_bytes, 64, 32);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("a header");
    writer.write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif(6)).expect("the orientation");
    writer.write_image_data(&rgba).expect("pixels");
    writer.finish().expect("a PNG");
    save("turn6.png", png_bytes);

    let webp = encoded(EncodedImageFormat::WEBP);
    let chunk = |kind: &[u8], body: &[u8]| [kind, &(body.len() as u32).to_le_bytes(), body].concat();
    let body = [
        b"WEBP".as_slice(),
        &chunk(b"VP8X", &[8, 0, 0, 0, 63, 0, 0, 31, 0, 0]),
        &webp[12..],
        &chunk(b"EXIF", &exif(6)),
    ]
    .concat();
    save("turn6.webp", chunk(b"RIFF", &body));

    let frames = stage.render("image_turn.tsx", "turned", |_| {}).expect("renders");
    let files = ["1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg", "6.jpg", "7.jpg", "8.jpg", "6.png", "6.webp"];
    for (row, file) in files.iter().enumerate() {
        let cells = |left: usize| {
            [(16, 16), (48, 16), (16, 48), (48, 48)]
                .map(|(x, y)| pixel(&frames[0], left + x, row * 64 + y).map(|channel| channel > 128))
        };
        assert_eq!(cells(64), cells(0), "turn{file}: the grid and <Img> disagree");
    }
}

#[test]
fn a_geojson_polygon_extrudes_with_its_hole_open() {
    let stage = Stage::new();
    let frames = stage.render("city.tsx", "city", |_| {}).expect("renders");
    let red = |x, y| pixel(&frames[0], x, y)[0] > 128;
    assert!(!red(100, 100), "the hole is filled");
    assert!(red(100, 45) && red(100, 155), "the block is missing");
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

fn arm_model() -> serde_json::Value {
    let corners: [[f32; 3]; 4] = [[-0.1, 0.1, 0.0], [0.1, 0.1, 0.0], [0.1, -0.1, 0.0], [-0.1, -0.1, 0.0]];
    let mut bytes: Vec<u8> = corners.iter().flatten().flat_map(|value| value.to_le_bytes()).collect();
    bytes.extend([0, 0, 2, 0, 1, 0, 0, 0, 3, 0, 2, 0].iter().map(|&byte| byte as u8));
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    serde_json::json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "Shoulder", "children": [1]},
            {"name": "Elbow", "translation": [1, 0, 0], "children": [2]},
            {"name": "Hand", "translation": [1, 0, 0], "mesh": 0},
        ],
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0}, "doubleSided": true}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len()}],
        "bufferViews": [{"buffer": 0, "byteLength": 48}, {"buffer": 0, "byteOffset": 48, "byteLength": 12}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [-0.1, -0.1, 0], "max": [0.1, 0.1, 0]},
            {"bufferView": 1, "componentType": 5123, "count": 6, "type": "SCALAR"},
        ],
    })
}

#[test]
fn a_box_in_a_hand_follows_its_reach_and_a_hidden_hand_is_not_drawn() {
    let stage = Stage::new();
    std::fs::write(stage.entry("arm.gltf"), arm_model().to_string()).expect("writes the model");
    let draw = |mode: &str, workers: usize| {
        stage.render("attach.tsx", "held", |job| {
            job.props = Some(serde_json::json!({ "mode": mode }));
            job.concurrency = Some(workers);
        })
    };
    let bare = draw("bare", 1).expect("renders");
    let held = draw("held", 1).expect("renders");
    let posed = draw("posed", 1).expect("renders");
    let hidden = draw("hidden", 1).expect("renders");
    for (frame, y) in [38, 58, 79, 99].into_iter().enumerate() {
        let lit = |images: &[Image], x: usize| pixel(&images[frame], x, y)[0] > 60;
        assert!(lit(&bare, 160) && !lit(&bare, 175), "frame {frame}: the hand alone is small");
        assert!(lit(&held, 175) && lit(&held, 145), "frame {frame}: the box is around the hand");
        assert!(lit(&posed, 175) && lit(&posed, 145), "frame {frame}: useModelPose finds the same place");
        assert!(!lit(&hidden, 160), "frame {frame}: the hidden hand is not drawn");
    }
    for (mode, single) in [("held", held), ("posed", posed)] {
        assert!(draw(mode, 4).expect("renders") == single, "{mode}: the worker count changes the pixels");
    }
    for (mode, message) in
        [("outside", "Group3D: node needs a <Mesh src> around it"), ("shape", "Mesh: children need a model file (src)")]
    {
        let Err(error) = draw(mode, 1) else { panic!("{mode} fails the render") };
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn reach_and_look_at_pose_a_model_towards_a_point() {
    let stage = Stage::new();
    let model = arm_model();
    std::fs::write(stage.entry("arm.gltf"), model.to_string()).expect("writes the model");
    let mut tail = model.clone();
    tail["nodes"] = serde_json::json!([
        {"name": "Base", "children": [1]},
        {"name": "Mid", "translation": [0.7, 0, 0], "children": [2]},
        {"name": "Low", "translation": [0.7, 0, 0], "children": [3]},
        {"name": "Tip", "translation": [0.6, 0, 0], "mesh": 0},
    ]);
    std::fs::write(stage.entry("tail.gltf"), tail.to_string()).expect("writes the model");
    let draw = |mode: &str, workers: usize, frames: Option<(u32, u32)>| {
        stage.render("reach.tsx", "arm", |job| {
            job.props = Some(serde_json::json!({ "mode": mode }));
            job.concurrency = Some(workers);
            job.frames = frames.map(|(start, end)| supermotion::FrameRange { start, end }.into());
        })
    };
    let lit = |mode: &str, x: usize, y: usize| {
        let images = draw(mode, 1, None).expect("renders");
        pixel(&images[0], x, y)[0] > 60
    };
    let (rest, raised, middle) = ((240, 120), (160, 38), (160, 120));
    assert!(lit("none", rest.0, rest.1), "the hand rests to the right");
    assert!(lit("reach", raised.0, raised.1) && !lit("reach", rest.0, rest.1), "the hand lands on the target");
    assert!(
        draw("zero", 1, None).expect("renders") == draw("none", 1, None).expect("renders"),
        "weight 0 changes nothing"
    );
    assert!(lit("floor", middle.0, middle.1), "the floor lifts the target");
    assert!(lit("look", 194, 120) && !lit("look", rest.0, rest.1), "the elbow turns its front to the point");
    let moving = draw("move", 1, None).expect("renders");
    assert!(draw("move", 4, None).expect("renders") == moving, "the worker count changes the pixels");
    assert!(draw("move", 1, Some((2, 3))).expect("renders") == moving[2..], "a later start changes the pixels");
    let curled = draw("chain", 1, None).expect("renders");
    assert!(lit("tail", rest.0, rest.1), "the tail rests to the right");
    assert!(pixel(&curled[2], 12, 54)[0] > 60, "the tip of a three bone chain lands on the target");
    assert!(draw("chain", 4, None).expect("renders") == curled, "the worker count changes the pixels");
    assert!(draw("chain", 1, Some((2, 3))).expect("renders") == curled[2..], "a later start changes the pixels");
    let Err(error) = draw("bad", 1, None) else { panic!("an unknown node fails the render") };
    assert!(error.contains("Mesh: model reach: the model has no node \"Paw\""), "{error}");
    let Err(rig) = draw("rig", 1, None) else { panic!("the fixture reports the rig") };
    assert!(rig.contains("Shoulder<null@0,0,0 Elbow<Shoulder@1,0,0 Hand<Elbow@2,0,0"), "{rig}");
}

#[test]
fn a_subdivided_box_is_rounded_the_same_on_any_worker_count() {
    let stage = Stage::new();
    let draw = |levels: u32, workers: usize, frames: Option<(u32, u32)>| {
        stage
            .render("subdivide.tsx", "block", |job| {
                job.props = Some(serde_json::json!({ "levels": levels }));
                job.concurrency = Some(workers);
                job.frames = frames.map(|(start, end)| FrameRange { start, end }.into());
            })
            .expect("renders")
    };
    let smooth = draw(3, 1, None);
    let (corner, middle) = ((60, 20), (160, 120));
    assert!(pixel(&draw(0, 1, None)[0], corner.0, corner.1)[0] > 60, "the box fills its corner");
    assert!(pixel(&smooth[0], corner.0, corner.1)[0] < 60, "the corner is rounded away");
    assert!(pixel(&smooth[0], middle.0, middle.1)[0] > 60, "the middle stays");
    assert!(draw(3, 4, None) == smooth, "the worker count changes the pixels");
    assert!(draw(3, 1, Some((2, 3))) == smooth[2..], "a later start changes the pixels");
}

#[test]
fn conditional_children_inside_group3d_appear_when_condition_turns_on() {
    const HALF: usize = 80;
    let stage = Stage::new();
    let draw = |workers: usize| {
        stage
            .render("group.tsx", "group-on", |job| {
                job.every = 10;
                job.concurrency = Some(workers);
            })
            .expect("renders")
    };
    let frames = draw(1);
    assert_eq!(frames.len(), 2);
    assert_eq!(red_pixels(&frames[0], 0, HALF), 0, "frame 0: bare side has no box");
    assert_eq!(red_pixels(&frames[0], HALF, HALF), 0, "frame 0: Group3D side has no box");
    assert!(red_pixels(&frames[1], 0, HALF) > 100, "frame 10: bare side shows the red box");
    assert!(red_pixels(&frames[1], HALF, HALF) > 100, "frame 10: Group3D side shows the red box");
    assert!(draw(4) == frames, "the worker count changes the pixels");
}

#[test]
fn conditional_children_inside_group3d_unmount_when_condition_turns_off() {
    const HALF: usize = 80;
    let stage = Stage::new();
    let draw = |workers: usize| {
        stage
            .render("group.tsx", "group-off", |job| {
                job.every = 10;
                job.concurrency = Some(workers);
            })
            .expect("renders")
    };
    let frames = draw(1);
    assert_eq!(frames.len(), 2);
    assert!(red_pixels(&frames[0], 0, HALF) > 100, "frame 0: bare side shows the red box");
    assert!(red_pixels(&frames[0], HALF, HALF) > 100, "frame 0: Group3D side shows the red box");
    assert_eq!(red_pixels(&frames[1], 0, HALF), 0, "frame 10: bare side unmounted the box");
    assert_eq!(red_pixels(&frames[1], HALF, HALF), 0, "frame 10: Group3D side unmounted the box");
    assert!(draw(4) == frames, "the worker count changes the pixels");
}

#[test]
fn conditional_children_inside_mesh_src_update_across_frames() {
    const HALF: usize = 80;
    let stage = Stage::new();
    std::fs::write(stage.entry("arm.gltf"), arm_model().to_string()).expect("writes the model");
    let draw = |workers: usize| {
        stage
            .render("group.tsx", "model-condition", |job| {
                job.every = 10;
                job.concurrency = Some(workers);
            })
            .expect("renders")
    };
    let frames = draw(1);
    assert_eq!(frames.len(), 2);
    assert_eq!(red_pixels(&frames[0], 0, HALF), 0, "frame 0: turning-on child is not mounted yet");
    assert!(red_pixels(&frames[0], HALF, HALF) > 100, "frame 0: turning-off child is visible");
    assert!(red_pixels(&frames[1], 0, HALF) > 100, "frame 10: turning-on child appeared");
    assert_eq!(red_pixels(&frames[1], HALF, HALF), 0, "frame 10: turning-off child unmounted");
    assert!(draw(4) == frames, "the worker count changes the pixels");
}

#[test]
fn conditional_children_inside_nested_group3d_and_mixed_siblings_update_across_frames() {
    const QUARTER: usize = 40;
    let stage = Stage::new();
    let draw = |workers: usize| {
        stage
            .render("group.tsx", "nested-mixed", |job| {
                job.every = 10;
                job.concurrency = Some(workers);
            })
            .expect("renders")
    };
    let frames = draw(1);
    assert_eq!(frames.len(), 2);
    assert!(red_pixels(&frames[0], 0, QUARTER) > 100, "frame 0: static sibling is visible");
    assert_eq!(red_pixels(&frames[0], QUARTER, QUARTER), 0, "frame 0: conditional mixed sibling is absent");
    assert_eq!(red_pixels(&frames[0], QUARTER * 2, QUARTER), 0, "frame 0: nested Group3D conditional child is absent");
    assert!(red_pixels(&frames[0], QUARTER * 3, QUARTER) > 100, "frame 0: nested Group3D thunk child is visible");
    assert!(red_pixels(&frames[1], 0, QUARTER) > 100, "frame 10: static sibling stays mounted");
    assert!(red_pixels(&frames[1], QUARTER, QUARTER) > 100, "frame 10: conditional mixed sibling appeared");
    assert!(red_pixels(&frames[1], QUARTER * 2, QUARTER) > 100, "frame 10: nested Group3D conditional child appeared");
    assert_eq!(red_pixels(&frames[1], QUARTER * 3, QUARTER), 0, "frame 10: nested Group3D thunk child unmounted");
    assert!(draw(4) == frames, "the worker count changes the pixels");
}
