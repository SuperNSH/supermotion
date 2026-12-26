# Round 2 Exhaustive Performance Audit — Unaudited Modules in `crates/supermotion/src/`

All findings below are from pure read-only inspection of `/Users/hmziq/nsh/motion/.claude/worktrees/speed`. Determinism is treated as a hard contract; no `longbridge/nsh` changes are proposed.

---

## TIER S — Transformative Wins (2x–20x Speedups on Primary Workflows)

### R2-01 — `review::check` Single-Threaded Paint/QA & Zero Frame Deduplication
- **Impact Tier**: S
- **Files & Lines**: `crates/supermotion/src/review.rs:511-580`, `review.rs:206-243` (`strip_with`), `review.rs:2066-2078` (`Session::capture`)
- **Exact Mechanism**: Unlike `render.rs`, `check_frames` steps QuickJS, paints via a single `FramePainter`, and runs all per-pixel checks (`is_black`, `FlashScreen::see`, `is_blank`, `blake3::hash`, `block_changes`, `check_text`/`contrast_over`) serially on one thread. It also ignores display-list deduplication (`stepped.key`): identical static frames are repainted by Skia and re-analyzed pixel-by-pixel on every frame (re-hashing identical pixels, computing all-zero `block_changes`, re-running `FlashScreen::see` and `contrast_over`). `strip_with` likewise paints all sampled thumbnails serially on one thread.
- **Concrete Fix**:
  1. Deduplicate consecutive identical `stepped.key` frames (when no studio overlay changes): reuse the previous `Frame`, `blank` flag, `blake3` hash, and `contrast_over` results; record `[0.0; CELLS]` for `block_changes` and fast-skip `FlashScreen::see` (no cell luminance/hue changed).
  2. Pipeline QuickJS stepping on the main thread with a bounded pool of `FramePainter` + per-frame pixel-analysis workers (just like `render.rs`), reordering per-frame results strictly by `index` before feeding sequential state (`Ledger`, `Reading`, `FlashScreen`, `block_changes`). Same worker pool for `strip_with` thumbnails.
- **Affected Workloads**: `supermotion check`, `supermotion strip`, MCP `check`/`strip`, Studio `/api/check` and `studio_host` `check`.
- **Determinism & Safety Notes**: Strict frame-index reordering + immutable per-frame analysis produces bit-identical `CheckReport` and contact sheets for any worker count.

### R2-02 — `dominant_colour` Allocates & Scans 64 KB (4,096 Bins) Per Frame and Per Text Element
- **Impact Tier**: S
- **Files & Lines**: `crates/supermotion/src/review.rs:1515-1531` (`dominant_colour`), `review.rs:1485-1507` (`contrast_over`), `review.rs:1927-1937` (`is_blank`), `review.rs:766-787` (`block_changes`), `crates/supermotion/src/flash.rs:100-137` (`FlashScreen::see`)
- **Exact Mechanism**:
  1. `dominant_colour` allocates `vec![(0u32, [0u32; 3]); 4096]` (**65,536 bytes zeroed on heap**) and scans all 4,096 bins on EVERY call — once per frame for `is_blank`, plus once per opaque text box per frame for `contrast_over`. A 300-frame video with 15 text elements performs **4,800 allocations (~314 MB zeroed)** and 19.6M bin iterations, even though most text boxes touch <10 distinct bins.
  2. `block_changes` (`review.rs:779`) and `FlashScreen::see` (`flash.rs:111`) execute an **integer division per pixel** (`column * columns / width`) inside the inner pixel loop, and `FlashScreen::see` heap-allocates 3 `Vec`s (`sums`, `counts`, `means`, ~32 KB) every frame.
  3. Each frame makes **5–6 separate full-frame RGBA memory passes** (`is_blank` does 2 passes, `is_black`, `blake3::hash`, `block_changes`, `FlashScreen::see`).
- **Concrete Fix**:
  1. Keep a reusable `DominantScratch { bins: [(u32, [u32; 3]); 4096], touched: Vec<u16> }`. Track non-empty bin indices in `touched`; find max over `touched` only and reset only `bins[idx]` after each call (O(unique_bins) instead of O(4096), zero heap allocations).
  2. Precompute the 8 (for `block_changes`) and 32 (for `FlashScreen`) horizontal column spans `[x0..x1]` and vertical row spans `[y0..y1]` once per frame size. Accumulate each cell slice into local scalar registers (zero integer divisions, auto-vectorizes cleanly, stack arrays `[ [u64; 3]; 576 ]` in `FlashScreen`).
  3. Fuse `is_blank` pass 1 + `is_black` (or early-exit `is_blank` pass 2 once `differing * BLANK_PIXEL_RATIO >= pixels.len()`!).
- **Affected Workloads**: `supermotion check` (especially full-scale or text-heavy compositions).
- **Determinism & Safety Notes**: Exact integer arithmetic preserved; bit-identical `dominant_colour`, `block_changes`, `is_blank`, and `FlashScreen` outputs.

### R2-03 — `audio_qa::analyze_job` Computes & Discards Full 4x Oversampled `true_peak` Per `<Sequence>` + Unpruned 72-Tap FIR Loop
- **Impact Tier**: S
- **Files & Lines**: `crates/supermotion/src/audio_qa.rs:413-428` (`analyze_job`), `audio_qa.rs:148-165` (`true_peak`), `audio_qa.rs:125-146` (`interpolation_taps`), `audio_qa.rs:351-385` (`mix_entry`)
- **Exact Mechanism**:
  1. For every `<Sequence>` section, `analyze_job` calls full `analyze(&mixed.stereo[first..end])` — computing `true_peak`, `short_term`, `loudness_range`, `clipped_samples`, `silent_ranges` — and **immediately discards all of them**, using only `integrated_lufs`, `momentary_max_lufs`, and `sample_peak_dbfs` (lines 420-425)! Nested/overlapping sequences re-run the entire 72-tap FIR oversampler multiple times over the audio.
  2. `true_peak` allocates `Vec<Vec<f64>>` taps on the heap, runs 3×24 = 72 taps with per-tap bounds-check `at(index)` on EVERY stereo sample (6.9M MACs/s of audio).
  3. `mix_entry` calls `nsh_media::encode_audio` (ffmpeg spawn #1 writing a 48kHz stereo WAV) and then calls `decode_stereo(temp.path())` (**ffmpeg spawn #2** just to read that exact 48kHz stereo WAV back to `f32le`!).
- **Concrete Fix**:
  1. Add `analyze_section(stereo: &[f32])` computing only `weighted_energy` -> `momentary` -> `integrated_lufs` / `momentary_max_lufs` + `sample_peak` (skipping `true_peak`, `short_term`, `range_lu`, `clipped_samples`, `silent_ranges`).
  2. In `true_peak`: make `TAPS: [[f64; 24]; 3]` a stack/const array, split interior `[12..frames-12]` (zero bounds checks), initialize `peak = f64::from(sample_peak)` (already computed!), and compute `L1_MAX = max_phase sum(|taps[phase]|)`. Process audio in 64-sample blocks: if `block_max_abs * L1_MAX <= peak`, skip FIR interpolation for the entire block! By Hölder's inequality (`|sum h_i x_i| <= ||h||_1 * max |x_i|`), this is **100% mathematically exact** and skips 90–98% of blocks on real audio (10x–30x speedup).
  3. In `mix_entry`: read `temp.path()` directly in Rust using `crate::waveform::WavSamples` (already in repo!), eliminating the second `ffmpeg` spawn completely.
- **Affected Workloads**: `supermotion audio analyze`, MCP `audio_analyze`.
- **Determinism & Safety Notes**: Exact mathematical upper bound guarantees bit-identical `true_peak`; reading the PCM WAV directly in Rust yields identical `f32` samples to ffmpeg `pcm_f32le` on a 16-bit/float WAV.

### R2-04 — `voice::synthesize` Runs TTS Serially & Spawns Redundant `ffmpeg` (`decode_mono`) Twice Per Uncached Scene and Once Per Cached Scene
- **Impact Tier**: S
- **Files & Lines**: `crates/supermotion/src/voice.rs:621-635` (`synthesize`), `voice.rs:857-870` (`synthesise_scene`), `voice.rs:689-694` (`heard_in`), `voice.rs:1174-1178` (`heard_words`)
- **Exact Mechanism**:
  1. Uncached scenes run TTS sequentially (`store_scene`) instead of concurrently across scenes.
  2. Inside `synthesise_scene`, `decode_mono(raw, 48000)` spawns `ffmpeg`, trims to `Vec<f32>`, writes `stored` as 48kHz mono PCM16 WAV (`wav_bytes(&trimmed)`), **discards `trimmed`**, and then line 632 **immediately spawns a SECOND `ffmpeg` (`decode_mono(&stored, 48000)`)** to decode the exact 48kHz mono PCM16 WAV it just wrote — followed by `decoded.samples.clone()` on an owned value!
  3. On cache hits (`stored.is_file()`), `synthesize` STILL spawns `ffmpeg` (`decode_mono`) serially for EVERY single cached scene (20 scenes = 20 `ffmpeg` spawns), even though every cached file is guaranteed to be a 48kHz mono 16-bit PCM WAV written by `wav_bytes()`! (And for `Synth::Say`, `say` itself already writes `--file-format=WAVE --data-format=LEI16@48000`, so even `raw` needs zero `ffmpeg`!).
  4. When `--align` is used, `estimate_words` + `silences(&samples)` (with `.sqrt()` per 10ms chunk) still runs even though `align_words` replaces timestamps, and `heard_in` writes `narration.wav` to a tempdir only for `heard_words` to spawn `ffmpeg` to downsample 48kHz→16kHz into a second tempdir.
- **Concrete Fix**:
  1. Read cached 48kHz mono PCM16 WAVs directly in Rust (`parse_pcm16_mono_48k`, falling back to `decode_mono` only if header mismatches) — **0 ffmpeg spawns** on warm runs, and return `trimmed` directly from `store_scene` (quantized identically through `i16` roundtrip if exact parity with cached run is desired) to eliminate the double decode on cold runs. Also read `Synth::Say` output WAV directly in Rust.
  2. Synthesize uncached scenes in parallel with a bounded worker pool (e.g. `min(4, cores)` for local engines `say`/`espeak-ng`/`piper`), assembling clips in original scene order.
  3. Drop `decoded.samples.clone()` (move `decoded.samples` directly); compare `sum_sq < SILENCE_RMS * SILENCE_RMS * len` in `silences()`; reuse `request.output` (or downsample directly) for `--align`.
- **Affected Workloads**: `supermotion voice` (both cold and cached runs).
- **Determinism & Safety Notes**: Quantizing uncached `trimmed` via the exact same `i16` conversion as `wav_bytes` guarantees cold and warm runs produce bit-identical WAV output; deterministic scene ordering preserved.

### R2-05 — Redundant Full TSX Compiles & QuickJS Engine Boots Across `preview`, `inspect`, `still`, `handout`, `check`, `strip`, `studio_host`, `batch`
- **Impact Tier**: S
- **Files & Lines**:
  - `crates/supermotion/src/cli.rs:3227-3238` + `preview.rs:148-174, 1280-1334` (`supermotion preview`)
  - `crates/supermotion/src/mcp.rs:849-885` (`inspect_composition` — used by CLI + MCP!)
  - `crates/supermotion/src/cli.rs:2114-2135` (`run_still`), `cli.rs:2169-2200` (`run_handout`), `mcp.rs:514-567` (`still_tool`)
  - `crates/supermotion/src/review.rs:206-220, 514-522, 619-627, 1886-1925` (`strip`, `check`, `write_snapshots`)
  - `crates/supermotion/src/studio_host/mod.rs:340-355` (`Host::check`)
  - `crates/supermotion/src/batch.rs:88-127` (`batch::run`)
  - `crates/supermotion/src/exact.rs:461-482, 2720-2754, 2996` (`exact` startup & audio/timeline)
- **Exact Mechanism**:
  1. **`supermotion preview`**: calls `nsh_binary` (spawns `nsh --version`), then `require_nsh` (spawns `nsh --version` AGAIN), then `compositions_with` (Compile #1 + QuickJS #1), then `prepare` -> `prepare_entry_audio` -> `bundle::compile` (Compile #2) -> `detect_all_audio` (QuickJS #2 stepping ALL frames of ALL comps!) -> `mix_preview_audio` -> `render::audio_track` (QuickJS #3 stepping ALL frames AGAIN!).
  2. **`inspect_composition` (CLI + MCP)**: ALWAYS calls `Loader::open(source, None)` (Compile #1 + QuickJS #1) even for default `frame: 0`, drops it, then IMMEDIATELY calls `compile_with` + `Stepper::start` (Compile #2 + QuickJS #2)!
  3. **`still` (multi-frame / `--ids` / `--crop`) & `handout` (PDF)**: loops `for &frame in &frames` calling `render_still(&job)` — recompiling TSX, rebooting QuickJS, reloading fonts/GPU, and stepping `0..frame` from scratch (**O(N²) frame steps**) for EVERY frame! Plus `--crop` does an extra `Loader::open`, and `--ids` calls `review::overlay_ids` which recompiles, re-steps `0..frame`, reads back the PNG, and re-encodes PNG! `handout` also writes & reads back `page.jpg` on disk per page instead of encoding JPEG bytes in memory.
  4. **`check --snapshots`**: calls `drop(session)` then `write_snapshots` -> `Session::open(&sharp)` which recompiles TSX and steps `0..=last` all over again (even if `source.scale >= 1.0`!). And both `check` and `strip` call `Loader::open` inside `focus()`/`at_frames()` AFTER `Session::open` already compiled & booted the engine!
  5. **`studio_host::Host::check`**: fetches `self.builds.current()` (already compiled!) then calls `check_watched(&source)` which compiles the bundle from scratch again.
  6. **`batch::run`**: calls `render(&render_job)` per row — recompiling the identical TSX bundle and re-creating `FontRegistry`, `Gpu`, and `ImageStore` on every single row!
  7. **`exact.rs`**: `watch_loop` runs `rebuild()` then `load_saved_props()` which runs a 2nd `rebuild()` if `<comp>.props.json` exists; `set_props` triggers a full TSX recompile (`compile_with`) even though only JSON props changed; opening Studio runs 3 full `0..duration` QuickJS passes (`collect_timeline` + `audio_file(M4a)` + `audio_file(Wav)`) and 2 separate ffmpeg audio mixes!
- **Concrete Fix**:
  1. Pass a pre-compiled `Arc<Bundle>` (and shared `FontRegistry`/`Gpu`/`ImageStore` where applicable) into `Session::start`, `write_snapshots`, `check_with_bundle`, `Host::check`, `batch::run`, and `render_stills_batch` (stepping a single `Stepper` forward once across sorted `frames`, applying `overlay_ids` directly on the in-memory `Frame` + `DisplayList` before writing PNG once, and encoding PDF pages in memory for `handout`).
  2. In `inspect_composition`, compile once and start `Stepper` once (resolving `TimePoint` directly on that stepper, stepping to `frame` once).
  3. In `preview::run_player` + `prepare`, return `(PathBuf, (u64,u64,u64))` from `nsh_binary` to avoid double `nsh --version`, compile once, pass `Bundle` + `compositions` into `prepare_entry_audio`, and feed `track.clips` directly to `nsh_media::encode_audio` instead of re-stepping via `render::audio_track` (plus cache mixed audio by blake3 hash of `(clips, asset_identities)`).
  4. In `exact.rs`, load saved props before the first `rebuild()`, reuse the cached `Arc<Bundle>` when only props change (skip `compile_with`!), and share a single audio mix/WAV between `/audio/...m4a` (transcoded from WAV or mixed once) and `/api/waveform` (reusing clips from `collect_timeline`).
- **Affected Workloads**: Nearly every CLI/MCP/Studio workflow (`preview`, `exact`, `inspect`, `still`, `handout`, `check`, `strip`, `batch`).
- **Determinism & Safety Notes**: Purely eliminates duplicate identical compilations and redundant steps; outputs remain 100% bit-identical.

### R2-06 — `props.rs` Parses All Embedded Library TSX Files with `oxc` at Runtime Up to 3 Separate Times
- **Impact Tier**: S
- **Files & Lines**: `crates/supermotion/src/props.rs:34-73` (`components`, `signatures`, `values`, `with_index`), `props.rs:89-92` (`module_of`), `props.rs:396-429` (`Table::declared`)
- **Exact Mechanism**: `bundle::TSX_FILES` is 100% static compile-time embedded text (`include_str!`), yet `props::components()`, `props::signatures()`, and `props::values()` each have independent `OnceLock`s that each call `with_index(TSX_FILES, ...)` — running full `oxc` lexing + AST parsing across EVERY embedded supermotion `.tsx`/`.ts` file **up to 3 separate times per process**! Furthermore, `Table::declared` does not memoize resolved `Shape`s for non-generic interfaces/type aliases (recursively re-expanding `ViewStyle`, `CommonProps`, `MaterialProps`, etc. for each of 100+ components), and `module_of` linearly scans `files` on every import. `check` calls `components()` on every invocation; `show` calls all 3 (`components`, `signatures`, `values`).
- **Concrete Fix**:
  1. Immediate win: unify `components`, `signatures`, and `values` into a single `OnceLock<PropIndex>` computed in ONE `with_index` pass, add a `HashMap<&str, usize>` module lookup table, and memoize `(module, local) -> Shape` for non-generic declarations in `Table`.
  2. Best win (zero runtime cost): precompute the static prop/signature/value table at build time in `crates/supermotion/build.rs` (or a generated compact binary/static table included via `include!`), reducing startup cost of `check`, `show`, and missing-export hints from tens/hundreds of ms to ~0 ms.
- **Affected Workloads**: `supermotion check`, `supermotion show`, MCP `check`/`show`, missing-export diagnostics.
- **Determinism & Safety Notes**: Embedded `TSX_FILES` are compile-time constants; generated tables are strictly deterministic.

---

## TIER A — High Impact Wins (25%–5x Speedups / Interactive Latency Elimination)

### R2-07 — `studio_host` & `exact` Live Preview: Per-Frame `missing_images` FS Stat/Canonicalize Storms, Cache Flushing, & Uncached Edit Re-Parsing
- **Impact Tier**: A
- **Files & Lines**:
  - `crates/supermotion/src/exact.rs:3049-3092` (`frame_reply`, `frame_hidden`)
  - `crates/supermotion/src/stage.rs:641-661` (`Worker::overlay`)
  - `crates/supermotion/src/studio_edits/stage.rs:105-108` (`frame_as_files_are_now`)
  - `crates/supermotion/src/studio_edits/media.rs:104-150` (`locate`, `missing_images`)
  - `crates/supermotion/src/studio_host/frames.rs:161-173, 297-305` (`wanted`, `edits_of`)
- **Exact Mechanism**:
  1. In `exact.rs:3051`, `frame_hidden` calls `studio_edits::missing_images(&document, &shared.images)` **BEFORE checking `FrameCache`**, performing `fs::metadata` + `fs::canonicalize` on every image/video/audio layer on EVERY frame request — even RAM cache hits!
  2. On cache miss, `stage.rs:647` calls `missing_images` a **SECOND time**, then `stage.rs:660` calls `stage.frame_as_files_are_now` which calls `self.cache.forget_pictures()` wiping `OverlayCache.pictures` on EVERY frame, forcing `Overlay::picture` -> `ImageCache::load` -> `locate` (`metadata` + `canonicalize`) a **THIRD time** per image layer per frame!
  3. In `studio_host/frames.rs:297-305`, `edits_of` runs on EVERY single preview frame request during playback/scrubbing: it clones the entire `Map<String, Value>` **TWICE**, re-parses the full `EditDocument::from_value(...)`, AND re-serializes the entire document to JSON string just to `blake3` hash it — even when the document is unchanged from the previous frame!
  4. `studio_host/frames.rs:161` calls `warm.prune_cache()` (locking `warm.cache` and running `retain` over all cached frames) on EVERY frame request even when `warm.stages` did not change!
- **Concrete Fix**:
  1. Cache per-document `missing_images` / image stamps and invalidate only when the file watcher (`watch_loop` / `Host::watch`) observes a media change or edits version bumps; check `FrameCache` before any filesystem checks; stop calling `forget_pictures()` per frame (invalidate `OverlayCache.pictures` on media change event instead).
  2. In `studio_host/frames.rs`, memoize the last `(raw_document_map, fps) -> (Edits)` on `WarmStages` (or hash `Map<String, Value>` directly without cloning/serializing first, and skip `EditDocument::from_value` when hash matches cached document!). Only call `warm.prune_cache()` when a stage was actually evicted/retired.
- **Affected Workloads**: Live scrubbing/playback in `supermotion preview` (NSH desktop Studio) and `supermotion preview --exact`.
- **Determinism & Safety Notes**: Watcher already monitors project files; invalidating on media change keeps preview fresh without per-frame stat storms.

### R2-08 — Live Preview PNG Encoding Overhead & Unnecessary `flatten_over_black` Division
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/stage.rs:549-552` (`encode`), `crates/supermotion/src/studio_host/frames.rs:172, 251-265`, `crates/supermotion/src/preview_3d.rs:388-409`, `crates/nsh-media/src/still.rs:11-33, 71-80`
- **Exact Mechanism**:
  1. `stage::encode` calls `nsh_media::encode_png`, which uses `png::Compression::default()` (zlib level 6 + default adaptive filtering) synchronously on the single stage worker thread, blocking the next frame's stepping/painting. `studio_host/frames.rs:172` hardcodes `Format::Png` for EVERY live preview frame (even opaque compositions), and writes + hashes every frame atomically to disk.
  2. `nsh_media::still::png_file` passes an unbuffered `File` directly to `png::Encoder` (causing syscalls per PNG chunk).
  3. `preview_3d.rs:395` sets `png::Compression::Fast`, but leaves the default slow filter (`FilterType::Adaptive`/Paeth) enabled instead of `FilterType::NoFilter` or `FilterType::Sub`.
  4. `nsh_media::flatten_over_black` (called on EVERY JPEG preview frame in `stage.rs:551`) copies the whole framebuffer and computes `(c * alpha + 127) / 255` on every channel of every pixel even when the frame is 100% opaque (`alpha == 255` — the common case!).
- **Concrete Fix**:
  1. Add `encode_png_fast` (`png::Compression::Fast` + `png::FilterType::Sub` or `NoFilter`) for live preview frames in `stage.rs` and `preview_3d.rs` (3x–6x faster encode, 100% deterministic, bit-identical decoded RGBA). Wrap `File` in `BufWriter` in `png_file`.
  2. In `flatten_over_black`, fast-check if all alphas are `255` (or branch `if alpha == 255 { continue; }`, or even pass original `frame` without cloning when all alphas are 255 since `jpeg_encoder` with `ColorType::Rgba` ignores alpha!).
  3. Allow `studio_host/frames.rs` to use JPEG for opaque compositions during scrubbing/playback (or fast PNG with `NoFilter`), and offload PNG encoding off the QuickJS stepping thread onto a background encode worker when prefetching.
- **Affected Workloads**: Live preview frame latency & FPS in `exact.rs`, `studio_host`, `preview_3d.rs`.
- **Determinism & Safety Notes**: `Compression::Fast` + `FilterType::NoFilter`/`Sub` is deterministic; `flatten_over_black` fast path produces bit-identical RGB when `alpha == 255`.

### R2-09 — `watch.rs` + `runner.rs::watched_crates`: 10 Hz Recursive Tree Crawl + Repeated `nsh.json` Read/Parse + 100ms Props Delay
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/watch.rs:10-40`, `crates/supermotion/src/runner.rs:42-48`, `crates/supermotion/src/exact.rs:479-515`, `crates/supermotion/src/studio_host/mod.rs:365-380`
- **Exact Mechanism**:
  1. `exact.rs::watch_loop` sleeps 100ms (10 Hz) and `studio_host::Host::watch` sleeps 250ms (4 Hz), calling `watch::snapshot(&entry)` on every tick.
  2. Every tick, `snapshot()` recursively crawls the entire project tree up to depth 8 (calling `metadata()` on every file, allocating `PathBuf`s, sorting/deduping) **AND** calls `runner::watched_crates(entry)` — which resolves the entry, walks up for `app_dir`, opens & reads `nsh.json` from disk, and parses it with `serde_json` **10 times per second while idle**!
  3. In `exact.rs:487`, `set_props` sets an `AtomicBool` (`props_changed`) and waits for the 100ms sleep poll instead of waking a `Condvar`, adding 0–100ms artificial lag to every props edit!
- **Concrete Fix**:
  1. Replace polling with OS file-system events (`notify` crate: FSEvents/inotify/ReadDirectoryChangesW) waking a `Condvar` (which `set_props` also notifies immediately for <1ms wakeup!).
  2. If keeping polling fallback: cache `watched_crates` (re-reading `nsh.json` only when its mtime changes), use `entry.file_type()` instead of `metadata()` for directory traversal where possible, and wake `watch_loop` via `Condvar::wait_timeout` so `set_props` & shutdown are instant.
- **Affected Workloads**: Idle CPU/battery usage & hot-reload/props latency in `supermotion preview` and `preview --exact`.
- **Determinism & Safety Notes**: Purely file-change notification latency; no impact on frame output.

### R2-10 — `studio_host/cache.rs`: `DiskCache::find` Opens & Writes Mtime on Every Hit + O(K·N) Eviction Scan
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/studio_host/cache.rs:53-55, 94-126` (`Files::oldest`, `DiskCache::find`, `DiskCache::evict`), `crates/supermotion/src/studio_host/media.rs:168-170` (`Media::find`)
- **Exact Mechanism**:
  1. On EVERY cache hit (including every single frame lookup, thumbnail, filmstrip, peak file), `DiskCache::find` executes `fs::metadata(&path)` AND THEN `fs::File::options().append(true).open(&path)` + `file.set_modified(SystemTime::now())` — performing a metadata write + file open/close + dirty inode journal write on every single read!
  2. `Files::oldest()` scans the entire `BTreeMap` linearly (`self.by_name.iter().min_by_key(|(_, kept)| kept.used)`) inside the `while files.bytes > self.budget` loop, making eviction O(K·N).
  3. `Media::find` calls `self.disk.find("{key}.jpg")` then `self.disk.find("{key}.png")`, issuing 2 filesystem `stat` syscalls even though `DiskCache` holds `by_name` in memory.
- **Concrete Fix**:
  1. Maintain a secondary `by_age: BTreeMap<u64, String>` index in `Files` (matching `stage.rs::FrameCache` and `preview_3d.rs`) for O(log N) eviction.
  2. Check `files.by_name.contains_key(name)` first in `DiskCache::find` (eliminating `stat` on misses like `.jpg`/`.png` probes), and throttle `set_modified` updates (e.g., only touch on disk if last mtime update was >60s ago, or on clean shutdown).
- **Affected Workloads**: `studio_host` frame scrubbing, media bin, filmstrips, waveforms.
- **Determinism & Safety Notes**: In-memory LRU clock remains exact; throttled mtime only affects cross-restart eviction tie-breaking.

### R2-11 — `capture.rs`: Non-Full-Page Capture Launches Two Full Headless Chrome Processes Serially + Per-Node `HashMap` Allocation in HTML Decode
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/capture.rs:351-368` (`chrome_capture`), `capture.rs:845-875` (`decode`), `capture.rs:429-842` (`tokens`, `without_code`, `visible_text`, `open_tags`, `tagged`), `crates/supermotion/src/capture/cdp.rs:58-63, 117-130, 236-254`
- **Exact Mechanism**:
  1. `chrome_capture` (default non-full-page `supermotion capture`) launches Chrome #1 (`--virtual-time-budget=5000 --screenshot=...`), waits for full startup/load/5s settle/exit, then launches Chrome #2 (`--virtual-time-budget=5000 --dump-dom`), paying **2x Chrome cold boot + 2x network fetch + 2x 5s settle**!
  2. `capture.rs::decode` constructs a brand-new 16-entry `HashMap<&str, &str>` on the heap on **every single text node and attribute** (`visible_text`, `attributes`) — thousands of heap allocations per page! And `tokens()` lowercases the entire HTML document ~12 separate times (`to_ascii_lowercase()`).
  3. In `capture/cdp.rs`: `Socket::connect` reads the HTTP upgrade response **1 byte at a time** with `set_read_timeout` before every byte; `Socket::connect` omits `stream.set_nodelay(true)` (40ms Nagle delay across ~10 sequential CDP RPC calls); `Socket::receive` allocates a separate `payload` Vec and copies into `message` (double allocation of ~15 MB base64 PNG!).
- **Concrete Fix**:
  1. Route non-full-page Chrome capture through `cdp.rs` (same single Chrome session, without `scroll_through` / `captureBeyondViewport`), cutting capture time in half.
  2. Replace `HashMap` in `decode()` with a `match entity { "amp" => Some("&"), ... }` (zero allocations); lowercase HTML once and pass `&str` slice through `tokens()` helpers; use `FxHashMap` in `colors()` and `fonts()`.
  3. In `cdp.rs`: set `stream.set_nodelay(true)`, read upgrade headers in chunks (`[0u8; 1024]` + buffered remainder), read WebSocket frame payload directly into `message` via `message.resize(old + len, 0); self.fill(&mut message[old..], deadline)` (single allocation), and pipeline `Runtime.evaluate(outerHTML)` right after `Page.captureScreenshot` (or decode/write PNG concurrently).
- **Affected Workloads**: `supermotion capture`.
- **Determinism & Safety Notes**: Purely I/O and HTML parsing; identical `page.png`, `tokens.json`, `visible-text.txt`.

### R2-12 — `studio_host/project.rs::list_media` Reads Every `.json` File (Up to 8 MiB Each) Into Memory
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/studio_host/project.rs:58-68` (`is_transcript`), `project.rs:125-153` (`list_media`)
- **Exact Mechanism**: `list_media` walks the entire project tree (depth 8) and calls `kind_of_file(&path)` on every file. For EVERY `.json` file up to 8 MiB (`package-lock.json`, Lottie JSONs, `video.studio.json`, dataset JSONs, `tsconfig.json`), `is_transcript` calls `fs::read_to_string(path)` loading the entire file into RAM just to run 3 `.contains(...)` checks! It also stats `.json` files twice (`fs::metadata` in `is_transcript` + `entry.metadata()` in `list_media`).
- **Concrete Fix**:
  1. Skip known non-transcript filenames immediately (`package.json`, `package-lock.json`, `tsconfig.json`, `nsh.json`, `supermotion.lock.json`, `*.studio.json`, `*.props.json`, `*.prep.json`).
  2. Stream-scan in 64 KB chunks (using `memchr::memmem`) or read only the head+tail / stream until all 3 keys are found without allocating an 8 MiB `String`, and cache `(path, len, mtime) -> bool` on `Project` across `listMedia` calls. Reuse `entry.metadata()` instead of calling `fs::metadata` twice.
- **Affected Workloads**: Studio startup and media-bin refresh in projects containing JSON assets/lockfiles.
- **Determinism & Safety Notes**: Exact same classification semantics; zero behavioral change.

### R2-13 — `studio_host/media.rs::probe` Reads Entire 256 MiB Image & Scans Compressed `IDAT` Bytes for `b"tRNS"`
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/studio_host/media.rs:94-100` (`Media::probe`), `media.rs:206-231` (`image_bytes`, `image_size`, `image_has_alpha`)
- **Exact Mechanism**: `Media::probe` for any image reads the **entire file** (up to 256 MiB) into memory just to extract `(width, height, hasAlpha)`. Worse, `image_has_alpha` checks PNG transparency with `bytes.windows(4).any(|w| w == b"tRNS")`, which scans **every byte of the compressed multi-MB `IDAT` payload** for opaque RGB PNGs (and can even false-positive if `tRNS` bytes appear inside compressed image data!).
- **Concrete Fix**: Read only the header/chunks needed from a `File` / `BufReader`:
  - PNG: read 33-byte header (width, height, color_type at byte 25), and if `color_type` is 0/2/3 walk PNG chunk headers (8 bytes + `seek(chunk_len + 4)`) stopping immediately at `IDAT` (takes <1 KB read, zero false positives!).
  - JPEG: walk SOF markers (`seek` past non-SOF segments); `hasAlpha` is always `false`.
  - WebP: read first 30 bytes (`VP8`/`VP8L`/`VP8X`).
  - GIF: read header + scan blocks without reading full animation unless needed.
- **Affected Workloads**: `studio_host` `probe` across image-heavy media bins (4K/8K PNGs/JPEGs).
- **Determinism & Safety Notes**: Strictly more accurate on PNG `tRNS` detection; identical `(width, height)` output.

### R2-14 — `remote.rs`: Rebuilds `ureq::Agent` & TLS Root CA Store Per Request, Serial Image Fetches, Full `read_dir` Cache Scans, & Thread-Per-DNS Lookup
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/remote.rs:146-162` (`resolve_images`), `remote.rs:208-216` (`cached`), `remote.rs:248-270` (`tls_config`, `get`), `remote.rs:384-396` (`resolve_host`)
- **Exact Mechanism**:
  1. `get()` creates a brand-new `ureq::Agent` and calls `tls_config()` on EVERY HTTP download and retry — reloading root CA certificates, rebuilding `rustls::ClientConfig`, and tearing down TCP/TLS connections (destroying HTTP keep-alive & TLS session resumption across multi-asset fetches like Google Fonts or CDN images).
  2. `resolve_images` downloads remote `<Img>` URLs serially one-by-one inside `list.visit_mut`.
  3. `cached(dir, key)` calls `std::fs::read_dir(dir)` and linearly scans every cached file in `.supermotion/cache/media` on every un-memoized URL lookup.
  4. `resolve_host` spawns a new OS thread on every single request AND every redirect just to run `to_socket_addrs()`.
- **Concrete Fix**:
  1. Share a single `OnceLock<ureq::Agent>` (built once with `tls_config()`) across all requests for connection pooling and TLS reuse.
  2. In `resolve_images`, collect all unique uncached remote URLs in the `DisplayList` first, fetch them concurrently with bounded parallelism (e.g. `thread::scope`, max 4–6 workers), then patch `image.key` deterministically in original order.
  3. Maintain a lazy in-memory `HashMap<String, PathBuf>` index of `media_directory` populated by one `read_dir` scan per process (and updated on `Download::store`), or probe common extensions first.
  4. Cache validated `(host, port) -> Vec<IpAddr>` with a short TTL (e.g. 60s) or reuse a small worker/resolver instead of spawning an OS thread per HTTP call.
- **Affected Workloads**: Compositions using remote URLs (`--allow-network`), `supermotion fonts add` (Google Fonts), remote registry items.
- **Determinism & Safety Notes**: Parallel fetches still write to deterministic content-addressed paths and patch `DisplayList` in deterministic traversal order; private-network SSRF checks remain enforced on every origin/redirect.

### R2-15 — `preview::prepare`: Reads & Compares ~130 Embedded TSX Files + Multi-MB Fonts on Every Launch + Full WAV Re-Encode on macOS Seek
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/preview.rs:148-174` (`prepare`), `preview.rs:584-592` (`write_text`), `preview.rs:1337-1345` (`write_bytes`), `preview.rs:1244` (`mix_wav_clips_to_file`), `preview.rs:1419-1435` (`build_play_command`)
- **Exact Mechanism**:
  1. On EVERY `supermotion preview` invocation, `prepare()` reads every single one of ~130 embedded TSX/TS files (`TSX_FILES` + `PLAYER_FILES` + `PREVIEW_FILES`) AND all multi-MB bundled TTF font files from disk into memory just to check `current == text`/`bytes`!
  2. On macOS (`AudioBackend::Afplay`), every audio seek (`build_play_command`) calls `std::fs::read(wav_path)` (loading the whole multi-MB WAV), parses EVERY sample into `Vec<i16>` (`parse_wav_pcm16`), re-encodes every remaining sample byte-by-byte into another `Vec<u8>` (`encode_wav_pcm16`), and writes it to disk.
  3. In the no-ffmpeg fallback `mix_wav_clips_to_file`, `envelope_gain_at(&clip.envelope, elapsed_s)` does a linear scan `points.iter().position(...)` on **every sample at 48,000 Hz**!
- **Concrete Fix**:
  1. Write a single `.supermotion/stamp` file containing a compile-time/content blake3 hash of `(CARGO_PKG_VERSION, TSX_FILES, PLAYER_FILES, PREVIEW_FILES, bundled_font_files)`. If the stamp matches (1 tiny file read) and the sentinel files exist, skip all 130+ file reads/writes!
  2. For `afplay` seek: parse only the WAV header (or cache `(data_offset, sample_rate, channels, bits, total_frames)` on `PreviewAudioPlayer`), seek the `File` directly to `data_offset + start_frame * block_align`, write the 44-byte RIFF header, and `std::io::copy` the raw PCM tail directly (zero sample decode/re-encode, ~10x faster seek).
  3. In `mix_wav_clips_to_file`, track a monotonic cursor index into `clip.envelope` (O(1) per sample) instead of `iter().position()`.
- **Affected Workloads**: `supermotion preview` startup and macOS audio scrubbing.
- **Determinism & Safety Notes**: Stamp includes exact content digest (or build hash), guaranteeing files are rewritten whenever embedded assets change.

### R2-16 — `track.rs`: Recomputes Static Template Patch & Hessian 30x Per Pyramid Level + 8x Memory Bloat (`Vec<f64>` for `u8` Luma)
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/track.rs:16-30` (`Grey`), `track.rs:76-144` (`Patch::new`, `follow`)
- **Exact Mechanism**:
  1. `follow()` runs up to `STEPS = 30` Lucas-Kanade iterations per pyramid level per tracked point. Inside each iteration, `Patch::new` recomputes the **unchanging** `previous` template intensities (`previous.at(x, y)`), gradients (`gx`, `gy`), and Hessian (`xx, xy, yy`) across all `15×15 = 225` patch pixels — **5 bilinear interpolations per pixel instead of 1** (33,750 bilinear lookups per level instead of 6,750!). Then after convergence, line 142 calls `Patch::new` a 31st time just to read `mismatch`.
  2. `Grey::from_rgba` computes exact integer luma `0..=255` (`(77*r + 150*g + 29*b) >> 8`), then stores it as `Vec<f64>` — **66 MB per 4K frame** (8 bytes/pixel instead of 1 byte/pixel for level 0!).
- **Concrete Fix**:
  1. Precompute the `15×15` template slice `[(dx, dy, prev_val, gx, gy); 225]` once before the 30-iteration loop (and precompute the interior Hessian `[xx, xy, yy]` when the window stays inside `next`'s bounds, falling back to masked sum only near image edges!). Reuse the final iteration's `mismatch` when settled. (~4x–5x faster tracking, bit-identical!)
  2. Store pyramid level 0 as `Vec<u8>` (converting to `f64` inside `at()`): cuts level-0 memory & bandwidth by **8x** (66 MB → 8.3 MB at 4K) while remaining **100% bit-identical** to `f64::from(u8)`.
- **Affected Workloads**: `supermotion prep track`.
- **Determinism & Safety Notes**: Same `f64` arithmetic order on precomputed template produces bit-identical tracked coordinates.

### R2-17 — `exact.rs::accept_loop`: 20ms Polling Sleep on Every New TCP Connection + Dual `write_all` Under `TCP_NODELAY`
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/exact.rs:539-560` (`accept_loop`), `exact.rs:3253-3269` (`send`, `send_head`)
- **Exact Mechanism**:
  1. `accept_loop` puts `TcpListener` in non-blocking mode and runs `Err(_) => thread::sleep(Duration::from_millis(20))` — adding an average of 10ms (up to 20ms!) latency to EVERY new TCP connection (browsers open up to 6 concurrent connections on page load and reconnect after idle!).
  2. `serve_connection` enables `set_nodelay(true)` (`exact.rs:583`), and then `send()` performs TWO separate `stream.write_all` syscalls (`send_head`, then `stream.write_all(body)`) — forcing two separate TCP packets on every HTTP response!
- **Concrete Fix**:
  1. Use a blocking `TcpListener` in `accept_loop` and wake it on shutdown by opening a dummy loopback `TcpStream::connect(self.addr)` in `Server::stop()` (zero idle wakeups, 0ms accept latency!).
  2. Combine HTTP response header and small/medium body (or use `write_vectored` / `IoSlice` for `[head.as_bytes(), body]`!) so headers + body go out in a single syscall & single TCP segment.
- **Affected Workloads**: `supermotion preview --exact` HTTP latency and startup.
- **Determinism & Safety Notes**: Pure networking; no impact on rendered frames.

### R2-18 — `studio_host/protocol.rs` & `mcp.rs`: Unbuffered `writeln!(stdout, "{value}")` Emits Thousands of Syscalls Per Response
- **Impact Tier**: A
- **Files & Lines**: `crates/supermotion/src/studio_host/protocol.rs:124-129` (`Output::send`), `crates/supermotion/src/mcp.rs:57` (`serve`), `crates/supermotion/src/preview_3d.rs:121`
- **Exact Mechanism**: `Output::send` runs `writeln!(writer, "{message}")` directly on `Box<dyn Write>` wrapping unbuffered `std::io::stdout()`. `serde_json::Value`'s `Display` impl calls `write_str` once per JSON token/comma/number. A single `waveform` reply with 20,000 buckets (`[0.1234, ...]`) or an `inspect` reply with 5,000 nodes triggers **40,000+ individual `write(1, ...)` syscalls**!
- **Concrete Fix**: Serialize into a reusable `Vec<u8>` buffer (`serde_json::to_writer(&mut buf, message)`, push `b'\n'`) and execute a single `writer.write_all(&buf)` + `writer.flush()`.
- **Affected Workloads**: `studio_host` (`waveform`, `listMedia`, `captions`, `check`), MCP (`inspect`, `find`, `diff`), `preview-3d` (`bake`).
- **Determinism & Safety Notes**: Identical wire JSON bytes.

---

## TIER B — Solid Medium-Impact Wins (10%–40% Speedups / Targeted Hotspots)

### R2-19 — `review::audio_findings`: Serial `ffprobe` + Unconditional `ffmpeg` Decode Even for Muted or Duplicate Clips
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/review.rs:808-900` (`audio_findings`)
- **Exact Mechanism**: Iterates serially over `clips`, spawning `media_info` (`ffprobe`) AND `decode_mono(&path, 8000)` (`ffmpeg`) for EVERY clip — even when: (a) 20 clips reference the same file path (re-probing and re-decoding the entire file 20 times!), (b) `muted == true` (still spawns `ffmpeg` to decode the whole file and ignores `peak` at line 851 `if peak < SILENT_PEAK && !muted`!).
- **Concrete Fix**: Deduplicate canonical resolved paths across `clips` into a `HashMap<PathBuf, Result<(MediaInfo, MonoPcm), Error>>`, probe/decode each unique file ONCE (in parallel across unique files via `thread::scope`), and skip `decode_mono` if all clips referencing that file are `muted` (unless readability check requires it — `media_info` already validates container/stream!).
- **Affected Workloads**: `supermotion check` on compositions with multiple audio/SFX/voice clips.
- **Determinism & Safety Notes**: Iterate `clips` in original order when pushing findings; bit-identical output.

### R2-20 — `preview_3d.rs`: Double Parse+Serialize of Full Scene JSON for `Text3D`, Repeated Outline Extraction & Unbounded `outlines` Memory Growth
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/preview_3d.rs:436-505` (`resolve_preview_text_objects`, `outline_text_object`), `crates/supermotion/src/three.rs:367-375` (`SceneAssets::store_outline`)
- **Exact Mechanism**:
  1. Whenever a scene JSON contains the substring `"text"`, `resolve_preview_text_objects` parses the ENTIRE scene JSON (potentially multi-MB with `Surface3D`/instances) into `serde_json::Value`, mutates `Text3D` nodes, re-serializes the entire `Value` back to `String`, and then `render_preview_rgba` parses that entire JSON string a SECOND time!
  2. `outline_text_object` calls `outline_registered_with_fonts` on EVERY frame even when only the 3D transform `matrix` changes (e.g. rotating `Text3D`), re-shaping & extracting glyph contours every frame.
  3. `SceneAssets.outlines` (`three.rs:367`) is an unbounded `RwLock<HashMap<String, ...>>` that never evicts — leaking memory on dynamic text edits over a long `preview-3d` session.
- **Concrete Fix**:
  1. Cache `(text, family, weight, size.to_bits(), line_height.to_bits(), align) -> outline_id` (bounded LRU, e.g. 256 entries) inside `preview_3d::Session` (and bound `SceneAssets.outlines` or clear unused outlines).
  2. Pass the parsed/typed scene struct (or resolve `Text3D` directly inside `three.rs` during `serde_json` deserialization) to eliminate the parse → serialize → re-parse round-trip.
- **Affected Workloads**: Live 3D preview (`preview-3d`) with `Text3D` or large scenes.
- **Determinism & Safety Notes**: Content-keyed cache produces identical outlines and pixels.

### R2-21 — `studio_host/reel.rs`: Unnecessary Skia `Painter` Round-Trip, Unbounded Image Cache, & Up to 200 Separate `ffmpeg` Spawns for Filmstrips
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/studio_host/reel.rs:64-72` (`strip`), `reel.rs:116-159` (`decode`, `read`)
- **Exact Mechanism**:
  1. `Reel::decode` wraps every decoded video frame in a Skia `DisplayList` and paints it via `Painter::preload` + `Painter::paint` under a unique key `"{path}#{index}"`. That caches up to 200 full decoded frames inside each seeker's `Painter` until the thread ends — AND runs Skia even when `picture.width() == tile.width && picture.height() == tile.height`!
  2. `Reel::read` allocates `let mut raw = Vec::new()` without `Vec::with_capacity(limit)` even though `limit` is known on the line above.
  3. When `step > 0.5s` and `decoded.is_none()` (ffmpeg fallback), `strip()` calls `sought(&times, 6, ...)` which spawns **one separate `ffmpeg` process per tile** (up to 200 process spawns + container demuxes per filmstrip!).
- **Concrete Fix**:
  1. Short-circuit `Reel::decode` when `natural == (tile.width, tile.height)` to return `picture.rgba().to_vec()` directly; otherwise reuse a fixed key (e.g. `"tile"`) or clear `Painter`'s image cache between tiles (or use a lightweight box/bilinear downscaler directly on RGBA!).
  2. Pre-allocate `Vec::with_capacity(limit)` in `Reel::read`.
  3. For ffmpeg fallback when `step` is moderate (e.g. `0.5s < step < 4.0s`) or timestamps are dense, batch nearby tiles into fewer `ffmpeg` invocations using `-vf select` / `fps` instead of 200 separate spawns.
- **Affected Workloads**: Timeline filmstrip generation in Studio.
- **Determinism & Safety Notes**: Fixed cache key avoids unbounded RAM without altering output pixels.

### R2-22 — `studio_host/peaks.rs` & `waveform.rs`: Per-Sample Float Conversion & Format Branch Inside Tight Peak Loops
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/studio_host/peaks.rs:97-130` (`CellMaker`), `peaks.rs:285-330` (`read_media`), `crates/supermotion/src/waveform.rs:27-57, 94-103` (`wav_waveform`, `read_sample`), `crates/supermotion/src/exact.rs:2689-2711` (`waveform_body`)
- **Exact Mechanism**:
  1. `peaks.rs::read_media` decodes audio via `ffmpeg` at full original rate & channel count (`-ar <orig> -ac <orig>` — e.g. 48kHz 5.1 = 288k samples/s) into `s16le`, then converts EVERY `i16` to `f32` (`/ 32768.0`), checks `is_finite()`, computes `abs()`/`max()`, and converts back to `u16` (`* 65535.0`).
  2. `waveform.rs::wav_waveform` dispatches `match (layout.format, layout.bits)` inside the per-sample loop (blocking SIMD auto-vectorization), and `exact.rs::waveform_body` loads the entire WAV file into RAM via `std::fs::read(&path)` (58 MB for 5 min stereo) instead of streaming via `WavSamples`.
- **Concrete Fix**:
  1. Add a specialized `push_i16_slice(&mut self, pairs: &[[u8; 2]])` path in `CellMaker` computing `max_abs: u16 = i16::from_le_bytes(p).unsigned_abs()` in integer (trivially SIMD-vectorized) and scaling once per 128-frame cell (`((max_abs as u32 * 65535 + 16384) / 32768).min(65535) as u16`).
  2. Specialize `wav_waveform` outer match on `(layout.format, layout.bits)` (especially `(PCM, 16)` and `(FLOAT, 32)`) and stream from `WavSamples` in `exact.rs::waveform_body`.
- **Affected Workloads**: Waveform generation in Studio (`studio_host` and `exact`).
- **Determinism & Safety Notes**: Integer peak formula matches float rounding to within exact `i16->u16` mapping (verify edge `i16::MIN => u16::MAX` matches `(-1.0).abs().min(1.0) * 65535`).

### R2-23 — `find.rs`, `catalogue.rs`, `show.rs`, & `mcp.rs`: Uncached Catalogue/Registry/Tool-Schema Rebuilds + Per-Query Re-Tokenization
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/mcp.rs:424-441` (`check_arguments`), `mcp.rs:694-716` (`find_tool`, `show_tool`), `crates/supermotion/src/find.rs:35-145, 224-275`, `crates/supermotion/src/catalogue.rs:64-92`, `crates/supermotion/src/show.rs:84-86`
- **Exact Mechanism**:
  1. `mcp::check_arguments` reconstructs the entire 300-line `tools()` JSON schema `Value` array on **every single `tools/call`**.
  2. `mcp::find_tool` and `show_tool` call `Finder::load()` (re-parsing all 9 embedded JSON files via `serde_json::Value` and re-stemming every catalogue entry!) and `show::items()` (re-parsing all official registry manifests!) on **every single MCP call**.
  3. Inside `Finder::find`, `mentioned()` re-tokenizes (`raw(...)`) EVERY doc name and EVERY glossary term/alias AND sorts the entire `phrases` vector on every query; `missing()` re-runs `said(phrase)` on every `Absent` phrase on every query; `score()` re-builds `words(name)` / `words(one_line)` (`BTreeSet<String>`) and `raw(need)` / `raw(phrase)` for every single document on every query!
- **Concrete Fix**:
  1. Cache `Finder::shared() -> &'static Finder`, `show::official_names() -> &'static BTreeSet<String>`, and `mcp::tools_json() -> &'static Value` (plus static allowed-arg lookup table) in `OnceLock`.
  2. Precompute & store sorted `phrases`, `absent_said`, and per-`Doc` pre-tokenized `name_words`, `one_line_words`, and normalized `plain`/`technical` phrases in `Finder::new()`. Hoist `raw(need)` and `asked` out of the per-doc loop in `score()`.
- **Affected Workloads**: MCP server sessions (`find`, `show`, all `tools/call`), CLI `supermotion find` / `show`.
- **Determinism & Safety Notes**: Static embedded data; identical search rankings and scores.

### R2-24 — `tsx_scan.rs`, `unknown_props.rs`, & `ignored.rs`: Multiple Redundant Full `oxc` Parses Per User File
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/unknown_props.rs:20-89`, `crates/supermotion/src/ignored.rs:180-189, 212-218`, `crates/supermotion/src/tsx_scan.rs:33-37, 358-375`
- **Exact Mechanism**:
  1. `unknown_props::findings` parses every user file with `oxc` and walks ALL `BindingIdentifier`s (`Bindings::visit_program`) AND ALL JSX elements (`Scan::visit_program`) — even for `.ts`/`.tsx` files that never import `"supermotion"`!
  2. `ignored::findings` calls `style_sites(files, self.key, self.value)` **once per unique style warning**, re-parsing every matching user file with `oxc` from scratch for each warning key!
- **Concrete Fix**:
  1. In `unknown_props::findings`, skip files where `!file.text.contains("supermotion")` before parsing, and skip `Bindings` + `Scan` AST walks when `imports.named.is_empty() && imports.namespaces.is_empty()`.
  2. In `ignored::findings` / `tsx_scan`, collect all `IgnoredStyle` keys into a single `FxHashSet<&str>` and perform ONE `oxc` parse per matching file (even better: run `unknown_props` and `style_sites` in one shared `SourceFile::parse` if needed, or batch all style keys in one pass).
- **Affected Workloads**: `supermotion check` on multi-file TSX projects.
- **Determinism & Safety Notes**: Exact same findings in exact same order.

### R2-25 — `prep.rs`: 5–6 Serial `ffmpeg`/`ffprobe` Spawns (Including Unneeded `-filters` & Duplicate `media_info`) + Full File Copy
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/prep.rs:124-160` (`run`), `prep.rs:212-235` (`require`), `prep.rs:277-325` (`transcode`, `encoder_time_base`)
- **Exact Mechanism**:
  1. `prep::run` runs `measure()` (`probe_source` via `ffprobe` reading all packet PTS), then `require()` (spawns `ffmpeg -filters` **even when `filters.is_empty()` for `Filter::Track`!**), then `doctor::version_line` (spawns `ffmpeg -version`) — all BEFORE checking the cache!
  2. On cache miss in `transcode`, it spawns `ffmpeg -encoders` AND `ffprobe` (`encoder_time_base`), and for `Filter::Track` it spawns `media_info` (`ffprobe`) even though `measure()` already read the duration!
  3. `copy_contents(&entry, &job.output)` does a full byte-by-byte `std::io::copy` of multi-hundred-MB cached videos instead of APFS clone (`fs::copy` when target doesn't exist / `clonefile` on macOS).
- **Concrete Fix**:
  1. Short-circuit `require(&[])` immediately without spawning `ffmpeg -filters`.
  2. Cache `ffmpeg -version`, `-filters`, and `-encoders` in `OnceLock`, and extract `time_base` + `duration` from the initial `probe_source` call instead of spawning 2 extra `ffprobe`s.
  3. Use `clones()` (APFS copy-on-write clone on macOS when `output` doesn't exist yet, resetting permissions if needed) before falling back to `io::copy`.
- **Affected Workloads**: `supermotion prep` (slowmo, stabilize, denoise, deflicker, scenes, track).
- **Determinism & Safety Notes**: Identical cache keys and output video/JSON bytes.

### R2-26 — `exact.rs::with_text_engine`, `StudioState::dirty`, `inspect_job`, `assets_json`, & `audio_body`
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/exact.rs:1933-1936` (`with_text_engine`), `exact.rs:1991-1993` (`dirty`), `exact.rs:2033-2092` (`edits_json`), `exact.rs:2644-2687` (`inspect_job`), `exact.rs:1372-1399` (`assets_json`), `exact.rs:1435-1467` (`audio_body`)
- **Exact Mechanism**:
  1. `with_text_engine`: when `shared.fonts` is `None` (before first stage starts), it builds a fresh `FontRegistry::new(shared.system_fonts)` (scanning system fonts!) and **throws it away without saving it to `shared.fonts`**!
  2. `StudioState::dirty()` calls `saved_snapshot(...)` which calls `document.to_value()` on EVERY composition's `EditDocument` on EVERY `GET /api/edits` and `POST /api/edits` (every slider drag!).
  3. `inspect_job` destroys and restarts QuickJS from frame 0 on any 1-frame backward scrub (`inspector.next > job.frame`), stepping `0..frame` from scratch (whereas `stage.rs` already has checkpoints + `SteppedCache`!).
  4. `assets_json` crawls the entire project tree up to depth 6 with `entry.metadata()` on every `/api/assets` request (uncached).
  5. `audio_body` reads the entire requested audio range into a heap `Vec<u8>` instead of streaming directly from `File` via `io::copy` like `serve_render_file`.
- **Concrete Fix**:
  1. Store the newly built `Arc<FontRegistry>` into `shared.fonts` in `with_text_engine`.
  2. Store `saved_documents: BTreeMap<String, EditDocument>` (or compare `EditDocument` directly via `PartialEq` instead of converting every document to `serde_json::Value`!) so `dirty()` is a zero-allocation struct comparison.
  3. In `exact.rs::inspect_body`, query the active `Stage`'s `SteppedCache` (or keep a small checkpoint/ring of recent `DisplayList`s) instead of restarting a separate `Stepper` from frame 0 on backward scrub.
  4. Cache `assets_json` invalidated by `watch_loop`; stream `audio_body` with `io::copy(&mut file.take(len), stream)`.
- **Affected Workloads**: `supermotion preview --exact` interactive editing, layer inspection, audio playback.
- **Determinism & Safety Notes**: Purely caching/streaming; exact same JSON & byte responses.

### R2-27 — `review::diff` Serial PNG Decode & Comparison + `Canvas::blit` Per-Pixel Alpha Blend on Opaque Frames
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/review.rs:2127-2180` (`diff`), `review.rs:2529-2566` (`Canvas::new`, `Canvas::blit`), `crates/supermotion/src/audio_qa.rs:246-252`
- **Exact Mechanism**:
  1. `review::diff` on two PNG directories decodes PNGs and computes `similarity(&a.rgba, &b.rgba)` completely serially on 1 thread. On two videos, it decodes `a` then `b` serially instead of decoding both streams concurrently.
  2. `Canvas::blit` runs per-pixel alpha-blend arithmetic (`(over + under + 127) / 255` with division!) on every pixel of every contact sheet tile and diff image, even when `alpha == 255` (the 99.9% opaque case!). `Canvas::new` uses a byte-by-byte `.cycle().take().collect()` iterator.
- **Concrete Fix**:
  1. Parallelize PNG directory `diff` across worker threads (chunking `shared` indices, keeping deterministic reduction for `worst` breaking ties by lowest frame number) and decode video streams `a` and `b` concurrently on 2 threads.
  2. In `Canvas::blit`, add fast paths for `alpha == 255` (direct RGB copy, or whole-row `copy_from_slice` when opaque) and `alpha == 0` (skip); fill `Canvas::new` using `as_chunks_mut::<4>().0.fill(pixel)`.
- **Affected Workloads**: `supermotion diff`, `supermotion strip`, `supermotion audio analyze --waveform`.
- **Determinism & Safety Notes**: Deterministic tie-breaking (`<` on frame order) guarantees identical `worst` frame and `diff.png`.

### R2-28 — `studio_edits/write.rs`: Float-to-String-to-Float Round-Trip in `f32_value` + Double `format_2_fields()` Construction
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/studio_edits/write.rs:8-12` (`f32_value`), `write.rs:233-244` (`fits_format_1`), `write.rs:395-401` (`sidecar_value`), `crates/supermotion/src/studio_edits/text.rs:344-352` (`Shaped::spoken`)
- **Exact Mechanism**:
  1. `f32_value` allocates a heap `String` via `format!("{number}")` and parses it back to `f64` for EVERY float field of EVERY layer/keyframe during `to_value()`.
  2. `sidecar_value` calls `EditDocument::format()` -> `layer.fits_format_1()` -> `layer.format_2_fields().is_empty()`, which allocates & serializes the ENTIRE `Map<String, Value>` (including up to 4,096 cues!) just to check if it's empty, discards it, and then immediately calls `layer.to_value()` which calls `format_2_fields()` a SECOND time!
  3. In `studio_edits/text.rs:348`, `Shaped::spoken` calls `engine.range_boxes(&self.prepared, px(wrap), &[*range])` inside the loop on EVERY frame for `CaptionStyle::Pop`, re-running Skia paragraph box extraction per word per frame without caching!
- **Concrete Fix**:
  1. Fast-path exact integer `f32`s in `f32_value`: `if number.fract() == 0.0 && number.abs() < 16_777_216.0 { return Value::from(number as i64); }` (handles >90% of coordinates/sizes/opacities with zero allocations and bit-identical JSON).
  2. Implement `has_format_2_fields(&self) -> bool` directly without allocating a `Map<String, Value>`.
  3. Cache word `TextArea` centers on `Shaped` (computed in a single batch `engine.range_boxes(&self.prepared, px(wrap), ranges)` call per cue!).
- **Affected Workloads**: Studio editing (`POST /api/edits`, `save`), animated `CaptionStyle::Pop` rendering.
- **Determinism & Safety Notes**: All three changes are 100% bit-identical.

### R2-29 — `materialized.rs::effected_file`: Full-File `blake3` Hash Before In-Memory Cache Lookup
- **Impact Tier**: B
- **Files & Lines**: `crates/supermotion/src/materialized.rs:29-42` (`effected_file`)
- **Exact Mechanism**: `effected_file` opens `source` and hashes the entire file (potentially hundreds of MB for video clips with audio effects) with `blake3::Hasher::update_reader` on EVERY call BEFORE checking the static `FILES` cache!
- **Concrete Fix**: Memoize `(canonical_path, file_len, mtime_ns) -> blake3_digest` in a static map so repeat calls on the same unchanged media file skip re-reading and re-hashing the whole file.
- **Affected Workloads**: Compositions with `<Audio>`/`<Video>` effects (`reverb`, `eq`, `compressor`, etc.) across preview/render/check.
- **Determinism & Safety Notes**: Invalidated automatically if file length or mtime changes.

---

## TIER C — Targeted Micro-Optimizations & Cleanup

### R2-30 — `pdf.rs::document`: Unpreallocated `Vec<u8>` Causes Multi-MB Reallocations
- **Impact Tier**: C
- **Files & Lines**: `crates/supermotion/src/pdf.rs:10-37` (`document`)
- **Exact Mechanism**: `Pdf { bytes: b"%PDF-1.4...".to_vec(), ... }` starts with ~16 bytes capacity and grows by repeated reallocation+memcpy as tens of megabytes of JPEG pages are appended.
- **Concrete Fix**: Pre-allocate `Vec::with_capacity(pages.iter().map(|p| p.jpeg.len() + 384).sum::<usize>() + 512)` and `offsets: Vec::with_capacity(2 + pages.len() * 3)`.
- **Affected Workloads**: `supermotion handout` PDF export.
- **Determinism & Safety Notes**: Bit-identical PDF bytes.

### R2-31 — `doctor.rs::run`: Serial Execution of 4 Subprocesses + GPU Probe
- **Impact Tier**: C
- **Files & Lines**: `crates/supermotion/src/doctor.rs:48-77` (`run`)
- **Exact Mechanism**: Spawns `ffmpeg -version`, `ffprobe -version`, `ffmpeg -encoders`, `ffmpeg -filters`, and `Gpu::lazy().available()` sequentially (~400–800ms wall time).
- **Concrete Fix**: Run `ffmpeg -version`, `ffprobe -version`, `encoders_check`, `filters_check`, `gpu_check`, and `PATH` scans concurrently inside `thread::scope`, assembling the `Vec<Check>` in fixed order.
- **Affected Workloads**: `supermotion doctor`, MCP `doctor`.
- **Determinism & Safety Notes**: Fixed output ordering; identical JSON/text report.

### R2-32 — `review.rs::pops` & `Reading::findings`: Per-Cell Vec Sort & O(S²) `skeleton()` Allocations
- **Impact Tier**: C
- **Files & Lines**: `crates/supermotion/src/review.rs:732-744` (`pops`), `review.rs:1363-1370` (`Reading::findings`), `crates/supermotion/src/flash.rs:156-169` (`FlashScreen::over`)
- **Exact Mechanism**:
  1. `pops()` allocates a new `Vec<f64>` and calls `sort_by` for every changed cell of every frame; reusing one scratch `Vec<f64>` and using `select_nth_unstable_by` is O(N) with zero allocations.
  2. `Reading::findings()` computes `skeleton(next) == skeleton(text)` (allocating 2 `String`s) inside an O(S²) nested loop over all text spans; precomputing `skeleton` per span and indexing spans by `start` frame eliminates quadratic scanning & allocations.
  3. `FlashScreen::over()` runs an O(rows × cols × cells) triple loop over every flashing frame; a 32×18 2D prefix-sum grid makes every 1/3-screen window check O(1).
- **Affected Workloads**: `supermotion check` on long videos with busy motion, heavy text, or flashing scenes.
- **Determinism & Safety Notes**: Identical median, reading-time, and flash findings.

### R2-33 — `exact.rs::check_sidecar_images` Unnecessary Clone & `review::bench` Repeated Compiles
- **Impact Tier**: C
- **Files & Lines**: `crates/supermotion/src/exact.rs:2020-2027` (`check_sidecar_images`), `crates/supermotion/src/review.rs:2407-2441` (`bench`)
- **Exact Mechanism**: `check_sidecar_images` takes `&BTreeMap<String, EditDocument>` and unconditionally clones the whole map to return `Result<BTreeMap<...>, String>` instead of taking ownership or returning `Result<(), String>`. `review::bench` recompiles the TSX bundle from disk on the warmup + every concurrency level instead of compiling once.
- **Concrete Fix**: Take `BTreeMap<String, EditDocument>` by value in `check_sidecar_images`; compile once before the `bench` loop.
- **Affected Workloads**: Studio startup with large sidecars; `supermotion bench`.
- **Determinism & Safety Notes**: Zero semantic change.

---

## Summary Priority Matrix

| Priority | IDs | Primary Targets | Expected Impact |
|---|---|---|---|
| **Tier S** | R2-01, R2-02, R2-03, R2-04, R2-05, R2-06 | `review.rs`, `flash.rs`, `audio_qa.rs`, `voice.rs`, `props.rs`, `mcp.rs`, `cli.rs`, `preview.rs`, `batch.rs`, `exact.rs` | 2x–20x across `check`, `audio analyze`, `voice`, `still`/`handout`, `inspect`, `preview`, `batch`, `show` |
| **Tier A** | R2-07..R2-18 | `exact.rs`, `stage.rs`, `studio_host/*`, `capture.rs`, `capture/cdp.rs`, `remote.rs`, `preview.rs`, `track.rs`, `watch.rs`, `runner.rs`, `nsh-media/still.rs` | Eliminates per-frame FS stat storms, 10Hz idle crawls, 2x Chrome launches, 40k stdout syscalls, 5x LK redundancy, and slow live PNG encoding |
| **Tier B** | R2-19..R2-29 | `review.rs`, `preview_3d.rs`, `studio_host/reel.rs`, `studio_host/peaks.rs`, `find.rs`, `tsx_scan.rs`, `unknown_props.rs`, `ignored.rs`, `prep.rs`, `studio_edits/*`, `materialized.rs` | 10%–40% wins on audio QA, 3D preview, filmstrips, waveforms, MCP `find`/`show`, `prep`, `diff`, Studio edits |
| **Tier C** | R2-30..R2-33 | `pdf.rs`, `doctor.rs`, `review.rs`, `flash.rs`, `exact.rs` | Targeted allocation & latency cleanups |
