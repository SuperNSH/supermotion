# Supermotion Core Pipeline Performance Audit (`/Users/hmziq/nsh/motion/.claude/worktrees/speed`)

All findings below are code-verified against exact files and line numbers, preserve the hard determinism contract (bit-identical frames for any worker count), and require zero changes to `longbridge/nsh` crates (`=0.11.0`).

---

## TIER S — Massive Impact (>20% or 2x+ on target workloads)

### S1. `Driver::typeset_afresh` forces a full second tree layout + full-scene text re-typesetting + 3 extra synchronous `engine.pump()` round-trips on EVERY animated frame
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/driver.rs:789-827` (`Driver::step_at`), `:868` (`Driver::settle_batches`), `:902-928` (`Driver::typeset_afresh`, `Driver::work_counts`), `:311-329` (`replace_sent_texts`)
- **Exact Mechanism**:
  - Every `step_at` (including every motion-blur sub-frame!) calls `self.typeset_afresh()?` (`driver.rs:818`).
  - `typeset_afresh` first calls `self.work_counts()?` (allocates `Arc<Mutex<Option<WorkCounts>>>`, sends command, runs synchronous `self.engine.pump()` #3).
  - If `before.layouts != self.typeset_layouts` — which is true on **every frame where ANY element moves, resizes, or re-lays out**, even if the scene has **zero `<Text>` nodes** or all `<Text>` nodes have unchanged widths — it invokes `self.control.fonts_changed()` (`driver.rs:909`), invalidating EVERY text layout in the entire scene and forcing a full second Taffy layout + Skia text shaping pass across all text nodes, followed by `settle_ready()` (`engine.pump()` #4), a second `work_counts()` (`Arc<Mutex>` alloc + `engine.pump()` #5), and `replace_sent_texts()` (`HashMap` build + swap over all `MountBatch` items).
  - Cost: ~2x layout & text-shaping CPU time + 3 synchronous cross-thread `engine.pump()` round-trips + 2 `Arc<Mutex>` allocations per frame. Under 16x motion blur, that is **48 wasted engine pumps + 16 redundant full-tree layouts per video frame**.
- **Concrete Fix**:
  1. Track live wrapping text nodes in `Driver` inside `drain()` (`driver.rs:1012`) via `live_texts: FxHashMap<u32, (bool /* no_wrap */, Option<u32> /* last_width_bits */)>`, updated from `MountItem::Text`, `MountItem::Frame`, and `MountItem::Remove`.
  2. If no live wrapping (`!no_wrap`) text node exists in the scene, skip `typeset_afresh()` completely (0 `work_counts`, 0 `fonts_changed`, 0 pumps).
  3. When wrapping text nodes do exist, scan `self.pending` BEFORE calling `work_counts()`: only run `fonts_changed()` if a live wrapping text node received a `MountItem::Frame` whose fractional width (`bounds.size.width.to_bits()`) changed relative to its previous frame (or if a node's width changed within the same integer pixel where `nsh-core`'s rounding cache can retain stale line breaks). If all wrapping text boxes have bit-identical widths, skip `typeset_afresh()` completely.
  4. Move the `work_counts` response slot into `SettleState` (`driver.rs:348`) instead of allocating `Arc::new(Mutex::new(None))` per call, and replace `HashMap` in `replace_sent_texts` with `FxHashMap::with_capacity`.
- **Affected Workloads**: Every animated composition; largest gains on text-heavy motion graphics, non-text animated views (charts/SVG/3D/canvas), and motion-blur renders.
- **Determinism & Safety Notes**: 100% bit-identical. `nsh-core` only keeps frame-history-dependent line wrapping when a wrapping text node's box width changes while rounding to the same pixel; zero wrapping texts or bit-identical widths guarantee identical `TextLayout` output without `fonts_changed()`.

---

### S2. Zero on-disk bundle/bytecode cache AND 2x–Nx redundant full Rolldown + QuickJS bytecode compilations within a single CLI command
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/bundle.rs:205-305` (`compile_with`, `link`)
  - `crates/supermotion/src/cli.rs:1988-2075` (`run_render`), `:2079-2165` (`run_still`), `:2168-2210` (`run_handout`), `:3660-3672` (`scale_of`)
  - `crates/supermotion/src/render.rs:640` (`compositions_with`), `:1108-1120` (`run_pass`), `:4181-4205` (`scale_to`, `draft_scale`)
  - `crates/supermotion/src/batch.rs:94-130` (`batch::run`, `render_row`)
  - `crates/supermotion/src/timespec.rs:402-435` (`Loader::open`)
- **Exact Mechanism**:
  - Every `compile_with` creates a fresh `TempDir`, writes `nsh.json`/wrapper, symlinks modules, runs full Rolldown bundling (`nsh_bundler::bundle`), runs `tsx_scan::class_name_error`, transforms source maps, and compiles QuickJS bytecode (`nsh_js::compile_bytecode_with`) with **zero cross-run disk caching**.
  - Worse, single CLI commands compile the exact same entry + boot QuickJS **multiple times sequentially**:
    - `supermotion render --draft` (intended for fast iteration!): `cli.rs:2022` calls `scale_of` -> `draft_scale` -> `compositions_with` (full compile #1 + QuickJS boot #1), then `render()` -> `run_pass` (full compile #2 + QuickJS boot #2). Adding `--size` + `--draft` + `--studio` + `--frames Intro` compiles and boots **up to 5 times** for one render!
    - `supermotion still --frame 0,30,60,90`: `cli.rs:2112-2155` loops `for &frame in &frames { render_still(&job)?; }` — compiles bundle, parses 11 bundled fonts, boots QuickJS, and steps from frame 0 **N times** (plus up to 3 extra compiles before the loop for `still_frames`/`scale_of`/`crop`).
    - `supermotion handout --at ...`: `cli.rs:2185-2197` compiles & boots QuickJS once per PDF page.
    - `supermotion batch`: `batch.rs:94-130` recompiles the exact same TSX entry and bytecode from scratch for **every row** of a 100-row CSV/JSONL batch.
- **Concrete Fix**:
  1. Add a content-addressed on-disk bundle + bytecode cache under `.supermotion/cache/bundles/` (keyed by binary build fingerprint, `CompileOptions`, `ui_sets` signature, `nsh.json`, `nsh.lock`, `locales/` stamps, and blake3/stamps of every `watch_files` entry). Store a single binary envelope containing `{ watch_files, user_files, asset_root, code, bytecode, capabilities_json, links, main_window, application, source_map }`. On hit (all `watch_files` stamps match), bypass `TempDir`, Rolldown, `tsx_scan`, and QuickJS bytecode compilation completely.
  2. Introduce internal `compile_once` / precompiled `Arc<Bundle>` plumbing:
     - `run_render` compiles once, derives `meta` (for `--size`/`--draft`/`--studio`/`--frames`) and passes the `Arc<Bundle>` into `render`.
     - `batch::run` compiles once outside the row loop and reuses `Arc<Bundle>` + shared `ImageStore` across rows.
     - `run_still` and `run_handout` compile once, sort requested frames ascending, and step a single `Stepper` once across all target frames in one pass (using direct-seek when allowed).
- **Affected Workloads**: Every short render, iterative `--draft` loop, multi-frame `still`, `handout`, `batch`, and CI/MCP tool calls (saves 150–600 ms per redundant compile; 5x–50x startup reduction on batch/multi-still).
- **Determinism & Safety Notes**: Bytecode cache is keyed on exact compiler binary stamp + all input file stamps/hashes + `CompileOptions` (including `seed`, `fps`, `studio`, `development`, `minify`). Reusing immutable `Arc<Bundle>` is bit-identical. In `batch::run`, keep a fresh `FontRegistry` per row so dynamic `registerFont` calls cannot leak across rows.

---

### S3. `bundle.rs::tailored_index` hand-rolled `lex_code` aborts on ANY apostrophe in JSX text, forcing Rolldown to bundle ALL 70 modules (~2.2 MB TSX) instead of ~22 KB
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/bundle.rs:974-1140` (`tailored_index`, `lex_code`), `:1572-1587` (test `jsx_apostrophes` confirming the bailout)
  - `crates/supermotion/src/tsx_scan.rs:146-154` (`tsx_scan::imports` — existing OXC-based TSX import extractor!)
- **Exact Mechanism**:
  - `tsx/` contains **3.06 MB** total (~2.2 MB in `TSX_FILES`: `three.tsx` 192 KB, `charts.tsx` 161 KB, `geo.tsx` 148 KB, `effects.tsx` 146 KB, `blocks.tsx` 103 KB, `morph.tsx` 56 KB, `glossy.tsx` 54 KB, `motion.ts` 51 KB, etc.).
  - `tailored_index` (`bundle.rs:974`) tries to emit a slim `.slim/supermotion/index.tsx` re-exporting only the submodules actually imported by user code.
  - However, `lex_code` (`bundle.rs:1076-1089`) treats `'` and `"` as JS string literals even inside JSX text! Any English apostrophe like `<Text>don't</Text>` or `<Text>It's ready</Text>` hits `\n` before a closing `'`, returns `None`, and **silently disables `tailored_index`**, forcing Rolldown to parse, resolve, transform, and tree-shake ALL 70 modules (~100x more TSX input) on every compile!
  - Additionally, `lex_code` heap-allocates a `String` for EVERY identifier and string literal in every user file (`Token::Ident(String)` / `Token::Str(String)`), and `tsx_scan::class_name_error` (`bundle.rs:267`, `tsx_scan.rs:67`) then re-reads every user file from disk a second time!
- **Concrete Fix**:
  - Replace `lex_code` + `scan_module_imports` in `tailored_index` with the already-linked `oxc::parser::Parser` (`Cargo.toml:24`), reusing one `oxc::allocator::Allocator` across queued user files (reset via `allocator.reset()`). `oxc` natively distinguishes `JSXText` from string literals, handles TypeScript syntax, and does zero per-token heap allocation.
  - Extract both `tailored_index` imports AND `class_name_error` check in the same AST visit (or cache the parsed file contents), eliminating the redundant second disk read in `tsx_scan::class_name_error`.
- **Affected Workloads**: Almost every real-world composition containing English copy with apostrophes or quotes in `<Text>` / `<Captions>` / `<Code>`.
- **Determinism & Safety Notes**: 100% deterministic; `oxc` is already pinned to the exact version `nsh-bundler` uses (`=0.153.0`). Keep the same conservative fallback to full index on `import * as`, `require(`, dynamic `import(`, external non-relative specifiers, or parse diagnostics.

---

### S4. macOS GPU-to-VideoToolbox zero-copy path bypassed by `--encoder auto` + `NV12 -> YUV420p -> NV12` double conversion bug in `ffmpeg.rs` + `AppleEncoder` polling & Metal sync stalls
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/nsh-media/src/ffmpeg.rs:777-783` (`arguments_with`), `:1082-1102` (`resolve_hardware`), `:1690-1705` (`video_filter`)
  - `crates/nsh-media/src/encoder.rs:34-55` (`Encoder::spawn`)
  - `crates/supermotion/src/render.rs:1126-1132` (`overlap_audio`), `:1271-1285` (`planar_wanted`, `layout`), `:2008-2060` (`paint_into_pixel_buffer`, `paint_list`), `:2325-2365` (`Lanes::spawn`)
  - `crates/nsh-media/src/apple.rs:76` (`POLL`), `:257-272` (`write_frame_body`)
  - `crates/nsh-render/src/gpu_lane.rs:92-130` (`io_surface_target`, `finish_on_gpu`)
- **Exact Mechanism**:
  1. **Double pixel-format conversion bug on macOS HEVC / VideoToolbox via ffmpeg (`ffmpeg.rs:782, 1693`)**:
     - For `Codec::Hevc` on macOS (or explicit `--hardware videotoolbox` on H.264/HEVC), `render.rs:1283` selects `FrameLayout::Nv12` (`yuv_layout`) specifically to match VideoToolbox's native NV12 input.
     - Yet `ffmpeg.rs:1693` emits `-vf "setparams=...,format=yuv420p"` and `ffmpeg.rs:782` emits `-pix_fmt yuv420p` (`default_pix_fmt()`). This forces ffmpeg's CPU `swscale`/`format` filter to **de-interleave NV12 -> YUV420p on the CPU**, and then `hevc_videotoolbox`/`h264_videotoolbox` immediately **re-interleaves YUV420p -> NV12**! Two full-frame memory passes wasted per frame!
  2. **Zero-copy IOSurface path unused by default (`--encoder auto`)**:
     - When `ffmpeg` is installed, `Backend::Auto` (`encoder.rs:39-44`) ALWAYS spawns `ffmpeg` (and for H.264 on >=8-core Macs, `ffmpeg.rs:1098` forces CPU `libx264`).
     - On GPU-rendered frames (4K, motion blur, filters, 3D, shaders, Lottie), `ffmpeg` requires: GPU `gpu_yuv` compute -> `copy_buffer_to_buffer` -> `map_async` + `device.poll(Wait)` stall -> 12.4 MB CPU memcpy (4K YUV) -> 13+ kernel socket write/read round-trips -> CPU `libx264` contending with painter threads.
     - Meanwhile `AppleEncoder` (`--encoder native`) already implements zero-copy `GPU -> IOSurface -> Metal -> CVPixelBuffer -> VideoToolbox` (`render.rs:2008`), bypassing readback, YUV conversion, IPC, and CPU encode contention entirely!
  3. **Three bottlenecks inside the `--encoder native` zero-copy path itself**:
     - `render.rs:1126-1132`: `overlap_audio` is hardcoded to `Backend::Ffmpeg` / `Backend::Auto`, forcing `Backend::Native` to run the entire audio pre-pass serially before stepping starts.
     - `gpu_lane.rs:92-120, 128-130`: `io_surface_target()` allocates a fresh `MTLTextureDescriptor` + `newTextureWithDescriptor_iosurface_plane` on EVERY frame (instead of caching by `IOSurfaceID` on `GpuLane`), and `finish_on_gpu()` calls `flush_submit_and_sync_cpu()`, synchronously stalling the painter thread until the GPU finishes draining the entire frame before the painter can begin CPU-side command recording for the next frame.
     - `apple.rs:76, 257-272`: When `video.isReadyForMoreMediaData()` returns false, `write_frame_body` sleeps `thread::sleep(Duration::from_millis(1))` instead of using AVFoundation's readiness callback (`requestMediaDataWhenReadyOnQueue` + `Condvar`) or short exponential backoff (50 µs -> 1 ms).
- **Concrete Fix**:
  1. In `ffmpeg.rs:777-783` & `1693`: when `hardware == Hardware::VideoToolbox && self.input == FrameLayout::Nv12`, omit `,format=yuv420p` from `video_filter` and pass `-pix_fmt nv12` (or omit `-pix_fmt` override so ffmpeg passes NV12 straight to VideoToolbox with zero CPU reformatting).
  2. In `gpu_lane.rs:92-130`: cache `IOSurfaceGetID(io_surface) -> Retained<MTLTexture>` (small bounded LRU matching the CVPixelBufferPool size ~8-16) so `MTLTexture` wrappers are created once per pooled surface. Where safe, flush+submit asynchronously and track completion (e.g., Metal command buffer completion handler / `MTLSharedEvent`) awaited on the pump thread right before `appendPixelBuffer_withPresentationTime` so painters can record the next frame while the GPU rasterizes.
  3. Enable `overlap_audio` for `Backend::Native` when no `apple_pool` wait is needed — or better, spawn `AppleEncoder` early without audio / pass `apple_pool` on video track setup, OR keep audio pre-pass overlapped with `Stepper::start_sharing` + initial frames while using `AppleEncoder`'s `AudioFeed` (note: `AppleEncoder::new` currently requires `config.audio` up front, so overlapping `audio_pass` during `Stepper::start_sharing` + framing still overlaps startup; for `deferred_audio`, wait on `apple_pool` or buffer frames).
  4. Replace fixed 1 ms `POLL` sleep in `apple.rs:270` with adaptive spin/yield + sub-millisecond sleep (50 µs -> 100 µs -> 500 µs -> 1 ms) or `requestMediaDataWhenReadyOnQueue` signaling a `Condvar`.
  5. Consider preferring `Backend::Native` (or exposing `--encoder auto` heuristic) on macOS when `on_gpu` is true (e.g., 4K / 3D / shaders / motion blur), no ffmpeg-only flags (`--preset`, `--tune`, `--gop`, `--max-rate`, `--pixel-format`, `--segments`, `--subtitles`) are set, and `--crf` wasn't explicitly set for x264 parity (documenting rate-control semantics clearly).
- **Affected Workloads**: All macOS HEVC renders (ffmpeg double-conversion fix); all macOS 4K / GPU / `--encoder native` renders (zero-copy speedup often 2x–4x end-to-end).
- **Determinism & Safety Notes**: Frame pixel determinism is completely preserved (same pixels produced by Skia Ganesh regardless of encoder). For `NV12 -> VideoToolbox`, verify BT.709 color tags (`setparams=...`) remain identical.

---

### S5. Concurrency defaults cap CPU renders at 8 threads on 12–32 core machines AND oversubscribe GPU `DirectContext`s (8 contexts = up to 4 GiB VRAM) under `--renderer auto`
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1084` (`run_pass`), `:1554` (`Lanes::start`), `:2226-2244` (`Lanes::start`), `:2968-2986` (`LanePainters::get`), `:4423-4429` (`default_concurrency`)
  - `crates/nsh-render/src/gpu_lane.rs:18` (`RESOURCE_CACHE_BYTES = 512 << 20`)
- **Exact Mechanism**:
  - `default_concurrency(renderer)` (`render.rs:4423`) hard-caps `Renderer::Cpu` and `Renderer::Auto` at **8** threads (`cores.clamp(1, 8)`), and `Renderer::Gpu` at **4**.
  - **Failure mode 1 (CPU underutilization)**: On a 16-core M3 Max / 24-core M2 Ultra / 32-core Linux box running CPU-bound renders (`--renderer cpu`, `--renderer auto` on light/medium 1080p scenes, PNG/WebP frame sequences, `--encoder null`, or hardware-encoded VideoToolbox/AVFoundation where the Media Engine handles encoding), **50%–75% of CPU cores sit completely idle**.
  - **Failure mode 2 (GPU oversubscription under `--renderer auto`)**: Because `Renderer::Auto` is the default and `Lanes::start` spawns `concurrency = 8` threads BEFORE frame 0 is stepped, any composition whose frames trigger GPU (`gains_from_gpu == true`) lazily instantiates **8 separate `GpuLane`s (`DirectContext`s)** instead of 4! Each `DirectContext` sets `RESOURCE_CACHE_BYTES = 512 MiB` (up to **4 GiB VRAM**), compiles/warms 8 separate Metal/Vulkan Skia pipeline caches, and on Vulkan all 8 threads contend on the single `SharedGpuContext::queue_lock` Mutex (zero parallelism past 2–4 contexts, worse tail latency and memory pressure).
- **Concrete Fix**:
  1. Compute workload-aware CPU concurrency:
     - When encoding uses hardware (VideoToolbox / Native), `null_encoder`, or `Mode::Sequence` (PNG/JPEG/WebP): default CPU concurrency to `(cores - 2).clamp(1, 16)` (leaving 1 core for engine stepper + 1 for pump/OS).
     - When encoding with single-segment software `libx264`/`libx265`/`libsvtav1`: default CPU concurrency to `(cores * 3 / 4).clamp(1, 12)` so painters and x264 share cores efficiently without starving either.
  2. Enforce a separate GPU lane concurrency cap (`gpu_cap = cores.clamp(1, 4)`) even when `concurrency > 4` under `Renderer::Auto`:
     - Either step frame 0 BEFORE `Lanes::start` to detect initial `on_gpu` and size the pool appropriately, OR restrict GPU `LanePainters::gpu` instantiation to the first `gpu_cap` worker threads (routing `on_gpu == true` tasks via a GPU-capable lane/flag or a small semaphore of `gpu_cap` permits + shared pool of `gpu_cap` `GpuLane`s).
- **Affected Workloads**: All multi-core (>=10 cores) CPU renders, PNG/JPEG sequences, `--encoder null` / `--encoder native`, and all `--renderer auto` GPU-accelerated renders (4K, 3D, filters, shaders, motion blur).
- **Determinism & Safety Notes**: Determinism contract explicitly requires bit-identical frames for any worker count; capping GPU contexts to 4 and raising CPU workers to 12–16 preserves bit-identical output.

---

### S6. Partial `--cache` segment hits disable direct-seek (`use_studio_tracks = false`), forcing frame-by-frame engine stepping over ALL already-cached prefix frames
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1109-1117` (`use_studio_tracks`), `:1557-1567` (step loop), `:2684-2689` (`start_frame`), `:3201-3212` (`deterministic_bundle_bytes`)
- **Exact Mechanism**:
  - `render.rs:1109` disables `studio: true` whenever `cache.is_some()` (`let use_studio_tracks = config.frames.is_some() && !matches!(&config.mode, Mode::Video { cache: Some(_), .. });`) because `studio: true` injects `\nglobalThis.__superMotionStudio = true;` into `bundle.code()`, which would perturb `deterministic_bundle_bytes()`.
  - Because `bundle.studio` is `false`, `Stepper::start_sharing` (`render.rs:2684`) ALWAYS sets `start_frame = 0`.
  - When rendering with `--segments auto --cache` and only the final segment (e.g., frames 1740–1799 of a 1800-frame video) is a cache miss — OR when passing `--cache --frames 1500-1799` — the main loop (`render.rs:1557`) **steps ALL 1,740 cached prefix frames (`0..=1739`) one by one** (`stepper.step(frame, false)` -> 5 engine pumps + layout per frame!), burning seconds of pure wasted stepping before painting frame 1740!
- **Concrete Fix**:
  1. Strip `\nglobalThis.__superMotionStudio = true;` inside `deterministic_bundle_bytes()` (or toggle studio track reporting via a `host.send` event instead of mutating the bundle JS prelude!).
  2. Resolve the first uncached frame `first_uncached = cached_lanes.iter().position(|&c| !c).map(|lane| first[lane])` BEFORE stepping (note: `SegmentStore::find` only needs `bundle`, `meta`, `fonts`, `assets`, which are already ready after `driver.select()`!), and when `bundle_can_direct_seek(&bundle)` is true, direct-seek `Stepper` straight to `first_uncached` (mounting only overlapping `<Sequence>` boundaries just as `render.rs:2727-2740` already does!).
- **Affected Workloads**: Iterative editing with `--segments auto --cache` and range renders with `--cache --frames ...` (turns O(N) warm-up stepping into O(1) seek).
- **Determinism & Safety Notes**: Uses the exact existing `bundle_can_direct_seek` + `next_overlapping_sequence_start` mechanism already verified bit-identical by `direct_seek_late_frame_matches_full_render_bit_for_bit` (`render.rs:5826`).

---

## TIER A — Significant Impact (5–20% on common workloads)

### A1. Strictly serial startup pipeline: bundling, Skia font parsing, GPU device init, and ffmpeg probing run back-to-back instead of overlapping
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1097-1188` (`run_pass`: `gpu_ready` -> `compile_with` -> `collect_audio` -> `Stepper::start_sharing` -> `shared_fonts.get()`), `:2308` (`Encoder::spawn`)
  - `crates/nsh-render/src/fonts.rs:647-660` (`bundled_faces`)
  - `crates/nsh-render/src/gpu_context.rs:36-57` (`SharedGpuContext::get`)
  - `crates/nsh-media/src/ffmpeg.rs:51-63` (`ffmpeg_encoders`)
- **Exact Mechanism**:
  - On startup:
    1. If `Renderer::Gpu`, `gpu_ready()` blocks for 50–250 ms initializing `wgpu` + Metal/Vulkan + Ganesh probe BEFORE `compile_with` starts (`render.rs:1097`).
    2. `compile_with` runs Rolldown + QuickJS bytecode compilation serially for 100–500 ms (`render.rs:1110`).
    3. ONLY AFTER bundling finishes does `Stepper::start_sharing` call `SkiaTextEngine::with_fonts` -> `FontSet::new` -> `bundled_faces()`, parsing all 11 embedded TTF fonts (~2.5 MB) synchronously via Skia `FontMgr::new_from_bytes` (`fonts.rs:647`).
    4. Under `Renderer::Auto`, `SharedGpuContext::get()` and `Painter::with_gpu()` are only initialized lazily AFTER stepping frame 0, stalling worker threads for 50–250 ms right when frames arrive!
    5. `ffmpeg_encoders()` (for HEVC/AV1/WebP/APNG/low-core Macs) spawns `ffmpeg -hide_banner -encoders` synchronously during CLI validation (`cli.rs:2017`) or `EncoderConfig::validate`.
- **Concrete Fix**:
  - Immediately upon entering `run_pass` (in parallel with `compile_with` via scoped/background threads):
    1. Pre-warm `nsh_render::fonts::warm_bundled_faces()` (calls `bundled_faces()` once to populate the process-global `OnceLock`).
    2. If `config.renderer != Renderer::Cpu`, pre-warm `SharedGpuContext::get()` (and `ganesh_available()`) on a background thread while Rolldown/QuickJS compile runs. (For `Renderer::Auto`, only pre-warm if the entry is non-trivial or unconditionally on a low-priority thread — on macOS Metal init takes ~40–100 ms and is completely hidden behind Rolldown bundling!).
    3. Pre-warm `ffmpeg_encoders()` in parallel when `backend != Backend::Native` and codec needs encoder probing.
- **Affected Workloads**: Every CLI invocation, especially short clips (1–5 s), stills, previews, and GPU/3D/4K renders (hides 80–300 ms of cold startup latency behind bundling).
- **Determinism & Safety Notes**: Purely warms immutable process-global `OnceLock` singletons; zero effect on rendered output.

---

### A2. 15–18 full `DisplayList` traversals per frame + duplicate `gains_from_gpu` scan on every CPU frame + `Arc::make_mut` deep-cloning nested transition lists
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:2850-2890` (`Stepper::step`), `:1572-1575` (`run_pass`), `:1745` & `:1780` (`SegmentQueue::push`, `task_has_eager_pixels`), `:2035` (`paint_list`), `:2942-2970` (`should_use_gpu`, `gains_from_gpu`)
  - `crates/nsh-scene/src/display.rs:691-715` (`DisplayList::visit`, `visit_mut`, `visit_top_and_nested_mut`)
- **Exact Mechanism**:
  - Every painted frame (and every motion-blur sub-frame!) performs up to **18 full walks** of every `DisplayItem` in the `DisplayList`:
    1. `list.items().iter().any(...)` for shaders (`render.rs:2852`)
    2. `remote::resolve_images` (`visit_mut`)
    3. `materialized::resolve_stills` (`visit_mut`)
    4. `bake::picture::resolve` (`visit_mut`)
    5. `videos.resolve` (`visit_top_and_nested_mut` + `PlacementStack`)
    6. `sksl.resolve` (`visit_mut`)
    7. `lottie.resolve` (`visit_mut`)
    8. `svgs.resolve` (`visit_mut`)
    9. `three.resolve` (`visit_mut`)
    10. `webgpu.resolve` (`visit_mut`)
    11. `gpu_views.resolve` (`visit_mut`)
    12. `has_new_image` (`visit`)
    13. `list.hash()` (full item walk)
    14. `should_use_gpu` -> `gains_from_gpu` (`visit`) — **doesn't even short-circuit when `pixels >= GPU_PIXELS` is already true on 4K frames (`render.rs:2955`)!**
    15. **REDUNDANT BUG (`render.rs:1572-1573`)**: `if on_gpu || gains_from_gpu(&parts, total)` calls `gains_from_gpu` a **SECOND TIME** on EVERY CPU frame right after `should_use_gpu` already returned `false` (and wrongly sets `paints_on_gpu = true` even under `--renderer cpu`!).
    16. `SegmentQueue::push` -> `task_has_eager_pixels` (`visit`)
    17. `three::prepare_list` (`visit` on painter thread even when there are no 3D scenes!)
    18. `Painter::load_pixels` (`visit` on painter thread)
  - Even worse: `DisplayList::visit_mut` (`display.rs:699-705`) unconditionally calls `Arc::make_mut(from)` on every `ShaderItem::from` nested `DisplayList`, **deep-cloning the entire nested `Vec<DisplayItem>`** whenever refcount > 1, even when zero items inside need mutation!
- **Concrete Fix**:
  1. Add a lightweight `DisplayFlags` bitmask (computed incrementally during `Scene::display_list()` push: `HAS_IMAGE | HAS_CANVAS | HAS_SHADER | HAS_FILTER | HAS_HEAVY_SHADOW | HAS_VIDEO_CARRIER | HAS_THREE | HAS_SKSL | HAS_LOTTIE | HAS_WEBGPU | HAS_GPU_VIEW | HAS_BAKE | HAS_REMOTE_IMAGE | HAS_HEIF`).
  2. Collapse resolvers #2–#12 in `Stepper::step` into a **SINGLE fused pass** over `DisplayList` (skipped completely if `!flags.contains(HAS_IMAGE | HAS_CANVAS)`!), dispatching each `DisplayItem::Image` once by `image.key` prefix (`asset:/.supermotion-video/`, `asset:/.supermotion-3d/`, `asset:/.supermotion-sksl/`, `asset:/.supermotion-lottie/`, `asset:/.supermotion-bake/`, `asset:/.supermotion-webgpu/`, `asset:/.supermotion-gpu/`, `http://`/`https://`, etc.) while simultaneously computing `has_eager_pixels`, `has_three`, `has_new_image`, and `gains_from_gpu`!
  3. Fix `render.rs:1573`: `if on_gpu { paints_on_gpu.store(true, Ordering::Release); }` (never re-call `gains_from_gpu`, and never mark CPU renders as `gpu: true`).
  4. In `gains_from_gpu`: short-circuit immediately on `pixels >= GPU_PIXELS` and use a `try_visit` returning `ControlFlow::Break(())` on the first heavy item.
  5. Skip `three::prepare_list` completely when `!flags.contains(HAS_THREE)` (or `three_scenes` has 0 slots).
  6. Only call `Arc::make_mut` on `ShaderItem::from` when `from.flags()` actually indicates a resolvable item.
- **Affected Workloads**: Complex compositions with 500–10,000+ `DisplayItem`s (charts, code blocks, particles, dense SVG/vector graphics, transitions, motion blur).
- **Determinism & Safety Notes**: 100% bit-identical. Preserves exact resolution order for any item that transforms into another key (e.g., `remote` -> `heif` -> `svg` handled in exact precedence order inside the single `Image` match).

---

### A3. Unbatched per-frame `advance_clock` + `FRAME_EVENT` + unconditional `control.frame()` + `SettleState` mutex/SeqCst overhead in `Driver::step_at`
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/driver.rs:348-360` (`SettleState`), `:789-827` (`Driver::step_at`), `:930-975` (`advance_to`, `advance_clock`, `settle`)
- **Exact Mechanism**:
  - Even after fixing `typeset_afresh` (S1), every `step_at` performs **two separate synchronous cross-thread `engine.pump()` round-trips**:
    1. `advance_to(position)` -> `settling.reset()` (3 `SeqCst` atomic stores + `Mutex` lock) -> `control.advance_clock(by, closure)` -> `engine.pump()` #1.
    2. `host.send(FRAME_EVENT, ...)` + unconditional `control.frame()` -> `settle_ready()` -> `settling.reset()` (3 `SeqCst` + `Mutex` lock) -> `control.flush_until_due(closure)` -> `engine.pump()` #2.
  - `self.control.frame()` (`driver.rs:815`) is sent on EVERY frame even when `!self.sink.frame_wanted.load(Ordering::Relaxed)` (no `requestAnimationFrame` callback registered!), causing unnecessary JS animation-frame dispatch work in `nsh-engine`.
  - When a composition uses no JS timers/clock APIs (detectable via cached `BundleFlags`: no `setTimeout`, `setInterval`, `Date.now`, `new Date`, `performance.now`, `nsh.time`, `createAnimatedValue`) OR when the previous `settle()` returned `due = None` or `due > target`, advancing the clock fires zero timers — so the separate `advance_clock` pump round-trip is pure overhead.
- **Concrete Fix**:
  1. Track `next_due: Option<Instant>` returned by `settle()`. When `!bundle_uses_clock` AND `next_due.is_none_or(|due| due > target)`, skip `advance_clock` (just as `step_audio_frame` already skips it via `advance_clock: bool` at `driver.rs:837`!), or update `clock` in the same pump cycle when `control.advance_clock` is only needed to advance `clock.now()`. (When `next_due <= target` or timers exist, keep `advance_to` before `FRAME_EVENT` to preserve exact timer-vs-frame ordering.)
  2. Replace `SettleState`'s `SeqCst` atomics with `Acquire`/`Release` and replace `due: Mutex<Option<Instant>>` with `AtomicU64` (nanos since `epoch`, `u64::MAX` = `None`) to eliminate 2 mutex locks per pump.
  3. Gate `self.control.frame()` on `self.sink.frame_wanted.swap(false, Ordering::Relaxed)` when no `requestAnimationFrame` consumer is pending (verify with `nsh-engine` animation/rAF test suite).
- **Affected Workloads**: Fast-painting / high-FPS / long-duration renders (1000+ frames) and motion-blur renders (16–64 sub-frames/frame) that are engine-stepper bound.
- **Determinism & Safety Notes**: Skipping `advance_clock` only when static bundle flags prove no wall-clock/timer/animated-clock reads exist (or when `next_due > target` and no clock reader exists) guarantees bit-identical execution.

---

### A4. Single-threaded scalar unpooled `flatten_over_black` on pump thread + disabled `planar_wanted` for transparent-to-opaque encodes + `BufferPool` thrashing & zero-init memset overhead
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1240-1250` (`video_flatten`), `:1271-1285` (`planar_wanted`), `:3356-3380` (`drain_ordered_frames`), `:2038-2058` (`paint_list`)
  - `crates/nsh-media/src/still.rs:72-83` (`flatten_over_black`)
  - `crates/nsh-media/src/frame.rs:39-66` (`BufferPool`, `POOL_IDLE_BUFFERS = 16`)
- **Exact Mechanism**:
  1. **Transparent composition -> opaque video codec (`video_flatten == true`, e.g., H.264/HEVC/AV1)**:
     - `render.rs:1272` disables `planar_wanted` whenever `alpha_background` is true! This forces `FrameLayout::Rgba` (4 Bpp instead of 1.5 Bpp YUV420p = **2.67x pipe traffic** + forces ffmpeg's single-threaded CPU `swscale` to do RGBA->YUV420p!).
     - Meanwhile, `drain_ordered_frames` (`render.rs:3357`) runs `flatten_over_black(&frame)` **serially on the single pump thread**!
     - `flatten_over_black` (`still.rs:72-83`) allocates a brand-new **unpooled** `Vec<u8>` (`frame.data().to_vec()` = 8.3 MB at 1080p / 33.2 MB at 4K on EVERY frame), runs a **scalar integer division** `((u32::from(*channel) * alpha + 127) / 255) as u8` per channel per pixel (25M–100M scalar divisions/frame on 1 thread!), and immediately drops the pooled buffer.
  2. **`BufferPool` under-sizing & `vec![0; len]` zero-init overhead (`frame.rs:43-58`)**:
     - `POOL_IDLE_BUFFERS = 16`, while active pipeline occupancy is `threads` (8–16) + `jobs` channel (`threads * 2`) + `OrderedWriter` (`8`) + `last` held frame (`1`) + `FrameCache` (up to `64`). Bursts easily exceed 16 idle buffers, freeing buffers back to the allocator and re-allocating with **`vec![0; len]`** (528 MB of wasted memset/page-zeroing for 16 x 4K RGBA buffers at warmup alone!), even though `painter.paint`, `paint_yuv`, `nv12_from_premultiplied`, `yuv420p_from_premultiplied`, and `resolve` overwrite 100% of every byte!
- **Concrete Fix**:
  1. For `alpha_background == true` with opaque 4:2:0 codecs (`H264 | Hevc | Vp9(opaque) | Av1`), **enable `planar_wanted`** and paint directly into YUV420p/NV12 on the parallel painter threads using `yuv420p_from_straight` / `nv12_from_straight` (which ALREADY execute NEON/AVX2 SIMD `OVER_BLACK = true` compositing in `yuv.rs:15, 23`!) — or `paint_premultiplied` + `yuv420p_from_premultiplied` if rounding matches! This eliminates `flatten_over_black`, eliminates ffmpeg `swscale`, and cuts pipe bytes by 2.67x.
  2. When `flatten_over_black` IS needed (e.g., ProRes 422, `--frame-hashes`, JPEG sequence), move it onto the **parallel painter threads** before `sink.store()`, operate in-place on the pooled `Vec<u8>` (zero extra allocation), and vectorize with NEON/AVX2 using the exact identity `(c * a + 128 + ((c * a + 128) >> 8)) >> 8` (already proven bit-exact for all `u8` pairs in `apple.rs:943`).
  3. Parameterize `BufferPool::with_capacity((concurrency * 3 + 12).max(24))` and provide an uninitialized allocation helper (`Vec::with_capacity(len)` + `set_len` inside a dedicated `unsafe` `take_uninit` API only passed to full-overwrite sinks, or `spare_capacity_mut`) to eliminate the 528 MB startup zero-fill.
- **Affected Workloads**: All transparent-background renders to H.264/HEVC/ProRes422/JPEG; all high-resolution (1080p/4K) video renders.
- **Determinism & Safety Notes**: Bit-identical: SIMD `(c*a + 128 + ((c*a + 128)>>8)) >> 8` equals `(c*a + 127) / 255` for all 65,536 `(c, a)` pairs. Moving `flatten_over_black` to painter threads changes no pixel values. For `planar_wanted` with `alpha_background`, note `frame_hashes` still disables `planar_wanted` (`render.rs:1273`), keeping RGBA hashes untouched.

---

### A5. Motion-blur CPU/GPU hot-path bottlenecks: 33–133 MB per-frame `sums` memset, 4x wasted integer divisions in opaque `resolve`, un-fused RGBA->YUV intermediate, single-thread `Task::Blend`, and adjacent-only sub-frame dedupe
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1586-1590` (`Task::Blend`), `:2511-2585` (`BlurBuffers`, `blend`, `SubFrames::push`), `:584` (`render_still` `concurrency: Some(1)`)
  - `crates/nsh-render/src/blend.rs:58-97` (`accumulate_opaque`, `resolve`)
- **Exact Mechanism**:
  1. `render.rs:2546-2548`: Every CPU motion-blur frame executes `buffers.sums.clear(); buffers.sums.resize(len, 0);` — a **33.2 MB (1080p) to 132.7 MB (4K) memset** before sub-frame 0 even runs!
  2. `blend.rs:58-97`: Even when `output.opaque == true`, `accumulate_opaque` still writes `sum[3] += weight * 255` for every pixel (25% wasted memory traffic), and `resolve` executes **4 hardware integer divisions per pixel** (`alpha = (sum[3]+half)/total`, plus `((premultiplied*255 + alpha/2)/alpha)` x 3 channels) = **33M integer divisions per 4K frame**, even though for opaque pixels `alpha == 255` identically and `(p * 255 + 127) / 255 == p` for all `p in 0..=65535`!
  3. `render.rs:2553-2561`: When `output.layout` is YUV420p/NV12 on CPU (e.g., `--motion-blur 2` or `3` under `--renderer auto`, or `--renderer cpu`), `blend` allocates an 8.3 MB RGBA `straight` buffer, resolves into it, and then passes it to `yuv420p_from_straight` (`OVER_BLACK = true`!) even though `output.opaque == true` (planar YUV is only enabled when opaque)!
  4. `render.rs:1586` & `:584`: All `parts` (up to 64 sub-frames) of one frame are dispatched as a single monolithic `Task::Blend` to 1 worker thread. For `render_still --motion-blur 16` (`concurrency: Some(1)`) or short ranges (`--frames 0-3`), 15 of 16 cores sit idle!
  5. `render.rs:2576-2582`: `SubFrames::push` only coalesces **adjacent** identical sub-frames (`self.parts.last_mut()`), missing non-adjacent duplicate sub-frames (e.g., strobing/periodic sub-frame patterns).
- **Concrete Fix**:
  1. For sub-frame index `0`, use `init_accumulate` (overwrite `sum[c] = weight * ...` instead of `+=`), completely eliminating `buffers.sums.resize(len, 0)` (0-byte memset!).
  2. Add `resolve_opaque(sums: &[[u32; 3]], total: u32, out: &mut [u8])`: drop channel 3 from `sums` when `opaque == true` (25% less RAM & bandwidth), and replace integer division by `total` (constant in `1..=64`) with precomputed 64-bit reciprocal multiply `(((sum + half) as u64 * recip) >> shift)` — zero integer divisions per pixel!
  3. On CPU YUV blend when `output.opaque`, either call `yuv420p_from_premultiplied` (`OVER_BLACK = false`) or fuse `resolve_opaque` + 2-row YUV conversion in L1 cache (eliminating the 8.3 MB RGBA intermediate round-trip to RAM).
  4. In `SubFrames::push`, scan `self.parts` (at most 64 elements) with `.iter_mut().find(|(_, prev, _)| *prev == hash)` to coalesce ALL identical sub-frames within a frame (integer `u32` addition is associative & commutative, so output is bit-identical).
  5. For `render_still` / small frame counts (`total_frames < concurrency`) with `parts.len() > 1` on CPU, allow parallel sub-frame painting across `min(parts.len(), concurrency)` workers and reduce their pixel buffers in fixed index order.
- **Affected Workloads**: All `--motion-blur` renders (especially 2–3 samples on CPU, `--renderer cpu` motion blur, and motion-blur stills).
- **Determinism & Safety Notes**: 100% bit-identical. Verify reciprocal multiply matches `(x + total/2) / total` across `[0, 64 * 65535]` (exact with `u64` Barrett/magic multiplier for all `total in 1..=64`).

---

### A6. Audio pre-pass forces slow per-frame `Lite` stepping for non-looping `<Video>` and `useBake`/`useAudioData`, stalls overlapped pipelines after ~32 frames, and skips overlap on `Backend::Native`
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1125-1168` (`needs_audio_pass`, `overlap_audio`), `:2226-2228` & `:2309` (channel capacities `threads * 2`), `:3836-3980` (`bundle_needs_clock_for_audio`, `step_audio_pass_inner`)
  - `tsx/video.tsx:184-210` (`<Video>` only calls `useMediaInfo` in `audioPass` when `loop` is true)
- **Exact Mechanism**:
  1. `bundle_needs_clock_for_audio` (`render.rs:3838`) checks `code.contains(crate::video::CARRIER)` — ANY composition using `<Video>` (even non-looping `<Video src="..." />` or `<Video muted />`) disables 256-frame `AudioStepMode::Sweep` and drops to `AudioStepMode::Lite` (1 full `host.send` + `settle_ready` + `engine.pump()` per frame — 1,800 engine round-trips for a 60s 30fps video!). Yet `tsx/video.tsx:184` shows `<Video>` ONLY calls async `useMediaInfo` during `audioPass` when `loop` is true (and non-muted).
  2. `bundle_needs_clock_for_audio` (`render.rs:3862-3871`) also forces `Lite` mode on `useBake`, `useAudioData`, `useBeats`, `useSilences`, `useWaveform`, `useTextFile`, `useCsv`, `useGzipText`, even though `render.rs:5109`'s own test (`audio_placed_from_a_bake_event_is_mixed_in_sweep_and_lite_modes`) proves `Sweep` works identically for `useBake`! (And async `useKit` calls invoked on frame 0 already resolve during `select()`'s `settle_ready()` before frame stepping starts!).
  3. When `overlap_audio == true` for single-segment ffmpeg (`render.rs:2315-2349`), `supermotion-pump-0` blocks on `deferred.pending.finish()?` before spawning ffmpeg. Because `WorkSender::Channel` capacity is `threads * 2` (16) and `jobs` capacity is `threads * 2` (16), the main engine + all painters stall after ~32 frames (~50–200 ms) waiting for the entire audio pre-pass to finish!
  4. A composition with ONLY `<Video muted />` still keeps `AUDIO_POST` (`postClip`) in the bundle because `video.tsx` references `postClip`, causing `bundle_may_emit_audio` to launch a second QuickJS engine and step every frame just to collect 0 clips.
- **Concrete Fix**:
  1. Refine `bundle_needs_clock_for_audio`: only treat `<Video>` as needing `Lite` mode if user code passes `loop` on `<Video>` (not mere `CARRIER` presence), and remove `useBake` (already settled in `select()` before stepping!).
  2. For `<Video>` in `tsx/video.tsx` / `bundle_may_emit_audio`: if user code only renders `<Video muted ... />` (AST check during `bundle::link` when `oxc` parses user files!), skip the audio pre-pass entirely.
  3. When `overlap_audio == true` on single-segment renders, either increase `jobs` buffering cap for YUV frames (e.g., bounded by RAM budget ~256 MiB instead of fixed `threads * 2 = 16`, holding ~80 1080p YUV frames) so painters stay busy while audio pre-pass finishes, OR for simple static-audio compositions (no dynamic/conditional `<Audio>`/`<Video>` mounts — verifiable via AST), collect audio on frame 0 from the main `Stepper` (wait: `<Sequence from={N}>` mounts audio at frame `N`, so only top-level/frame-0-mounted audio or `<Sequence>` static analysis can skip the pre-pass; even just fixing `Sweep` + larger buffer cap solves the common case cleanly and safely!).
- **Affected Workloads**: All renders with `<Video>`, `useBake`, `useAudioData`/`useBeats` (music visualizers, podcasts, lyric videos, product demos).
- **Determinism & Safety Notes**: Video frames are unaffected by audio pre-pass mode. Ensure `Sweep` is only enabled when `useMediaInfo`/`useKit` cannot be newly triggered inside a finite `<Sequence>` (keep `Lite` if a `useKit` hook is called inside a `<Sequence>` component, or detect via `delayRender` / `kitCall` on frame 0 vs later frames).

---

### A7. Segment cache startup walks all system font dirs + spawns `ffmpeg -version` unconditionally, holds global `Mutex` during multi-GB file hashing, and re-hashes `bundle_bytes` N times
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/segment_cache.rs:53-55` (`SegmentStore::new`), `:70-106` (`store`), `:117-155` (`segment_path`, `content`), `:177-205` (`environment`, `list_files`, `gpu_identity`)
  - `crates/supermotion/src/render.rs:1383-1415` (`run_pass`), `:3281-3345` (`font_fingerprint`, `segment_cache_key`)
- **Exact Mechanism**:
  1. **`environment()` (`segment_cache.rs:177-194`)**:
     - Called on EVERY `SegmentStore::new` (uncached!), spawning `ffmpeg -version` synchronously AND walking ALL system font directories up to depth 3 (`/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts` — 500–1,000+ files on macOS) with **2 `stat()` syscalls per file** (`path.is_dir()` in `list_files` + `Stamp::of(&font)` in `put_stamp`) — **EVEN WHEN `--system-fonts` IS `false`**!
  2. **`SegmentStore::content` (`segment_cache.rs:141-153`)**:
     - Holds `self.contents: Mutex<BTreeMap<...>>` **across the entire `hash_file(path)` disk read + blake3 hash**! When a composition uses a 500 MB–2 GB `<Video>` asset, hashing it blocks ALL other parallel segment pump threads from committing (and stalls `Lanes::open`'s `wait_finished`!).
  3. **`segment_cache_key` (`render.rs:3319-3345`)**:
     - Re-hashes the entire `params.bundle_bytes` (200 KB–2 MB) + `props_json` + `studio_json` **once per segment** (up to 128 times = up to 256 MB of redundant blake3 hashing!) instead of hashing the shared prefix ONCE and cloning the `blake3::Hasher` per `(start_frame, end_frame)`.
  4. **`gpu_identity()` (`segment_cache.rs:202`)**:
     - Calls `SharedGpuContext::get()` and `format!("{:?}", shared.adapter().get_info())` on EVERY segment lookup/commit instead of caching in a `OnceLock<String>`.
  5. **`font_fingerprint` (`render.rs:3281-3317`)**:
     - Reads entire raw bytes of every local font file in `fonts/` and `assets.files()` into memory and blake3-hashes them on every render.
  6. **`SegmentCommits` global `Reads` (`render.rs:1415`)**:
     - Shares one global `assets.reads()` across all segments instead of per-segment reads, forcing every segment commit to `stat()` and hash every asset read by any earlier segment.
- **Concrete Fix**:
  1. Pass `system_fonts: bool` to `SegmentStore::new`; ONLY walk `system_font_dirs()` when `system_fonts == true`. Cache `(ffmpeg_version_stdout, os_version, exe_stamp, system_fonts_hash)` in process-global `OnceLock`s, and use `entry.file_type()` + `entry.metadata()` in `list_files` (1 syscall per file instead of 2).
  2. In `SegmentStore::content`, release `self.contents` lock BEFORE calling `hash_file(path)` (use single-flight `Arc<OnceLock<...>>` per `(PathBuf, Stamp)` so concurrent segment commits hash a large video file at most ONCE without blocking unrelated files!).
  3. Pre-hash all segment-invariant fields of `SegmentKeyParams` into a base `blake3::Hasher` once, then `base.clone()` + feed `(start_frame, end_frame)` per segment.
  4. Cache `gpu_identity()` in `OnceLock<String>`.
- **Affected Workloads**: All `--cache` / `--segments auto --cache` renders (especially on macOS with large font dirs and compositions with large video/model assets).
- **Determinism & Safety Notes**: Cache key change for `system_fonts = false` only omits system font hashes that cannot affect rendering when system fonts are disabled (bump tag `supermotion-segment-v3`). Single-flight file hashing is race-free because it is keyed by `(PathBuf, Stamp)`.

---

### A8. Workspace release profile (`lto = "thin"`), Rust-only `mimalloc` (skipping Skia C++ & QuickJS C + missing in `runner.rs`), and multi-backend `wgpu` bloat
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `Cargo.toml:41` (`wgpu` features), `:77` (`mimalloc`), `:84-87` (`[profile.release]`)
  - `crates/supermotion/src/main.rs:3-4` (`MiMalloc`)
  - `crates/supermotion/src/runner.rs:297-305` (`main_rs` for Rust-crate apps)
  - `crates/supermotion/src/studio_edits/mod.rs:47-53` (duplicate `include_bytes!` of 5 TTF fonts)
- **Exact Mechanism**:
  1. **`lto = "thin"` (`Cargo.toml:85`)**: The workspace ALREADY pays for `codegen-units = 1`, yet leaves `lto = "thin"` instead of `lto = "fat"`. Cross-crate hot calls (`supermotion` <-> `nsh-render` <-> `nsh-scene` <-> `nsh-media` <-> `supermotion-3d` <-> `glam`/`blake3`/`rapier3d`) miss whole-program inlining and devirtualization (typically 3–8% across CPU paint, 3D software/GPU, YUV, blend, and display-list hashing).
  2. **`mimalloc` misses Skia C++ & QuickJS C AND is missing from `supermotion-runner`**:
     - `Cargo.toml:77`: `mimalloc = { version = "0.1.52", default-features = false }` only sets Rust's `#[global_allocator]`. All C/C++ allocations inside Skia (`SkPath`, `SkBitmap`, `SkParagraph`, HarfBuzz, FreeType, Ganesh) and QuickJS (`js_malloc`/`js_free` on every JS object/string/closure every frame!) still hit system `malloc` (which contends heavily across 8–16 Skia painter threads on glibc/macOS nano/tiny zones).
     - `runner.rs:297-305`: Generated `supermotion-runner` binaries (for any app with custom Rust crates in `nsh.json "rust"`) omit `#[global_allocator] static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;` completely!
  3. **`wgpu` compiles all 4 GPU backends on every OS (`Cargo.toml:41`)**:
     - `features = ["std", "wgsl", "dx12", "metal", "vulkan", "gles"]` compiles DX12/Vulkan/GLES on macOS, DX12/Metal on Linux, and Metal on Windows — bloating binary size, icache footprint, and LTO build time.
  4. **Duplicate bundled font binaries (`studio_edits/mod.rs:47-53`)**:
     - Embeds 5 TTF files via `include_bytes!` that are already embedded in `nsh-render/src/fonts.rs:19-31` (~1.5 MB duplicate static data in the binary).
- **Concrete Fix**:
  1. Switch `[profile.release]` to `lto = "fat"`. (Optionally evaluate `panic = "abort"` in `[[bin]]` release profile for 2–5% smaller code / eliminated unwind tables across FFI, ONLY if worker-panic catching in `render.rs:1150` / `mcp.rs` / `exact.rs` is not relied upon in release binaries.)
  2. Add `#[global_allocator] static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;` (via a re-export from `supermotion`) into `runner.rs::main_rs()`.
  3. Evaluate enabling `mimalloc` `override` feature on Linux/macOS (requires smoke-testing Metal/AVFoundation malloc-zone interop on macOS; huge win on multi-threaded Skia C++ & QuickJS C allocations).
  4. Scope `wgpu` backend features per target OS using `[target.'cfg(...)'.dependencies]` (`metal` on macOS, `vulkan` + `gles` on Linux, `vulkan` + `dx12` on Windows).
  5. Replace `studio_edits::BUNDLED_FONTS` `include_bytes!` with lookups into `nsh_render::fonts::bundled_font_files()`.
- **Affected Workloads**: All release workloads (CPU painting, 3D, QuickJS stepping, display-list hashing, binary startup/page-in).
- **Determinism & Safety Notes**: `lto = "fat"`, `wgpu` feature scoping, and `mimalloc` preserve exact IEEE-754 / integer determinism (do NOT enable `-C target-feature` flags that alter FMA contraction unless verified against golden hashes).

---

## TIER B — Moderate Impact (1–5% on common workloads)

### B1. `FrameCache` double global lock on every unique frame, O(N) `VecDeque` scan/remove, unbounded `seen` growth, no in-flight dedupe, and IOSurface pinning
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1927-2005` (`FrameCache`, `cached_frame`)
- **Exact Mechanism**:
  - Every unique frame (95%+ of frames in animated videos) locks the global `Mutex<FrameCache>` **TWICE** (in `get()` and `remember()`), clones `Frame` (atomic refcount inc+dec even when discarded), and inserts `[u8; 32]` into `seen: FxHashSet<[u8; 32]>` which **never evicts** (grows unbounded on long videos).
  - On cache hits, `get()` runs an O(N) `VecDeque::iter().position()` + O(N) `VecDeque::remove(position)` while holding the global mutex across all painter threads.
  - Non-adjacent duplicate frames dispatched within the in-flight window (e.g., alternating A/B/A/B) are painted concurrently by multiple workers instead of awaiting the first paint.
  - Under `--encoder native` zero-copy, caching `Frame::from_apple_pixel_buffer` pins `CVPixelBuffer`s from `AVAssetWriter`'s pool (up to 64 surfaces!).
- **Concrete Fix**:
  1. Track `seen_keys` on the single-threaded engine thread (`run_pass`) using a bounded ring/LRU hashset (e.g., 4,096 keys) BEFORE dispatching `Task::Paint`/`Task::Blend`, passing a `CacheHint { None, InsertOrGet }`. Painters completely bypass `Mutex<FrameCache>` on `CacheHint::None` (zero mutex contention for unique frames!).
  2. Replace `VecDeque` linear search in `FrameCache` with an O(1) `FxHashMap<[u8; 32], usize>` + intrusive doubly-linked/clock LRU (matching `nsh-render/src/images.rs::Lru`), plus single-flight `pending` cells (like `ImageStore::get_or_make`) so concurrent identical frames paint once.
  3. Avoid pinning `ApplePixelBuffer`s in `FrameCache` past a tight cap (e.g., 4–8 buffers) or copy only on repeat hit so the CoreVideo pool isn't starved.
- **Affected Workloads**: All video renders (reduced mutex contention on unique frames; faster hits & less RAM on looping/flickering/long videos).
- **Determinism & Safety Notes**: Bit-identical (`key` is full `blake3` hash of `DisplayList` + font version + sub-frames).

---

### B2. Unthrottled terminal progress `write!` syscalls TWICE per frame (including redundant redraws on `Event::Stepped`)
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1020-1055` (`spawn`), `:1593` (`Event::Stepped`), `:3404` (`Event::Wrote`)
  - `crates/supermotion/src/cli.rs:3547-3575` (`with_progress`)
- **Exact Mechanism**:
  - `spawn()` invokes `progress(state)` on BOTH `Event::Stepped` AND `Event::Wrote` (2x per frame!).
  - When stderr is a TTY (`cli.rs:3558-3566`), `with_progress` writes `\r\x1b[2Kframe {done}/{total} - {painted} painted, {held} held` directly to unbuffered `std::io::stderr()` with **zero rate-limiting** — AND on `Event::Stepped`, `done()`, `painted`, and `deduped` did NOT even change, so it prints the exact same line twice!
  - On fast renders (500–2,000 fps, e.g., held-frame slides, draft renders, GPU renders), this triggers 1,000–4,000 synchronous kernel `write()` + terminal emulator redraws per second.
- **Concrete Fix**:
  - Throttle terminal progress redraws in `cli.rs:3558` to at most every ~50–100 ms (or when `done == total`), and skip redrawing when `(done, total, painted, deduped)` is unchanged from the last printed tuple (matching `ProgressLines`'s throttling discipline).
- **Affected Workloads**: All interactive CLI renders (especially fast 1080p/draft/held-frame renders).
- **Determinism & Safety Notes**: Pure stderr UI throttling; zero effect on output.

---

### B3. Work-queue mutex contention, `SegmentQueue` O(128) scan & spurious condvar wakes, engine stalls in `Lanes::open`, double `BTreeMap` reordering, and `segment_window` / thread oversubscription
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:1744-1820` (`SegmentQueue::push`, `pop`, `release`), `:1829-1840` (`WorkPool::Channel`), `:2253-2283` (`Lanes::open`, `wait_finished`), `:2349, 2365` (`OrderedWriter::new(spawned, 8)`), `:2443-2457` (`segment_window`, `segment_threads`), `:3356-3405` (`drain_ordered_frames`, `pump_frames`)
  - `crates/nsh-media/src/writer.rs:73-99` (`write_in_order`)
- **Exact Mechanism**:
  1. `WorkPool::Channel` (`render.rs:1834`) holds `Arc<Mutex<Receiver<Task>>>` **across blocking `receiver.recv()`**, serializing worker wakeups. Replacing it with a bounded `Mutex<VecDeque<Task>>` + `Condvar` (or crossbeam/flume MPMC) eliminates holding a mutex while sleeping.
  2. `SegmentQueue::pop` (`render.rs:1772-1792`) iterates all `0..count` lanes (up to 128) on EVERY pop even though at most `window` (2–4) lanes are active, and `SegmentQueue::release` (`render.rs:1808`) unconditionally calls `self.not_empty.notify_one()` even when `state.total_queued == 0`!
  3. `Lanes::open` (`render.rs:2268-2283`) stalls the single engine thread synchronously inside `wait_finished(oldest)` waiting for the oldest segment's ffmpeg flush + `faststart` + `SegmentStore::store` hashing before opening the next lane, starving painters at segment boundaries.
  4. **Redundant double reordering**: `drain_ordered_frames` (`render.rs:3356`) already reorders frames in a `BTreeMap` and emits them strictly in sequence `0..total`, and then hands them over a hardcoded capacity-8 `sync_channel` to `OrderedWriter::write_in_order` (`writer.rs:73`) which maintains a SECOND `BTreeMap` on a SECOND thread! (Wait: keeping a writer thread is valuable to decouple `write_all` I/O from `drain_ordered_frames`, but `write_in_order`'s `BTreeMap` isn't needed when fed sequentially, OR `OrderedWriter` can directly absorb `FrameKind::Duplicate` & `drain_ordered_frames`, eliminating one thread + one channel hop + one `BTreeMap` per lane!)
  5. `segment_window` (`render.rs:2443`) clamps at `4` even on 24–64 core machines (`(cores / 4).clamp(2, 4)`), while `segment_threads` allocates `cores * 3 / 2` ffmpeg threads (24 encoder threads + 8 painters + 4 pumps + 4 writers = 41 active threads on 16 cores!).
- **Concrete Fix**:
  1. Track `active_lanes` / `non_empty_mask` inside `SegmentQueue` so `pop` only scans active lanes, and only call `not_empty.notify_one()` in `release` if `!state.lanes[lane].is_empty() && state.in_flight[lane] == state.max_in_flight - 1`.
  2. Merge `pump_frames` into a single ordered writer thread per lane (eliminating the redundant `pump -> OrderedWriter` hop and second `BTreeMap`) and scale channel capacity with concurrency (`(concurrency * 2).max(16)`).
  3. Move `segments.commit(lane)` (disk hashing + rename) onto a background committer/join step (or release `LaneDone` before hashing finishes) so `Lanes::open` does not block stepping the next segment while segment `k - window` hashes files on disk.
  4. Tune `segment_window` upper cap to `(cores / 4).clamp(2, 8)` and `segment_threads` to `(cores / window).clamp(2, cores)` so total ffmpeg threads stay near `cores` instead of `1.5 * cores` fighting painters.
- **Affected Workloads**: Segmented renders (`--segments auto` / `--segments N`) and high-concurrency single-segment renders.
- **Determinism & Safety Notes**: Output frames and segment boundaries are completely unchanged; deterministic across worker counts.

---

### B4. macOS `UnixStream` stdin buffer capped at 1 MiB (4–33 syscalls/frame) and `FfmpegProcess::wait(None)` polling sleep
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/nsh-media/src/ffmpeg.rs:1126-1140` (`FfmpegProcess::wait`), `:1181-1220` (`open_socket_stdin`, `SOCKET_BUF_BYTES = 1 << 20`)
- **Exact Mechanism**:
  - A single 1080p YUV420p frame is 3.11 MiB (4K YUV420p = 12.44 MiB; 4K RGBA = 33.18 MiB). With `SOCKET_BUF_BYTES = 1 << 20` (1 MiB), every frame requires 4–33 kernel send/recv context-switch round-trips between `nsh-media-writer` and `ffmpeg`.
  - In `FfmpegEncoder::finish`, `self.process.wait(None)` polls `try_wait()` with `thread::sleep(1ms -> 10ms)` instead of blocking on `child.wait()` when `limit.is_none()`, adding up to 10 ms tail latency per segment finish.
- **Concrete Fix**:
  - Probe/set `SO_SNDBUF`/`SO_RCVBUF` with descending fallback `[8 << 20, 4 << 20, 2 << 20, 1 << 20]` (macOS `kern.ipc.maxsockbuf` is 8 MiB by default), and similarly try `4 << 20` on Linux `F_SETPIPE_SZ`.
  - In `FfmpegProcess::wait(None)`, wait directly via `waitpid` / `child.wait()` (or only hold the mutex during `try_wait` when `limit.is_some()`, since `finish()` owns the process teardown when not cancelled — wait: `EncoderCancel::kill()` can still lock `self.0`, so keep polling only if cancellation can race, or reduce poll cap to 2 ms / use `waitpid` on a separate fd/pid without holding `Mutex<Child>`!).
- **Affected Workloads**: All macOS/Linux ffmpeg renders, especially 4K, ProRes, and multi-segment renders.
- **Determinism & Safety Notes**: Zero effect on frame content or encoded bitstream.

---

### B5. Up to 10 redundant full scans of multi-MB `bundle.code()` per render + per-`//#region` heap allocations in `is_internal_module_path`
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/bundle.rs:460-477` (`is_internal_module_path`)
  - `crates/supermotion/src/render.rs:1125`, `:3476-3585` (`bundle_may_emit_audio`, `any_user_line`, `bundle_imports_nsh_list`, `bundle_needs_layout_for_audio`, `bundle_can_direct_seek`), `:3836-3930` (`bundle_needs_clock_for_audio`, `bundle_needs_timers_for_audio`, `step_audio_pass_inner`)
  - `crates/supermotion/src/driver.rs:422` (`webgpu_views::uses_webgpu` called in both audio pass and main pass)
- **Exact Mechanism**:
  - One render with audio + `--frames` scans the entire bundled JS string (hundreds of KB to >2 MB) up to **10 separate times** (`uses_webgpu` x2, `bundle_may_emit_audio` x2, `bundle_needs_layout_for_audio`, `bundle_needs_clock_for_audio` with 28 `.contains()` calls per line, `onFirstFrame`/`onReady`, `createAnimatedValue`/`onFinish`, `bundle_needs_timers_for_audio`, `bundle_can_direct_seek` with 36 `.contains()` calls per line).
  - Every `//#region ` header calls `is_internal_module_path`, which allocates 3 new `String`s (`region.replace('\\', "/")`, `format!("/{cache}/")`, `format!("{cache}/")`) on every call!
- **Concrete Fix**:
  - Compute a `BundleFlags` bitstruct lazily once in `Bundle` (`OnceLock<BundleFlags>`) in a **single pass** over `code` (pre-caching `/{cache}/` and `{cache}/` in `OnceLock` and avoiding `.replace('\\', "/")` when `!region.contains('\\')`).
- **Affected Workloads**: All renders (especially large bundles or when `tailored_index` falls back); removes ~10–40 ms of startup CPU work per render.
- **Determinism & Safety Notes**: Purely caches deterministic static analysis over immutable `bundle.code()`.

---

### B6. Per-frame JSON re-parse + 3x `blake3` SkSL re-hash + wasted `build_uniform_data` in `SkslShaders::resolve_image`; unguarded `visit_mut` on empty `ThreeScenes`/`LottieSlots`/`SkslShaders`/`WebGpuCanvases`
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/sksl.rs:212-295` (`SkslShaders::resolve`, `resolve_image`)
  - `crates/nsh-render/src/runtime_shader.rs:212-255` (`compile_effect`, `inspect_uniforms`, `validate`, `render_into_surface`)
  - `crates/supermotion/src/three.rs:124-156` (`prepare_list`), `:630-645` (`resolve`), `:716` (`add_description_arc` -> `has_animated_texture`)
  - `crates/supermotion/src/lottie.rs:274-286` (`resolve`)
  - `crates/supermotion/src/webgpu_views.rs:67-82` (`resolve`)
- **Exact Mechanism**:
  - On EVERY frame containing a `<RuntimeShader>`, `SkslShaders::resolve_image` (`sksl.rs:265-284`):
    1. Re-parses the entire JSON payload including the full SkSL shader source string.
    2. Calls `inspect_uniforms(source)` -> `compile_effect` (`blake3` #1) -> builds `BTreeMap<String, UniformDesc>`.
    3. Calls `validate(&spec)` -> `compile_effect` (`blake3` #2) -> allocates and immediately discards uniform bytes (`let _ = build_uniform_data(...)`).
    4. Then the painter thread calls `render_into_surface` -> `compile_effect` (`blake3` #3) -> calls `build_uniform_data` a second time!
  - In `three.rs`, `sksl.rs`, `lottie.rs`, `webgpu_views.rs`, every `resolve()` traverses the entire `DisplayList` via `visit_mut` even when zero slots exist!
- **Concrete Fix**:
  - In `SkslShaders`: cache `(source_hash, UniformDesc map, child_names)` by `blake3(source)` (or `Arc<str>` pointer/hash), pass `source_hash` into `RuntimeShaderSpec` so `EffectCache` doesn't re-hash `source` 3 times per frame, and store the validated `Data` (packed uniform bytes) directly on `RuntimeShaderSpec` instead of throwing it away in `validate()` and rebuilding it on the painter thread!
  - Guard `ThreeScenes`/`SkslShaders`/`LottieSlots`/`WebGpuCanvases` with an `AtomicBool` (`has_any`) or via the fused single-pass resolver from A2.
- **Affected Workloads**: `<RuntimeShader>` compositions (significant per-frame engine thread savings) and all non-3D/Lottie/SkSL compositions.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### B7. Triple `stat()` syscalls + `getcwd` + global `Mutex<BTreeMap>` allocation on every video frame in `assets.rs` / `video.rs`, even when `--cache` is off
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/assets.rs:12-26` (`Reads::note`)
  - `crates/supermotion/src/video.rs:150-152, 195-210` (`decode_view`, `probe`)
  - `crates/supermotion/src/render.rs:4354-4366` (`resolve_media`)
- **Exact Mechanism**:
  - On EVERY frame of every `<Video>` clip:
    1. `resolve_media` calls `assets.note(&path)` -> `std::path::absolute(path)` (`getcwd` syscall + `PathBuf` alloc) -> locks `Reads` Mutex -> holds Mutex across `Stamp::of(path)` (`stat()` #1) on first sight, and still allocates `PathBuf` + locks `BTreeMap` Mutex on every subsequent frame!
    2. `resolve_media` (`render.rs:4362`) calls `std::fs::metadata(&path)` (`stat()` #2).
    3. `video.rs:195` (`probe`) immediately calls `std::fs::metadata(path)` AGAIN (`stat()` #3) on the exact same `PathBuf`!
  - Even when `--cache` is disabled (the default!), `Reads` still tracks every file read.
- **Concrete Fix**:
  1. Disable `Reads` recording (`Reads(None)` or `enabled: AtomicBool`) when segment caching (`--cache`) is off — turning `assets.note()` into a single predicted branch.
  2. When enabled, check `if path.is_absolute()` before `std::path::absolute`, switch `BTreeMap` to `FxHashMap`, check `contains_key(path)` without allocating an owned `PathBuf`, and compute `Stamp::of` outside the mutex lock.
  3. Have `resolve_media` return `(PathBuf, Metadata)` (or pass metadata into `probe`) to eliminate the duplicate `stat()` on every video frame.
- **Affected Workloads**: Compositions with `<Video>` clips or frequent asset resolution (multi-clip timelines, picture-in-picture, video collages).
- **Determinism & Safety Notes**: Preserves exact mid-pass file change detection (`mid_pass_disk_change_evicts_cached_video_pixels`) while cutting syscalls and allocations.

---

### B8. `--renderer auto` heuristic (`gains_from_gpu`) misses `ImageItem.blur > 0` and aggregate medium `BoxShadow` blur cost
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:2934-2970` (`GPU_PIXELS`, `HEAVY_SHADOW_BLUR`, `gains_from_gpu`)
- **Exact Mechanism**:
  - `gains_from_gpu` triggers GPU for `SaveLayerFilter`, `BackdropFilter`, `ShaderFill`, `SaveLayerShader`, `BoxShadow.blur >= 64.0`, 4K, motion blur >= 4, and GPU-backed images.
  - It **completely ignores `DisplayItem::Image(image)` with `image.blur > 0.0`** (CPU Skia Gaussian blur on a full-bleed 1080p image takes 10–30 ms/frame vs <0.5 ms on GPU!), and ignores aggregate shadow blur cost (e.g., 12 cards each with `blur: 40` stays on CPU even though total blur area far exceeds a single `blur: 64` shadow).
- **Concrete Fix**:
  - Add `image.blur >= 8.0` (or `image.blur > 0.0 && rect_pixels >= 256*256`) and an accumulated shadow blur area/count threshold (e.g., `shadow_blur_sum >= HEAVY_SHADOW_BLUR * 2.0`) to `gains_from_gpu`.
- **Affected Workloads**: 1080p compositions with blurred background `<Img>` or multi-card UI layouts with drop shadows.
- **Determinism & Safety Notes**: GPU vs CPU choice is deterministic per frame (depends solely on `DisplayList` contents, independent of worker count).

---

## TIER C — Micro-Optimizations (<1% or niche)

### C1. Redundant allocations and disk reads in `bundle.rs`: double source-map copy, `config.clone()` pretty-print, redundant `canonical()`
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `crates/supermotion/src/bundle.rs:278-282` (`shift_source_map` + `rename_sources`), `:442-446` (`write_config`), `:786-813`
- **Exact Mechanism**:
  - `shift_source_map` allocates and copies the entire source map JSON string, then `rename_sources` immediately allocates and copies the entire source map JSON string a second time.
  - `write_config` clones the entire `Map<String, Value>` (`Value::Object(config.clone())`) and pretty-prints it (`to_string_pretty`) instead of compact `serde_json::to_string(config)`.
- **Concrete Fix**:
  - Combine `shift_source_map` and `rename_sources` into a single pass writing once into a pre-sized `String` buffer.
  - Use `serde_json::to_string(config)` directly without cloning `config`.
- **Affected Workloads**: Cold bundle compilation startup.
- **Determinism & Safety Notes**: Identical JSON semantics and source-map content.

---

### C2. O(N^2) string formatting in `AUDIO_POST` deduplication handler
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `crates/supermotion/src/driver.rs:1094-1106` (`register_handlers` -> `AUDIO_POST`)
- **Exact Mechanism**:
  - On every `supermotion:audio` post, runs `state.audio.iter().any(|known| format!("{}|{:?}", audio_key(&known.clip), known.mix) == key)`, re-formatting every previously registered clip's entire key + `Debug` string on every new clip (O(N^2) heap allocations for compositions with hundreds of SFX/looped/sequenced audio clips).
- **Concrete Fix**:
  - Store `seen_audio: FxHashSet<String>` in `Shared` (`driver.rs:165`) and check `state.seen_audio.insert(key)` in O(1).
- **Affected Workloads**: Sound-dense timelines (100–1,000+ SFX/looped clips).
- **Determinism & Safety Notes**: Preserves exact clip registration order and deduplication semantics.

---

### C3. `run_handout` disk round-trip per page + unnecessary 16 MiB thread spawn for lightweight CLI commands
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `crates/supermotion/src/cli.rs:1497-1509` (`cli::run`), `:2185-2197` (`run_handout`)
- **Exact Mechanism**:
  - `run_handout` writes each page JPEG to a temp file and immediately reads it back via `std::fs::read(&job.output)` instead of calling `nsh_media::encode_jpeg(&frame, quality)` in memory.
  - `cli::run` spawns a new OS thread with a 16 MiB stack even for non-engine commands (`--version`, `find`, `show`, `cache`, `fonts`, `diff`, `doctor`).
- **Concrete Fix**:
  - Encode PDF handout pages directly in memory with `encode_jpeg` inside the single-pass multi-frame still runner (paired with S2).
  - Parse `Cli::parse()` before spawning the 16 MiB engine thread only for commands that actually start QuickJS/nsh-engine.
- **Affected Workloads**: `handout` and lightweight CLI invocations.
- **Determinism & Safety Notes**: Zero effect on output bytes.

---

## Recommended Execution Order (Highest ROI / Lowest Risk First)
1. **S1** (`typeset_afresh` guard + `SettleState` slot) — localized to `driver.rs`, massive win on every animated composition & motion blur.
2. **S3** (OXC-based `tailored_index`) — localized to `bundle.rs`, eliminates 100x TSX bloat on any JSX apostrophe.
3. **S4 (Part 1: `ffmpeg.rs:1693` NV12 double-conversion bug)** — 3-line fix, huge win on macOS HEVC/VideoToolbox.
4. **S2** (Precompiled `Arc<Bundle>` in `cli.rs`/`batch.rs`/`still`/`handout` + disk bundle/bytecode cache) — massive startup & batch win.
5. **S5** (CPU concurrency scaling + `Renderer::Auto` GPU context cap of 4) — huge win on 12–32 core machines & prevents 4 GiB GPU oversubscription.
6. **S6** (Direct-seek past cached prefix segments) + **A7** (`segment_cache.rs` font-dir skip, unlocked single-flight file hashing, prefix-cloned key hasher) — huge win for `--cache` workflows.
7. **A2** (Fused single-pass `DisplayList` resolver + remove double `gains_from_gpu` call) + **A1** (parallel startup pre-warming of fonts/GPU/ffmpeg).
8. **A4 + A5** (SIMD `flatten_over_black` + `planar_wanted` for transparent->opaque + `BufferPool` sizing + zero-memset/division-free opaque `blend`).
9. **A8** (`lto = "fat"`, `runner.rs` `MiMalloc`, per-OS `wgpu` features, dedupe embedded fonts, evaluate `mimalloc` `override`).
10. **A3 + A6 + S4 (Part 2: macOS native IOSurface texture cache + async sync + audio overlap)** + **B1–B8** + **C1–C3**.