# Supermotion Performance Audit: Engine-Thread Resolvers, Studio/Preview Runtime & Kit Modules

Scope: `/Users/hmziq/nsh/motion/.claude/worktrees/speed` (`crates/supermotion/src/*`, cross-checked against workspace crates `nsh-scene`, `nsh-render`, `nsh-media`, `supermotion-3d`; zero changes proposed to upstream `longbridge/nsh`).

Every finding below is code-verified against exact lines. Ordered strictly by impact tier (**S → A → B → C**), prioritizing serial engine-thread (`supermotion-engine`) bottlenecks first because they gate all painter threads.

---

## Tier S — Critical Engine-Thread Stalls, Major Algorithmic Multipliers & Pipeline Bottlenecks

### OPT-01: `svgs.resolve` runs BEFORE `three`/`webgpu`/`gpu_views` — causing 2 failed syscalls/frame, unbounded `Reads` leak & cache wipe on every 3D frame
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:2832-2841`
  - `crates/supermotion/src/svg_motion.rs:20-58`
  - `crates/nsh-render/src/painter.rs:1824-1845` (`image_path`)
  - `crates/supermotion/src/assets.rs:15-19` (`Reads::note`)
- **Exact Mechanism**:
  In `Stepper::step`, `self.svgs.resolve` runs at line 2832 *before* `self.three.resolve` (2837), `self.webgpu.resolve` (2838), and `views.resolve` (2839). Because `three.resolve` has not yet populated `image.pixels`, every animated 3D carrier key (`asset:/.supermotion-3d/<token>/<W>x<H>`, unique per frame) enters `SvgMotions::move_image`:
  1. Misses `self.known` on every frame.
  2. `preloader.image_path` matches `asset:` and returns `Ok(<asset_root>/.supermotion-3d/<token>/<W>x<H>)`.
  3. `self.assets.note(&path)` runs `std::path::absolute(&path)` + `Stamp::of(&path)` (**syscall #1: failed `stat`**) and inserts the fake path into `Reads(BTreeMap<PathBuf, Option<Stamp>>)` **permanently** (unbounded growth: 1 entry per 3D frame, also bloating segment-cache dependency validation).
  4. `svg_file(path)` calls `File::open(path)` (**syscall #2: failed `open`**).
  5. `self.known.insert(key, None)` fills to `MAX_KNOWN = 1024`, then runs `self.known.clear()` every 1024 frames, evicting all real SVGs/images and forcing re-reads from disk.
- **Concrete Fix**:
  Run `self.svgs.resolve` *after* `three.resolve`, `webgpu.resolve`, and `gpu_views.resolve` (or fuse all image resolvers into one pass, OPT-02), and skip any `asset:/.supermotion-*` / `webgpu-view:` / `gpu-view:` prefixes in `SvgMotions`.
- **Affected Workloads**: Every animated `<Scene3D>` composition (and first frames of WebGPU/GPU views).
- **Determinism & Safety Notes**: 100% bit-identical; carrier keys can never be real SVG files on disk.

---

### OPT-02: 14–17 redundant `DisplayList` traversals + full `scene.nodes` scan per sub-frame on the serial engine thread
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:2812-2860` (`Stepper::step`: 10 `visit_mut` passes + 2–3 `visit` passes)
  - `crates/supermotion/src/render.rs:1561-1565` (double `gains_from_gpu` call!), `2910-2936` (`gains_from_gpu`)
  - `crates/supermotion/src/render.rs:1786-1803` (`task_has_eager_pixels`)
  - `crates/nsh-scene/src/display.rs:716-732` (`visit_mut` calls `Arc::make_mut` on nested `ShaderItem::from`)
  - `crates/supermotion/src/gpu_views.rs:27-52` + `crates/nsh-scene/src/tree.rs:460-470` (`Scene::gpu_views`)
- **Exact Mechanism**:
  On **every sub-frame** (multiplied by `samples` under motion blur), the serial engine thread traverses the entire `DisplayList`:
  1. `gpu_views.step()` calls `scene.gpu_views()`, which iterates **every node in `scene.nodes`** (`HashMap<u32, Node>`) and sorts a `Vec`, **even when `self.views` is completely empty** (99% of compositions, including skipped frames!).
  2. Ten consecutive `visit_mut` loops (`remote`, `materialized`, `bake::picture`, `videos` + `PlacementStack` heap `Vec`, `sksl`, `lottie`, `svgs`, `three`, `webgpu`, `gpu_views`) visit every `FillRect`/`Text`/`Save`/`Restore`/`Concat` item — even when the composition uses zero videos/3D/SkSL/Lottie/WebGPU/GpuViews.
  3. Inside `DisplayList::visit_mut`, any `ShaderTransition`/`ScreenTransition` with shared `Arc<DisplayList>` (`item.from`) hits `Arc::make_mut(from)`, **deep-cloning the nested `DisplayList` and `Vec<DisplayItem>`** even if it contains zero carrier images.
  4. In `run_pass` (`render.rs:1561-1565`), `let on_gpu = should_use_gpu(...)?; if on_gpu || gains_from_gpu(&parts, total)` invokes `gains_from_gpu` **twice** on every CPU-rendered frame in `Renderer::Auto` and `Renderer::Cpu`; and `gains_from_gpu` doesn't short-circuit inside `list.visit` even when `pixels >= GPU_PIXELS` is already true before visiting.
  5. `SegmentQueue::push` (`render.rs:1786`) runs yet another full `list.visit` in `task_has_eager_pixels` to check for `supermotion-video:`.
- **Concrete Fix**:
  1. Guard `scene.gpu_views()` in `GpuFrames::step` with `if !self.views.is_empty()` (since `views.draw` is a no-op when `views` is empty). Track `has_gpu_view_carrier` / `uses_webgpu` booleans on `Stepper` (`uses_webgpu(bundle.code())` is already computed in `driver.rs:429`).
  2. Fuse all 10 image resolvers + `has_shader_item` + `has_eager_video` + `gains_from_gpu` flags + `has_new_image` into a **single pass** over `DisplayList` that dispatches `DisplayItem::Image` by prefix once (`http`/`https`, `asset:/.supermotion-*`, `webgpu-view:`, `gpu-view:`, else regular image → `resolve_still` → `svg_motion`), tracking `PlacementStack` lazily (reusing a `Vec` on `Stepper`/`VideoFrames`) only if needed.
  3. Only `Arc::make_mut` a nested `shader_from` list if a read-only check finds an unresolved image inside it.
  4. Compute `gains_from_gpu` once (or carry `heavy` & `has_eager_video` booleans on `Stepped`) and short-circuit immediately when `pixels >= GPU_PIXELS` or first heavy item is seen.
- **Affected Workloads**: All compositions (biggest relative win on complex 2D/UI/text/data-viz scenes with 500–5,000 display items, transitions, and motion blur).
- **Determinism & Safety Notes**: Preserves exact resolver precedence (`remote` → `still` → `carriers` → `svg_motion` → `preload` → `hash`) and exact `DisplayList` hash; bit-identical across all worker counts.

---

### OPT-03: `SkslShaders::resolve_image` re-parses JSON, double-compiles/hashes SkSL, base64-decodes inline data URIs & double-stats assets every frame on the serial engine thread
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/sksl.rs:195-210`, `235-298`, `344-475`
  - `crates/nsh-render/src/runtime_shader.rs:212-243` (`inspect_uniforms`, `validate`)
- **Exact Mechanism**:
  For every `<RuntimeShader>` on every sub-frame (serial engine thread):
  1. **No held-frame fast path**: Even when `payload_hash` + size haven't changed (held frame), `resolve_image` parses JSON (`serde_json::from_str::<Value>`), calls `inspect_uniforms`, parses uniforms, resolves all children, constructs `RuntimeShaderSpec`, and calls `validate` *before* checking `state.rendered`.
  2. **Double `blake3` + double `RuntimeEffect` lookup + discarded uniform buffer**: `inspect_uniforms(source)` (`sksl.rs:265`) hashes `source` with `blake3`, looks up `EFFECT_CACHE`, allocates a `BTreeMap<String, UniformDesc>` and a `Vec<String>` (`_child_names`, immediately discarded). Five lines later, `validate(&spec)` (`sksl.rs:276`) calls `compile_effect(&spec.source)` a **second time** (second `blake3` hash) and runs `build_uniform_data` allocating a Skia `Data` buffer only to immediately drop it.
  3. **Per-frame full base64 decode on `data:` child images (`sksl.rs:407-420`)**: `load_asset` runs `nsh_render::decode_data_uri(src)` AND `blake3::hash(&bytes)` on the entire decoded image on **every frame** *before* checking `state.assets`.
  4. **Double `stat()` + `Reads` lock + 3 `String` allocs per file child image (`sksl.rs:423-475`)**: `resolve_asset_path` calls `assets.note(&path)` (`absolute` + mutex) and `path.exists()` (**stat #1**), `readable_still` allocates a lowercased extension `String`, then `load_asset` calls `std::fs::metadata(&path)` (**stat #2**) and formats 3 `String`s (`size_tag`, `font_tag`, `cache_key`).
  5. **Extra per-frame allocations**: `rest.to_owned()` (254), `BTreeMap<&String, &Value>` in `resolve_children` (356), double `format!` for `cache_key` (280) and `image.key` (295), and scanning `DisplayList` even when `state.slots.is_empty() && state.descriptions.len() == 0`.
- **Concrete Fix**:
  1. Cache parsed `(Arc<BTreeMap<String, UniformDesc>>, Arc<[String]>)` by `source_hash: [u8; 32]` on `SkslShaders` so `inspect_uniforms` runs once per unique SkSL source, not per frame.
  2. Validate uniforms & child names directly against the cached `(UniformDesc, ChildNames)` without re-calling `compile_effect` or allocating Skia `Data` in `validate(&spec)`.
  3. For `data:` inputs, key `state.assets` by `blake3(src.as_bytes())` (plus `size_tag` & `font_tag`) *before* `decode_data_uri`.
  4. Drop `path.exists()` in `resolve_asset_path` (let `std::fs::metadata` report missing files in one syscall), cache `src -> PathBuf` + `noted` per `SkslShaders`, and use typed tuple cache keys instead of formatted strings.
  5. When a shader payload has no file/video inputs, check `state.rendered` by `(payload_hash, logical_w, logical_h, pixel_w, pixel_h)` *before* JSON parsing.
- **Affected Workloads**: Any composition using `<RuntimeShader>` (especially animated shaders with image/data-URI/SVG inputs).
- **Determinism & Safety Notes**: Uniform validation errors and `combined_hash` remain identical; file child inputs still check `len`/`mtime` via the single `stat()` call so mid-pass asset replacement still invalidates keys (preserving `identical_inputs_produce_identical_keys_and_changed_asset_invalidates_key`).

---

### OPT-04: `VideoFrames::end_pass()` clears `self.resolved` every frame (busting `GpuLane` GPU texture cache) + double `stat()` & allocations per video frame on the serial engine thread
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/video.rs:140-199`, `202-273`
  - `crates/supermotion/src/render.rs:2857`, `4255-4278` (`resolve_media`)
  - `crates/nsh-render/src/gpu_lane.rs:283-305` (`GpuLane::texture` caches uploads by `Arc::ptr_eq(&texture.pixels, pixels)`)
- **Exact Mechanism**:
  1. **GPU texture cache thrashing on repeated video frames**: `render.rs:2857` calls `self.videos.end_pass()` at the end of every frame, which calls `self.resolved.clear()` (`video.rs:141`). Whenever a video frame repeats across consecutive composition frames (30fps video in 60fps comp, 24fps in 60fps, slow-motion `playbackRate < 1`, paused/frozen frames, or multi-sample motion blur), the next frame misses `self.resolved`, re-formats the `key: Arc<str>`, and allocates a **brand-new `Arc<Pixels>`**. Because `GpuLane::texture` (`gpu_lane.rs:289-294`) looks up resident GPU textures by `Arc::ptr_eq(&texture.pixels, pixels)`, every repeated video frame misses the GPU texture cache and triggers a redundant 1080p/4K RGBA upload (+ mipmap generation).
  2. **Double `stat()` + `std::path::absolute` + `Reads` lock every frame**: `decode_view` (`video.rs:154-155`) calls `resolve_media` (which runs `assets.note(&path)` → `std::path::absolute` + `Reads` mutex + `std::fs::metadata(&path)` **stat #1**) and immediately calls `probe` (which runs `std::fs::metadata(path)` **stat #2** on the exact same path).
  3. **Per-frame heap allocations on the serial engine thread**:
     - `video.rs:184`: `image.key.strip_prefix(CARRIER).map(str::to_owned)` allocates a `String` copy before checking `rect.width <= 0.0`.
     - `video.rs:257`: `unescape` calls `escaped.replace('~', "%")` (full `String` allocation) just to loop over `b'%'` instead of checking `b'~'` directly (or returning `Cow::Borrowed` when no `'~'`).
     - `video.rs:161`: `cache_key = (path.clone(), index, view)` clones `PathBuf` on every lookup in a std `HashMap` (SipHash).
     - `video.rs:166`: `tone_tag(...).map_or_else(String::new, |tag| format!("-{tag}"))` allocates an extra `String` before `format!(...)`.
     - `video.rs:236`: `carrier_key` calls `key.push_str(&format!("~{byte:02X}"))`, allocating a temporary `String` per escaped byte.
     - `video.rs:126`: `PlacementStack::new()` allocates a fresh `Vec` every frame even on compositions with zero videos.
- **Concrete Fix**:
  1. Replace `self.resolved.clear()` in `end_pass()` with a 2-generation swap (`prev_resolved` / `curr_resolved`, or a small bounded LRU of e.g. 16 entries) so repeated video frames across consecutive composition frames return the **exact same `Arc<Pixels>`** (keeping `probe`'s `resolved.retain` on `len`/`mtime` change so `mid_pass_disk_change_evicts_cached_video_pixels` still passes).
  2. Combine `resolve_media` + `probe` metadata check into a single `std::fs::metadata` call; memoize `src -> (u32 /* source_id */, PathBuf)` on `VideoFrames` (noting to `assets` once per unique path) and key `resolved` as `FxHashMap<(u32, usize, View), ResolvedFrame>`.
  3. Parse `carrier` from borrowed `&str` (avoid `to_owned()`), scan `b'~'` directly in `unescape` (`Cow<'_, str>`), return `""`/`"-plain"`/`"-aces"`/`"-neutral"` from `tone_tag`, write hex nibbles directly in `carrier_key`, and reuse a `Vec` for `PlacementStack`.
- **Affected Workloads**: All `<Video>` compositions (especially 30fps-in-60fps, slow-mo, multi-clip timelines, and studio video layers).
- **Determinism & Safety Notes**: Bit-identical pixel bytes and resolved keys; `probe()` still detects mid-pass disk changes.

---

### OPT-05: Animated SVGs force synchronous SVG DOM parsing on the serial engine thread every frame + unbounded `seen_images` leak
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/render.rs:2832-2854`, `4305-4323` (`has_new_image`, `visit_image_files`)
  - `crates/supermotion/src/svg_motion.rs:49-57`
  - `crates/nsh-render/src/painter.rs:297-315` (`preload`)
- **Exact Mechanism**:
  For every frame of an animated SVG (SMIL / CSS `@keyframes`), `SvgMotions::move_image` generates a new SVG XML string `still`, hashes it to a **unique per-frame key** `"supermotion-svg:<blake3>"`, and puts the bytes into `image.data`. Immediately after, `render.rs:2842` runs `has_new_image(&list, &mut self.seen_images)`:
  1. Because the key is unique every frame, `seen_images` misses and inserts the key (**unbounded memory growth**: 1 `Arc<str>` per animated SVG per frame for the entire render).
  2. `has_new_image` returns `true` on **every single frame**, triggering `visit_image_files` (another full `DisplayList` walk) AND **`self.preloader.preload(&list)` on the serial engine thread**!
  3. `preloader.preload(&list)` walks *every* image in the display list, acquires `ImageStore`'s mutex for every image, and **synchronously parses the entire mutated SVG XML (`SvgImage::load` / `svg_cost::check` / DOM load) on the serial engine thread** — even though `MOVED_SVG` is never reused on any future frame and parallel painter threads can decode it concurrently!
- **Concrete Fix**:
  Skip `key.starts_with(nsh_render::MOVED_SVG)` in `has_new_image` (and in `preload` on the engine thread) so unique per-frame `MOVED_SVG` snapshots do not pollute `seen_images` and are decoded in parallel on painter threads instead of blocking the serial engine thread. (Also note: `MovingSvg::read` already validated `svg_cost::check` on the base SVG.)
- **Affected Workloads**: Compositions with animated SMIL or CSS `@keyframes` SVGs.
- **Determinism & Safety Notes**: Painter threads decode the exact same `image.data` bytes with the same `FontRegistry` version; any decode error still fails the render via `record_failure`. Bit-identical output for any worker count.

---

### OPT-06: `WebGpuTextures` forces CPU readback on macOS `Bgra8Unorm` canvases; `GpuViews::draw` creates a new GPU texture every frame & holds `lock_queue` across validation on the serial engine thread
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/webgpu_views.rs:44-59` (`WebGpuTextures::texture`), `137-200` (`read_back`)
  - `crates/supermotion/src/gpu_views.rs:27-36` (`GpuFrames::step`)
  - `crates/nsh-render/src/gpu_view.rs:133-198` (`GpuViews::draw`, `validated`)
- **Exact Mechanism**:
  1. **macOS WebGPU `Bgra8Unorm` misses zero-copy (`webgpu_views.rs:56-58`)**: `WebGpuTextures::texture` restricts zero-copy borrowing to `texture.format() == wgpu::TextureFormat::Rgba8Unorm`. On macOS Metal, `navigator.gpu.getPreferredCanvasFormat()` is `bgra8unorm` — so standard WebGPU canvases hit `None`, triggering `PixelBytes::lazy` → `read_back()` (**full synchronous `device.poll(Wait)` GPU stall + staging copy + CPU BGRA→RGBA byte-swap + Skia re-upload**) on every single frame, even though Metal + Skia Ganesh natively support `ColorType::BGRA8888` zero-copy (already used in `gpu_lane.rs:116` for IOSurface!).
  2. **`GpuViews::draw` per-frame GPU texture allocation & lock-hold on serial engine thread (`gpu_view.rs:133-198`)**: Every frame runs `device.create_texture(...)` with zero texture pooling (unlike `supermotion-3d`'s `GpuRenderer::recycle`), AND holds `shared.lock_queue()` across `prepare`, `create_texture`, `render`, `queue.submit`, AND `pollster::block_on(scope.pop())` on the **serial engine thread** — directly contending with all GPU painter threads.
- **Concrete Fix**:
  1. Extend `TextureSource` / `GpuLane::texture_image` to inspect `texture.format()` and wrap `wgpu::TextureFormat::Bgra8Unorm` with `ColorType::BGRA8888` on Metal, allowing `WebGpuTextures::texture` to borrow both `Rgba8Unorm` and `Bgra8Unorm` zero-copy.
  2. Pool `GpuViews` output textures (like `GpuRenderer::outputs` / `recycle` on drop of `Pixels`) and drop `shared.lock_queue()` before `pollster::block_on(scope.pop())` (or only enable validation error scopes on first frame / debug, keeping `lock_queue` strictly around queue submissions).
- **Affected Workloads**: Compositions using WebGPU canvases (`bgra8unorm` on macOS) or native `GpuView` renderers.
- **Determinism & Safety Notes**: Zero-copy `BGRA8888` texture sampling in Skia reads the exact same RGBA values as swizzled CPU readback (verify with existing `a_gpu_painter_borrows_the_presented_texture_and_a_cpu_painter_reads_it_back` test extended to `bgra8unorm`). Texture recycling must preserve `LoadOp::Clear(TRANSPARENT)` before render (already present at `gpu_view.rs:163`).

---

### OPT-07: `kit/audio.rs` (`analyse_beats`) runs the entire FFT `onset_envelope` (thousands of 2048-pt FFTs) TWICE on the same PCM
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/audio.rs:94-103` (`analyse_beats`)
  - `crates/supermotion/src/kit/audio/beats.rs:28-60` (`onsets`, `track`), `67-93` (`onset_envelope`), `195-225` (`refine`)
- **Exact Mechanism**:
  `analyse_beats` calls `beats::track(&pcm.samples, pcm.sample_rate)` AND `beats::onsets(&pcm.samples, pcm.sample_rate)`. Both functions independently execute the full `onset_envelope(samples, rate)` loop — for a 3-minute audio track at 22,050 Hz (`HOP = 256`), that runs **15,504 × 2 = 31,008** 2048-point FFTs + 15,504 × 740 × 2 `ln()` calls! Both also independently call `refine()`, allocating `levels: Vec<Option<f64>>` twice and recomputing overlapping window dB values.
- **Concrete Fix**:
  Add `beats::analyse(samples: &[f32], rate: u32) -> (Beats, Vec<f64>)` that computes `let envelope = onset_envelope(samples, rate);` once and shares both `envelope` and the memoized `levels` table in `refine()` between beat tracking and onset picking.
- **Affected Workloads**: `useBeats`, `audio-beats`, CLI beat analysis (`file_beats`). ~2x speedup immediately.
- **Determinism & Safety Notes**: 100% bit-identical floating-point operations and output.

---

### OPT-08: `three.rs` double-parses traced 3D scenes on GPU painters, holds `lock_queue` across nested GPU readbacks, lacks font cache & single-flight asset loading
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `crates/supermotion/src/three.rs:64-85` (`LazyScene`), `158-163` (`prepare_picture`), `703-717` (`PixelBytes::lazy`)
  - `crates/supermotion/src/three.rs:827-875` (`encode_embed_png`, `render_child_rgba`)
  - `crates/supermotion/src/three.rs:342-348` (`model_asset`), `880-955` (`SharedLoader::texture`/`derived_texture`/`env_map`/`lut`/`font`), `1013-1020` (`SvgEmbed::Scene`)
- **Exact Mechanism**:
  1. **Double full scene parse for path-traced scenes on GPU painters**: `prepare_picture` (`three.rs:159`) calls `picture.scene.get(Some(shared))`, parsing the entire JSON into `parsed_gpu`. Seeing `traced == true`, it calls `pixels.rgba.load()`, whose closure calls `on_cpu.get(None)` (`three.rs:704`) — **parsing the entire scene JSON a second time** into `parsed_cpu`! (Both slots are only needed if the scene actually contains a GPU-rendered nested sub-scene.)
  2. **Global GPU queue lock held across synchronous nested-scene readback (`three.rs:856-868`)**: `render_child_rgba` acquires `let _queue = shared.lock_queue();` and holds it across BOTH `renderer.encode_and_submit` AND `renderer.read_image(&gpu_image)` (which calls `device.poll(Wait)`). That stalls **all** GPU painter threads for the entire child GPU render + readback wait.
  3. **Wasteful PNG encode + decode roundtrip for `SvgEmbed::Scene` (`three.rs:827-839`, `1013-1020`)**: Child 3D scenes embedded in SVG textures are rendered to RGBA, PNG-encoded on CPU by `encode_embed_png`, and immediately PNG-decoded back to RGBA by Skia's SVG rasterizer.
  4. **Uncached `SharedLoader::font` (`three.rs:949-951`)**: Every animated 3D frame with `Text3D` referencing a font file reads the entire `.ttf`/`.otf` from disk (`resolve_media` + `std::fs::read`).
  5. **Coarse locks & thundering herd across parallel painters**: `SceneAssets::model_asset` (342) holds `self.model_assets.lock()` across full disk I/O + GLB/glTF parsing, and `SharedLoader::derived_texture` (902) holds `self.assets.textures.lock()` across procedural texture generation — blocking all other painters. Conversely, `texture`, `env_map`, `generated_env_map`, `lut`, `model`, `svg_texture`, `scene_texture` drop the lock before building with no single-flight dedup, so on frames 0..N under `--concurrency K`, all `K` painters miss simultaneously and decode the same 4K HDR maps, models, and textures `K` times!
- **Concrete Fix**:
  1. For `LazyScene`, if `parsed_gpu` is already initialized and `traced(&scenes)` (or no nested sub-scenes were rendered with GPU), reuse `parsed_gpu` directly in `PixelBytes::lazy` instead of re-parsing into `parsed_cpu`.
  2. In `render_child_rgba`, release `_queue` before `device.poll(Wait)` inside `read_image` (taking `_queue` only around `queue.submit`, matching `webgpu_views.rs:336`).
  3. Cache `SharedLoader::font` bytes in `SceneAssets` (e.g. `FxHashMap<String, Arc<[u8]>>`).
  4. Use a per-key single-flight table (`pending: FxHashMap<K, Arc<OnceLock<...>>>`, identical to `ImageStore::get_or_make`) for `model_asset`, `model`, `texture`, `derived_texture`, `env_map`, `lut`, `svg_texture`, and `scene_texture` — eliminating both coarse lock-held-across-IO stalls and `K`-way parallel startup decoding.
  5. Where `SvgEmbed::Scene` feeds Skia's SVG resource provider, consider an uncompressed BMP/PNG-store (`Compression::NoCompression`) or direct `SkiaImage` resource provider callback to avoid zlib deflate+inflate on every nested 3D-in-SVG frame.
- **Affected Workloads**: All `<Scene3D>` compositions (especially path-traced scenes, multi-worker renders with HDR/glTF/textures, `Text3D` with custom fonts, and nested 3D-in-SVG/scene textures).
- **Determinism & Safety Notes**: Single-flight dedup and font caching return identical `Arc` payloads; releasing `_queue` before `poll(Wait)` preserves Vulkan queue submission serialization while unblocking other workers.

---

## Tier A — High-Impact Studio/Preview, Kit & Pixel-Loop Bottlenecks

### OPT-09: Studio preview re-parses & re-hashes `EditDocument` JSON every frame, runs 4 syscalls/media-layer/frame, and wipes `TextCache` on every drag edit
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/studio_host/frames.rs:300-314` (`document_of`, `edits_of`)
  - `crates/supermotion/src/stage.rs:682-704` (`Worker::overlay`)
  - `crates/supermotion/src/studio_edits/stage.rs:82-113` (`revise`, `frame_as_files_are_now`, `frame_without`)
  - `crates/supermotion/src/studio_edits/media.rs:49-146` (`names`, `load`, `locate`, `missing_images`)
  - `crates/supermotion/src/studio_edits/paint.rs:252-264` (`Overlay::picture`)
- **Exact Mechanism**:
  On every single studio preview frame request:
  1. `edits_of` (`studio_host/frames.rs:306-314`) clones the entire `edited.document` JSON `Map` **twice**, parses the entire `EditDocument` from scratch (`EditDocument::from_value`), then serializes the entire JSON back to a `String` and `blake3`-hashes it — even during playback when the document hasn't changed!
  2. `Worker::overlay` (`stage.rs:688`) calls `missing_images(document, &self.sources)` across **all** layers (even invisible/inactive ones): each media layer locks `ImageCache`, allocates a lowercased extension `String` (`names`), runs **`std::fs::metadata`** + **`std::fs::canonicalize`** (2 syscalls), and formats a `stamp` string that is thrown away.
  3. Immediately after, `frame_as_files_are_now` (`studio_edits/stage.rs:104`) calls `self.cache.forget_pictures()`, wiping `OverlayCache::pictures` every frame. Because `studio_edits::Stage` owns a *separate* `ImageCache` from `Worker::sources`, `Overlay::picture` runs **`metadata` + `canonicalize` again** (syscalls #3 & #4 per image layer per frame) and formats `"{src}@{stamp}"`.
  4. `frame_without` (`studio_edits/stage.rs:108-112`) always runs `self.videos.resolve(&mut list)` + `self.videos.end_pass()` even when the document has zero `Kind::Video` layers.
  5. `Stage::revise` (`studio_edits/stage.rs:82-98`) replaces `self.cache = OverlayCache::new(...)`, **nuking `TextCache`** on every single edit/drag tick (even moving an unrelated shape's `x` forces re-shaping every text/badge layer in the document!).
- **Concrete Fix**:
  1. Parse `(Arc<EditDocument>, u64 /* version */)` once when the document arrives/changes in `studio_host` (`Edited`), passing the cached `Edits` to every frame request.
  2. Share one `ImageCache` between `Worker` and `studio_edits::Stage`; cache `canonicalize` per `(root, src)` and coalesce `missing_images` + `load` (or validate once per edit version / media-change event from `Builds::media_changed()`).
  3. Skip `self.videos.resolve` / `end_pass` when `!self.has_video_layers`.
  4. In `Stage::revise`, preserve `TextCache` entries whose `(text, style)` did not change (keying by layer `id` + text/style fields instead of discarding `TextCache`).
  5. Replace `extension.to_ascii_lowercase()` in `MediaKind::names` with `eq_ignore_ascii_case`.
- **Affected Workloads**: Interactive Studio preview playback, scrubbing, and live layer editing/dragging.
- **Determinism & Safety Notes**: File-change freshness in Studio is still guaranteed via `metadata` (`mtime`/`len`) or `media_changed()`; rendered frames remain bit-identical.

---

### OPT-10: `stage.rs` allocates up to 9 separate `FramePainter`s (and GPU contexts) on a single thread; `studio_edits::composite` deep-clones uniquely-owned `DisplayList`s
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/stage.rs:514-563` (`Engine` owns `painter: FramePainter`), `777-807` (`Worker::cached_painter`)
  - `crates/supermotion/src/render.rs:1553-1559`, `2885-2905` (`FramePainter::paint` allocates `&mut Vec::new()`)
  - `crates/supermotion/src/studio_edits/paint.rs:28-43` (`composite`, `append`, `stepped_with`)
- **Exact Mechanism**:
  1. `run_stage` is single-threaded, yet every parked checkpoint `Engine` (`MAX_CHECKPOINTS = 8`) constructs its own `FramePainter` (`stage.rs:552`), plus `Worker::cached_painter` (9th painter). Each `FramePainter` lazily creates its own Skia `Painter` (`GrDirectContext`, `GpuLane`, surfaces, `Paragraph` cache, `LayerCache`, `PrefixSnapshot`), multiplying VRAM/RAM usage and cold-starting Skia caches whenever switching between checkpoints and `paint_cached`.
  2. `FramePainter::paint` (`render.rs:2902`) passes `&mut Vec::new()` as `scratch` instead of reusing a field on `FramePainter` (minor for RGBA, avoids re-allocating if ever used with YUV).
  3. In `render.rs:1555-1556`, `*list = studio_edits::composite(list, &overlay)` clones `list` (bumping `Arc<Vec<DisplayItem>>` strong count to 2), so `append`'s `list.push(...)` triggers `Arc::make_mut` to **deep-clone the entire base `DisplayList`** and repeatedly grow `Vec` without `reserve(overlay.len())`.
  4. In `stage.rs:154`, `FrameCache::get` clones `FrameKey` (including `composition: String` heap allocation) on every cache hit to re-insert into `by_age`.
- **Concrete Fix**:
  1. Remove `painter: FramePainter` from `Engine` and use a single `Worker::painter` (re-syncing `FontRegistry` only when `!Arc::ptr_eq`) for both `paint_and_capture` and `paint_cached`.
  2. Add `studio_edits::composite_into(list: &mut DisplayList, overlay: &DisplayList)` using `Arc::make_mut(&mut list.items)` with `reserve(overlay.len())` (and `extend_from_slice` / `cloned()`) for uniquely-owned lists in `render.rs:1555`, and pre-allocate `DisplayList::with_capacity(list.len() + overlay.len())` in `composite`.
  3. Change `FrameKey::composition` from `String` to `Arc<str>` (or use index-based LRU without cloning keys on hit).
- **Affected Workloads**: Studio preview (especially scrubbing with checkpoints & edits) and CLI renders with studio overlays.
- **Determinism & Safety Notes**: `Painter` caches are strictly keyed by `DisplayList` / font version / size, so sharing one `FramePainter` on the single `run_stage` thread is deterministic and bit-identical.

---

### OPT-11: `kit/text.rs` rebuilds Skia `FontSet`/`FontCollection` per call, re-shapes 20x in `balanced_width`, runs 20x uncached `hyphen_lines`, and clones `TextShape` inside binary search loops
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/text.rs:116-129`, `216`, `253`, `277-386`, `407-445`
  - `crates/nsh-render/src/text.rs:975-1035` (`TextShaper::new` + `shape`)
  - `crates/nsh-render/src/fonts.rs:412-436` (`FontSet::new`)
- **Exact Mechanism**:
  1. **Skia `FontCollection` rebuilt on every kit call**: `measure`, `units`, `fit`, and `text_fit` each construct `TextShaper::new(fonts)`, which creates a fresh `FontSet::new` → `FontMgr::new()` + registers all 11 bundled fonts + copies all custom fonts into a new Skia `TypefaceFontProvider` & `FontCollection`, discarding Skia's HarfBuzz shaping cache on every call.
  2. **20x redundant HarfBuzz shaping in `balanced_width` (`kit/text.rs:277-295`)**: Only `trial.max_width` changes across the 20 binary-search steps, yet `TextShaper::shape` calls `build_paragraph` (full BiDi + HarfBuzz shaping) from scratch 21 times instead of calling `paragraph.layout(middle)` on a single pre-built `Paragraph`! Also, when `balanced_width` returns `shape.max_width` early (1-line / truncated / `min_width >= limit`), `measure` (`kit/text.rs:128`) discards `greedy` and shapes the identical text a second time.
  3. **20x full `hyphen_lines` passes + uncached hyphenation (`kit/text.rs:297-386`)**: When `balance == true`, `hyphenated` binary-searches `1.0..=limit` for all 20 iterations (no early stop when `high - low < 0.5`), re-running `dictionary.hyphenate(word)` on the same words every pass, allocating `format!("{}-", &rest[..at])` twice per hyphenated line (`343` & `348`), and allocating `rest[..end].to_owned()` in `first_lines` (`379`).
  4. **Full `TextShape` (including `text: String`) cloned every binary-search iteration**: `fits_at` (`408`) clones `shape` 22 times per `fit-text` call; `line_width` (`422`) clones `shape.text` and immediately overwrites it on every iteration of `fit_line` (`436-443`), and line 443 re-measures `cut(low)` even though the loop already measured it.
- **Concrete Fix**:
  1. Reuse a thread-local (or `Kit`-cached) `FontSet` inside `TextShaper` (synced lazily via `registry.version()`).
  2. Add a `TextShaper::balance_width(&mut self, shape: &TextShape)` method that calls `build_paragraph` **once** and runs `paragraph.layout(middle)` in the 20-step binary search, returning the final `ShapedText` directly to `measure()`.
  3. In `hyphenated`, cache `word -> Vec<usize>` hyphen breaks per call, reuse a single `String` scratch buffer in `trial.text` (pushing `'-'` and popping instead of `format!`), and stop binary search once `(high - low) < 0.5` (or start `low` at the widest unbreakable word/fragment).
  4. Mutate one `trial: TextShape` in-place in `largest_size` and `fit_line`, and remember `best_width` for `low` in `fit_line`.
- **Affected Workloads**: Kinetic typography, `measureText`, `fitText`, `textFit`, `useTextUnits`, balanced/hyphenated paragraphs.
- **Determinism & Safety Notes**: Reusing `Paragraph::layout(w)` on the same built `Paragraph` matches Skia's layout contract; verify `balanced_width` & `hyphenated` unit tests remain bit-identical (note: check `high.ceil()` vs exact `high` if early-stopping binary search — stopping when `low.ceil() == high.ceil()` is mathematically guaranteed to give the exact same `high.ceil()`!).

---

### OPT-12: `FlashScreen::see` executes 2M–8.3M hardware integer divisions per frame; `FlashScreen::over` has a 4-level nested loop (~165K iters/frame)
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/flash.rs:95-145` (`FlashScreen::see`)
  - `crates/supermotion/src/flash.rs:154-205` (`FlashScreen::over`)
- **Exact Mechanism**:
  1. `FlashScreen::see` (`flash.rs:106-114`) computes `column * columns / width` (a 64-bit hardware `udiv`) on **every single pixel of every frame** (2,073,600 divisions/frame at 1080p; 8,294,400 at 4K), indexes `sums[cell][0..3]` and increments `counts[cell] += 1` per pixel, and allocates 3 heap `Vec`s (`sums`, `counts`, `means`) per frame even though `COLUMNS * ROWS == 576` is tiny and fixed!
  2. `FlashScreen::over` (`flash.rs:163-167`) scans `cells.iter_mut().find(...)` ($O(576)$ linear scan) per cell/window/frame, then at lines `171-183` checks every `11×6` window across `32×18` via a 4-level nested loop (`13 × 22 × cells.len()`, up to **164,736 iterations per flashing frame**).
- **Concrete Fix**:
  1. Precompute the exact 32 horizontal column spans `[x0..x1]` (where `x0 = (c * width).div_ceil(columns)`, exact inverse of `col * columns / width == c`) and 18 vertical row spans once per `(width, height)`. Iterate row bands → rows → column spans, accumulating into 3 scalar `u64` registers `(sr, sg, sb)` per span and writing into stack-allocated `[[u64; 3]; COLUMNS * ROWS]` (zero per-pixel division, zero per-pixel `counts` increment, zero per-frame heap allocation; enables LLVM unrolling/SIMD).
  2. In `over`, store per-frame grid occupancy/counts in a fixed `[u16; 576]` (or bitset + max count) and evaluate all `13×22` windows via a stack 2D prefix-sum table in $O(1)$ per window (286 ops vs 164,736 = ~575x faster on dense flashes).
- **Affected Workloads**: `supermotion review` / WCAG 2.3.1 flash screening across full videos.
- **Determinism & Safety Notes**: Integer addition of `u64` linear LUT entries per cell is associative/exact; cell pixel memberships match `col * columns / width == c` identically; 100% bit-identical findings.

---

### OPT-13: `lottie.rs` double-parses 32MB JSON & double-reads sidecars on payload load (even on cache hits), and allocates/clones per frame on the serial engine thread
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/lottie.rs:220-350` (`load_payload`, `resolve`, `resolve_image`)
  - `crates/supermotion/src/lottie.rs:556-645` (`confine_under_root`, `resolve_confined`, `read_capped`, `files_beside`, `animation_cache_key`, `read_info`)
- **Exact Mechanism**:
  1. **Double 32MB JSON parse + double sidecar disk reads (`load_payload` + `animation_cache_key`)**: `load_payload` reads the full Lottie file (up to 32MB) via `resolve_confined` (which calls `root.canonicalize()` + `candidate.canonicalize()` + `metadata`) + `read_capped` (second `metadata` + full read), then `animation_cache_key` calls `files_beside` which runs **`serde_json::from_slice::<Value>(bytes)` on the entire 32MB JSON** AND reads+hashes every sidecar image/font from disk — **even when the animation is already in `state.animations`**! On a miss, `parse_animation` then re-parses the entire 32MB JSON a second time and re-reads every sidecar file a second time via `loader`. (If `useLottieInfo` was also called, that's a **3rd** full file read + JSON parse.)
  2. **Per-frame engine-thread overhead (`lottie.rs:274-350`)**:
     - `resolve` walks the entire `DisplayList` even when 0 Lottie slots exist.
     - `resolve_image` allocates `rest.to_owned()` (302), `slot_key.to_owned()` (306), clones `FrameState` (including `LottieOptions` with `marker: Option<String>` and `colors: BTreeMap<String, [f32; 4]>`, line 325) *before* checking `state.rendered`, formats `cache_key()` (`String` #1), formats `cache_hash` (`String` #2), and on miss clones `LottieScene` (`BTreeMap` clone #2) and formats `resolved` (`String` #3).
     - Unseen 0×0 Lottie (`291-299`) clones the entire `Slot` just to touch the LRU instead of `state.slots.touch(slot_key)` and allocates fresh `Pixels`.
- **Concrete Fix**:
  1. Cache `canonical_root` once on `LottieSlots`; drop the duplicate `metadata` in `read_capped`.
  2. Add a file-stamp fast path `(canonical_path, len, mtime, overrides_fp) -> (sidecar_stamps, hash)` so remounts / multiple `<Lottie>` instances sharing one `src` hit `state.animations` with `stat()` checks only (zero 32MB read, zero JSON parse). On a miss, retain the sidecar `Vec<u8>`s read during hashing in a temporary `FxHashMap<String, Vec<u8>>` passed to `loader` so sidecars are read once, not twice.
  3. Short-circuit `resolve` via an `AtomicUsize` `slot_count == 0` check; compute `LottieScene::cache_key` from borrowed `&Slot` before cloning `FrameState`/`LottieOptions`, avoiding `rest.to_owned()` and `slot_key.to_owned()`.
- **Affected Workloads**: Compositions with `<Lottie>` (especially multi-instance / remounted Lottie layers, large `.json`/`.lottie` files, and `useLottieInfo`).
- **Determinism & Safety Notes**: Checking `(len, mtime)` of both the main file and referenced sidecar files preserves mid-pass edit invalidation while eliminating redundant full reads/parses; bit-identical output.

---

### OPT-14: `studio_edits` hot-path inefficiencies: double Skia layout, per-frame `range_boxes` during `CaptionStyle::Pop`, exponential `shown_at` in nested groups, and 25 linear scans + `Layer::clone()` per frame
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/studio_edits/text.rs:143-175` (`shape`, `paint_text`, `paint_caption`), `320-348` (`spoken`)
  - `crates/supermotion/src/studio_edits/eval.rs:106-143` (`settled`), `213-257` (`timed_words`, `spoken_words`)
  - `crates/supermotion/src/studio_edits/paint.rs:116-147` (`shown_at`, `paint`), `483-582` (`paint_shape`)
  - `crates/supermotion/src/studio_edits/model.rs:342-344` (`Tracks::of`)
- **Exact Mechanism**:
  1. **Double Skia paragraph layout (`text.rs:150-152`)**: `TextCache::shape` calls `engine.layout(&prepared, ...)` AND immediately calls `engine.measure(&prepared, Some(px(job.wrap)))` (note `ShapedParagraph::measure` reuses `wrapped_at`, EXCEPT `layout` uses `(job.wrap, job.rect.height/pr)` — verify `measure` width matches, or read height directly from `layout`/prepared!).
  2. **Per-frame `range_boxes` Skia query during `CaptionStyle::Pop` (`text.rs:334-340`)**: `Shaped::spoken` calls `engine.range_boxes(&self.prepared, px(wrap), &[*range])` on **every single frame** while a word is popping, instead of caching word centers on `Shaped` (like `Shaped::units` already does for `TextUnit`!).
  3. **Wasted per-frame string/Vec allocations on cache hits (`text.rs:158`, `169-174`)**: `paint_text` calls `style.transform.apply(&style.text)` (allocating a `String` for uppercase/lowercase/capitalize) on every frame even when `self.shaped` hits; `paint_caption` runs `spoken_words` → `timed_words` (`find` + `chars().count()` + 2 `Vec`s) + `transformed_ranges` (new `String` + `Vec<Utf16Range>`) every frame even on the same cue!
  4. **Exponential $O(2^d)$ `shown_at` in nested groups (`paint.rs:116-126`, `220-226`)**: `paint` calls `shown_at(group)` which recursively calls `shown_at(child)` for every descendant; then `paint_content(Group)` calls `paint(child)` which calls `shown_at(child)` **again** at every level, plus O(H) `self.hidden.contains(&layer.id)` linear scans.
  5. **`Tracks::of` linear scan × 25 + full `Layer::clone()` (`model.rs:342`, `eval.rs:106-143`)**: `settled` loops over 17 `LOOK_PROPERTIES` even when `layer.keyframes.is_empty()`; `Tracks::of` does a linear scan even though `Tracks::new` already sorted by `Property`; when *any* single look property is keyframed, `settled` deep-clones the entire `Layer` (all `String`s, `Vec<Shadow>`, `TextStyle`, `BoxStyle`, etc.) every frame *before* `place_box` even checks if opacity/scale/clip culls the layer!
  6. **Shape `CanvasOp` rebuilt every frame (`paint.rs:483-582`)**: Non-rect shapes (`Star`, `Ellipse`, `Arrow`, etc.) rebuild `Arc::new(shape_drawing(...))` every frame, and `Star` computes trig (`cos`/`sin` separately instead of `sin_cos()`) twice (in `shape_extents` and `shape_drawing`).
- **Concrete Fix**:
  1. Cache caption cue's `timed_words`, transformed text, `Utf16Range`s, and word bounding-box centers inside `Shaped` (invalidated only when `cue` or `ShapeKey` changes); only run `style.transform.apply` inside `TextCache::shape` on cache miss.
  2. Short-circuit `settled` with `if layer.keyframes.is_empty() && layer.color_keyframes.is_empty()` first, change `Tracks::of` to `binary_search_by_key` (or a direct lookup table), and evaluate `place_box` opacity/clip visibility before cloning `Layer` where possible.
  3. Memoize `shown_at` per frame (or compute bottom-up / skip re-calling `shown_at` on children already tested, or only push `Save`/group layers lazily if any child actually paints) and use `FxHashSet<&str>` for `hidden` when non-empty.
  4. Use `angle.sin_cos()` once for `Star` vertices and cache static `Arc<Drawing>` on `OverlayCache` for unkeyframed shapes.
- **Affected Workloads**: Studio overlays with animated captions (`Pop`/`Karaoke`), animated text, nested groups, or keyframed layers (both Studio preview and CLI renders with studio sidecars).
- **Determinism & Safety Notes**: 100% bit-identical display items and hashes.

---

### OPT-15: `kit/tex.rs` allocates 200–400 `String`s per glyph, lacks a glyph path cache, double-parses on `texColors`, and allocates per char in `tint()`
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/tex.rs:116-127` (`layout_request`), `167-189` (`typeset`), `217-244` (`tint`), `299-365` (`commands_d`, `number`, `glyph_path`, `Pen`)
- **Exact Mechanism**:
  1. **~200–400 heap `String` allocations per glyph**: `glyph_path` collects outline commands into a heap `Vec<PathCommand>`, then `commands_d` calls `format!("C{} {} {} {} {} {}", number(x1), ...)` — each `number()` calls `format!("{value:.5}")` + `.to_owned()` (up to 7 heap `String` allocations per curve × 30–60 curves/glyph!).
  2. **No glyph SVG-path cache**: Repeated glyphs (`x`, `+`, `=`, digits, matrix entries) re-extract Skrifa outlines and re-format SVG `d` strings every time across the same formula and across animated formulas.
  3. **Double TeX parse when `texColors` (`tints`) is non-empty (`tex.rs:168-174`)**: Always calls `parse(&self.source)`, discards the AST, then calls `parse(&tinted)`.
  4. **Per-character heap `String` allocation in `tint()` (`tex.rs:217-244`)**: Collects `Vec<char>`, then calls `chars[at].to_string()` on every non-backslash character and `format!` on every tinted token.
  5. **Double caching & serialization (`tex.rs:116-127` + `kit/mod.rs:26`)**: `Kit::answer` serializes `args` and caches in `KitAnswers`, and `layout_request` serializes `args.to_string()` a second time into a static `HashMap` with a hard `clear()` cliff at 256 entries.
- **Concrete Fix**:
  1. Write SVG path commands directly into a single pre-sized `String` inside `OutlinePen` (`Pen { scale, d: String }`) using a zero-alloc `write_number(&mut String, f64)` helper (format into `d`, trim trailing `'0'`/`'.'`/`"-0"` in-place by truncating `d.len()`).
  2. Add a bounded glyph path cache keyed by `(FontId, char_code, scale.to_bits()) -> Arc<str>` (e.g. 2048 entries).
  3. When `!self.tints.is_empty()`, parse `tinted` first and only run `parse(&self.source)` in the `Err` branch to produce source-accurate error locations.
  4. Rewrite `tint()` to slice `&source[at..end]` with `write!` (zero per-char `String` allocations).
- **Affected Workloads**: Math/LaTeX compositions (`<Tex>`, animated formulas, matrices, `texColors`).
- **Determinism & Safety Notes**: In-place formatting produces byte-for-byte identical `d` strings; glyph outlines depend solely on `(FontId, char_code, scale.to_bits())` from immutable packed KaTeX fonts.

---

## Tier B — Medium-Impact Allocations, Uncached Kit Paths & Inner-Loop Vectorization

### OPT-16: `three.rs` engine-thread overhead (`has_animated_texture` 3× multi-MB scans, `prepare_list` scan when no 3D scenes exist) & duplicated `Lru<V>` across `three`/`lottie`/`sksl`
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/three.rs:124-156` (`prepare_list`), `206-259` (`Lru`), `542-627` (`has_animated_texture`, `store_slot`), `669-740` (`resolve_image`, `resolve_picture`, `add_description_arc`)
  - `crates/supermotion/src/lottie.rs:33-86` (`Lru`)
  - `crates/supermotion/src/sksl.rs:64-110` (`Lru`)
- **Exact Mechanism**:
  1. `add_description_arc` (`three.rs:733`) calls `has_animated_texture(&scene)` on every new 3D scene JSON (up to 8MB), performing **3 full linear scans** (`<animate`, `<set`, `keyframes`) on the serial engine thread — even when the JSON doesn't contain `"\"svg\""` (which is required for `holds_animated_svg` to ever return `true`!).
  2. `three::prepare_list` (`three.rs:124`) walks every `DisplayItem` on every painted frame of *every* composition (in both `paint_list` and `blend`), even when `GPU_PICTURES` has 0 entries.
  3. The `Lru<V>` struct duplicated across `three.rs`, `lottie.rs`, and `sksl.rs` stores `entries: FxHashMap<String, (V, u64)>` + `order: BTreeMap<u64, String>`: every `insert` clones the 64-byte hex key `String` twice, and every `get()` does **two** `FxHashMap` lookups + a `BTreeMap::remove` + `BTreeMap::insert`!
  4. `three.rs:669`, `675`, `696`: `resolve_image` allocates `rest.to_owned()`, formats `"{hash}@{width}x{height}"` in `resolve_picture`, then formats `"{RESOLVED}{hash}@{width}x{height}"` again; `store_slot` allocates `id.to_owned()` on every frame even when the slot already exists; `state.rendered` doesn't store the resolved `Arc<str>` key.
- **Concrete Fix**:
  1. Guard `has_animated_texture` with `scene.contains("\"svg\"")` (or scan once with a fast byte check) before checking `<animate`/`<set`/`keyframes`.
  2. Maintain an `AtomicUsize` active count on `GPU_PICTURES` so `prepare_list` returns immediately in O(1) when 0 3D pictures exist.
  3. Replace the 3 duplicated `BTreeMap`-backed `Lru<V>`s with one shared intrusive index-based LRU (like `nsh-render/src/images.rs`'s `Lru`) keyed by `[u8; 32]` (for blake3 hashes) or `Arc<str>` (zero key clones, O(1) touch, single lookup).
  4. Store `(Arc<Pixels>, Arc<str>)` in `ThreeScenes::State::rendered` keyed by `([u8; 32], u32, u32)`, borrow `rest` without `to_owned()`, and use `state.slots.get_mut(id)` before allocating `id.to_owned()`.
- **Affected Workloads**: All `<Scene3D>`, `<Lottie>`, and `<RuntimeShader>` compositions; `prepare_list` guard helps all non-3D compositions.
- **Determinism & Safety Notes**: Pure data-structure/fast-path changes; bit-identical keys, hashes, and eviction order.

---

### OPT-17: `kit/three.rs` & `kit/mod.rs`: uncached `three-text` disk/font parsing, $O(M^2)$ char indexing, `Vec2↔f32` roundtrip, `model_parts` cache bypass, and redundant `Kit::answer` cache-hit work
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/mod.rs:21-40`, `144-160` (`Kit::answer`)
  - `crates/supermotion/src/kit/three.rs:64-90`, `119-131`, `180-210`, `253-294`
  - `crates/supermotion/src/three.rs:638-640` (`model_parts`)
- **Exact Mechanism**:
  1. **`three-text` is missing from `SHARED_CALLS`/`FONT_SHARED_CALLS`** (`kit/mod.rs:21-40`), and `custom_font` (`kit/three.rs:180-210`) reads `fontPath` from disk (`std::fs::read`) or strips whitespace + base64-decodes `fontData` and parses the entire font into a brand-new `FontBook` on every call!
  2. **$O(M^2)$ cluster indexing (`kit/three.rs:266`)**: `index: before + line[..start].chars().count()` rescans from byte 0 of `line` for every glyph cluster.
  3. **Wasted `Vec2 → f32 → Vec2` round-trip (`kit/three.rs:119-131`, `158-165`, `232-246`)**: `outline()` flattens `Vec<Vec<Vec2>>` into `Vec<Vec<f32>>`, and `outline_handle` immediately repacks `Vec<Vec<f32>>` back into `Vec<Vec<Vec2>>`!
  4. **`model_parts` bypasses `SceneAssets::models` cache (`three.rs:638-640`)**: `useScatter` calls `kit.three.model_parts(src)` which calls `model_asset(src)?.evaluate(None, 0.0, false)` directly instead of checking `self.scene_assets.models`.
  5. **`scattered` (`kit/three.rs:65`)**: `.map(|place| place.to_cols_array().to_vec())` allocates one heap `Vec<f32>` per scattered instance instead of serializing `[f32; 16]` directly.
  6. **`Kit::answer` (`kit/mod.rs:144-159`)**: Calls `self.assets.source_path(src)` (which may hit `sfx:`/`remote:`/`stat()`) + `answers.reads().note(&path)` (`absolute()` + `stat()` + mutex) on **every call**, even on a `KitAnswers` cache hit!
- **Concrete Fix**:
  1. Cache `FontBook` / parsed font bytes by `(path, len, mtime)` or `blake3(fontData)` (or add `three-text` to `FONT_SHARED_CALLS` when using registered fonts, noting `three.store_outline` idempotence).
  2. Track a monotonic `(cursor_byte, cursor_char)` pair in `registered_layout` to make indexing $O(M)$.
  3. Have `outline_points()` return `Vec<Vec<glam::Vec2>>` directly for `outline_handle`.
  4. Route `ThreeScenes::model_parts` through `self.scene_assets.models` LRU cache (same as `SharedLoader::model`).
  5. Record `reads().note(&path)` inside `KitAnswers::get_or_run`'s miss closure (or store `Option<PathBuf>` with the cached entry and note once per `Reads` instance).
- **Affected Workloads**: `<Text3D>`, `useScatter`, and repeated `useKit` calls.
- **Determinism & Safety Notes**: 100% bit-identical; `ThreeScenes::store_outline` is content-addressed by `contours_key` so caching `three-text` within a single `ThreeScenes` lifetime is exact (careful: do not share `three-text` handles across *different* `ThreeScenes` instances unless `store_outline` is also populated!).

---

### OPT-18: `kit/audio` & `fft.rs` & `beats.rs`: slow per-sample `fill_window`, loop-invariant `log2` per frame, and wasted high-frequency FFT bin magnitudes
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/audio/fft.rs:36-78` (`amplitudes`, `fill_window`)
  - `crates/supermotion/src/kit/audio.rs:171-225` (`analyse`, `loudness`, `Band::level`, `band_layout`)
  - `crates/supermotion/src/kit/audio/beats.rs:67-93` (`onset_envelope`)
- **Exact Mechanism**:
  1. `fill_window` (`fft.rs:73-78`) performs 2048 checked `i64 → usize` conversions + bounds checks per FFT window when 99.9% of windows are strictly interior and can be copied with a single `copy_from_slice` (or consumed directly by `Spectrum::amplitudes` without a separate `window` buffer copy!).
  2. `Band::level` (`kit/audio.rs:213`) recomputes `TILT_DB_PER_OCTAVE * (self.centre_hz / 1000.0).log2()` on **every band of every frame** (`64 × frames` calls to `log2`) even though `centre_hz` is constant across the whole track!
  3. `onset_envelope` (`beats.rs:76-85`) computes `real.hypot(imaginary)` for all 1,025 FFT bins inside `Spectrum::amplitudes`, then ignores ~280 high-frequency bins above `high` (8 kHz at 22,050 Hz) and ignores `0..low`; and computes `window` power in a separate pass over 2,048 floats.
  4. `loudness` (`kit/audio.rs:197-205`) scans `span` twice (sum of squares, then max abs) instead of one fused pass.
  5. *(Optional, check determinism)* `fft.rs:68` calls `real.hypot(imaginary)` (slow software libm call with overflow/underflow guards) 1,025 times per FFT instead of `(real * real + imaginary * imaginary).sqrt()` (hardware `sqrtss`/`fsqrt`).
- **Concrete Fix**:
  1. Precompute `tilt_db: f32` inside `Band` in `band_layout`.
  2. Specialize `fill_window` with clamped `0..left_pad` zero fill + `copy_from_slice` + `right_pad` zero fill (or fold directly into `Spectrum::amplitudes_slice(samples, start, bin_range, out)`).
  3. Let `Spectrum::amplitudes_range` unpack only `low..=high` for `onset_envelope` (skipping ~27% of unpack + `hypot` calls) and fuse `loudness` into a single pass.
- **Affected Workloads**: `useAudioData`, `useBeats`, `audio-data`, `audio-beats`.
- **Determinism & Safety Notes**: Items 1–3 are 100% bit-identical. Replacing `hypot` with `(r*r + i*i).sqrt()` is deterministic across threads/machines on IEEE-754 hardware, *but* can differ by 1 ULP from `libm::hypotf` (potentially changing golden hashes if tests pin exact quantized values); keep `hypot` unless golden updates are acceptable.

---

### OPT-19: `kit/code.rs`: 2 `String` allocations per line, `syntect` regex parsing on `"plain"` text, and $O(|stack| \cdot |KINDS|)$ scope matching per token
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/code.rs:121-200` (`tokenize`, `tokenize_lines`, `kind_of`, `column_of`, `expand_tabs`)
- **Exact Mechanism**:
  1. `code.rs:139`: `let line = format!("{}\n", expand_tabs(raw));` allocates TWO `String`s per line (up to 1,000 allocs per call), and `expand_tabs` walks every char calling `column_of` even when `!raw.contains('\t')` (95%+ of code lines).
  2. `code.rs:127-135`: Unknown/`"plain"` language still runs `syntect::ParseState::parse_line` over every line instead of emitting `vec![(expanded, "plain")]` directly.
  3. `code.rs:171-177`: `kind_of` checks all 15 `KINDS` prefixes against every `Scope` in the `ScopeStack` (60–120 prefix comparisons per token).
  4. `code.rs:179-185`: `column_of` does a linear scan over 51 sorted `WIDE_RANGES` instead of binary search.
- **Concrete Fix**:
  1. Short-circuit `extension(lang).is_none()` without invoking `syntect`.
  2. Reuse one scratch `line_buf: String` across lines; fast-path `!raw.contains('\t')` with `line_buf.push_str(raw); line_buf.push('\n');`.
  3. Memoize `Scope -> Option<&'static str>` in a small per-call `FxHashMap<Scope, Option<&'static str>>` (only ~10–30 distinct scopes appear in a listing) so `kind_of` is O(depth) hash lookups instead of O(depth × 15).
  4. Binary-search `WIDE_RANGES` in `column_of`.
- **Affected Workloads**: `<CodeBlock>` / code animation compositions.
- **Determinism & Safety Notes**: 100% bit-identical token output.

---

### OPT-20: `kit/path.rs`: 20,000 `Value::clone()` + `serde_json::from_value` calls per invocation and no bounded cache
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/kit/path.rs:1-79` (`tool`, `subpaths`)
- **Exact Mechanism**:
  `subpaths` (`kit/path.rs:68-74`) calls `serde_json::from_value::<[f64; 6]>(curve.clone())` on every curve — cloning up to `MAX_CURVES = 20_000` heap `Vec<Value>` arrays and running serde's `ValueDeserializer` 20,000 times per call. Additionally, `path-tool` is not cached, so identical static `usePathOffset`/`useRoundedPath`/`usePathBoolean` calls recompute full geometry on every invocation.
- **Concrete Fix**:
  1. Extract `[f64; 6]` directly from `curve.as_array()` checking `arr.len() == 6` and `arr[i].as_f64()` with zero clones and zero serde overhead.
  2. Add a small bounded LRU cache (e.g., 128 entries) inside `kit/path.rs` (avoiding unbounded `KitAnswers` growth for animated paths while accelerating static/repeated path operations).
- **Affected Workloads**: `usePathOffset`, `useRoundedPath`, `usePathBoolean`.
- **Determinism & Safety Notes**: Bit-identical `[f64; 6]` extraction (also rejects non-finite numbers via `as_f64()` identically to serde); bounded LRU is pure.

---

### OPT-21: `waveform.rs`: per-sample format dispatch in tight inner loops inhibits SIMD + heap alloc in `WavSamples::read`
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `crates/supermotion/src/waveform.rs:39-52` (`wav_waveform`), `94-103` (`read_sample`), `150-165` (`WavSamples::read`)
- **Exact Mechanism**:
  Both `wav_waveform` and `WavSamples::read` call `read_sample(layout, sample)` inside a `chunks_exact(width)` loop where `width` is runtime-variable and `read_sample` branches on `(layout.format, layout.bits)` for **every sample** (millions of samples per track), preventing LLVM auto-vectorization. For integer PCM (`8`/`16`/`24`/`32`-bit), `wav_waveform` also runs redundant `raw.is_finite()` and `raw.clamp(-1.0, 1.0)` checks on every sample. `WavSamples::read` (`waveform.rs:155`) allocates `vec![0; width]` on the heap for split reads when `width <= 8`.
- **Concrete Fix**:
  1. Hoist `match (layout.format, layout.bits)` outside the per-sample loops in both `wav_waveform` and `WavSamples::read` using constant-stride `chunks_exact(2)` / `chunks_exact(3)` / `chunks_exact(4)` / `chunks_exact(8)` (skipping `is_finite`/`clamp` on integer PCM paths).
  2. Replace `let mut split = vec![0; width];` with a stack buffer `let mut split = [0u8; 8]; let split = &mut split[..width];` and call `out.reserve(whole / width)` before extending in `WavSamples::read`.
- **Affected Workloads**: `wav_waveform` and Studio waveform peak generation (`studio_host/peaks.rs`) for WAV assets.
- **Determinism & Safety Notes**: Keep the exact `f64::from(value) * f64::from(value)` sequential accumulation order per bucket to guarantee bit-identical RMS values.

---

## Tier C — Targeted Cleanups & Micro-Optimizations

### OPT-22: `webgpu_views.rs` & `gpu_view.rs` global lock O(N) `retain()` every frame, two-pass readback swizzle, exact-only staging buffer match, and per-frame unseen-pixel allocations
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `crates/supermotion/src/webgpu_views.rs:24-26`, `106-109`, `127-129`, `181-214`
  - `crates/nsh-render/src/gpu_view.rs:34-36`, `219-221`, `325-336`
  - `crates/supermotion/src/three.rs:664-666`, `video.rs:188-190`, `lottie.rs:297-299`, `sksl.rs:249-251`, `gpu_views.rs:61-65`
- **Exact Mechanism**:
  1. Both `PRESENTED` (`webgpu_views.rs:128`) and `DRAWN` (`gpu_view.rs:220`) run `retain(|_, (held, _)| held.strong_count() > 0)` over the entire global std `HashMap` (SipHash) on **every single presented frame** instead of amortized pruning (`prune_at`, as in `three.rs`/`sksl.rs`) + `FxHashMap`.
  2. `webgpu_views::read_back` (`181-196`) copies the entire mapped staging buffer to `Vec<u8>` and then makes a second full pass over the image to swap B↔R for BGRA; fusing the BGRA swizzle into the copy pass halves memory bandwidth on CPU/Vulkan readbacks.
  3. `staging_buffer` (`webgpu_views.rs:201-214`, `gpu_view.rs:325-336`) requires `buffer.size() == size` (thrashing allocation on resize instead of best-fit `buffer.size() >= size` as in `supermotion-3d`'s `take_readback`), and evicts with `remove(0)`.
  4. All 6 resolvers allocate a brand-new `Arc<str>` + `Arc<Pixels>` + `Arc::new(vec![0; 4])` every frame for unseen (0×0) or no-frame views instead of sharing a `LazyLock<(Arc<str>, Arc<Pixels>)>` singleton.
- **Concrete Fix**: Switch `PRESENTED`/`DRAWN` to `FxHashMap` with amortized `prune_at`, fuse BGRA swizzle into the copy loop, use best-fit `>= size` staging buffer reuse, and use a static singleton `Pixels` for unseen/no-frame placeholders.
- **Affected Workloads**: WebGPU / GpuView renders and compositions with offscreen/0×0/unmounted media items.
- **Determinism & Safety Notes**: `insert` already overwrites any dead entry at a reused address, and lookups already check `Arc::ptr_eq`; 100% safe and bit-identical.

---

### OPT-23: `materialized::names_heif` per-image `String` alloc, `svg_motion::svg_file` 4KB read on raster images, and `kit/lottie.rs` duplicate read/parse
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `crates/supermotion/src/materialized.rs:124-127` (`names_heif`)
  - `crates/supermotion/src/svg_motion.rs:37-69` (`move_image`, `svg_file`)
  - `crates/supermotion/src/kit/lottie.rs:9-31` + `crates/supermotion/src/lottie.rs:642-645` (`read_info`)
- **Exact Mechanism**:
  1. `names_heif` calls `extension.to_ascii_lowercase()` (heap `String` alloc) for **every `ImageItem` with a `.` in its key on every sub-frame** (including `.png`, `.jpg`, `.svg`, and `asset:/.supermotion-*`).
  2. `svg_motion::svg_file` allocates a `Vec<u8>` and reads up to `4096` bytes on first sight of every `.png`/`.jpg`/`.webp` file before checking magic bytes; and `move_image` does a double `FxHashMap` lookup (`contains_key` + `get`) and wipes the entire map at `MAX_KNOWN = 1024`.
  3. `kit/lottie.rs` (`lottie-info`) calls `lottie::read_info`, which reads & parses the Lottie JSON completely independently of `LottieSlots`'s cache.
- **Concrete Fix**:
  1. Replace `names_heif` with `ext.eq_ignore_ascii_case("avif") || ext.eq_ignore_ascii_case("heic") || ext.eq_ignore_ascii_case("heif")` (zero allocation).
  2. In `svg_file`, read the first 16 bytes into a stack `[u8; 16]` and bail immediately on raster magic headers (PNG/JPEG/WebP/GIF) before allocating a `Vec` or reading 4KB; use `entry()` API in `move_image`.
  3. Have `kit/lottie.rs` check `kit.lottie` for an already-loaded `LottieAnimation` (or expose `info()` on `LottieAnimation`) before re-reading from disk.
- **Affected Workloads**: All image-heavy compositions and compositions calling `useLottieInfo` alongside `<Lottie>`.
- **Determinism & Safety Notes**: 100% bit-identical; magic-header check only rejects formats that cannot be UTF-8 `<svg>` or gzipped `.svgz`.

---

## Top Recommended Execution Order (Highest FPS/$ ROI First)
1. **OPT-01 + OPT-02 + OPT-23 (part 1)** — Single-pass `DisplayList` resolver, fix `svgs.resolve` ordering before `three`, guard `scene.gpu_views()`, remove duplicate `gains_from_gpu`, zero-alloc `names_heif`. Immediate win on **every** composition and huge win on 3D & complex 2D scenes.
2. **OPT-04** — Keep previous-pass `VideoFrames::resolved` (fixing `GpuLane::texture` GPU upload thrash), single `stat()`, zero-alloc carrier parsing.
3. **OPT-03 + OPT-05** — Cache SkSL uniform/child metadata & avoid double compile + per-frame data-URI base64 decode; move animated `MOVED_SVG` DOM parsing off the engine thread.
4. **OPT-06 + OPT-08** — Zero-copy Metal `Bgra8Unorm` WebGPU borrow, `GpuViews` texture pool, fix `three.rs` traced double-parse, nested readback `lock_queue` stall, font cache, and single-flight 3D asset loading.
5. **OPT-07 + OPT-11 + OPT-12 + OPT-15** — Eliminate 2x FFT in `analyse_beats`, reuse `FontSet`/`Paragraph` in `kit/text.rs`, eliminate per-pixel divisions & 4-level scan in `flash.rs`, zero-alloc SVG path writer + glyph cache in `kit/tex.rs`.
6. **OPT-09 + OPT-10 + OPT-13 + OPT-14** — Studio preview caching (`edits_of`, shared `FramePainter`, `ImageCache`, `TextCache` retention, `composite_into`, `lottie.rs` double-parse fix).