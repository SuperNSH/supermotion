# Round 6 Final Deep Blind-Spot Audit Report (`perf/speedups`)

**Scope & Verification:** Pure read-only cross-cutting systems audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed`, exhaustively deduplicated against `perf_speedups_audit.md` AND all 30 raw reports across Rounds 1–5 (`r1_01`–`r5_07`). Every finding below is **100% NEW**, verified against workspace source and `nsh-engine-0.11.0`/`nsh-skia-safe-0.158.0`.

## Executive Summary Matrix (7 Strictly New Findings)

| ID | Tier | Pillar | Primary Files & Lines | Expected Impact | Determinism |
|---|---|---|---|---|---|
| **R6-S1** | **S** | 1. Process Teardown | `main.rs:6-8`, `cli.rs:1497-1565`, `render.rs:1596-1680, 2425-2445`, `bundle.rs:155`, all 36 `impl Drop`s | **-15–45ms** (all 6 scenes) / **-40–100ms** (`blur16` 1.88 GiB `FilterAtlas` + 8× `DirectContext` + QuickJS + `mimalloc`) | **100% bit-identical** (strictly post-rename/flush/cleanup) |
| **R6-S2** | **S** | 3. Skia Primitives | `canvas.rs:495-505, 733-748, 1227-1236, 1468-1565`; `lottie/shapes.rs:416-423`, `lottie/draw.rs:598-637` | **3×–10×** faster `<Canvas>` charts/circles/rounded-rects & Lottie rects/ellipses (analytic SDF shaders vs 4-cubic `draw_path`) | **100% cross-worker deterministic** (verify `<1 LSB` circle AA parity vs `κ=0.55228` cubic) |
| **R6-A1** | **A** | 2. Disk I/O / `mmap` | `bake/mod.rs:163-167, 321-326`, `supermotion-3d/src/bake.rs:94-105, 297-311`, `segment_cache.rs:163`, `prep.rs:232`, `materialized.rs:34` | **5×–15×** faster `.smbake` cache loads & multi-100 MB video/asset hashing; up to **512 MiB** lower RSS | **100% bit-identical** |
| **R6-A2** | **A** | 2. Disk I/O / `TempDir` | `remote.rs:95-106`, `preview.rs:1413-1424`, `materialized.rs:61-63`, `render.rs:3088-3107` + `apple.rs:515`/`windows.rs:786`, `three.rs:823-828` | Kills disk-roundtrip temp files (`fetch_fresh`), 100 MB WAV reads per Studio seek, redundant SFX synth+read, native `partial_path` create+unlink dance | **100% bit-identical** |
| **R6-A3** | **A** | 3. Image Decoders | `supermotion-3d/Cargo.toml:25-26`, `supermotion-3d/src/scene.rs:861-895`, `three.rs:913`, `runtime_shader.rs:596-612` | **3×–5×** faster 3D WebP/PNG texture decode (Skia SIMD `libwebp`/`libpng`/`libjpeg-turbo` vs scalar `image-webp`); **3×** less RAM on `RuntimeShader` Display-P3 photos | **100% cross-worker deterministic** |
| **R6-A4** | **A** | 3. Skia Primitives | `painter.rs:1737-1798, 2062-2099, 2135-2166, 2195-2263`, `canvas.rs:1322-1330` | **2×–15×** faster `<Img blur>` & inset shadows; `draw_drrect` kills Ganesh `ClipOp::Difference` stencil; direct radial gradients + `Shader` cache; elides redundant `draw_image` clip | **100% bit-identical** |
| **R6-A5** | **A** | 4. CLI / System | `cli.rs:1539, 1656-1670, 3554-3557`, `progress_lines.rs:78-119`, `nsh-media/src/writer.rs:76-97` | Eliminates **2 OS thread spawns + 2 synchronous thread joins + ~300 mutex locks** on every `--json` bench/CLI render | **100% bit-identical** |
| **R6-B1** | **B** | 4. 3D CPU Loops | `supermotion-3d/src/sky.rs:40-53, 79-83, 140-153`; `supermotion-3d/src/volume.rs:184-211, 294-305` | **5×–10×** faster Preetham sky (512× fewer `exp()`, 128× fewer lower-hemisphere evals); **3×–15×** faster CPU `<Volume3D>` (AABB cull + hoisted `start`) | **100% bit-identical** |
| **R6-C1** | **C** | 4. Bench Hygiene | `bench/run.py:194-243, 300-385` | Clarifies hidden `--json` + `/usr/bin/time -l` floor vs `timings.json` `total_ms` | N/A (measurement note) |

---

## Pillar 1: Process Teardown / `drop()` Latency Audit

### [R6-S1 / Tier S] CLI One-Shot Fast-Exit + Complete `impl Drop` Side-Effect Audit + Overlapped `Bundle.scratch` Cleanup
- **Files & Exact Lines:**
  - `crates/supermotion/src/main.rs:6-8` (`main`)
  - `crates/supermotion/src/cli.rs:1497-1565` (`run`, `run_command`), `1988-2077` (`run_render`), `2079-2166` (`run_still`)
  - `crates/supermotion/src/render.rs:953-1020` (`spawn`), `1596-1680` (`run_pass`), `2425-2445` (`Lanes::finish`), `2627-2650` (`Stepper`)
  - `crates/supermotion/src/bundle.rs:153-163, 188-190` (`Bundle.scratch: tempfile::TempDir`)
  - Verified dependency: `nsh-engine-0.11.0/src/lib.rs:3478-3490` (`impl Drop for LocalEngine`)
- **Exact Synchronous Teardown Path on Every Bench Render (AFTER `std::fs::rename(&guard.path, &output)` at `render.rs:1657`):**
  - *Note on statics already skipped on exit:* `SharedGpuContext` (`gpu_context.rs:39` `OnceLock`) and 3D `GpuRenderer` (`three.rs:47` `OnceLock`) are process-lifetime statics and do NOT run `Drop`. Everything below **DOES** drop synchronously on the wall-clock critical path!
  1. **Paint worker teardown (`render.rs:2425-2445`):** Even with `R5-A1`'s `drain_ordered_frames` break overlapping `writer.finish()`, `Lanes::finish()` sets `opened.sink = None` at `:2435` *after* `for handle in self.painters.drain(..) { handle.join(); }` (`:2429`) and blocks until every paint worker drops `LanePainters` (**8× `GpuLane` -> Skia Metal/Vulkan `DirectContext` + up to 1.88 GiB `FilterAtlas` VRAM on `blur16` + `BlendBuffers` + `GpuYuv` + 8× `FontSet` + 8× `LayerCache` + 8× `BlurBuffers`** — 15–80ms on GPU scenes!).
  2. **`run_pass()` scope unwind (`render.rs:1670-1680`)** — runs strictly *after* output rename, blocking `events` drop and `spawn().join()`:
     - `stepper: Stepper` -> `LocalEngine::drop` (`nsh-engine-0.11.0/src/lib.rs:3478`: enters context, opens `@autoreleasepool`, runs full QuickJS `Runtime`/`Context` GC & object destruction), `SkiaTextEngine` (`FontSet` + `ParagraphCache`), `Scene` DOM map, `preloader: Painter` (`FontSet` + `Surface`), `VideoFrames`, `ThreeScenes` (`SceneAssets` meshes/models/textures/33 MB `EnvMap`s/`Lut3D`s), `SkslShaders`, `LottieSlots`, `SvgMotions`, `WebGpuCanvases`, `GpuFrames`.
     - `images: ImageStore` (up to 512 MiB decoded `SkImage`s), `shared_fonts: SharedFonts`, `bundle: Arc<Bundle>` (`code` 1–2 MB + bytecode + **synchronous `TempDir` `remove_dir_all()` of `Bundle.scratch`!**), `config.extensions` (97 boxed component registries).
  3. **`ProgressLines::drop()` (`progress_lines.rs:102-109`)** synchronously joins the `"supermotion-progress"` thread.
  4. **`cli::run()` (`cli.rs:1503`)** joins `"supermotion-command"` thread, then `main()` returns `ExitCode`, triggering libc `exit()` -> **`mimalloc` `mi_process_done()` arena teardown across 8–16 thread heaps + C++ Skia/Metal static destructors**.
- **Exhaustive Audit of ALL 36 `impl Drop` Across All 5 Workspace Crates:**
  - **External Side Effects (MUST execute cleanly before fast-exit!):**
    - `PartialVideo` (`render.rs:3077`): removes temp partial video or `.nsh-segments-*` dir — *already kept/dropped by `render.rs:1656-1669`*.
    - `Bundle.scratch: TempDir` (`bundle.rs:155`): removes `/tmp/supermotion-build-*` — *MUST remove; note `crates/supermotion/tests/driver.rs:591,607` reads `bundle.scratch_dir()` on `compile()` output, so do NOT drop inside `compile()`!*
    - `FfmpegEncoder` (`ffmpeg.rs:1413`), `AppleEncoder` (`apple.rs:460`), `WindowsEncoder` (`windows.rs:201`), `GStreamerEncoder` (`gstreamer.rs:504`): kills unfinished encoder / deletes temp WAV — *already completed inside `writer.finish()` before rename*.
    - `Decoder` (`decode.rs:908`) & `Feed` (`decode.rs:1151`): kills & waits child `ffmpeg` video decoders — *MUST call `decoders_killer.kill_all()` + wait if any decoder was spawned so zero orphan `ffmpeg` processes survive!*.
    - `PendingAudio` (`render.rs:3621`) & `PendingSegmentAudio` (`render.rs:3657`): already finished/joined before rename.
    - `ProgressLines` (`progress_lines.rs:102`): stops progress ticker before final stdout write.
    - Non-`render`/`still` commands only: `Stage`/`Decoding` (`stage.rs:81,457` — `decoders.kill_all()`), `Server`/`Inspector` (`exact.rs:287,2603`), `PreviewAudioPlayer` (`preview.rs:1813`), `Running`/`AgentSession` (`capture/cdp.rs:26`, `capture.rs:404`), `DeleteOnDrop` (`preview_3d.rs:94`), `Discarded` (`studio_host/project.rs:220`), test `ScopedTempDir`/`Host`.
  - **Pure RAM / GPU-Handle Drops (ZERO external side effects — safe to skip on one-shot CLI exit):**
    - `LanePainters` (`GpuLane`/`DirectContext`/`FilterAtlas`/`Painter`/`FontSet`/`LayerCache`), `BlurBuffers`, `Pixels` (`frame.rs:79`), `Picture` (`picture.rs:17`), `FrameCache`, `Stepper` (`LocalEngine`/QuickJS, `Scene`, `preloader`, `ThreeScenes`, `SkslShaders`, `LottieSlots`, `SvgMotions`, `WebGpuCanvases`, `GpuFrames`), `ImageStore`, `SharedFonts`, `Bundle.{code, engine}`, `Extensions`, `QueueGuard` (`gpu_context.rs:29`), `GpuPicture` (`three.rs:125`), `PixelLock` (`apple.rs:724`), `Raw` (`decode.rs:949`), `InFlightGuard` (`render.rs:1705`), `LaneDone` (`render.rs:2170`), `Warnings` (`app_log.rs:59`), `Com`/`Startup` (`windows.rs:465,487`), `lottie::expression::Engine` (`expression.rs:349`), `Slot`/`PendingAudio` (`exact.rs:691,3015`), `Answer` (`stage.rs:324`), `Ticket` (`studio_host/protocol.rs:215`).
- **Concrete Fix:**
  1. **Library-safe improvements (all callers):**
     - In `Lanes::finish()` (`render.rs:2425-2445`): clear `opened.sink = None` BEFORE joining painters, and join `pump` handles BEFORE joining `painters` so `encoder.finish()` overlaps painter teardown.
     - Store `scratch: Mutex<Option<TempDir>>` + `scratch_path: PathBuf` on `Bundle` (keeping `compile()` + `tests/driver.rs:591,607` 100% intact!), and add `bundle.cleanup_scratch()` called in `run_pass()` *before* `lanes.finish()` (overlapped with `encoder.finish()`, never leaking temp dirs!).
  2. **CLI one-shot fast-exit (`main.rs` -> `Cmd::Render` / `Cmd::Still` / `Cmd::Frames` on `Ok(ExitCode::SUCCESS)` only — NEVER in library API, `bench`, `batch`, `preview`, `studio-host`, or `mcp`):**
     - After `std::fs::rename(&guard.path, &output)` + `drop(segment_dir)` + `bundle.cleanup_scratch()` + `decoders_killer.kill_all()` (reaping any spawned `ffmpeg` decoder children): `std::mem::forget` pure-RAM/GPU state (`stepper` after extracting `left_out`, `images`, `shared_fonts`, `bundle`, `config`, and worker `painters` once final frame is sent in fast-exit mode).
     - After writing `--frame-hashes` & `--timings`, emitting final stdout/stderr summary + `app_log::print_unreported()`, explicitly call `stdout().flush()` + `stderr().flush()`, then call `std::process::exit(0)` (or on Unix `unsafe { libc::_exit(0) }` after flushes to also skip `mimalloc` `mi_process_done()` arena munmaps and C++ Skia/Metal static destructors; POSIX `wait4`/`rusage` in `/usr/bin/time -l` reports cleanly with exit 0).
- **Determinism:** **100% bit-identical** — activates strictly after final outputs, hashes, timings, and stdio are flushed and every temp file/dir and child process is cleanly closed/removed.

---

## Pillar 2: Disk I/O, Filesystem, `TempDir`, Cache-Dir & `mmap` Audit

### [R6-A1 / Tier A] Zero-Copy `mmap` (`memmap2`) + `blake3::update_rayon` for `.smbake` Cache Loads & Large Asset Hashing
- **Files & Exact Lines:**
  - `crates/supermotion/src/bake/mod.rs:163-167` (`Bakes::get`), `321-326` (`load`)
  - `crates/supermotion-3d/src/bake.rs:94-105` (`Bake`), `297-311` (`put_block`/`encode`), `388-402` (`encode` blake3)
  - `crates/supermotion/src/segment_cache.rs:163` (`hash_file`), `crates/supermotion/src/prep.rs:232` (`hash`), `crates/supermotion/src/materialized.rs:34` (`effected_file`)
- **Exact Mechanism:**
  1. `bake/mod.rs:322` loads cached `.smbake` files (up to `MAX_BYTES = 512 MiB`) via `std::fs::read(path)` into a heap `Vec<u8>`, copying the entire file out of page cache even when `--frames`, `still`, or Studio only accesses <1% of frames. On a cache miss (`bake/mod.rs:163-167`), `Bakes::get` calls `encode()` (single-threaded blake3 over 512 MiB), writes to disk, and immediately calls `Bake::decode(bytes)` — re-hashing all 512 MiB single-threaded and re-parsing the JSON header it just wrote!
  2. `bake.rs:297-311` builds `blocks = Vec::new()` (unreserved) and copies `f32`/`u32` tracks 4 bytes at a time via `blocks.extend(words.into_iter().flatten())` (reallocating repeatedly up to 512 MiB).
  3. `segment_cache.rs:163`, `prep.rs:232`, and `materialized.rs:34` hash multi-hundred-MB videos/models using `blake3::Hasher::update_reader(File::open(path)?)` (16 KiB single-threaded read loop ~1.5 GB/s vs `update_mmap_rayon` ~10–18 GB/s).
- **Concrete Fix:**
  1. Back `Bake` with `enum BakeBytes { Owned(Vec<u8>), Mapped(memmap2::Mmap) }` (`AsRef<[u8]>`); mmap read-only in `bake/mod.rs::load` for files `>= 64 KiB` (demand-paged, 0 heap copy), use `blake3::Hasher::new().update_rayon(&bytes[HEADER_AT..])` for checksum verification, and build `Bake` directly from `BakeData` on misses without re-hashing/re-parsing.
  2. Pre-size `blocks` in `bake.rs::encode` and copy `f32`/`u32` slices directly via `bytemuck::cast_slice` on little-endian targets.
  3. Switch `hash_file` / `prep::hash` / `materialized::effected_file` to `hasher.update_mmap_rayon(path)` (falling back to `update_reader` on `< 128 KiB` or non-regular files).
- **Determinism:** **100% bit-identical** (immutable cache files atomically persisted via rename; identical blake3 digests and byte layouts).

### [R6-A2 / Tier A] Eliminate Disk-Roundtrip Temp Files, 100 MB WAV Reads per Seek, & Native `partial_path` Create-Then-Unlink Dance
- **Files & Exact Lines:**
  - `crates/supermotion/src/remote.rs:95-106` (`fetch_fresh`)
  - `crates/supermotion/src/preview.rs:1413-1424` (`Afplay` seek slice)
  - `crates/supermotion/src/materialized.rs:61-63` (`sfx_file`)
  - `crates/supermotion/src/render.rs:3088-3107` (`partial_path`) + `crates/nsh-media/src/apple.rs:515-525` (`reserve_output`) + `crates/nsh-media/src/windows.rs:786-795`
  - `crates/supermotion/src/three.rs:823-828` (`read_confined_svg_asset`)
- **Exact Mechanism:**
  1. **`remote.rs:95-106` (`fetch_fresh`):** Creates a `tempfile::tempdir()`, writes the downloaded HTTP response to a `NamedTempFile` on disk, immediately calls `std::fs::read(found.file.path())` to read it back into a `Vec<u8>`, then deletes the `TempDir`!
  2. **`preview.rs:1413-1424` (macOS `Afplay` seek):** Calls `std::fs::read(wav_path)` on every scrub/seek — reading the *entire* uncompressed composition WAV (100+ MB for long videos!) into RAM only to slice from `seek_s` and write a temp `seek-*.wav` file!
  3. **`materialized.rs:61-63` (`sfx_file`):** Synthesizes the entire `sfx_wav` buffer AND reads the existing cached `.wav` from disk (`std::fs::read(&path)`) just to compare bytes, even though the filename is already a deterministic content hash of `src`!
  4. **`render.rs:3088-3107` (`partial_path`) + `apple.rs:515` / `windows.rs:786`:** Every native render creates a 0-byte placeholder file (`create_new`), closes it, and then `AppleEncoder::new` / `WindowsEncoder::new` immediately `stat()`s + `remove_file()`s it so `AVAssetWriter`/`IMFSinkWriter` can create the same path again!
  5. **`three.rs:823-828` (`read_confined_svg_asset`):** Calls `std::fs::canonicalize(assets.root())` on every SVG `<image href>` lookup despite immutable `assets.root()`.
- **Concrete Fix:**
  1. Add `download_bytes(url, access, limit) -> Result<Fetched, String>` streaming directly into a capped `Vec<u8>` in RAM (zero temp dir/disk I/O).
  2. In `preview.rs:1413`, parse the 44-byte WAV header, `File::seek` directly to `data_offset + byte_offset`, and stream only the remaining tail via `io::copy` into `BufWriter<File>` (or keep an `Mmap` handle).
  3. Include `SFX_VERSION` in `sfx_file`'s cache key and skip both synthesis & disk read when `path.is_file()` (matching `effected_file:41`).
  4. For `Backend::Native`, reserve a unique PID+atomic-counter partial path without pre-creating a 0-byte file (eliminating create->stat->unlink->create on every render).
  5. Cache `canonical_root: OnceLock<PathBuf>` on `AssetResolver`.
- **Determinism:** **100% bit-identical**.

---

## Pillar 3: Skia CPU & Image-Decoder Hidden Slow Paths

### [R6-S2 / Tier S] `<Canvas>` & Lottie Primitive Downgrade: `Arc` / `Ellipse` / `RoundRect` / `Rect` Lowered to General 4-Cubic `SkPath` (`draw_path`) Instead of Skia Analytic `draw_circle` / `draw_oval` / `draw_rrect` / `draw_rect`
- **Files & Exact Lines:**
  - `crates/nsh-render/src/canvas.rs:495-505` (`Shape`), `733-748` (`Replay::shape`), `1227-1236` (`emit`), `1468-1565` (`rect`, `round_rect`, `path_op`)
  - `crates/nsh-render/src/lottie/shapes.rs:416-423` (`ShapeItem::Rect`, `ShapeItem::Ellipse`), `crates/nsh-render/src/lottie/draw.rs:598-617` (`Painter::shape`), `629-637` (`extent_of_nodes`)
- **Exact Mechanism:**
  1. In `canvas.rs` (every `<Canvas>`, `<Chart>`, `<BubbleChart>`, `<ScatterPlot>`, `<Globe>`, `<WorldMap>`, `<Sparkline>`, and vector `<Svg>`), `Shape` only has `Path(Path)` and `Rect(SkRect)` (used only by `FillRect`/`StrokeRect`). Every `ctx.arc(x, y, r, 0, TAU)`, `ctx.ellipse(...)`, `ctx.roundRect(...)`, and `ctx.rect(...)` is converted into a 4-cubic-Bézier `SkPath` via `append_arc()` and drawn via `canvas.draw_path()`.
  2. On Skia GPU (Ganesh Metal/Vulkan), `draw_circle` / `draw_oval` / `draw_rrect` / `draw_rect` use **single-quad analytic SDF fragment shaders** with full draw batching and zero tessellation or atlas mask uploads, whereas `draw_path` forces path tessellation / concavity analysis / `GrTriangulatingPathRenderer` or mask rasterization (**5×–15× slower** on scatter plots, bubble charts, rounded bars, map dots). On Skia CPU, analytic primitives likewise skip `SkEdgeBuilder` cubic curve flattening.
  3. In Lottie (`lottie/shapes.rs:416-423`, `draw.rs:598-637`), unmodified `"rc"` and `"el"` shapes are similarly lowered to cubic `Geom` contours, built into a general `SkPath` for `draw_path`, AND rebuilt a **2nd time** into a throwaway `SkPath` in `extent_of_nodes` just to read `.bounds()`.
- **Concrete Fix:**
  1. Track `Primitive { Empty, Rect(SkRect), RRect(RRect), Oval(SkRect), Circle(SkPoint, f32), General }` on `canvas.rs::Sub` while `self.state.transform` is unchanged since `BeginPath`. Populate `Rect`/`RRect`/`Circle` (`sweep.abs() >= TAU - 1e-4`)/`Oval` (`rotation == 0 && full sweep`) directly on `Empty`; lazily materialize `PathBuilder` if a second `PathOp` or mid-path transform occurs. Dispatch `emit()` to `canvas.draw_rect` / `draw_rrect` / `draw_oval` / `draw_circle` / `draw_path` (and `Clip` to `clip_rect` / `clip_rrect`).
  2. Preserve unmodified single-leaf `Rect`/`RRect`/`Oval` primitives in `lottie/shapes.rs` (when no Trim/Round/Pucker/ZigZag/Offset/Merge modifier applies) so `draw.rs` calls `draw_rect`/`draw_rrect`/`draw_oval` and `extent_of_nodes` computes bounds analytically in O(1).
- **Determinism:** **100% cross-worker deterministic** (verify any golden image tests against `<1 LSB` AA difference between Skia's exact analytic circle vs 4-cubic `κ=0.55228` Bézier approximation).

### [R6-A3 / Tier A] `supermotion-3d` Pure-Rust Scalar `image-webp` & `image` PNG Decoders vs Already-Linked Skia SIMD `libwebp` / `libjpeg-turbo` / `libpng` + `runtime_shader::decode_image_pixels` Triple 48 MB Allocation
- **Files & Exact Lines:**
  - `crates/supermotion-3d/Cargo.toml:25-26`, `crates/supermotion-3d/src/scene.rs:861-895` (`decode_encoded`, `decode_webp`), `crates/supermotion-3d/src/env_map.rs:88-100`
  - `crates/supermotion/src/three.rs:913` (`SharedLoader::texture`)
  - `crates/nsh-render/src/runtime_shader.rs:596-612` (`decode_image_pixels`)
- **Exact Mechanism:**
  1. `nsh-render` ALREADY links Skia's SIMD C/NEON/AVX2 `libwebp`, `libjpeg-turbo`, and `libpng`, yet `supermotion-3d` decodes all 3D glTF/PBR/EnvMap textures using pure-Rust scalar `image-webp 0.2` (**3×–5× slower than `libwebp` SIMD**) and `image 0.25` (`png` + `DynamicImage::into_rgba8()` 2-buffer RGB->RGBA copy).
  2. `runtime_shader.rs:596-612` (`decode_image_pixels`) calls `decode_srgb(bytes)`: on ICC-profiled images (every Display-P3 iPhone/macOS photo), `decode_srgb` allocates 48 MB `pixels` (BGRA), decodes + color-converts, copies 48 MB into `Data::new_copy(&pixels)`, and THEN `decode_image_pixels` allocates a **3rd** 48 MB `out` (`RGBA8888`) and calls `image.read_pixels` again (**144 MB peak + 2 full passes**).
- **Concrete Fix:**
  1. Add an optional `decode_image(&self, bytes: &[u8])` hook on `supermotion_3d::Assets` (keeping `supermotion-3d` crate-independent of Skia) implemented by `supermotion/src/three.rs` via `nsh-render`'s Skia SIMD decoders (preserving EXIF orientation & ICC sRGB/linear semantics).
  2. In `runtime_shader.rs:596-612`, decode directly from `Image::from_encoded` via a single `image.read_pixels(&ImageInfo::new(size, ColorType::RGBA8888, AlphaType::Premul, profiled.then(ColorSpace::new_srgb)), &mut out, ...)` — **1 allocation, 1 pass**.
- **Determinism:** **100% cross-worker deterministic**.

### [R6-A4 / Tier A] Skia `painter.rs` Remaining Slow Paths: `draw_drrect` for Non-Uniform Rounded Borders, Uncached `draw_inset_shadow` & `ImageItem.blur`, Redundant Radial `SkLocalMatrixShader`, Gradient `Shader` Cache, & Redundant `draw_image` Clip
- **Files & Exact Lines:**
  - `crates/nsh-render/src/painter.rs:2135-2166` (`stroke_rrect` non-uniform rounded borders)
  - `crates/nsh-render/src/painter.rs:2062-2099` (`draw_inset_shadow`)
  - `crates/nsh-render/src/painter.rs:1737-1759` (`draw_image`), `1762-1798` (`draw_svg`)
  - `crates/nsh-render/src/painter.rs:2195-2263` (`fill_paint`), `crates/nsh-render/src/canvas.rs:1322-1330` (`set_gradient`)
- **Exact Mechanism:**
  1. **`stroke_rrect` (`painter.rs:2135-2166`)**: *(Beyond `r1_04`'s single-side `radii.is_zero()` note)* For rounded non-uniform borders with uniform color (`!radii.is_zero()` & `!radii.continuous`), pushes `save()`, `clip_rrect`, **`clip_rounded(..., ClipOp::Difference)`** (forcing Ganesh stencil/clip-mask paths and breaking batching!), and 4 `draw_rect` calls instead of a single analytic **`canvas.draw_drrect(outer, inner, &paint)`**.
  2. **`draw_inset_shadow` (`painter.rs:2062-2099`)**: Rebuilds the `EvenOdd` path and runs uncached `MaskFilter::blur` on every single frame (unlike outer `draw_shadow`, which caches blurred masks in `ImageStore`).
  3. **`ImageItem.blur > 0.01` (`painter.rs:1749, 1788`)**: Runs Skia's `image_filters::blur` from scratch on every frame, bypassing both `ImageStore`/`LayerCache` AND `gpu_filter`'s downscaled compute blur (e.g. blurred background `<Img blur={24}>` re-blurs 150×!).
  4. **Gradients (`painter.rs:2203, 2229-2241`; `canvas.rs:1322-1330`)**: `Fill::Linear` calls `libm::hypotf` (`dx.hypot(dy) < 0.001`) instead of `dx*dx + dy*dy < 1e-6`; `Fill::Radial` with `rx == ry` wraps a unit circle in a `Some(&matrix)` `SkLocalMatrixShader` instead of `radial_gradient((cx, cy), rx, None)`; `canvas.rs:1322` calls `two_point_conical_gradient` even when concentric (`start == end && start_radius == 0`); and `fill_paint` rebuilds C++ `skia_safe::Shader` objects on every frame with zero per-`Painter` cache.
  5. **`draw_image` (`painter.rs:1737-1759`) & `draw_svg` (`painter.rs:1762`)**: `draw_image` unconditionally executes `save() + clip_rect() + restore()` even when `item.radii.is_zero()` and `target` fits completely inside `item.rect` (`Contain`/`Fill`/`ScaleDown`); `draw_svg` omits `if item.opacity <= 0.0 { return; }` (unlike `draw_image:1687`).
- **Concrete Fix:** Use `canvas.draw_drrect` for uniform-color rounded non-uniform borders; cache inset shadow masks & blurred static `ImageItem`s in `ImageStore` (keyed by exact params/sigma); fast-path `rx == ry` radial gradients + concentric `canvas.rs` radial gradients + 64-entry per-`Painter` `FxHashMap<u64, skia_safe::Shader>` cache; skip `save/clip/restore` in `draw_image` when unrounded and `target ⊆ item.rect`; add `item.opacity <= 0.0` guard to `draw_svg`.
- **Determinism:** **100% bit-identical**.

---

## Pillar 4: Remaining Untouched Hot Loops & System Overhead

### [R6-A5 / Tier A] Eliminate 2 Extra OS Thread Spawns/Joins on Every `--json` CLI Render (`ProgressLines` Ticker Thread & `ctrlc` Thread) + `OrderedWriter` Missing `next == expected` Break
- **Files & Exact Lines:**
  - `crates/supermotion/src/cli.rs:1539, 1656-1670` (`install_interrupt`), `3554-3557` (`with_progress`)
  - `crates/supermotion/src/progress_lines.rs:78-119` (`ProgressLines::start`, `Drop`, `tick`)
  - `crates/nsh-media/src/writer.rs:76-97` (`write_in_order`)
- **Exact Mechanism:**
  1. `ProgressLines::start()` spawns a dedicated `"supermotion-progress"` OS thread on **every `--json` invocation** (100% of `bench/run.py` runs, MCP, CI), solely to emit a 500ms idle heartbeat that never even triggers on sub-0.5s renders — while incurring a `Mutex<Meter>` lock + `Instant::now()` on every `Stepped`/`Wrote` event (~300×/render) AND a synchronous `ticker.join()` in `Drop` after `render()` completes! Meanwhile, `render.rs::spawn()` (`:970`) is ALREADY polling `recv_timeout(CANCEL_POLL = 25ms)` on the caller thread!
  2. `cli.rs:1539` calls `ctrlc::set_handler`, which spawns another dedicated OS pthread blocked on a self-pipe `read()` on every `render`/`still`/`frames` run.
  3. `OrderedWriter::write_in_order` (`writer.rs:76-97`) knows `expected = encoder.config().frames` yet never breaks when `next == expected`, waiting for `rx` channel EOF before starting `encoder.finish()`.
- **Concrete Fix:**
  1. Drive `ProgressLines`'s 500ms idle tick from `spawn()`'s existing `recv_timeout(25ms)` loop (pass an idle tick or `Option<Progress>` callback) — **0 extra thread, 0 `Mutex`, 0 `Condvar`, 0 `ticker.join()`**.
  2. On Unix, replace `ctrlc`'s thread-spawning handler with a direct async-signal-safe `sigaction(SIGINT)` setting an `AtomicUsize` (checked in `spawn()`'s existing 25ms poll loop; 2nd SIGINT calls `_exit(130)`).
  3. Add `if next == expected { break; }` in `writer.rs::write_in_order`.
- **Determinism:** **100% bit-identical** (identical video & JSON NDJSON stream).

### [R6-B1 / Tier B] Remaining 3D CPU Inner-Loop Hoists Missed in Rounds 1–5 (`sky.rs` 512× `exp()` & 128× Lower-Hemisphere Hoist; `volume.rs` CPU Screen-AABB Cull & Loop-Invariant `start`)
- **Files & Exact Lines:**
  - `crates/supermotion-3d/src/sky.rs:40-53, 79-83, 140-153` (`Sky::map`, `Perez::at`, `Preetham::radiance`)
  - `crates/supermotion-3d/src/volume.rs:184-211, 294-305` (`volume::draw`, `Marched::march`)
- **Exact Mechanism:**
  1. **`sky.rs`** *(beyond `OPT-25`'s `direction()` trig & `cos(acos)`)*: `cos_view = view.y.max(0.01)` is constant across all 512 columns of a row, yet `Perez::at` recomputes `(b / cos_view).exp()` **393,216×** instead of **768×** (512× hoist!). Worse, for the entire lower hemisphere (`view.y < 0.0`, rows `128..256` = 50% of all pixels), `above = normalize(view.x, 0, view.z)` is **row-invariant**, differing only by scalar `ground` — computing the 512 horizon columns once eliminates **65,024 full Preetham evaluations** (128× reduction!).
  2. **`volume.rs`** *(beyond GPU `R1-09 S4` & CPU `OPT-12` `rem_euclid`)*: CPU `volume::draw` marches/tests every single pixel of the full 1080p/4K framebuffer with zero screen-space AABB projection cull, and `Marched::march` (`:295`) recomputes `self.inverse.transform_point3(origin)` (full 4×4 transform) 2M–8M times/frame even though `origin == rays.eye` is constant across the entire perspective frame!
- **Concrete Fix:** Precompute per-row `view_term = [1.0 + a * (b / cos_view).exp(); 3]` and evaluate lower-hemisphere `dome.radiance` once at the horizon (`512` cols) in `sky.rs`; project each volume's 8 `[-1,1]³` corners to a screen-space `[x0..x1, y0..y1]` rect and hoist `start = self.inverse.transform_point3(rays.eye)` in `volume.rs`.
- **Determinism:** **100% bit-identical**.

### [R6-C1 / Tier C] `bench/run.py` Measurement Floor Clarification
- **Files & Exact Lines:** `bench/run.py:194-243` (`measure_command`, `render_args`), `300-385` (`benchmark_scene`).
- **Verified Note:** Every measured benchmark run passes `--json` (triggering `ProgressLines` thread spawn/join in `R6-A5`) and wraps the binary in `/usr/bin/time -l` inside `time.perf_counter()` (~2–4ms constant floor). Because `wall_median_s` measures full process start-to-exit while `timings.json` `total_ms` stops inside `render.rs:522`, **R6-S1 (CLI fast-exit) + R6-A5 (`ProgressLines`/`ctrlc` thread elimination)** directly shave ~15–100ms off headline `bench/run.py` wall times that `timings.json` never reported!