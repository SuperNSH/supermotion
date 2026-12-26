# ROUND 2 AUDIT: Cold-Start Latency, Process Launch, Bundling, Global SipHash Audit, Memory Footprint & Workspace Dependency/Build Optimization

Target workspace: `/Users/hmziq/nsh/motion/.claude/worktrees/speed`
Deduplicated against Round 1 (`01_pipeline_driver` S1–C3, `04_render_cpu` A4/B5/C1, `05_render_gpu` B1, `11_path_bake` PT-05). Every item below is **NEW** and verified directly against source files, `Cargo.lock`, the 89 MB release Mach-O binary, and read-only inspection of the pinned `nsh-* =0.11.0` registry sources (zero NSH modifications suggested).

---

## TIER S — Critical Cold-Start & Bundler Multipliers (Targeting 2x Cold-Start Reduction on `hold` / `simple` / `webgpu` / `4k`)

### CS-01 [S] Eliminate 4–5× Redundant `nsh_base::registry()` (97-Component) Rebuilds & Pass Filtered `ui_sets` (`&[]`) to `nsh-bundler` (Eliminating a 35× Inner `ModuleTable::compiling` Loop!), `compile_bytecode_with`, and `LocalEngine::start`
- **Files & Lines**:
  - `crates/supermotion/src/main.rs:7`
  - `crates/supermotion/src/bundle.rs:120-121` (`Extensions::default`), `146` (`CompileOptions::default`), `248-256`, `282` (`link`)
  - `crates/supermotion/src/render.rs:319`, `409`, `465`, `1100-1103`, `1327`
  - `crates/supermotion/src/review.rs:133`
  - `crates/supermotion/src/driver.rs:509`
  - *(Upstream behavior verified in `nsh-bundler-0.11.0/src/compile.rs:64-68` & `nsh-js-0.11.0/src/lib.rs:117` — no NSH changes needed)*
- **Exact Mechanism**:
  1. `Extensions::default()` constructs `vec![nsh_base::registry(), nsh_webgpu::__nsh_native_module()]` from scratch on every call, building **97 UI component specs** (`nsh/base`'s 80 controls/editors/pickers/tables + `nsh/base/plot`'s 17 chart components, ~1,000+ prop/event specs and `Arc<ComponentSpec>`s).
  2. A single `supermotion render` invokes `Extensions::default()` **4–5 times** (`main.rs:7`, `RenderJob::new` line 319, `review::Source::new` line 133, `CompileOptions::default` line 146, and `render.rs:1327` solely to check `.len() == 2`!), immediately overwriting and dropping 3–4 copies! Even `--help`, `find`, `show`, `cache`, `doctor`, and `diff` eagerly build all 97 components in `main.rs:7` before Clap parses argv.
  3. Worse: `bundle.rs:248-256` converts all 97 components to `Vec<SetDescription>` and passes them into `nsh_bundler::bundle`. Inside `nsh-bundler-0.11.0/src/compile.rs:64-68`, `NativeModules::new(ui_sets)` loops over all ~35 native module specifiers and calls `nsh_js::native_module_exports(spec, ui_sets)` — which reconstructs `ModuleTable::compiling(ui_sets)` **35 times per compile** (`35 × ~100 components ≈ 3,500 component export registrations + HashMap builds`!). Then `compile_bytecode_with` (`bundle.rs:282`) and `LocalEngine::start` (`driver.rs:509`) index all 97 components **two more times**.
  4. Yet **99% of headless video compositions** (`hold`, `simple`, `4k`, etc.) import **neither** `nsh/base` nor `nsh-webgpu` (only `tsx/native-studio-*.tsx` and `tsx/player.tsx` import `nsh/base`; `webgpu.tsx` imports `nsh-webgpu` only).
- **Concrete Fix**:
  1. Cache `Extensions::default()` behind a `static DEFAULT: OnceLock<Extensions>` (or `LazyLock`) and accept `Option<Extensions>` / lazy closure in `cli::run` so non-engine CLI commands (`--help`, `find`, `show`, `cache`, `doctor`, `diff`, `audio beats`, `skill`, etc.) never construct `nsh_base::registry()`. Replace `render.rs:1327` with a `const DEFAULT_UI_SETS: usize = 2` (or `extensions.has_custom_ui_sets()`).
  2. Filter `ui_sets` in `bundle.rs::link()`:
     - **Before `nsh_bundler::bundle()`**: when `tailored_index` succeeds cleanly (saw every static import) and observed no `"nsh/base"` / `"nsh/base/plot"` / `"nsh-webgpu"` import (and `extensions` has no custom user-crate sets beyond defaults), pass `ui_sets = &[]` (or `[nsh-webgpu]` only for `webgpu.tsx`) to `nsh_bundler::bundle()`. When `tailored_index` falls back (`None`), pass cached `SetDescription`s.
     - **After `nsh_bundler::bundle()`**: ALWAYS filter both `ui_sets` and `Bundle.extensions` against `bundled.natives` (Rolldown's exact, exhaustive list of imported native modules!). Thus `compile_bytecode_with` and `LocalEngine::start` receive `&[]` for `hold`/`simple`/`4k` and `[nsh-webgpu]` only for `webgpu`.
- **Affected Workloads**: Every cold start (`hold`, `simple`, `webgpu`, `4k`, `still`, `frames`, `check`, `--help`, `find`, `show`).
- **Determinism & Safety**: 100% bit-identical. `bundled.natives` is exact; pre-bundle filtering is strictly gated on a complete static import scan.

---

### CS-02 [S] Eliminate Runtime Full-SDK Hashing & 70-File Line-by-Line Parsing in `bundle.rs` (`module_cache_name` + `build_index_catalog`) via Build-Time Codegen in `build.rs` + Trim `core_body`
- **Files & Lines**:
  - `crates/supermotion/src/bundle.rs:480-498` (`module_cache_name`), `813-970` (`index_catalog`, `build_index_catalog`, `collect_module_exports`, `collect_source_exports`), `517-539` (`link_module_dir` / `link_modules`)
  - `crates/supermotion/build.rs:7-20`
  - `tsx/index.tsx:29-36`
- **Exact Mechanism**:
  - Note: `bundle.rs:499-539` **already** materializes `TSX_FILES` + `WEBGPU_TSX` once into `$TMPDIR/supermotion-modules-<hash>` and symlinks the two directories on Unix (avoiding 75 file writes per compile on Unix, though Windows still falls back to 75 `create_dir_all` + `hard_link` syscalls instead of an NTFS directory junction).
  - **HOWEVER**, on EVERY cold process launch, `bundle.rs` pays three avoidable costs over static `include_str!` data:
    1. `module_cache_name()` (`bundle.rs:480-498`) computes a **runtime BLAKE3 hash over all ~1.6 MB of embedded static TSX files** (`MODULE_DIRS`) just to compute a constant 16-hex-char directory name!
    2. `build_index_catalog()` (`bundle.rs:830-883`) **parses all 70 embedded `TSX_FILES` (~1.6 MB, ~45,000+ lines) line-by-line at runtime** inside `OnceLock`, allocating ~70 `FxHashSet<String>`s and thousands of heap `String`s (`format!("{module}.ts")`, `to_owned()`, `block.replace(...)`) on every cold CLI render!
    3. `tsx/index.tsx:29-36` unconditionally imports `./bake.ts` (7.3 KB), `./gain.ts` (16 KB), `./math.ts` (13 KB), `./kit.ts` (3 KB), `./style.ts` (0.9 KB), and `./host.ts` (9.4 KB) into `core_body` (26 KB) — forcing **76 KB of SDK TypeScript** through Rolldown/OXC transform, `nsh-bundler`'s OXC `calls_host` + `SemanticBuilder` pass, `NativeUse` OXC parse, AND QuickJS bytecode compilation on EVERY minimal scene (`hold`, `simple`, `4k`, `webgpu`), even when `bake.ts` + `gain.ts` + `kit.ts` (26.3 KB, >34% of core) are completely unused!
- **Concrete Fix**:
  1. Compute `const MODULE_CACHE_NAME: &str` (BLAKE3 digest over `MODULE_DIRS`), `const CORE_BODY: &str`, `const REEXPORTS: &[&str]`, and a sorted `const EXPORT_TO_CLAUSE: &[(&str, u16)]` lookup table **at compile time in `crates/supermotion/build.rs`** (emitting `cargo:rerun-if-changed=../../tsx`). Runtime startup drops to **0 ns / 0 heap allocations / 0 MB scanned**.
  2. Split `gain.ts` (`Audio`), `bake.ts` (`declareBakes`), and `kit.ts` (`mediaInfo`) out of unconditional `core_body` in `tsx/index.tsx` (or emit a `CORE_BODY_MINIMAL` variant when user files don't reference `Audio`/`bakes`/`calculateMetadata`), cutting bundled JS input size for minimal compositions by ~35% across all 4 bundler/QuickJS passes.
  3. On Windows (`link_module_dir`), use NTFS directory junctions (no admin/Developer Mode required) instead of 75+ per-file hard links.
- **Affected Workloads**: Every cold compile (`hold`, `simple`, `webgpu`, `4k`, `still`, `frames`).
- **Determinism & Safety**: 100% deterministic; `build.rs` rerun directives guarantee build-time tables match embedded TSX.

---

### CS-03 [S] Defer ALL Source-Map Processing Until an Error Occurs + Pass `Strip::Source` to `nsh_js::compile_bytecode_with`
- **Files & Lines**:
  - `crates/supermotion/src/bundle.rs:273-294` (`prelude`, `shift_source_map`, `rename_sources`, `compile_bytecode_with`), `778-811`
  - `crates/supermotion/src/driver.rs:290-305` (`Sink::report_error`), `500-530`
  - `crates/supermotion/src/app_log.rs:196-225`
  - *(Verified in `nsh-engine-0.11.0/src/script.rs:410-412`, `nsh-engine-0.11.0/src/lib.rs:1021`, and `nsh-js-0.11.0/src/bytecode.rs:28-44`)*
- **Exact Mechanism**:
  1. Round 1 C1 noted the double copy in `shift_source_map` + `rename_sources`, but inspecting `nsh-engine-0.11.0/src/script.rs:410-412` reveals the bigger win: `host.set_source_mapper(...)` is `#[cfg(debug_assertions)]`-only! In release builds, `nsh-engine` **NEVER touches the source map unless an uncaught JS exception or unhandled rejection happens**. Yet `bundle.rs:277-281` eagerly byte-scans the entire multi-MB Rolldown source map JSON (including megabytes of `sourcesContent` that `nsh-engine`'s `ParsedMap` immediately throws away!) TWICE and allocates TWO multi-MB `String`s on every single render.
  2. `bundle.rs:282` calls `nsh_js::compile_bytecode_with(&code, false, &ui_sets)`. In `nsh-js-0.11.0/src/bytecode.rs:28-48`, `false` converts to `Strip::Nothing` (`strip_source: false, strip_debug: false`), which embeds the **entire JS source text of every function** inside the serialized QuickJS bytecode! `nsh_js::Strip::Source` (`strip_source: true, strip_debug: false`) strips function source text while **preserving exact `bundle.js:LINE:COL` line/column tables** for stack traces and source-map symbolication.
- **Concrete Fix**:
  1. On release builds (or unconditionally), do NOT call `shift_source_map` / `rename_sources` / `engine.with_source_map(...)` eagerly. Retain `(raw_source_map: Option<Arc<str>>, prelude_lines, scratch_dir, app)` lazily on `Bundle` and symbolicate **only on error** in `Driver`'s `Sink::report_error` + `app_log` (for `target: "js"`) via the public `nsh_engine::symbolicate(&map, &msg)`!
     - *(Alternative if keeping `engine.with_source_map`: emit `prelude` as `./prelude.js` imported first in `wrapper.tsx` so `prelude_lines == 0` and `shift_source_map` disappears completely, and strip `sourcesContent` + `names` while renaming `sources` in a single pass — shrinking map size & RAM by 85–95%.)*
  2. Change `bundle.rs:282` from `compile_bytecode_with(&code, false, &ui_sets)` to `compile_bytecode_with(&code, nsh_js::Strip::Source, &ui_sets)` (confirming no TSX code inspects `fn.toString()`). Reduces bytecode size, QuickJS `JS_WriteObject`/`JS_ReadObject` time, and on-disk bytecode cache size by ~30–40%.
- **Affected Workloads**: Every render (`hold`, `simple`, `webgpu`, `4k`, `three3d`, `still`).
- **Determinism & Safety**: 100% bit-identical frames; error stack traces remain fully symbolicated.

---

### CS-04 [S] Eliminate Eager 11-Font TTF Parsing (2.0 MB), `Stepper::preloader` Full `Painter`, Double `FontSet` Init in `lane_painter` (18 `FontSet`s/Render!), and 2.0 MB Font Heap Copy
- **Files & Lines**:
  - `crates/nsh-render/src/fonts.rs:21-33` (`BUNDLED`), `413-436` (`FontSet::new`), `686-700` (`bundled_faces`)
  - `crates/nsh-render/src/painter.rs:176-214` (`Painter::new`), `242-248` (`set_font_registry`)
  - `crates/nsh-render/src/text.rs:106-116` (`SkiaTextEngine::with_fonts`)
  - `crates/supermotion/src/render.rs:2707-2709` (`Stepper::preloader = Painter::new()`), `3003-3007` (`lane_painter`)
- **Exact Mechanism** *(all four issues below are NEW beyond Round 1 `04_render_cpu` A4)*:
  1. **`Stepper::preloader` (`render.rs:2707`) allocates a full `Painter::new()`** solely to call `image_path()` and `preload()` — it NEVER paints or shapes text, yet eagerly compiles `PLUS_DARKER_SKSL` and constructs a `FontSet` + `TypefaceFontProvider` + `FontCollection`!
  2. **`lane_painter` (`render.rs:3003-3007`) constructs `FontSet` TWICE per worker**: `Painter::new()` builds `FontSet::new(false)`, and 2 lines later `painter.set_font_registry(fonts)` (`painter.rs:243`) **discards it and builds a brand-new `FontSet::new(registry.system_fonts())`**! Across 8 workers + `SkiaTextEngine` + `preloader`, cold start constructs **18 `FontSet` + `TypefaceFontProvider` + `FontCollection` instances** (registering 11 faces each = 198 typeface registrations!).
  3. **`bundled_faces()` (`fonts.rs:686-700`) eagerly parses ALL 11 embedded TTF fonts (2.0 MB)** via CoreText/FreeType (`Inter` ×3, `JetBrains Mono` ×2, `Newsreader` ×3, `Oswald` ×1, `Space Grotesk` ×2) on EVERY cold render — even though `hold`, `simple`, `webgpu`, and `4k` ONLY use `Inter` (8 unused fonts parsed on every run!), and zero-text scenes pay for all 11!
  4. **`manager.new_from_bytes(bytes, None)` (`fonts.rs:692`) copies all 2.0 MB of `'static` TTF bytes** into Skia's heap (`SkData::MakeWithCopy`), whereas `skia_safe::Data::new_with_owner(bytes)` (`nsh-skia-safe-0.158.0/src/core/data.rs:105`) accepts `&'static [u8]` safely with **zero copy**!
- **Concrete Fix**:
  1. Replace `Stepper::preloader: Painter` with a dedicated `ImagePreloader` holding only `(asset_root, asset_files, ImageStore)` — zero Skia fonts/SkSL!
  2. Make `FontSet` lazy (`OnceCell<FontSet>`) inside both `Painter` and `SkiaTextEngine`, and add `Painter::with_fonts(registry)` so `lane_painter` never double-constructs a `FontSet` (and workers/scenes that draw no text create 0 `FontSet`s!).
  3. Split `BUNDLED` into **5 per-family `OnceLock`s** (`Inter`, `JetBrains Mono`, `Newsreader`, `Oswald`, `Space Grotesk`), parsing each TTF via zero-copy `manager.new_from_data(Data::new_with_owner(bytes), None)`. Register `Inter` initially; lazily parse & register any other bundled family only when `FontSet::resolve()` matches its name (case-insensitive check against the 5 family names) or when `uncovered_char()` misses `Inter`.
- **Affected Workloads**: Every cold start (`hold`, `simple`, `webgpu`, `4k`, `still`, `three3d`), especially macOS CoreText & Linux Fontconfig.
- **Determinism & Safety**: 100% bit-identical; `Inter` is always loaded first and any requested/fallback bundled family is registered identically before paragraph shaping.

---

### CS-05 [S] Eliminate Synchronous `ffmpeg -hide_banner -encoders` Subprocess Spawn (20–50ms) + Uncached 26-Dir `$PATH` Scans on Cold Start
- **Files & Lines**:
  - `crates/nsh-media/src/ffmpeg.rs:40-65` (`ffmpeg_installed`, `installed`, `ffmpeg_encoders`), `1082-1102` (`resolve_hardware`)
  - `crates/supermotion/src/render.rs:1131`, `1279`, `1449`, `2338`, `2485-2489` (`yuv_layout`)
  - `crates/supermotion/src/cli.rs:2017`
- **Exact Mechanism**:
  1. `ffmpeg_encoders()` (`ffmpeg.rs:53-65`) synchronously forks & execs `ffmpeg -hide_banner -encoders` (loading ~30 Homebrew dynamic libraries = **20–50 ms** on macOS!) on every cold render that hits `resolve_hardware()` for HEVC, `hevc-alpha`, H.264 on <8 cores, or `--crf` VideoToolbox warning checks (`cli.rs:2017`).
  2. `ffmpeg_installed()` (`ffmpeg.rs:40-50`) is **completely uncached**: every call splits `$PATH` (26 directories on this dev machine) and runs `stat()` across `$PATH` until found — invoked 2–4× per render (`render.rs:1131`, `1279`, `check_subtitles`, etc. = 26–104 redundant `stat()` syscalls).
  3. `encoder.validate()` is called **2–3 times** per render (`render.rs:1449`, `render.rs:2338`, and inside `AppleEncoder::new` / `FfmpegEncoder::spawn`).
- **Concrete Fix**:
  1. Persist `ffmpeg_encoders()` in a tiny cache file (`.supermotion/cache/ffmpeg-encoders.json` or OS cache dir) keyed by `(canonical_ffmpeg_path, file_len, mtime)` — replacing a 20–50ms process spawn with one `stat()` + tiny read (~50µs), automatically invalidated whenever `ffmpeg` changes.
  2. Memoize `ffmpeg_installed()` in-process (keyed on `(FFMPEG, PATH)` env vars) so `$PATH` is walked at most once.
  3. Deduplicate `encoder.validate()` across `render.rs:1449` and `2338`.
- **Affected Workloads**: Every cold HEVC / `hevc-alpha` / <8-core H.264 render; all renders on long `$PATH`s.
- **Determinism & Safety**: Read-only capability probe; safe auto-invalidation on binary path/mtime/size change.

---

## TIER A — Major Cold-Start, Thread/GPU Init, Binary Size, SipHash & Dependency Wins

### CS-06 [A] Eliminate Nested Double 16 MiB Thread Spawns, Bypass Paint Workers for `Task::Duplicate`, Lazy-Spawn Workers, and Restrict macOS `wgpu` Probe to `Backends::METAL`
- **Files & Lines**:
  - `crates/supermotion/src/cli.rs:1538-1552` (`cli::run` 16 MiB `"supermotion-command"` thread)
  - `crates/supermotion/src/render.rs:1012-1055` (`spawn` 16 MiB `"supermotion-engine"` thread), `1571-1583`, `1901`, `2195-2240` (`Lanes::start`)
  - `crates/nsh-render/src/gpu.rs:247-255` (`backend_order`)
- **Exact Mechanism**:
  1. Beyond Round 1 C3 (lightweight CLI commands), **even `supermotion render` spawns TWO nested 16 MiB stack threads**: `cli::run` spawns `"supermotion-command"` (16 MiB stack) which immediately calls `render::spawn` spawning a SECOND `"supermotion-engine"` thread (another 16 MiB stack) while `"supermotion-command"` idles in a `recv_timeout(20ms)` loop!
  2. `Lanes::start` (`render.rs:2195-2240`) eagerly spawns all `concurrency` (default 8) paint OS threads BEFORE stepping frame 0, AND sends every `Task::Duplicate` (80% of frames in `hold` = 120 of 150 frames!) through the paint-worker channel just to wake a worker thread so it can call `sink.duplicate(index)`.
  3. `nsh-render/src/gpu.rs:254` sets `backend_order()` on macOS (`else` branch) to `wgpu::Backends::PRIMARY | wgpu::Backends::GL` — forcing `wgpu::Instance::new()` on `webgpu` and `4k` cold starts to probe Vulkan (`dlopen` MoltenVK/libvulkan) AND OpenGL/EGL in addition to Metal!
- **Concrete Fix**:
  1. Run `cli::run_command` directly on the main thread for `Render`/`Still`/`Frames`/`Bench`/`Batch` (whose `render::spawn` already creates the 16 MiB `"supermotion-engine"` thread), spawning a 16 MiB thread only for commands that directly host `LocalEngine` on the calling thread (`Compositions`, `Inspect`, `Timeline`, `Dev`, `Check`, `Strip`, `Audio Analyze/At`, `Preview`, `StudioHost`).
  2. Dispatch `Task::Duplicate` directly to `sink.duplicate(index)` on the engine thread (zero worker wakeups; `OrderedWriter` already orders by `index`), and spawn paint worker threads lazily on demand up to `concurrency` as unique `Task::Paint`/`Task::Blend` tasks queue up (so `still` and `hold` avoid spawning idle OS threads + `Painter`s).
  3. Add `else if cfg!(target_os = "macos") { vec![wgpu::Backends::METAL] }` in `nsh-render/src/gpu.rs:254`.
- **Affected Workloads**: `hold`, `simple`, `webgpu`, `4k`, `still`, all CLI commands.
- **Determinism & Safety**: 100% bit-identical (`OrderedWriter` guarantees strict frame-index ordering; Ganesh on macOS only supports Metal).

---

### CS-07 [A] Deduplicate ~2.0 MB of Triple-Embedded TTF Fonts & Zstd-Compress 4.1 MB of Cold-Only Embedded Assets (Shrinking 89 MB Binary & Cold-Start Page Faults)
- **Files & Lines**:
  - `crates/supermotion/src/studio_edits/mod.rs:44-50` (**771 KB** duplicate `include_bytes!` of 5 TTFs — comment on line 44 is outdated; `nsh_render::bundled_font_files()` is already `pub` at `nsh-render/src/fonts.rs:53`!)
  - `crates/supermotion-3d/src/text3d.rs:20-22` (**1.22 MB** duplicate `include_bytes!` of `Inter-{Regular,SemiBold,Bold}.ttf`)
  - `crates/supermotion/src/preview.rs:35-138` (**1.8 MB** of 104 uncompressed `native-studio-*.ts/tsx` files, only used by `preview`)
  - `crates/supermotion/build.rs:22-66` (**676 KB** `registry/` + **464 KB** `exact.html`/`studio/`), `catalogue.rs:4-15` (**604 KB**), `skill.rs:5-16` (**392 KB**), `init.rs:113-136` (**180 KB**)
- **Exact Mechanism**:
  - `size -m target/release/supermotion` shows an **89 MB** release binary with **19.1 MB in `__TEXT,__const`** (plus 59.7 MB `__text` and 8.2 MB unwind tables).
  - Bundled TTF fonts are embedded 2–3× across crates (~2.0 MB duplicate `.rodata`), and **4.1 MB of cold-command-only UTF-8 text** (`native-studio`, `registry`, `catalogue`, `exact.html`, `skills`, `templates`) sits uncompressed in `__TEXT,__const`, increasing binary size, download time, and macOS cold-start mmap/AMFI/dyld footprint.
- **Concrete Fix**:
  1. Have `studio_edits::bundled_font` look up bytes from `nsh_render::bundled_font_files()`. Pass Inter font bytes into `supermotion-3d` from `nsh-render` (gating `supermotion-3d`'s own `include_bytes!` behind an opt-in standalone feature disabled in workspace builds).
  2. Zstd-compress the 4.1 MB of cold-only text bundles in `build.rs` (3.5–4.5× ratio → ~1.0 MB, using `zstd` which is already a dependency), lazily decompressing only when `preview`, `add`, `find`, `show`, `skill`, or `init` executes.
- **Affected Workloads**: Binary size (~5 MB saved), cold-start page-fault/code-signing overhead, install footprint.
- **Determinism & Safety**: 100% lossless and bit-identical.

---

### DEP-01 [A] Workspace Dependency, Feature & Build Profile Optimizations (`flate2`/`png` `zlib-rs`, `jpeg-encoder/simd`, `blake3/rayon`, `zstd` Minimal Features, `symphonia/opt-simd`, and `panic = "abort"` Safety Audit)
- **Files & Lines**:
  - `Cargo.toml:28` (`blake3`), `31` (`flate2`), `41` (`png`), `48` (`jpeg-encoder`), `77` (`zstd`), `78` (`symphonia`), `89-93` (`[profile.release]`)
  - `crates/nsh-render/src/gpu_view.rs:233`, `crates/supermotion/src/exact.rs:3359`, `crates/supermotion/src/studio_host/protocol.rs:284` (`catch_unwind` sites)
- **Exact Mechanism & Concrete Fixes** *(all NEW beyond Round 1 A8's `lto = "fat"`, `mimalloc/override`, and `wgpu` backends)*:
  1. **`flate2` + `png` explicit `zlib-rs`**: `Cargo.toml:31,41` specifies `flate2 = "1"` (enabling default `rust_backend`/`miniz_oxide`, compiling BOTH `miniz_oxide 0.8.9` and `0.9.1`!) and `png = "0.18"` without `zlib-rs`. Change to:
     - `flate2 = { version = "1", default-features = false, features = ["zlib-rs"] }`
     - `png = { version = "0.18", features = ["zlib-rs"] }`
     Guarantees SIMD-accelerated `zlib-rs` (2–4× faster deflate/inflate for PNG stills/sequences, `.lottie` zip extraction, and gzip reads) across ALL workspace crates and standalone tests, and stops `flate2` from pulling `miniz_oxide`.
  2. **`jpeg-encoder` `simd` feature**: `Cargo.toml:48` has `jpeg-encoder = "0.7"` (`default = ["std"]`, **`simd` is OFF**!). Verified in `jpeg-encoder-0.7.1/src/avx2/{ycbcr.rs,fdct.rs}` that `simd` is pure fixed-point integer AVX2 (`jfdctint-avx2`), bit-identical to scalar integer math! Change to `jpeg-encoder = { version = "0.7", features = ["simd"] }` for 2–3× faster x86_64 JPEG encoding (`still`, `handout`, `frames --format jpeg`).
  3. **`blake3` `rayon` feature**: Verified `blake3 1.8.9` already auto-enables NEON (aarch64) and SSE4.1/AVX2/AVX-512 asm (x86_64), and `rayon-core` is **already in `Cargo.lock`** (via `rolldown`). Enabling `blake3 = { version = "1", features = ["rayon"] }` unlocks `Hasher::update_rayon` (for inputs ≥128 KB) in `segment_cache.rs` (multi-GB video file hashing), `bake/mod.rs` (up to 512 MB bake payload hashing), and `render.rs` (33 MB 4K `--frame-hashes`) — 3–6× faster, 100% bit-identical BLAKE3 Merkle tree!
  4. **`zstd` drop unused default features + route to Rust allocator**: `zstd` is called in **one line** workspace-wide (`kit/tex.rs:452`: `zstd::decode_all(MATH_FONTS)`). Yet `Cargo.toml:77` has `zstd = "0.14"` enabling `default = ["legacy", "arrays", "zdict_builder"]` (compiling legacy v0.1–v0.7 decoders & dictionary trainer C code into the binary!). Change to `zstd = { version = "0.14", default-features = false, features = ["with-rust-allocator"] }` — shrinks binary and routes zstd C allocations through `mimalloc`.
  5. **`symphonia` `opt-simd` (with determinism caveat)**: `Cargo.toml:78` disables `default-features` and omits `"opt-simd"` (`opt-simd-sse`, `opt-simd-avx`, `opt-simd-neon`), leaving MP3/AAC/Vorbis IMDCT on scalar fallback (`symphonia-core/src/dsp/mdct/mod.rs:12-23`). Adding `"opt-simd"` accelerates audio decode via `rustfft` SIMD. **Determinism caveat**: `rustfft` f32 SIMD is bit-identical across worker counts on one architecture, but x86_64 vs aarch64 audio PCM may differ by ±1 LSB (verify cross-arch audio hash tests before enabling).
  6. **`panic = "abort"` SAFETY AUDIT (DO NOT BLINDLY ENABLE)**: `__eh_frame` + `__gcc_except_tab` + `__unwind_info` total **8.19 MB** (9.2% of the 89 MB binary), **but 3 active `std::panic::catch_unwind` boundaries exist**: `nsh-render/src/gpu_view.rs:233`, `supermotion/src/exact.rs:3359`, and `supermotion/src/studio_host/protocol.rs:284`. Enabling `panic = "abort"` would turn those guarded catches into hard aborts unless refactored first.
  7. **Verified non-issues (do not chase)**: `blake3` NEON/AVX2 is already active (`pure` off); `moxcms` AVX/SSE/NEON LUTs are already default-on; `glam 0.30` uses SSE2/NEON by default (`fast-math` must stay off for determinism; the 4 `glam` versions in `Cargo.lock` come from `nalgebra 0.35` via `rapier3d`); `rapier3d`'s `enhanced-determinism` must stay on.

---

### HASH-01 [A] Workspace-Wide `std::collections::HashMap` / `HashSet` (SipHash-1-3) Replacement Audit
Complete inventory of EVERY remaining SipHash `std::collections::HashMap`/`HashSet` across `crates/*/src/**/*.rs` (excluding files already aliasing `FxHashMap` like `painter.rs` & `tree.rs`). None rely on iteration order for frame determinism; `rustc-hash` is already a workspace dependency.

| Priority | File & Exact Lines | Field / Local & Key Type | Hotness & Recommended Replacement |
| :--- | :--- | :--- | :--- |
| **Hot** | `crates/nsh-render/src/gpu_view.rs:34` | `DRAWN`: `Mutex<HashMap<usize, (Weak<Pixels>, wgpu::Texture)>>` | **Per-frame** `<GpuView>` lookup under global `Mutex` on integer ptr key → `FxHashMap<usize, ...>` |
| **Hot** | `crates/supermotion/src/webgpu_views.rs:25,65` | `PRESENTED`: `Mutex<HashMap<usize, ...>>`; `shown: HashMap<u32, Shown>` | **Per-frame** WebGPU `<Canvas>` lookup (under global `Mutex` + per-canvas) → `FxHashMap<usize, ...>` + `FxHashMap<u32, Shown>` (or small `Vec<(u32, Shown)>`) |
| **Hot** | `crates/nsh-render/src/runtime_shader.rs:183,189` | `EffectCache.entries: HashMap<[u8; 32], CachedEffect>` | **Per-frame** `<RuntimeShader>` lookup hashing an ALREADY-cryptographic BLAKE3 `[u8; 32]` with SipHash! → `FxHashMap<[u8; 32], ...>` or tiny linear `Vec` (bounded by `EFFECT_CACHE_LIMIT`) |
| **Hot** | `crates/nsh-render/src/lottie/text.rs:39-40,108,137,813` | `FontBook.{faces: HashMap<String, _>, glyphs: Mutex<HashMap<GlyphKey, _>>}`; `Selector::weights` `memo: HashMap<usize, [f64; 3]>` | **Per-character per-frame** under `Mutex` → `FxHashMap` for `faces`/`glyphs`; dense `Vec<Option<[f64; 3]>>` of len `total` for `memo` (0 hashing; cross-ref LOT-16 for line 813) |
| **Hot** | `crates/supermotion/src/video.rs:33,98,107-108` | `sources: HashMap<PathBuf, Probed>`; `resolved: HashMap<(PathBuf, usize, View), ResolvedFrame>` | **Per-video-frame** lookup → `FxHashMap` |
| **Hot** | `crates/supermotion/src/driver.rs:313` | `replace_sent_texts`: `places: HashMap<u32, (usize, usize)>` | **Per-frame** allocated on `typeset_afresh` for `u32` node IDs → `FxHashMap::with_capacity_and_hasher(...)` |
| **Hot** | *(Cross-refs already in R1)* | `nsh-render/src/fonts.rs:403,408` (R1 `04_render_cpu` B5); `supermotion-3d/src/path/photons.rs:33,85` (R1 `11_path_bake` PT-05) | Already audited in Round 1 (`FxHashMap` + ASCII fast-path) |
| **Med** | `crates/nsh-render/src/lottie/parse.rs:102-105,258,264,274` | `Reader.{assets, comps, images, active}` + per-comp `numbers: HashMap<i64, usize>` | **Per-layer** during Lottie JSON load → `FxHashMap` / `FxHashSet` |
| **Med** | `crates/supermotion-3d/src/gltf_model.rs:74-75` & `gltf_material.rs:56-57` | `decoded: HashMap<(usize, bool), Texture>`; `sampled: HashMap<SamplerKey, Arc<Texture>>` | **Per-texture** during glTF load → `FxHashMap` |
| **Med** | `crates/supermotion/src/kit/mod.rs:52` | `KitAnswers(Arc<Mutex<HashMap<String, Arc<OnceLock<Answer>>>>>)` | **Per-`useKit` call** under global `Mutex` → `FxHashMap` |
| **Med** | `crates/supermotion/src/kit/tex.rs:137,446-454` | `CACHE: Mutex<HashMap<String, Value>>`; `FACES: HashMap<FontId, Face>` | **Per-glyph** TeX layout (`FontId` is a small enum/id!) → `FxHashMap` (or dense array for `FACES`) |
| **Med** | `crates/supermotion/src/review.rs:1041,1079` | `Ledger.open: HashMap<..., usize>`; `TextChecker.drawn: HashMap<char, bool>` | **Per-char per-frame** in `supermotion check` → `FxHashMap` + `[u8; 128]` ASCII fast table for `drawn` |
| **Med** | `crates/supermotion/src/props.rs:142-144,268` | `Module.{types, values, imports}`; `Arguments` | Full 70-file SDK analysis → `FxHashMap` |
| **Med** | `crates/supermotion/src/three.rs:1052`; `preview_3d.rs:87` | `resolved_embeds: HashMap<String, Vec<u8>>`; `cache: HashMap<String, CachedFrame>` | SVG embeds / 3D preview cache → `FxHashMap` |
| **Cold** | `crates/supermotion/src/capture.rs:849` | `named: HashMap<&str, &str>` (re-allocated on every call!) | Replace per-call SipHash map with `match` or `const` sorted `&[(&str, &str)]` |
| **Cold** | `crates/nsh-media/src/ffmpeg.rs:54,1836,1913`; `capture/cdp.rs:37` | `ENCODERS: HashSet<String>`, `index_of`, `known`, `events` | Low-frequency (`nsh-media` has no `rustc-hash` dep; `ENCODERS` can be sorted `Box<[String]>` binary search) |

---

## TIER B — Targeted Cold-Start, Command Startup & Memory Footprint Optimizations

### CS-08 [B] Eliminate Triple User-File Disk Read (`tailored_index` + Rolldown + `tsx_scan::class_name_error`) & Symlink `locales/` Instead of Copying
- **Files & Lines**:
  - `crates/supermotion/src/bundle.rs:206-217`, `249-251`, `444` (`copy_locales` → `copy_dir` lines 555-573)
  - `crates/supermotion/src/tsx_scan.rs:64-83` (`class_name_error`)
- **Exact Mechanism**:
  - Every compile reads every user `.tsx`/`.ts` file from disk **3 separate times**: (1) `tailored_index` (`std::fs::read_to_string`), (2) Rolldown, and (3) `tsx_scan::class_name_error` (`SourceFile::read` line 67). Once `tailored_index` moves to `oxc::Parser` (Round 1 S3), `className` detection can run on the **exact same single file read + AST**!
  - `copy_locales` (`bundle.rs:555-573`) recursively copies every file in `app/locales/` into `TempDir` on every compile instead of symlinking the directory on Unix like `link_module_dir` already does for `supermotion/` and `nsh-webgpu/`.
  - *(Note: `write_config` `config.clone()` pretty-print was noted in R1 C1; switching to compact `serde_json::to_vec(config)` also speeds up the 6 internal `nsh.json` reads inside `nsh-bundler`!)*
- **Concrete Fix**: Share the read/parsed `SourceFile`s between `tailored_index` and `class_name_error` (only reading from disk any `user_files` not already visited), and symlink `locales/` on Unix with `copy_dir` fallback on non-Unix.
- **Affected Workloads**: Multi-file projects and localized apps.
- **Determinism & Safety**: 100% identical behavior.

---

### CS-09 [B] Unify `props.rs` Triple Full-SDK `oxc` Parse (`components`, `signatures`, `values`) Into One Single-Pass `OnceLock`
- **Files & Lines**:
  - `crates/supermotion/src/props.rs:35-72`
  - `crates/supermotion/src/show.rs:42-104`
- **Exact Mechanism**:
  - `supermotion show <name>` calls `props::components()`, `props::signatures()`, AND `props::values()` (`show.rs:42, 55, 85, 104`). Each has its own independent `OnceLock` calling `with_index(TSX_FILES, ...)`, which parses **all 70 embedded TSX files (~1.6 MB) with `oxc::Parser` THREE SEPARATE TIMES** (3 arenas, 210 full TypeScript AST parses) in one invocation!
- **Concrete Fix**: Combine into a single `static INDEX: OnceLock<PropsIndex>` computed in one `with_index` pass (or precompute in `build.rs` alongside CS-02). Cuts cold `supermotion show` latency and peak RAM by ~3×.
- **Affected Workloads**: `supermotion show`, missing-export diagnostics.
- **Determinism & Safety**: 100% identical output.

---

### CS-10 [B] Eliminate Redundant `canonicalize` + `app_dir` + `nsh.json` Parse Cascade Across `runner::delegate` → `bundle::compile_with` → `link()`
- **Files & Lines**:
  - `crates/supermotion/src/cli.rs:1556-1561`
  - `crates/supermotion/src/runner.rs:84-103` (`plan`, `app_plan`)
  - `crates/supermotion/src/bundle.rs:193-195`, `235`, `379-384`, `437`, `629` (`import_literal` → `relative_path`)
- **Exact Mechanism**:
  - Before Rolldown starts, every CLI render runs:
    1. `runner::delegate`: `canonicalize(entry)` → `app_dir` upward stat walk → reads `nsh.json` → full `serde_json::from_str::<Value>(&text)` just to see `"rust"` is absent.
    2. `compile_with`: `canonicalize(entry)` (#2) → `app_dir` walk (#2) → reads `nsh.json` (#2) → `serde_json::from_str` (#2).
    3. `link`: `app_root(&entry)` → `app_dir` walk (#3) → `canonicalize(&app)`.
    4. `write_scratch` → `import_literal` → `relative_path`: `canonicalize(scratch)` + `canonicalize(entry)` (#3), followed by `canonicalize(scratch)` (#2) in `link()`.
- **Concrete Fix**: Fast-path `runner::app_plan` with `if !text.contains("\"rust\"") { return Ok(None); }` (skipping JSON DOM parsing on normal TSX projects), canonicalize `scratch` once in `compile_with`, and pass already-canonical `(entry, app, scratch_dir)` into `write_scratch`/`link`/`import_literal`.
- **Affected Workloads**: Every CLI command taking an entry path.
- **Determinism & Safety**: 100% identical path resolution.

---

### CS-11 [B] Scale Per-Worker GPU Resource Cache Limit to Frame Size (Preventing 2–4 GiB Unified-Memory Spike on 1080p Apple Silicon)
- **Files & Lines**:
  - `crates/nsh-render/src/gpu_lane.rs:18`, `56` (`RESOURCE_CACHE_BYTES: usize = 512 << 20` per `DirectContext`)
  - `crates/nsh-render/src/painter.rs:52-53`, `2008-2013` (`FONT_CACHE_BYTES = 64 MiB`, `RESOURCE_CACHE_BYTES = 256 MiB`)
- **Exact Mechanism**:
  - Every `GpuLane::open()` sets Skia Ganesh's resource cache ceiling to a flat **512 MiB per worker** (2 GiB across 4 workers; 4 GiB across 8 workers) regardless of output resolution or frame count (`still`, `1080p`, or `4K`). On Apple Silicon unified memory, 1080p frames are only 8 MB each — holding 512 MiB per worker causes unnecessary memory pressure and page-zeroing on longer runs.
- **Concrete Fix**: Parameterize `GpuLane` resource cache limit from the job's frame byte size and workload (e.g., `(frame_rgba_bytes * 16).clamp(64 << 20, 512 << 20)`, or `32 MiB` for `Mode::Still`).
- **Affected Workloads**: Peak RSS / unified memory footprint on `webgpu`, `4k`, `three3d`, `still`.
- **Determinism & Safety**: 100% bit-identical (`allow_path_mask_caching = false` already isolates output from Ganesh cache capacity).

---

## Top Execution Priority (Highest Cold-Start & Global Throughput ROI)
1. **CS-01** (`Extensions` lazy/cached + filtered `ui_sets` eliminating 35× `ModuleTable::compiling` loop & 97-component churn)
2. **CS-04** (`ImagePreloader` replacing `Stepper::preloader: Painter` + lazy `FontSet` + per-family lazy TTF parsing + zero-copy `Data::new_with_owner`)
3. **CS-02** (Build-time `MODULE_CACHE_NAME` + static `IndexCatalog` in `build.rs` + trim unconditional `core_body`)
4. **CS-03** (Defer multi-MB source-map rewriting until error + `Strip::Source` bytecode)
5. **CS-05** (Disk-cached `ffmpeg -encoders` + memoized `ffmpeg_installed()`)
6. **CS-06** (Eliminate nested double 16 MiB thread + direct `Task::Duplicate` + lazy workers + macOS `Backends::METAL`)
7. **DEP-01** (`flate2`/`png` `zlib-rs` + `jpeg-encoder/simd` + `blake3/rayon` + minimal `zstd`; keep `panic = "unwind"` for 3 `catch_unwind` sites)
8. **HASH-01** (Workspace-wide hot SipHash → `FxHashMap`/dense `Vec` replacements)
9. **CS-07 / CS-08 / CS-09 / CS-10 / CS-11** (Binary deduplication/zstd compression, shared user-file scan, unified `props.rs`, canonicalize cleanup, scaled GPU cache)
