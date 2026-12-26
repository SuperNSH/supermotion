# ROUND 3/4 ADVERSARIAL VERIFICATION AUDIT REPORT

Every claim below was verified directly against the actual source files in `/Users/hmziq/nsh/motion/.claude/worktrees/speed/` and the pinned crates (`nsh-core 0.11.0`, `nsh-engine 0.11.0`, `nsh-js 0.11.0`, `nsh-bundler 0.11.0`, `nsh-webgpu 0.4.0`, `naga 30.0.2`).

**Headline Catches (Bugs/False Claims Prevented Before Implementation):**
1. **`R1-01 S1` & `R2-01 #7` (`Driver::typeset_afresh`)**: Both proposed fixes **break all 15 tests in `tests/text_start_frame.rs`** (determinism hazard — `nsh-core` emits NO `MountItem::Frame`/`Text` when fractional width changes within 1 pixel).
2. **`R2-02 XC-04` vs `R1-04 A7` (Pre-shaped `SkPicture` vs `draws_colors_from_text`)**: Direct cross-report contradiction (enabling both freezes animated span colors forever!) **plus** `XC-04` folds `draw_text_backgrounds` into `paint_text`, breaking perspective background rendering.
3. **`R2-01` `blur16.tsx` #3 ("35+ submits / 1 `shared_texture`")**: **100% FALSE** — `gpu_blend.rs:8` already sets `BATCH = 16` and `painter.rs:429-480` already batches all 16 subframes in 1 Skia submit + 1 compute submit.
4. **`R2-07 GPU2-A7` #3 (`gpu_filter.rs` removing `STORAGE_BINDING` from `t0` with `t1 <-> t2` ping-pong)**: **FALSE / WGPU HAZARD** — multi-step `DsVComposite` simultaneously reads `src` (`aux`), reads `tmp`, and writes a 3rd full-res texture `dst`.
5. **`R2-02 XC-06` #4 (`tsx/webgpu.tsx:125` calling `.destroy()` on displaced `#presented`)**: **USE-AFTER-DESTROY HAZARD** — background paint workers still sample the cloned `wgpu::Texture` while `present()` runs on the engine thread.
6. **`R2-01` `4k.tsx` #2 ("raise `glyphs_as_paths_font_size`")**: **DETERMINISM HAZARD** — violates `gpu_context.rs:124-129` and breaks `painter.rs:4447` (`text_on_the_gpu_is_bit_identical_warm_and_cold`).
7. **`R2-02 XC-01` / `R1-07 M-05` (`420v` IOSurface pool)**: Breaks `--frame-hashes` (`render.rs:2356` still activates `apple_pool` when `frame_hashes.is_some()`) and `ApplePixelBuffer::straight_rgba()` (`CVPixelBufferGetBaseAddress` returns NULL on planar `420v`!) unless gated.
8. **`R1-12 TSX-07` (`Lottie` `AffineFrame`)**: Removing `info.animated === undefined` without a `nonAffine` flag breaks `<Freeze>`, `<Sequence premountFor/postmountFor>`, and `camera.tsx::shiftedFrame` (`<Trail>`, `<EchoTunnel>`, `<Split>`).
9. **`R1-09 S1` (`override CLIPPED` in `scene.wgsl`)**: `naga 30.0.2` does **not** dead-code-eliminate `if (false) { Statement::Kill }` in IR (`pipeline_constants.rs:926`); separate entry points are safer to guarantee Metal/Vulkan HSR & Early-Z.
10. **`R1-02 OPT-06` vs `R2-01 #6` (`webgpu.tsx` `rgba8unorm`)**: `tsx/webgpu.tsx:30-33` already overrides `getPreferredCanvasFormat` to `"rgba8unorm"` — standard canvases already stay zero-copy on Metal.

---

## Detailed Verdicts (Items 1–9)

### 1. `Driver::typeset_afresh` (`R1-01 S1` / `R2-01 #7`)
- **VERDICT**: `DETERMINISM HAZARD / PARTIALLY FALSE`
- **Verified Exact Code Evidence**:
  - `crates/supermotion/src/driver.rs:901-928`: calls `work_counts()`, checks `if before.layouts == self.typeset_layouts`, then sends `control.fonts_changed()`, `settle_ready()`, `work_counts()`, and `replace_sent_texts()`.
  - `nsh-core-0.11.0/src/core/frames.rs:41, 235, 342`, `layout.rs:1166, 1363`, `text_measure.rs:168`: `frame_geometry()` rounds layout boxes to integer device pixels. `set_frame()` only emits `MountItem::Frame` if `node.frame != frame` (rounded!), and `frames.rs:235` only calls `queue_text` if `cx.content_box != content_box(&l)` (rounded!).
  - In `crates/supermotion/tests/fixtures/text/fractional.tsx` (15 cases tested by `tests/text_start_frame.rs`), `<View style={{ width: 200 + frame() * 0.13 }}><Text>...</Text></View>` changes `unrounded.width` (`200.0 -> 200.13 -> 200.26`) while `rounded` remains `200.0`. `nsh-core` emits **zero `MountItem::Frame` and zero `MountItem::Text`** (`self.pending` is empty!), yet `typeset_width(200.0, 200.13, 1.0) = 200.13` shifts centered glyphs and changes line breaks (`fixed-height`, `cut-by-height`) vs a standalone render starting at frame 1.
  - Also overstated in R1-01 S1: `Core::fonts_changed()` does **not** bump `FontRegistry::version()`, so `SkiaTextEngine::prepare_with` (`nsh-render/src/text.rs:190-209`) and `layout()` (`text.rs:239-243`) **do** hit `self.shaped` and `prepared.laid_out` in O(1) for unchanged sizes (no HarfBuzz re-shaping — the real cost is 3 cross-thread `engine.pump()` round-trips, Taffy relayout, `ParagraphSpec::from_attributed` allocations before cache hit, and `Arc<Mutex>` in `work_counts()`).
- **Required Guardrail / Correction**:
  - **DO NOT** implement R1-01 S1 Fix #3 (checking `self.pending` for `MountItem::Frame` width change) or R2-01 #7's fix (checking font version / text content change) — both fail `tests/text_start_frame.rs`.
  - **Safe, bit-identical subset**:
    1. Track live `ViewKind::Text | ViewKind::TextInput` count via `MountItem::Create`/`Remove` in `Driver::drain()`. When `live_text_or_input == 0`, skip `typeset_afresh()` completely (`nsh-core-0.11.0/src/core/fonts.rs:112` provably loops over 0 nodes).
    2. When every live text node has mounted with `no_wrap == true` and there are 0 `Input` nodes (and no `fit`/`pretty`), `typeset_width` (`layout.rs:1166`) and `lines_in_box` (`text_measure.rs:490`) ignore unrounded width — safe to skip once all created text nodes have reported `no_wrap == true`.
    3. Fix root causes of spurious Taffy layouts (e.g., `tsx/layer.tsx:1244-1249` unguarded `onLayout` `measured.set({width, height})`, which alone eliminates all 1,440 false `typeset_afresh` fires on `blur16.tsx`!).
    4. Move `work_counts` response slot into `SettleState`, use `FxHashMap` in `replace_sent_texts`, and apply zero-alloc `prepare_with` lookup (`R1-04 S4`).

---

### 2. `PrefixSnapshot` Single-Root `Save` Fix + `MIN_PREFIX_LEN = 4` (`R1-04 S1` / `R2-01 #5`)
- **VERDICT**: `CONFIRMED WITH CAVEAT`
- **Verified Exact Code Evidence**:
  - `crates/nsh-scene/src/tree.rs:1241`: wraps every node (including single root `<View>`) in `Save`..`Restore`.
  - `crates/nsh-render/src/painter.rs:54` (`MIN_PREFIX_LEN = 4`), `711`, `3047-3112` (`common_balanced_prefix_from`): `Save` pushes `LayerOpener::Restore`, so `stack.is_empty()` never holds until `items.len() - 1` (0% hit rate on all single-root TSX scenes).
  - `painter.rs:3479-3523` (`prefix_cache_respects_save_restore_and_root_transform_boundaries`): explicitly asserts 0 hits for BOTH an open `Save + Translate` AND an un-saved bare root `ClipRect`.
  - `painter.rs:617, 656, 727-745`: `self.surface = Some(surface)` reuses the same Skia `Surface` across frames without an outer `save()/restore()`, and `leading_opaque_fill` advances `paint_from = skip` and optionally pushes 1 `save()`.
- **Required Guardrail / Correction**:
  1. Distinguish plain `DisplayItem::Save` from offscreen layers (`SaveLayerAlpha`, `SaveLayerFilter`, `SaveLayerBlend`, `BackdropFilter`, `SaveLayerShader`). Cut prefix ONLY when `open_layers == 0 && backdrop_depth == 0`. Closed inner `SaveLayer..Restore` pairs inside `0..k` are already composited to the base surface and ARE safe.
  2. **Keep bare un-saved root `Translate`/`Concat`/`Clip*` (when `plain_save_depth == 0`) blocking the prefix** — otherwise bare root clips would leak across reused `self.surface` frames. Update the `Save + Translate` half of `painter.rs:3479` and add a new test verifying open `SaveLayer*` still blocks snapshots.
  3. Record ONLY the `Save`/`Translate`/`Concat`/`Clip*` ops belonging to still-open `Save` frames (drop ops from closed inner `Save..Restore` blocks). On hit: blit `cached.image` (`BlendMode::Src`) at identity/unclipped canvas FIRST, THEN replay open state ops, THEN `draw_items(&items[prefix_len..])`. Guard `new_snapshot_len >= paint_from` when `leading_opaque_fill` runs.
  4. Cost-based threshold (`R2-01 #5`): allow `prefix_len < 4` when prefix includes a gradient, `Text`, `BoxShadow`, or `Image` (unlocks `4k.tsx`'s 3-item gradient prefix), and on GPU conversely skip snapshotting trivial solid-rect prefixes (`R1-05 B3` copy-on-write VRAM copy cost).
  5. **Determinism warning on `R2-01` `4k.tsx` #2 (`r2_01_bench_tracer.md:194`)**: Do **NOT** raise `glyphs_as_paths_font_size = 128.0` or set `allow_path_mask_caching = true` in `gpu_context.rs:124-129` — that breaks `painter.rs:4447` (`text_on_the_gpu_is_bit_identical_warm_and_cold`, testing 248px text).

---

### 3. Pre-Shaped `SkPicture` Inside `ParagraphLayout` (`R2-02 XC-04`) vs `draws_colors_from_text()` (`R1-04 A7`)
- **VERDICT**: `PARTIALLY FALSE / CORRECTED` (Direct cross-report contradiction + perspective background bug)
- **Verified Exact Code Evidence**:
  - `crates/nsh-render/src/text.rs:230`: `SkiaTextEngine::draws_colors_from_text()` currently returns **`false`**. Per `nsh-core-0.11.0/src/text.rs:1735-1747`, `false` means the text engine **DOES** bake colors into `Prepared`/`TextLayout` (verified at `text.rs:647`: `style.set_color(...)`), so `nsh-core` re-prepares & re-lays out whenever colors change.
  - **Contradiction with `R1-04 A7` & `R2-01` (`kinetic.tsx`)**: `R1-04 A7` flips `draws_colors_from_text()` to **`true`** so `nsh-core` reuses the same `TextLayout` across animated color changes and shares it across differently colored text nodes (`nsh-core-0.11.0/src/core/text_measure.rs:416`). If `XC-04` replays a colored `SkPicture` stored in `ParagraphLayout` without checking span colors against `item.text`, **every animated-color text (`kinetic.tsx`, karaoke `<CueText>`, `RevealText` `hidden` spans) freezes on frame-0 colors forever!**
  - **Bug in `XC-04` (`draw_text_backgrounds` under perspective)**: `painter.rs:1627-1628` draws `draw_text_backgrounds(canvas, paragraph, &spec)` **outside** `paint_text(canvas, spec.ink(paragraph), ...)`. `gpu_context::paint_text` (`gpu_context.rs:108-126`) rasterizes its closure onto a temp surface clipped to `ink` when `matrix.has_perspective() && on_gpu` (`spec.ink()` at `text.rs:362` does NOT include `background.top`/`bottom`). Recording `draw_text_backgrounds` inside `XC-04`'s `SkPicture` clips backgrounds and alters perspective rendering.
  - **Serial overhead**: Eagerly calling `spec.ink()` (`get_line_metrics()` FFI) + `PictureRecorder` in `SkiaTextEngine::layout()` adds serial engine-thread work even for `opacity == 0`, `item.color`/`outline`/`fill`, audio passes, or skipped frames.
- **Required Guardrail / Correction**:
  1. Store `color_hash: u64` (span colors + decoration colors + hidden flags + shadow color) in `PreShapedText`, and in `Painter::draw_text()` ONLY replay `pre_shaped.picture` when `pre_shaped.color_hash == item_color_hash(&item.text)` (alongside `item.outline.is_none() && item.color.is_none() && item.fill.is_none() && pre_shaped.font_version == self.font_version`). This lets **`R1-04 A7` (`draws_colors_from_text() = true`) AND `XC-04` safely coexist**!
  2. Never record `draw_text_backgrounds` inside the `SkPicture` passed to `paint_text`; either skip `pre_shaped` when any span has `background.is_some()` or store separate `bg_rects` drawn BEFORE `paint_text`.
  3. Do NOT eagerly call `spec.ink()` in `SkiaTextEngine::layout()` — on the rare `matrix.has_perspective() && on_gpu` path, fall back to `self.paragraph()` (or compute `ink` lazily).

---

### 4. macOS `420v` (NV12) IOSurface GPU Compute (`R2-02 XC-01` & `R1-07 M-05`) + `gpu_blend` Direct IOSurface Write (`R1-05 S6` / `R2-07 GPU2-S7`)
- **VERDICT**: `CONFIRMED WITH CAVEAT`
- **Verified Exact Code Evidence**:
  - `crates/nsh-media/src/apple.rs:662`: pool currently requests `kCVPixelFormatType_32BGRA` + `kCVPixelBufferMetalCompatibilityKey: true`.
  - `crates/nsh-render/src/gpu_context.rs:45`: enables `adapter.features() - all_experimental_mask()` -> `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` is already enabled on Metal (`R8Unorm`/`Rg8Unorm` `STORAGE_BINDING` write works via `wgpu::hal::metal::Device::texture_from_raw`).
  - `crates/nsh-render/src/painter.rs:362-383`: `paint_blended_into_io_surface` confirmed to write intermediate `BlendBuffers.target`, borrow into Skia Ganesh, blit fullscreen to `32BGRA` IOSurface, and call `finish_on_gpu()` (`flush_submit_and_sync_cpu`).
  - **Critical Caveat (`--frame-hashes` & `straight_rgba()`)**:
    - `crates/supermotion/src/render.rs:2356` enables `apple_pool` even when `config.frame_hashes.is_some()` (unlike `planar_wanted` at `render.rs:1273`, which checks `config.frame_hashes.is_none()`!).
    - `apple.rs:762-780` (`ApplePixelBuffer::straight_rgba`) calls `CVPixelBufferGetBaseAddress()` expecting single-plane `32BGRA` — on planar `420v`, `CVPixelBufferGetBaseAddress()` returns **NULL** (silently hashing all-zero frames via `frame.rs:174`!), and 4:2:0 YUV is lossy so straight RGBA cannot be recovered for `--frame-hashes`.
    - `apple.rs:1178-1197` (`a_pixel_buffer_frame_from_the_pool_is_appended_as_it_is`) explicitly fills `32BGRA` and asserts `assert_eq!(frame.data(), rgba.data())`.
- **Required Guardrail / Correction**:
  1. Disable `420v` `apple_pool` (or keep `32BGRA`) whenever `config.frame_hashes.is_some()` so `--frame-hashes` remains lossless straight RGBA matching `--encoder ffmpeg`.
  2. Track buffer format (`Bgra32` vs `Nv12_420v`) on `ApplePixelBuffer`; for `420v`, read/write via `CVPixelBufferGetBaseAddressOfPlane` + `CVPixelBufferGetBytesPerRowOfPlane` (planes 0 and 1), attach `BT.709` VideoRange tags without `kCVImageBufferAlphaChannelModeKey`, and update/split `apple.rs:1178`.
  3. Combine `XC-01` (fused `gpu_blend + gpu_yuv` -> `420v` `R8Unorm`/`Rg8Unorm` IOSurface planes for opaque even `H264`/`Hevc`) with `GPU2-S7` (direct `gpu_blend` -> `32BGRA` IOSurface for `HevcAlpha`/`ProRes422`/odd sizes).

---

### 5. `Lottie` `AffineFrame` Dead Path (`R1-12 TSX-07`)
- **VERDICT**: `CONFIRMED WITH CAVEAT`
- **Verified Exact Code Evidence**:
  - `tsx/index.tsx:370`: `<Composition>` ALWAYS sets `animated: clock`.
  - `tsx/lottie.tsx:241-249`: checks `info.animated === undefined` -> **100% dead inside `<Composition>`** (`crates/supermotion/src/lottie.rs:88-93, 336-338, 360-383` never runs).
  - Audited EVERY `FrameContext.Provider` across `tsx/`:
    - Nested `<Sequence>` with `trimBefore` and `playbackRate` (`index.tsx:480-505`): algebraically **exact** (`parent.toAbsolute(offset)` folds parent `start`/`rate`/`trimBefore` into `child.start`).
    - `<Loop>` / `<SeamlessLoop>` (`index.tsx:579, 617`): already set `looped: true`.
    - **3 HIDDEN NON-AFFINE SITES**:
      1. `<Sequence premountFor > 0 || postmountFor > 0>` (`held == true`, `index.tsx:485, 495`): clamps `frame()` to `[trimBefore, lastLocal]`.
      2. `<Freeze frame={X}>` (`index.tsx:652-667`): copies `parent.start`/`parent.rate`/`parent.looped` WITHOUT setting `looped: true`!
      3. `tsx/camera.tsx:205-215` (`shiftedFrame` used by `<Trail>`, `<EchoTunnel>`, `<Split>`): subtracts `shift` from `frame()` while copying `parent.start`/`parent.trimBefore` unchanged!
      4. Also `tsx/player.tsx:580`, `tsx/native-studio-stage-layers.tsx:362`, and `tsx/transitions.tsx:643`.
- **Required Guardrail / Correction**:
  - Add `nonAffine?: boolean` to `FrameInfo`, inherit in `<Sequence>` as `parent.nonAffine || held`, set `nonAffine: true` on `<Freeze>`, `camera.tsx::shiftedFrame` (or adjust `trimBefore: parent.trimBefore - shift`), `player.tsx`, and `native-studio-stage-layers.tsx`, and replace `info.animated === undefined` in `tsx/lottie.tsx:244` with `!info.nonAffine`.

---

### 6. `gpu_filter` `MAX_COMPUTE_SIGMA` + `ds=8` + `t0` `STORAGE_BINDING` (`R1-05 A4` / `R2-07 GPU2-A7`) + CPU NEON Blur (`R2-01 blur16`)
- **VERDICT**: `MIXED` — **Two FALSE claims pruned (`GPU2-A7` #3 & `R2-01` "35 submits"); Two CONFIRMED WITH CAVEAT (`R1-05 A4` & CPU NEON blur)**
- **Verified Exact Code Evidence**:
  1. **`GPU2-A7` #3 (`gpu_filter.rs:254` removing `STORAGE_BINDING` from `t0` and ping-ponging `t1 <-> t2`) — FALSE / WGPU HAZARD**:
     - `gpu_filter.rs:581-583` uses 3-slot cyclic rotation `tmp = (src + 1) % 3, dst = (src + 2) % 3` — on Step 1 (`src = 2`), `t0` IS written as `tmp`, and on Step 2 (`src = 1`), `t0` IS written as `dst`.
     - Even if rewritten to avoid `t0`, `DsVComposite` (`gpu_filter.rs:1126-1132`, full-res DropShadow with `sigma < 4` on Step >= 1) **simultaneously reads `src` (`aux`), reads `tmp` (`src`), and writes a 3rd texture `dst`**. You cannot ping-pong full-res `DropShadow` on Step >= 1 using only `t1 <-> t2` without a resource hazard (would require either a 3rd compute texture `+64 MB` VRAM or moving full-res `DsH` alpha to a separate R8 scratch texture).
     - By contrast, `GPU2-A7` #4 (Vulkan 128 MB dummy `Load+Store` render pass at `gpu_filter.rs:1244-1255`) and #1 (`LoadOp::DontCare` at `gpu.rs:169`) are **100% CONFIRMED**.
  2. **`R2-01` `blur16.tsx` #3 ("35+ submits / 32 subframe submits because all 16 subframes reuse 1 `shared_texture`") — 100% FALSE**:
     - `gpu_blend.rs:8`: `pub(crate) const BATCH: usize = 16;`.
     - `painter.rs:429-480`: at 1080p (`<= 2,500,000` px), `batch_limit == 16`; `blend_batches` ALREADY allocates 16 `shared_texture`s, calls `hand_back_all` **once**, and calls `lane.blend` **once** (~4–5 total submits/frame, NOT 35+!). Prune this item completely.
  3. **`R1-05 A4` (`MAX_COMPUTE_SIGMA` 32 -> 100 + `ds=8` + nonzero ColorMatrix offsets) — CONFIRMED WITH CAVEAT**:
     - `gpu_filter.rs:11` (`32.0`) and `gpu_filter.wgsl:117-130` (`down_box` only has `ds=2` and `ds=4`) verified. `effective_sigma(64, 8) = 7.92`, `effective_sigma(100, 8) = 12.40`.
     - **Test update required**: `gpu_filter.rs:1496` (`supported_filters_rejects_color_matrix_with_nonzero_offsets`) explicitly asserts rejection of nonzero offsets — update it to verify PSNR parity instead.
  4. **CPU NEON Downscaled Blur + CPU `blend_cacheable` (`R2-01 blur16.tsx`) — CONFIRMED WITH CAVEAT**:
     - `render.rs:2534-2540` confirmed never sets `blend_cacheable` on CPU `blend()` (2,880 wasted surfaces on `blur16`).
     - No CPU test hardcodes exact blake3 golden digests of Skia CPU blurs (tests check `>= 48 dB` PSNR vs Skia, CPU/GPU PSNR+SSIM, and cross-worker bit-identity).
     - **Guardrail**: Apply CPU NEON downscaled blur uniformly in `Painter::save_layer_filter` for BOTH single-frame `still` and motion-blur `blend` so `tests/exact.rs:499` (`motion_blur_frames_match_the_stills`) remains 100% bit-identical!

---

### 7. `nsh-scene` `DisplayItem` 104B→56B, `Node` 820B→96B & `animator.write_dirty()` (`R1-03 S4/S5/A3`)
- **VERDICT**: `CONFIRMED WITH CAVEAT`
- **Verified Exact Code Evidence**:
  - `nsh-core-0.11.0/src/animation/animator.rs:551`: `Animator::write_dirty` exists and is unit-tested (`animator.rs:927`).
  - `crates/nsh-scene/src/tree.rs:120-139`: `Node` is private to `tree.rs` and embeds `Option<Live>` (~400B) and `Option<ImageRecord>` (~260B) inline.
  - `crates/nsh-scene/src/display.rs:621-646, 2257`: `DisplayItem` currently `<= 104B` (`display.rs:2257` asserts `<= 104`, so shrinking to `<= 56B` passes).
  - `crates/nsh-scene/src/display.rs:12, 2242-2254`: `HASH_VERSION = 11` pins **4 exact blake3 hex digests** in `the_staged_hash_is_the_digest_master_computed_byte_by_byte`.
- **Required Guardrail / Correction**:
  1. `R1-03 S2` (`hash_style` pre-hashing) & `A6` (`HashWriter` bulk writes) MUST emit the **exact same byte sequence** as today to preserve `HASH_VERSION = 11` golden digests at `display.rs:2242`. Drop `R1-03 C2`'s `BlendMode` 1-byte tag change unless bumping `HASH_VERSION`.
  2. With `animator.write_dirty()` (`R1-03 S5`), clean `self.animated.remove(&id)` and `self.canvas_values.remove(&id)` in `delete()`, on cleared default `AnimValues`, AND refresh `canvas_values` when `MountItem::Canvas` replaces a node's `Drawing`.
  3. Update `tree.rs:3433` (`image_bytes_are_retained_once`) if trimming `ImageRecord.source` (`R1-03 A3`).

---

### 8. `supermotion-3d` (6 Specific Claims)
1. **GPU `discard` `override CLIPPED` (`R1-09 S1`)** — **VERDICT: `CONFIRMED WITH CAVEAT`**
   - *Evidence*: `scene.wgsl:1707-1865` has unconditional `if clipped_by_scene(input.world) { discard; }` in all 8 main fragment entry points, disabling Apple Silicon HSR & Early-Z.
   - *Guardrail*: Verified `naga-30.0.2/src/back/pipeline_constants.rs:926` does **NOT** dead-code-eliminate `if (false) { Statement::Kill }` in IR. Use **separate unclipped entry points** (instead of relying on `override CLIPPED` + driver DCE) to guarantee zero `discard` in MSL/SPIR-V across all drivers, and separate `AlphaMode::Mask` `discard` from opaque `fs_opaque` too.
2. **`shadow.wgsl` left-associative `mat4 * mat4 * vec4` (`R1-09 A5`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `shadow.wgsl:52, 58` literally execute `layer.view_projection * draw.model * vec4f(...)` (full 64-FMA `mat4 * mat4` per vertex, unlike `vs_shadow_clip` at line 64). Parenthesizing `layer.view_projection * (draw.model * vec4f(...))` matches `vs_shadow_clip` and CPU `shadow.rs`, improving CPU/GPU parity.
3. **`three3d.tsx` 7 shadow maps (`R2-01 #7`)** — **VERDICT: `CONFIRMED WITH CAVEAT`**
   - *Evidence*: `bench/scenes/three3d.tsx:27-28` has 1 directional (`2048²`) + 1 point light (6 cube faces, `1024²`). On GPU (`gpu/mod.rs:6826`), `size = max(layer.size) = 2048` allocates ONE `2048²×7` `Depth32Float` array (`117.4 MB`) and clears all 6 point faces at `2048²` (`96 MB/frame` wasted clear). On CPU (`shadow.rs:161`), each plan already uses its own size (`2048² + 6×1024² = 41.9 MB/frame × 120f = 5.0 GB` allocated across 120 frames, NOT `2048²×7`). Splitting directional vs local GPU shadow arrays + pooling CPU shadow buffers + culling empty cube faces (0 casters in face frustum) is 100% bit-identical.
4. **`Texture::as_linear_data` (`R1-10 OPT-02`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `scene.rs:607-755` & `json.rs:1966-1968` store `pub texels: Vec<Vec4>` and `raw_rgba8: Option<Vec<u8>>` unshared (64–80 MB per 2K clone/re-conversion). Verified all `.texels` usages across the workspace are 100% read-only (`texels[i]`, `.iter()`, `assert_eq!`), so changing to `pub texels: Arc<[Vec4]>` + cached linear view requires zero call-site breakage.
5. **`extrude.rs` `cover()` (`R1-10 OPT-09`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `extrude.rs:210-250` runs global scanline trapezoidation across ALL contours of ALL glyphs simultaneously (`O(V × glyphs)` sliver cap triangles). Grouping outer loops with their contained holes (already computed via `contains()` at line 48) before triangulating per glyph cuts cap triangles ~10× (and ear-clipping cuts further) with identical flat cap geometry and 100% worker-count determinism.
6. **`path/mod.rs` `any_hit` RNG trap (`R1-11 PT-01`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `path/mod.rs:327-382` calls `random.next()` in `point()` for `AlphaMode::Auto | Blend` (`alpha < 1.0`). R1-11 PT-01's exact `!has_stochastic_alpha` guard is **mandatory** for RNG-stream bit-identity; stripping PBR shading in `shadow_point()` is unconditionally bit-identical.

---

### 9. Remaining 6 Specific Claims
1. **`bundle.rs` `Extensions::default()` filtering (`R2-05 CS-01`)** — **VERDICT: `CONFIRMED WITH CAVEAT`**
   - *Evidence*: `bundle.rs:120-121, 248-282` verified; `nsh-bundler-0.11.0/src/compile.rs:64` confirmed looping `native_module_exports(spec, ui_sets)`; `nsh-bundler-0.11.0/src/bundle.rs:181` confirmed `pub natives: Vec<String>` exists.
   - *Guardrail*: When pre-filtering `ui_sets` before `nsh_bundler::bundle()` (gated on `tailored_index` succeeding), **also retain `nsh_base::registry()` if any user file imports `"supermotion/player"`** (`tsx/player.tsx:4` imports `nsh/base`), in addition to `"nsh/base"`, `"nsh/base/plot"`, and `"nsh-webgpu"`. Post-bundle filtering via `bundled.natives` for `compile_bytecode_with` and `LocalEngine::start` is exact unconditionally.
2. **`Strip::Source` (`R2-05 CS-03`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `bundle.rs:282` passes `false` (`Strip::Nothing`); `nsh-js-0.11.0/src/bytecode.rs:31-44` confirms `Strip::Source` drops function source text while preserving exact `bundle.js:LINE:COL` stack-trace tables. Verified zero `Function.prototype.toString()` calls in `tsx/`.
3. **`tailored_index` apostrophe bug (`R1-01 S3`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `bundle.rs:1076-1089` (`lex_code`) returns `None` on any `'`/`"` in JSX text before `\n`, disabling `tailored_index`.
   - *Test note*: `bundle.rs:1572-1587` (`jsx_apostrophes`) explicitly asserts `is_none()` — update to assert `is_some()` + slim output after switching to `oxc::parser::Parser`.
4. **`ffmpeg.rs` NV12→YUV420p→NV12 bug (`R1-07 M-03` / `R1-01 S4`)** — **VERDICT: `CONFIRMED WITH CAVEAT`**
   - *Evidence*: `ffmpeg.rs:780-782, 1694` injects `,format=yuv420p` and `-pix_fmt yuv420p` even when `hardware == Hardware::VideoToolbox && input == FrameLayout::Nv12`.
   - *Guardrail*: Existing test `ffmpeg.rs:3448` (`nv12_input_is_declared_to_ffmpeg_and_only_tagged`) uses `h264()` which sets `Hardware::Software` (`libx264` DOES require `yuv420p`). Only omit `,format=yuv420p` and pass `-pix_fmt nv12` when `hardware != Hardware::Software && input == FrameLayout::Nv12 && pix_fmt == PixelFormat::Yuv420p` (keeping `Hardware::Software` and `ffmpeg.rs:3448` passing).
5. **`Picture` `BufferPool` 0% recycle (`R2-02 XC-07`)** — **VERDICT: `CONFIRMED`**
   - *Evidence*: `nsh-media/src/picture.rs:10-25` checks `Arc::get_mut(&mut self.rgba)` in `Picture::drop`, while `supermotion/src/video.rs:171` strips `Picture` via `Arc::clone(picture.rgba()).into()`. `DisplayList` clones always keep refcount > 1 when `Picture` drops in `Reader::window` -> 0% pool recycle. Moving `pool` inside the `Arc` (like `frame.rs:64-76`) fixes it to 100%.
6. **`webgpu.tsx` `rgba8unorm` vs `bgra8unorm` (`R2-01 #6` vs `R1-02 OPT-06` + `XC-06` #4)** — **VERDICT: `PARTIALLY FALSE / SAFETY HAZARD IN XC-06 #4`**
   - *Evidence*: `tsx/webgpu.tsx:30-33` already overrides `navigator.gpu.getPreferredCanvasFormat = () => "rgba8unorm"`, so `bench/scenes/webgpu.tsx` and standard WebGPU scenes ALREADY run zero-copy on Metal (`R2-01 #6` right; `R1-02 OPT-06` `Bgra8Unorm` support only helps scenes explicitly hardcoding `format: "bgra8unorm"`).
   - *Confirmed fix*: `tsx/webgpu.tsx:83` + `nsh-webgpu-0.4.0/src/surface/offscreen.rs:203` omit `GPUTextureUsage.TEXTURE_BINDING` — add `| GPUTextureUsage.TEXTURE_BINDING` in `tsx/webgpu.tsx:83`.
   - *Critical Safety Rejection (`XC-06` #4)*: **DO NOT** call `.destroy()` on the displaced `#presented` `GPUTexture` in `tsx/webgpu.tsx:125`! Background paint workers still sample the cloned `wgpu::Texture` in `PRESENTED`, and `GPUTexture.destroy()` immediately destroys the underlying GPU texture across all `Arc` clones (use-after-destroy / black frame / validation error).

---

## 10. Master Cross-Report Deduplication & Conflict Matrix (All 19 Reports)

| Topic | Overlapping Reports | Resolution / Canonical Owner |
|---|---|---|
| `Driver::typeset_afresh` | `R1-01 S1`, `R2-01 #7` | **Prune both unsafe filters**; keep only `live_text_or_input == 0` skip + `layer.tsx` `onLayout` fix (`TSX-06`) + `SettleState` slot + `R1-04 S4` zero-alloc `prepare_with`. |
| Text shaping / color cache | `R1-04 S4/A7`, `R2-01 #3`, `R2-02 XC-04` | **Conflict resolved**: Land `R1-04 S4` (lazy `spec.ink()` + zero-alloc hash) + `R1-04 A7` (`draws_colors_from_text() = true`); if adding `XC-04` `SkPicture`, **must** gate on `color_hash` match & keep `draw_text_backgrounds` + `spec.ink()` out of `SkPicture`. |
| `PrefixSnapshot` | `R1-04 S1/B1`, `R1-05 B3`, `R2-01 #5` | Unify into one change: plain-`Save` state replay (not bare root clips) + cost-based threshold (allowing len 3 gradient on CPU/GPU, blocking trivial solid-rect copy-on-write on GPU). |
| macOS Zero-Copy IOSurface & `gpu_blend` | `R1-01 S4`, `R1-05 S1/S6`, `R1-07 M-01/M-05`, `R2-02 XC-01/XC-03`, `R2-07 GPU2-S7` | Unify into one pipeline: `420v` NV12 IOSurface + fused `gpu_blend+gpu_yuv` + async fence for opaque even H264/HEVC (gated OFF when `frame_hashes.is_some()`); direct `32BGRA` IOSurface write for `HevcAlpha`/`ProRes422`; adaptive backoff/`Condvar` replacing 1ms `POLL`. |
| `ffmpeg` NV12 double conversion | `R1-01 S4`, `R1-07 M-03` | Same bug — fix ONLY for `hardware != Hardware::Software && input == Nv12 && pix_fmt == Yuv420p` (preserves `ffmpeg.rs:3448`). |
| GPU worker cap (8 -> 4) & CPU cap (8 -> 12–16) | `R1-01 S5`, `R2-01 #0/#4`, `R2-05 CS-11`, `R2-02 XC-10` | Unify: workload-aware CPU workers (12–16), cap `GpuLane`s at `<= 4` even under `--renderer auto`, scale `RESOURCE_CACHE_BYTES` to frame size (`CS-11`), and cap nested `supermotion-3d`/`planes.rs` threads to 1 when inside multi-worker `Lanes` (`XC-10`). |
| Font init & 18× `FontSet` rebuilds | `R1-04 A4/C1`, `R2-01 #4`, `R2-02 XC-09`, `R2-05 CS-04/CS-07` | Unify: `Painter::with_fonts` + lazy `OnceCell<FontSet>` + `ImagePreloader` replacing `Stepper::preloader` + 5 per-family lazy `OnceLock`s with zero-copy `Data::new_with_owner` + lazy `PLUS_DARKER_SKSL`. |
| `gpu_filter` atlas & `blur16` | `R1-05 S5/A4/B4`, `R2-01 #4`, `R2-07 GPU2-A7` | **Prune** `R2-01` "35 submits" (false: `BATCH=16`) and `GPU2-A7` #3 `t0` `STORAGE_BINDING` removal (hazard on Step>=1 `DsVComposite`). Keep: Vulkan 128 MB dummy pass removal, directional `filter_reach` + clipped atlas clear, `MAX_COMPUTE_SIGMA=100` + `ds=8` + single-frame/4K support, CPU `blend_cacheable` + uniform CPU NEON downscaled blur. |
| CPU Motion Blur (`blend.rs`) & `peek_pixels` | `R1-01 A5`, `R1-04 S2/S3`, `R2-06 R2-S1` | Same subsystem — combine `Surface::peek_pixels()` + `const BGRA: bool` YUV + NEON/AVX2 pre-weighted LUT & `vqdmulhq_n_s32` / Granlund-Montgomery reciprocal `resolve` + 2-row L1 YUV strip fusion. |
| `DisplayList` traversals & `Scene` rebuilds | `R1-01 A2`, `R1-02 OPT-02`, `R1-03 S1/S3/A5`, `R2-01 #1/#6` | Unify: `DisplayList` content-flag bitmask + image-index sidecar (eliminates 14–17 empty resolver walks) + whole-scene clean `DisplayList` fast path (eliminates 120 held-frame rebuilds in `hold.tsx`) + `animator.write_dirty()`. |
| Cold start & redundant compiles | `R1-01 S2/S3/A1/C1`, `R2-03 R2-05/R2-06`, `R2-05 CS-01..CS-10` | Unify: `compile_once` `Arc<Bundle>` + disk bytecode cache + `oxc` `tailored_index` + `build.rs` static catalog + filtered `ui_sets` (`CS-01`, keep `supermotion/player` -> `nsh/base`) + `Strip::Source` + lazy source maps + cached `ffmpeg_encoders` + single `OnceLock` `props.rs`. |
| `supermotion-3d` GPU/CPU/IPC | `R1-09`, `R1-10`, `R2-01 #7`, `R2-02 XC-05/XC-06`, `R2-06 R2-S2/S3/S5/S6/A4/A6/A7/A8/A9` | Complementary; apply `S1` via separate unclipped entry points (not `override CLIPPED`), keep `PT-01`'s `!has_stochastic_alpha` guard, unify `XC-05` retained delta IPC with `TSX-01..03`. |
| `WebGPU` interop | `R1-02 OPT-06/OPT-22`, `R2-01 #6`, `R2-02 XC-06` | Keep `TEXTURE_BINDING` fix + `Bgra8Unorm` fallback + drop redundant `size()` FFI & `PRESENTED` O(N) `retain()`; **prune** `#presented.destroy()` (use-after-destroy hazard). |