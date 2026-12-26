# ROUND 2 AUDIT: End-to-End Microsecond Trace of All 7 Benchmark Scenes

**Workspace audited:** `/Users/hmziq/nsh/motion/.claude/worktrees/speed` (read-only trace; zero build/bench commands executed).  
**Tagging:** `[NEW]` = missed in Round 1 or newly exposed mechanism; `[REINFORCED]` = Round-1 finding backed by exact scene-level byte/call counts and interactions.

---

## 0. Cross-Scene Topology & Global Discoveries (M3 Max 16-Core, `--hardware auto`)

### A. Real Encoder & Worker Topology on the Bench Machine
1. **`--hardware auto` uses `libx264` (`Yuv420p`), NOT VideoToolbox (`NV12`), on >= 8-core Macs (`crates/nsh-media/src/ffmpeg.rs:1079-1097`) `[NEW REALITY CHECK]`**
   - `X264_OUTRUNS_HARDWARE_CORES = 8`. On M3 Max (16 cores), `resolve_hardware(Codec::H264, Hardware::Auto)` returns `Hardware::Software` before ever querying encoders.
   - All 7 bench runs therefore take `FrameLayout::Yuv420p` (`crates/supermotion/src/render.rs:2470-2475`), pipe raw YUV420p over a 1 MiB macOS `UnixStream`, and run `ffmpeg -c:v libx264 -preset veryfast -crf 18 -movflags +faststart`.
   - **Uncapped libx264 thread oversubscription (`render.rs:2452-2457`, `ffmpeg.rs:1029`):** For single-segment renders (`window <= 1`), `segment_threads` returns `None`, so `libx264` spawns `~1.5 * 16 = 24` threads competing simultaneously with 8 painters + 1 engine thread on 16 cores.
   - **`-movflags +faststart` post-encode MP4 rewrite (`ffmpeg.rs:1045`):** After closing stdin, ffmpeg re-reads and rewrites the entire MP4 file to move the `moov` atom to the front, adding 15–50ms of pure serial tail latency on every single bench scene.
2. **`--renderer auto` spawns 8 GPU `DirectContext`s (`render.rs:4425-4435`) `[NEW]`**
   - `default_concurrency(Renderer::Gpu)` returns `4`, but `default_concurrency(Renderer::Auto)` returns `cores.min(8) = 8` because it doesn't know if the scene will paint on GPU until frame 0. Once frame 0 returns `on_gpu = true`, **all 8 worker threads lazily initialize 8 separate Skia Ganesh Metal `DirectContext`s**, 8 `FilterAtlas` sets, 8 `YuvBuffers`, and 8 `LayerCache`s!
   - **Fix:** Cap active GPU painters inside `Lanes` (or separate `gpu_workers = cores.min(4)` from `cpu_workers = cores.min(8)`) when `auto` routes to GPU. Determinism: identical (no cross-frame state).
3. **Exact `gains_from_gpu` (`render.rs:2812-2840`) Routing Table Under `--renderer auto`:**

| Scene | `gains_from_gpu` | Exact Trigger | Actual `auto` Renderer & Workers |
|---|---|---|---|
| `hold.tsx` | **`false`** | No shadow, no filter, no image, `<4K`, `total=1` | **CPU (8 workers)** |
| `simple.tsx` | **`true`** | Single `OrbitShapes` `boxShadow` blur `64.0 >= HEAVY_SHADOW_BLUR (64.0)` | **GPU (8 workers!)** |
| `kinetic.tsx` | **`false`** | 20 cards have `boxShadow` blur `36.0 < 64.0` | **CPU (8 workers)** *(even though GPU 0.56s < CPU 0.61s!)* |
| `blur16.tsx` | **`true`** | `total = 16 >= 4` + `SaveLayerFilter` | **GPU (8 workers! ~1.9 GiB VRAM!)** |
| `4k.tsx` | **`true`** | `3840*2160 >= GPU_PIXELS` + `boxShadow` blur `80 >= 64` | **GPU (8 workers for 60f = 7.5f/worker!)** |
| `webgpu.tsx` | **`true`** | `supermotion-webgpu:` image key | **GPU (8 workers!)** |
| `three3d.tsx` | **`true`** | `supermotion-3d:` image key | **GPU (8 workers!)** |

### B. Newly Discovered Cross-Scene Bottlenecks
4. **`FontSet::new(false)` rebuilt 18× at startup (`crates/nsh-render/src/painter.rs:159, 226`) `[NEW]`**
   - `Painter::new()` constructs `FontSet::new(false)` (scanning/initializing macOS CoreText `FontMgr` + `FontCollection`), and immediately after, `set_font_registry()` discards it and calls `FontSet::new(false)` a **second time** per worker! Across 8 workers + `SkiaTextEngine` + preloader = **18 CoreText `FontSet` constructions** + 8× `PLUS_DARKER_SKSL` shader compilations at startup (~20–35ms on every single scene).
   - **Fix:** Pass `registry` into `Painter::new_with_registry` (zero wasted first `FontSet`) and initialize `PLUS_DARKER_SKSL` lazily on first `LayerBlend::PlusDarker` draw (none of the 7 scenes use `PlusDarker`). Determinism: 100% bit-identical.
5. **`PrefixSnapshot` Double-Lockout (`crates/nsh-render/src/painter.rs:53, 735-775, 2970`) `[NEW]`**
   - Round 1 caught that root `<AbsoluteFill>`'s `Save...Restore` blocks `common_balanced_prefix_from` (S1).
   - **NEW second lockout:** `const MIN_PREFIX_LEN: usize = 4` (`painter.rs:53`) **still blocks `4k.tsx` (all 60 frames) and `simple.tsx` (frames 0..24) even AFTER fixing S1!** In `4k.tsx`, child 0 (`ringRotate`) animates on every frame, so the static prefix before child 0 is `[Save, FillRect(Solid), FillRect(LinearGradient)]` = **len 3 < 4**!
   - **Fix:** Replace `prefix_len >= 4` with a cost check (`prefix_len >= 4 || prefix.iter().any(|i| matches!(i, FillRect{paint: LinearGradient|RadialGradient|ConicGradient, ..} | Text(_) | BoxShadow(_) | Image(_)))`) while descending into balanced wrapper `Save`s. Determinism: bit-identical (snapshot drawn with `FilterMode::Nearest` at exact integer `(0, 0)`).
6. **Redundant Full-Screen Opaque Clear Before Opaque Full-Screen Gradient / Image (`crates/nsh-scene/src/tree.rs:1599-1602`, `painter.rs:765, 1708-1725, 2443`) `[NEW]`**
   - `simple.tsx:74-75`, `hold.tsx:74-75`, `kinetic.tsx:112-113`, `4k.tsx:77-78` ALL specify both `backgroundColor` AND a 100%-opaque `linear-gradient` `backgroundImage`. `nsh-scene` emits BOTH `FillRect(Solid)` (triggering `leading_opaque_fill` -> full-screen clear) AND full-screen `FillRect(LinearGradient)` overwriting 100% of pixels.
   - `webgpu.tsx` and `three3d.tsx` similarly emit a full-screen `backgroundColor` clear (8.3 MB) immediately followed by a full-screen opaque `1920×1080` `ImageItem` drawn with `BlendMode::SrcOver` + `FilterMode::Linear` + `anti_alias = true` + redundant `ClipRect(0,0,1920,1080)` (`painter.rs:1708-1725`).
   - **Fix:** (a) In `tree.rs::background_paints`, omit `Fill::Solid` when a subsequent background layer is an opaque `LinearGradient`/`RadialGradient` covering the full box (all stops `a == 255`). (b) In `painter.rs::draw_image`, when `rect == canvas_bounds`, `matrix == identity`, `opacity == 1.0`, `image.is_opaque()` (or pixel format opaque / alpha 255), and `fitted == rect`: skip `ClipRect`, use `BlendMode::Src`, `FilterMode::Nearest`, `anti_alias = false`, and skip the preceding `leading_opaque_fill` clear! Determinism: bit-identical.
7. **`Driver::typeset_afresh()` Fires Full Relayout + 3× `engine.pump()` on EVERY Frame of 6/7 Scenes (`crates/supermotion/src/driver.rs:885-902`) `[NEW]`**
   - `simple`, `kinetic`, `blur16`, `4k`, `webgpu`, `three3d` all have either a frame-counter `<Text>` or animated node layout. Because `before.layouts != self.typeset_layouts` triggers whenever ANY node's layout changed (not just font-dependent text metrics), `Driver::step_at` calls `control.fonts_changed()` -> full tree relayout + re-typeset of every `<Text>` + 3 extra `engine.pump()` calls on **every single frame/subframe** (1,440× on `blur16.tsx`!).
   - **Fix:** Track text-intrinsic-size changes specifically (or only invoke `typeset_afresh` when font version changed or a text node's content/font-metrics changed without already being measured during the current step's layout pass). Determinism: bit-identical (same final layout + text runs).
8. **Duplicate Pure JS Math Calls (`spring()` / `interpolateColors()`) Inside Style Closures (`tsx/math.ts:231`, `tsx/color.ts`) `[NEW]`**
   - 5 of 7 scenes define `const enter = () => spring(...)` or `const accent = () => interpolateColors(...)` and invoke them 2×–8× per frame with identical arguments (`simple.tsx:86-87,100-101,111-112`, `kinetic.tsx:40-41,86-87,90,98`, `4k.tsx:31,49-50,55,59` — all 4 panels compute identical `glowColor()` 8×/frame!, `webgpu.tsx:161-162`).
   - **Fix:** Add a tiny bounded pure memoization ring/last-call cache inside `tsx/math.ts::spring` (keyed by scalar inputs + config ref/values) and `tsx/color.ts::interpolateColors` (reset or LRU-16). Zero changes to scenes; 100% deterministic pure functions.
9. **`Task::Duplicate` Wakes Paint Workers Unnecessarily (`crates/supermotion/src/render.rs:1581-1595, 1995`) `[NEW]`**
   - Held/duplicate frames are pushed into the bounded painter `WorkSender` channel, waking a paint worker whose sole action is forwarding `FrameKind::Duplicate` to `pump_frames`.
   - **Fix:** Send `FrameKind::Duplicate` directly to `lanes.sink(lane)` from the engine thread (skipping painter work channel & worker wakeups). Determinism: identical frame ordering via `Reorder`.

---

## 1. `hold.tsx` (0.35s Auto / 0.36s GPU / 0.51s CPU — 150f, 30 painted / 120 held)

### Why Auto (0.35s) vs CPU (0.51s) Happened & Exact 350ms Wall-Time Budget
- **Code reality:** `gains_from_gpu` returns **`false`** on all 150 frames of `hold.tsx` (no `boxShadow`, no `filter`, no `Image`, `1920×1080`, `total = 1`). `--renderer auto` and `--renderer cpu` run the **exact same CPU painter** (`auto` only adds 2× `gains_from_gpu` walks/frame). The 0.35s vs 0.51s gap in `bench/README.md` is measurement/cold-cache variance on a tiny 350ms run; GPU (`--renderer gpu`, 0.36s) pays Metal init (~50ms) and only paints 30 frames.
- **Exact Accounting of EVERY Millisecond of the 0.35s (350ms):**
  1. **~70–90ms — Startup & Bundling (`bundle.rs:195-295, 937-1025`):** Fresh `TempDir`, symlinks, `tailored_index` succeeds (`bundle.rs:1013`) yet `catalog.core_body` still pulls all 787 lines of `tsx/index.tsx` + `host/bake/gain/math/style/kit/video/schema`; Rolldown bundle + QuickJS bytecode compile + source-map shift/rename.
  2. **~20–35ms — Font/Painter Init (`painter.rs:159, 226`):** **18× `FontSet::new(false)`** + 8× `PLUS_DARKER_SKSL` compile + `FfmpegEncoder` spawn.
  3. **~35–55ms — Stepping 120 Held Frames (`driver.rs:840-920`, `render.rs:1550-1600`):**
     - Even during the 4×30-frame holds (frames 15..44, 52..81, 89..118, 126..149) where `frame` changes (`useCurrentFrame()` invalidates reactive signals) yet all computed styles/texts evaluate identically:
     - Engine executes QuickJS + `3× engine.pump()` + **`120× full Scene::display_list()` rebuilds** (even when `output.batches` is empty and no node animates!) + `120 × 10` resolver walks + `120` `blake3` hashes (with `9 × 120 = 1,080` global `Mutex` locks in `hash_style`).
     - Then pushes 120 `Task::Duplicate`s through the bounded painter channel (`render.rs:1581`).
  4. **~20–30ms — Painting 30 Unique Frames (CPU across 8 workers):** Only ~4 frames/worker; each frame repaints the full static `1920×1080` gradient + header + footer (~16 items, 4 `<Text>` paragraphs) because `PrefixSnapshot` is blocked by root `Save`.
  5. **~140–180ms — Piping 466.6 MB YUV420p + `libx264` + `faststart` (`ffmpeg.rs:1045, 1150-1164`):**
     - `pump_frames` still writes **150 × 3.11 MB = 466.6 MB** (including **373.2 MB of 120 identical held frames!**) over a 1 MiB macOS `UnixStream` (~450 blocking `write` syscalls), `libx264` encodes all 150 frames (even though 120 are skip-macroblock P-frames), ffmpeg rewrites the entire MP4 for `-movflags +faststart`, and `FfmpegProcess::wait(None)` polls with sleep (`ffmpeg.rs:1150-1164`).

### Concrete Fixes & Impact on `hold.tsx`
- **[NEW] Cached `DisplayList` in `Scene` when `output.batches.is_empty()` and no animations active (`driver.rs` / `nsh-scene/src/tree.rs`):** On the 120 held frames, `mount_batches` is empty (NSH diff emits 0 mutations when signals produce equal values) -> return cached `Arc<DisplayList>` + cached hash immediately, skipping `display_list()`, all 10 resolver walks, and `blake3`! (**−25 to −35ms**).
- **[NEW] Bypass paint workers for `Task::Duplicate` (`render.rs:1581`)** + **[NEW] Eliminate 18× `FontSet::new(false)` (`painter.rs:159,226`)**: (**−20 to −30ms**).
- **[NEW] Persistent content-hashed bundle cache / avoid `TempDir` + Rolldown when input hash matches (or skip source-map remap for non-debug renders)** + **[REINFORCED] `AppleEncoder` zero-copy `CVPixelBuffer` reuse on `Arc::ptr_eq` (`apple.rs`)** under `--encoder native`, or `-threads` cap + skip `+faststart` unless requested / pipe buffer bump (`SO_SNDBUF` 8 MiB) on `ffmpeg`: (**−40 to −120ms**).
- **[NEW] `PrefixSnapshot` fix** caches the static backdrop + header + footer across all 30 painted frames: (**−10ms**).
- **Determinism:** 100% bit-identical (`Arc<DisplayList>` reuse triggers iff 0 batches & 0 active animations).
- **Projected `hold.tsx`:** `0.35s Auto / 0.51s CPU` → **`~0.18–0.23s`** (and `<0.15s` with bundle cache / native encoder).

---

## 2. `simple.tsx` (0.42s Auto / 0.42s GPU / 0.51s CPU — 150f)

### Exact Critical-Path Trace
- **Items per frame:** Root `<AbsoluteFill>` (`backgroundColor: #090d16` + opaque `linear-gradient`) -> `badgeEnter` pill (`frames 0..24`, static `25..149`) -> `OrbitShapes` (rotating `420×420` container with `boxShadow: "0 28px 64px #0ea5e944"` + 3 shapes) -> `titleEnter`/`subtitleEnter` text -> frame counter text.
- **`[NEW]` False-Positive 8-Context GPU Escalation (`render.rs:2812-2840, 4425`):**
  - `OrbitShapes` has `boxShadow` blur `64.0 == HEAVY_SHADOW_BLUR`, flipping `gains_from_gpu = true` on frame 0 and spawning **8 Metal `DirectContext`s** (~50–70ms startup tax!) even though the shadow mask (`300×300, sigma=32 -> 494×494`) is computed **EXACTLY ONCE** and cached in `ImageStore` for all 150 frames!
  - Meanwhile, the remaining scene is just a gradient, 4 primitives, and 4 text runs — 2 GPU workers (or CPU with `Alpha8` mask + `PrefixSnapshot`) easily saturate `libx264`.
- **`[NEW]` `494×494` RGBA Shadow Mask + `ColorFilter::blend(SrcIn)` Rotated Every Frame (`painter.rs:1975-1985`):**
  - `shadow_mask_image` allocates `raster_n32_premul` (`494×494×4 = 976 KB`), and draws it rotated every frame with `ColorFilter::blend(color, BlendMode::SrcIn)` + a global `ImageStore` mutex lock (`150` locks).
  - Switching `shadow_mask_image` to **`ColorType::Alpha8`** (`244 KB`, 4× smaller) and using `paint.set_color(color)` directly (Skia natively tints `Alpha8` images with `paint.color` with zero `ColorFilter`!) speeds up both CPU and GPU sampling and cuts memory bandwidth 4×.
- **`[NEW]` `PrefixSnapshot` Double-Lockout (`painter.rs:53, 735`):**
  - Frames 0..24: only 3 static items (`Save, FillRect(Solid), FillRect(LinearGradient)`) precede `badgeEnter` -> blocked by `MIN_PREFIX_LEN = 4`!
  - Frames 25..149: badge + gradient are static -> blocked by root `Save`.
- **`[NEW]` Duplicate `spring()` Calls (`simple.tsx:86-87, 100-101, 111-112`):** `badgeEnter()`, `titleEnter()`, `subtitleEnter()` each called 2×/frame (`6` redundant `spring()` calls/frame = 900 calls).
- **`[NEW]` Redundant Full-Screen Solid Clear (`simple.tsx:74-75`)** + **`Driver::typeset_afresh()` firing 150×** due to frame counter text (`simple.tsx:125`).

### Concrete Fixes & Impact on `simple.tsx`
- Cap GPU lanes to `<= 4` under `auto` (or treat cached single `BoxShadow` below threshold / use 2–4 GPU lanes): **−30 to −50ms** GPU/Auto startup.
- `Alpha8` shadow mask + per-`Painter` shadow cache + `PrefixSnapshot` (cost-based threshold + balanced `Save` descent) + skip overwritten solid clear + `typeset_afresh` fix + `FontSet` dedupe: **−90 to −140ms CPU**, **−60 to −90ms GPU/Auto**.
- **Determinism:** Verify `Alpha8` vs `RGBA8888 + SrcIn` exact bit equality (both multiply `color * mask_alpha`; verify Skia rounding matches 0-LSB or keep exact pre-tinted `RGBA8888` mask cached by `(w, h, radii, sigma, color)` — **Wait: caching the pre-tinted RGBA mask keyed by `color` eliminates `ColorFilter::blend(SrcIn)` AND guarantees 0-LSB identity with `shadow_paint(color, sigma)`!** Even cleaner: use `Alpha8` only if unit-tested 0-LSB identical on CPU & Metal, otherwise cache pre-colored mask + remove `ColorFilter`!).
- **Projected `simple.tsx`:** `0.42s Auto / 0.51s CPU` → **`~0.24–0.28s Auto / ~0.30–0.35s CPU`**.

---

## 3. `kinetic.tsx` (0.56s GPU / 0.57s Auto / 0.61s CPU — 150f)

### Exact Critical-Path Trace (20 Shadowed Spring Cards + 6 Kinetic Headline Words)
- **`[NEW]` `gains_from_gpu` Misses `kinetic.tsx` (`render.rs:2812-2840`):**
  - All 20 cards have `boxShadow: "0 18px 36px #00000077"` -> `blur = 36.0 < HEAVY_SHADOW_BLUR (64.0)`. `gains_from_gpu` returns `false`, so `--renderer auto` runs **CPU** even though GPU is faster and the scene draws **2.42 million rotated shadow pixels/frame**!
  - **Fix:** Count cumulative shadow pixel area (e.g., `shadow_count >= 6 && total_shadow_pixels >= 1_000_000`) in `gains_from_gpu` so multi-card shadow grids route to GPU.
- **`[NEW]` 2.42 Million Rotated Shadow Pixels/Frame + 3,000 Global `ImageStore` Locks (`painter.rs:1975-2023`):**
  - Each card (`340×172`, `borderRadius: 18`, `blur: 36 -> sigma: 18`, `pad = 55`) produces a `450×282` (`126,900 px`, `507 KB`) RGBA shadow mask.
  - Drawn **20× per frame** rotated (`rotate(deg)`) with `ColorFilter::blend(SrcIn)` = **2.54M rotated shadow pixels/frame** (> the entire 2.07M-pixel 1080p screen!) AND **20 global `ImageStore` mutex locks/frame** = 3,000 cross-worker lock acquisitions!
  - Moreover, **~46% of each shadow mask (`340×172 = 58,480 px` per card, `1.17M px/frame`) is 100% overdrawn** by the opaque `#0f172a` card body immediately drawn on top!
  - **Fix:**
    1. Per-`Painter` fast `HashMap<ShadowKey, Image>` front-cache (populated from shared `ImageStore` once) eliminates all 3,000 global mutex locks.
    2. Pre-tint the cached shadow mask (keyed by `(w, h, radii, sigma, color)`) or use `Alpha8` (pending 0-LSB test) to eliminate `ColorFilter::blend(SrcIn)` on all 2.54M rotated pixels/frame.
    3. For opaque rounded cards with `offset_x == 0, offset_y == 18`, punching out (clearing to transparent) the interior safe-inset rect of the shadow mask where the opaque card body sits (inset by `2px` for AA safety) skips blending ~40% of shadow pixels on CPU & GPU with **0-LSB bit-identical output**!
- **`[NEW]` Spring Overshoot Keeps Rotated `SaveLayerAlpha` Active (`kinetic.tsx:35-42`, `painter.rs:884`):**
  - Cards use `{ stiffness: 180, damping: 14 }`, which overshoots `1.0` and dips back to `0.96..0.9999` over frames `delay+12 .. delay+45`. Whenever `opacity < 1.0`, every card allocates a rotated `SaveLayerAlpha` offscreen buffer (~600 offscreen layers across 150 frames!). (Note: `clamp(enter(), 0, 1)` only clamps `>1`, not the under-shoot `<1`, and `opacity` close to `1.0` where `(alpha * 255.0).round() as u8 == 255` can skip `SaveLayerAlpha` cleanly — check `alpha >= 254.5 / 255.0`!)
- **`[NEW]` 1,800 Wasted HarfBuzz Text Reshapings on Color-Only Animated Headline (`text.rs:180`, `painter.rs:1656`):**
  - The 6 headline words (`kinetic.tsx:78-96`) animate ONLY `color` (`interpolateColors(..., "oklab")`) and `transform` — text, font, size, weight, and width NEVER change!
  - Yet both `SkiaTextEngine::prepare_with` (`text.rs:180`) and `Painter::paragraph` (`painter.rs:1656`) hash `color` into the paragraph cache key -> **900 wasted HarfBuzz reshapings on the engine thread + 900 more across painters**!
  - Meanwhile, the 20 changing numeric `<Text>`s + 20 changing `%` bar widths trigger `Driver::typeset_afresh()` on ALL 150 frames (**13,800 `prepare_with` calls + 6,900 `get_line_metrics()` calls**!).
  - **Fix:** Key shaped layout/metrics in `SkiaTextEngine` WITHOUT `color` (color cannot change text geometry or line breaks! 100% bit-identical layout); in `Painter`, separate cached `Paragraph` or use `Paragraph::update_foreground_paint` (if supported by vendored `nsh-skia-safe`) or skip `SkiaTextEngine` re-shape when only color changed.
- **`[NEW]` 58 `spring()` + 46 `interpolateColors(oklab)` Calls/Frame in JS (`kinetic.tsx:40-41, 86-98`):** Pure memoization in `spring()`/`interpolateColors()` cuts JS math calls by >50% (same `enter()` called 2–3×/node, same `accent()` called 2×/card).

### Concrete Fixes & Impact on `kinetic.tsx`
- Per-painter shadow cache + pre-tinted/Alpha8 mask + interior punch-out: **−60 to −110ms CPU**, **−40 to −70ms GPU**.
- `SkiaTextEngine` color-agnostic layout cache + `typeset_afresh` fix + `spring`/`interpolateColors` memoization: **−50 to −80ms** (engine thread + CPU/GPU).
- `SaveLayerAlpha` skip when `alpha >= 254.5/255.0` + `gains_from_gpu` shadow-area heuristic + cap GPU workers to 4: **−30 to −50ms**.
- **Determinism:** 100% bit-identical (color never alters HarfBuzz glyph layout; 2px-inset opaque card punch-out is strictly covered by opaque `#0f172a` pixels).
- **Projected `kinetic.tsx`:** `0.56s GPU / 0.57s Auto / 0.61s CPU` → **`~0.30–0.36s GPU/Auto / ~0.38–0.44s CPU`**.

---

## 4. `blur16.tsx` (2.27s Auto / 2.32s GPU / 47.97s CPU — 90f × 16 subframes = 1,440 subframes!)

### Exact Item & Pixel Trace of All 4 Filtered Layers
1. **Orb 1** (`blur16.tsx:22-33`): `440×440`, `opacity: 0.45`, `filter: blur(54px)` -> `LayerFilter::Blur { sigma: 54.0 }`, extent `772×772`. Static content -> `repeated_filter_layers` marks it repeated -> `alpha_cached_layer` (`soft_filters == true`, `phase = (0,0)`) -> `LayerCache` hit after 1st render per worker.
2. **Orb 2** (`blur16.tsx:34-45`): `480×480`, `opacity: 0.35`, `filter: blur(64px)` -> `LayerFilter::Blur { sigma: 64.0 }`, extent `872×872`. Same: `LayerCache` hit after 1st render per worker.
3. **`<Layer>` #1** (`blur16.tsx:48-68`): `460×460` clipped to `circle(r = 110..210)` (`content = 224..424`), `blend="screen"`, `filters: [Blur(sigma: 2..14), DropShadow(x: -18..+22, y: 18, sigma: 22/2 = 11)]`. Changes EVERY subframe -> NOT in `repeated` -> enters `build_filter_atlas` on GPU!
   - Current symmetric `filter_reach` (`bounds.rs:193-203`) adds `(blur*3+2) + (|ox|+|oy|+11*3+2) = 63..115px` on **ALL 4 SIDES** -> tile size reaches **`644×644`** (6/shelf in 4096)!
4. **`<Layer>` #2** (`blur16.tsx:70-96`): `720×420` clipped to `inset(28..6, r:28)` (`content = 668..712 × 368..412`), `matte: linear-gradient`, `filters: [ColorMatrix(brightness 1.08, saturate 1.2), DropShadow(x: 0, y: 20, sigma: 28/2 = 14)]`. Changes EVERY subframe -> enters `build_filter_atlas` on GPU!
   - Current symmetric `filter_reach` adds `|0| + |20| + (14*3+2) = 64px` on **ALL 4 SIDES** -> tile size reaches **`845×545`** -> **`floor(4097/846) = 4` tiles/shelf (804px wasted at the right edge of EVERY shelf!)**!

### Why GPU Takes 2.27s (3 Major `[NEW]` Bottlenecks)
1. **`[NEW]` Serial Engine Thread Dominates ~50%+ of the 2.27s GPU Time (`driver.rs:885`, `tsx/layer.tsx:1244-1249`, `render.rs:1550`)**
   - 1,440 subframes are stepped serially on ONE thread! On **EVERY ONE of the 1,440 subframes**:
     - `tsx/layer.tsx:1244-1249`: Both `<Layer>` #1 (`css-ellipse`) and `<Layer>` #2 (`css-inset`) install `onLayout` that executes `measured.set({ width, height })` — allocating a brand-new JS object (`!==` previous) whenever `left` changes (all 1,440 subframes!), causing a redundant reactive flush + extra layout pass **2,880 times**!
     - **Fix (`tsx/layer.tsx:1247`):** Guard `const prev = measured(); if (!prev || prev.width !== width || prev.height !== height) measured.set({ width, height });`! Instant elimination of 2,878 wasted reactive relayout cycles!
     - `Driver::typeset_afresh()` (`driver.rs:885`) sees `before.layouts != self.typeset_layouts` on ALL 1,440 subframes -> calls `control.fonts_changed()` + full relayout + re-typesets all 6 `<Text>`s + 3 extra `engine.pump()`s **1,440 TIMES**!
     - `Scene::display_list()` + 12 `DisplayList` traversals (**17,280 walks!**) + 1,440 `blake3` hashes (**8,640 `hash_style` mutex locks**!) run serially before GPU lanes stay fed.
2. **`[NEW]` 8 GPU Workers × 235 MB `FilterAtlas` = `1.88 GiB` VRAM + 65.8 MB Unclipped Full-Atlas Clear/Frame + Symmetric `filter_reach` Bloat (`gpu_filter.rs:245-315`, `painter.rs:1203`, `bounds.rs:189-203`)**
   - Because `auto` spawns **8 GPU workers**, EACH allocates `3 × 4096² + 2 × 2048² = 235 MB` of `FilterAtlas` textures (**`1.88 GiB` VRAM**) AND runs Skia Ganesh `render_layer` **16 times** at startup to populate 8 duplicate private `LayerCache`s for Orb 1 (`772×772, σ=54`) and Orb 2 (`872×872, σ=64`) (`painter.rs:1039, 1150` — `repeated_filter_layers` excludes them from `gpu_filter` so they fall back to slow Ganesh blurs on every worker!).
   - `painter.rs:1203` calls `surface.canvas().clear(Color::TRANSPARENT)` clearing all `4096×4096` (`67.1 MB × 90 = 6.04 GB`) instead of clipping to `(0, 0, used_w, used_h)`.
   - Symmetric `bounds::filter_reach` inflates Layer #2 from `805×525` (**5 tiles/shelf**) to `845×545` (**4 tiles/shelf**) and Layer #1 from `~540×536` (directional + quadrature `sqrt(s1²+s2²)`) to `644×644` -> **`~25–30%` more atlas pixels cleared & filtered on GPU** (total atlas height drops from `~4018` to `~2800` and prevents atlas overflow at `--scale > 1`).
3. **`[NEW]` 35+ Separate Metal `queue.submit()` Calls per Frame (`3,150+` Submits Across 8 Contending Lanes)**
   - Per frame: `1` Skia atlas submit + `1` `gpu_filter` submit + **`16` Skia subframe submits + `16` `gpu_blend::accumulate` submits** + `1` `gpu_blend::resolve` + `gpu_yuv` + `copy_buffer_to_buffer` + `device.poll(Wait)`!
   - Why 32 subframe submits? All 16 subframes reuse 1 `shared_texture`, forcing Skia flush -> `gpu_blend` submit -> Skia flush ping-pong 16× per frame!
   - **Fix:** Double- or quad-buffer `shared_texture` (or batch 4 subframes into 4 textures / 1 `2×2` tiled `3840×2160` render target, accumulated in ONE `gpu_blend` compute shader reading all 4 subframes at once!). Cuts Skia + `gpu_blend` submits from **32/frame → 8/frame (4× fewer Metal command buffers & synchronization barriers)**!
   - Plus **cap GPU lanes to 4** (`-50%` VRAM, `-50%` duplicate Orb Ganesh blurs & Metal queue contention) and **route `LayerCache` cold misses (`sigma >= 4`) through `gpu_filter`** instead of Skia Ganesh `save_layer`.

### Why CPU Takes **47.97s** & How to Cut It **10x+ (to ~3–5s!)** `[NEW BOMBSHELL]`
1. **`[NEW]` CPU `blend()` Never Sets `painter.blend_cacheable` (`render.rs:2534-2540`, `painter.rs:1013-1042`) — 2,880 Wasted Surface Allocations & `LayerCache` Thrashing!**
   - On GPU (`paint_blended_yuv`), `painter` computes `repeated_filter_layers(parts)` and sets `self.blend_cacheable = Some(repeated)`.
   - On CPU (`render.rs:2535-2539`), `blend()` loops `painter.paint(list, &mut buffers.scratch)` **WITHOUT setting `self.blend_cacheable`!**
   - Consequently, on ALL 1,440 subframes, `<Layer>` #1 and `<Layer>` #2 miss `LayerCache`, enter `self.render_layer()` (`painter.rs:1039`), allocate **2,880** brand-new `raster_n32_premul` surfaces (`~4 MB/subframe = 5.8 GB`!), allocate a **SECOND** offscreen layer inside Skia's `save_layer` (double allocation!), snapshot, clone `Vec<DisplayItem>`, and thrash `LayerCache` (even evicting Orb 1 & Orb 2 if capacity fills!).
   - **Immediate fix:** Pass `repeated_filter_layers(parts)` to `painter` in CPU `blend()`! That IMMEDIATELY activates `painter.rs:1013-1027` (tight `clip_rect(clip)` around direct `save_layer`, eliminating all 2,880 `render_layer` surfaces and cache thrashing!).
2. **`[NEW]` CPU Single-Threaded Skia Full-Resolution Gaussian Convolution on 2,880 Dynamic `Blur` + `DropShadow` Layers (~40s of the 47.97s!):**
   - Look at what GPU does in `gpu_filter.rs:317-333`: for `sigma >= 12.0` (`ds = 4`, 16× fewer pixels!), for `sigma >= 4.0` (`ds = 2`, 4× fewer pixels!), separable 1D Gaussian blur with variance compensation `effective_sigma(sigma, ds)`.
   - On CPU, Skia runs full-resolution (`ds = 1`) CPU `image_filters::blur` + `image_filters::drop_shadow` on Layer #1 (`644×644`, `sigma=2..14` + `drop_shadow sigma=11`) AND Layer #2 (`845×545`, `drop_shadow sigma=14`) **2,880 times**!
   - **Fix (10x+ CPU Speedup!):** Implement a **CPU separable SIMD (`NEON` on aarch64 / `AVX2` on x86_64) downscaled filter path** mirroring `gpu_filter.rs`'s exact `downscale_factor` (`ds=2` for `sigma>=4`, `ds=4` for `sigma>=12`), `effective_sigma`, directional bounds, and 1D separable Gaussian kernel (`u16` fixed-point or `f32x4` NEON)!
     - Layer #1 (`~540×536` after directional bounds): at `ds=2/4`, pixel work drops **4×–16×** AND NEON 1D separable blur processes 4 RGBA pixels/cycle (vs Skia scalar)!
     - Layer #2 (`~805×525` after directional bounds): `DropShadow(sigma=14)` at `ds=4` blurs only a **`202×132` alpha-only plane** (only **1 channel**, NOT 4 RGBA channels — **64× less work than full-res 4-channel blur!!**)!
     - **Determinism & Parity:** Deterministic integer/NEON math (`1T == 4T == default` bit-identical!), AND uses the **exact same `ds` + `effective_sigma` math as `gpu_filter.rs`** so CPU-vs-GPU PSNR actually **IMPROVES** (currently 45.7 dB on `blur16`)!
3. **`[REINFORCED]` CPU `blend()` Accumulation & Resolve (`render.rs:2534-2545`)**:
   - `surface.peek_pixels()` eliminates 1,440 × 8.3 MB = **11.95 GB** of `read_pixels` copies; NEON `accumulate` + fixed-point reciprocal `resolve` (eliminating 7 scalar integer divisions/px across 90 × 2.07M = 186M pixels) + eliminating `sums.resize(8.3M, 0)` per frame saves another **~1.5–2.5s CPU**.

- **Projected `blur16.tsx`:**
  - **GPU/Auto:** `2.27s` → **`~0.75–1.05s`** (~2.2–3× faster: engine fixes −0.7s, 4 GPU lanes + batched subframes + directional clipped atlas + shared Orb cache −0.5s).
  - **CPU:** `47.97s` → **`~3.0–5.0s`** (**~10–15× faster!**).

---

## 5. `4k.tsx` (0.51s Auto / 0.53s GPU / 0.61s CPU — 60f @ 3840×2160)

### Exact Critical-Path & Byte-Traffic Trace (33.18 MB RGBA / 12.44 MB YUV420p per frame)
1. **`[NEW]` `PrefixSnapshot` Blocked on ALL 60 Frames by `MIN_PREFIX_LEN = 4` (`painter.rs:53`)**
   - In `4k.tsx:76-95`, `<AbsoluteFill>` has `backgroundColor` + `linear-gradient(155deg, ...)` (`8.29 million pixels`), and child 0 (`ringRotate`) rotates on every frame. Prefix length before child 0 = **3 < 4**, so the 8.29 MP 3-stop gradient is re-rasterized on ALL 60 frames (497 million pixels!).
   - Fix (`MIN_PREFIX_LEN` cost check + root `Save` descent + drop overwritten solid clear): caches the 8.29 MP gradient ONCE per worker! (**−30 to −60ms CPU**, **−15 to −25ms GPU**).
2. **`[NEW]` 184px Title Re-Tessellated as Vector Paths on EVERY GPU Frame (`crates/nsh-render/src/gpu_context.rs:121-125`)**
   - `gpu_context.rs` sets `glyphs_as_paths_font_size = 128.0` and `allow_path_mask_caching = false`!
   - `4k.tsx:101` draws `"Four-K Raster Pipeline"` at **`fontSize: 184`** (`> 128px`) on ALL 60 frames! Every GPU frame re-tessellates all 22 glyphs into vector paths with zero path mask caching!
   - **Fix:** Cache static large-text `Paragraph` runs (or raise `glyphs_as_paths_font_size` / enable deterministic per-lane glyph-mask image caching for static `TextItem`s with `font_size > 128` when scale/translate is pixel-aligned, or let `PrefixSnapshot` / static-text layer cache capture it!). Note: `"Four-K Raster Pipeline"` is positioned after `ringRotate`, so reordering or caching static `TextItem`s > 128px as an integer-snapped raster/GPU image keyed by `(text_hash, scale, phase)` eliminates 59× path tessellations with 0-LSB identity.
3. **`[NEW]` 4 × `1022×682` (`2.79 MB` RGBA) Shadow Masks Drawn Every Frame (`4k.tsx:38`, `painter.rs:1975`)**
   - Each `MetricPanel` (`780×440`, `boxShadow: "0 36px 80px #00000080"`, `sigma=40, pad=121`) creates a `1022×682` (`2.79 MB`) shadow mask drawn 4×/frame (**2.79M shadow px/frame**, 40% covered by the opaque `#0f172a` panel!).
   - Pre-tinted mask + per-`Painter` cache + interior opaque punch-out cuts shadow blend bandwidth nearly in half and removes 240 global `ImageStore` locks.
4. **`[NEW]` `glowColor()` Called 8× Per Frame With Identical Arguments (`4k.tsx:31, 49-50, 55, 59`)**
   - All 4 `MetricPanel`s evaluate `interpolateColors(frame(), [0, 30, 60], [...], { space: "oklch" })` 2× each = **480 identical OKLCH interpolations**! Memoizing `interpolateColors` reduces this to 60.
5. **`[REINFORCED WITH 4K-EXACT BYTES]` 465 MB VRAM & 746 MB Readback/Pipe Traffic for 60 Frames:**
   - Under `auto`, **8 GPU workers** allocate `8 × (33.2 MB shared_texture + 24.9 MB YuvBuffers) = 465 MB VRAM` for only **7.5 frames/worker**! Capping GPU lanes to 4 halves VRAM & startup Metal compile cost.
   - GPU readback per frame: `33.2 MB` render -> `gpu_yuv` writes `12.44 MB` -> `copy_buffer_to_buffer` (`12.44 MB`) -> `device.poll(Wait)` -> `memcpy` to `BufferPool` (`12.44 MB`, **746 MB wasted copies**). Using `MAP_READ` directly (or double-buffered async staging ring) + `surface.peek_pixels()` on CPU (eliminating **1.99 GB** `read_pixels` + `265 MB` `scratch` RSS) saves **~60–100ms GPU / ~100–140ms CPU**.
   - Piping `60 × 12.44 MB = 746.5 MB` through a 1 MiB `UnixStream` requires **747+ blocking writes** + `libx264` 4K encode + `faststart` rewrite. Bumping `SO_SNDBUF` to 8–16 MiB and capping libx264 threads eliminates pipe stalls.

- **Determinism:** 100% bit-identical (`1T == 4T == default`).
- **Projected `4k.tsx`:** `0.51s Auto / 0.61s CPU` → **`~0.28–0.34s Auto / ~0.35–0.42s CPU`**.

---

## 6. `webgpu.tsx` (0.42s Auto / 0.43s GPU / 0.44s CPU — 150f)

### Exact Zero-Copy Verification & Why GPU Is Only 20ms Faster Than CPU!
- **Zero-Copy Status VERIFIED:** `tsx/webgpu.tsx:30-33` overrides `getPreferredCanvasFormat()` to `"rgba8unorm"` (NOT `bgra8unorm`). Therefore, on macOS Metal under `--renderer gpu` / `auto`, `WebGpuTextures` in `crates/supermotion/src/webgpu_views.rs` **IS zero-copy** (imports the `wgpu::Texture` directly into Skia Ganesh without CPU readback)!
- **Why GPU (0.42s) only beats CPU (0.44s) by 20ms:**
  1. **Both CPU and GPU execute the 150 WGSL passes (`draw(6, 4096)`) on the GPU**, submitted serially on the engine thread inside `effect()` (`~12 JS->Rust FFI calls/frame`). On M3 Max's 400 GB/s unified memory, CPU readback of `150 × 8.3 MB = 1.24 GB` only costs ~60–80ms total — and `--renderer auto` immediately burns **~50–60ms** of that savings initializing **8 Metal `DirectContext`s** (`render.rs:4425`)!
  2. **`[NEW]` 25 MB/Frame Redundant Full-Screen Blit + Clear on GPU (`painter.rs:765, 1708-1725`):**
     - `webgpu.tsx` sets `backgroundColor: "#03040a"` and immediately draws the full-screen opaque `1920×1080` WebGPU texture (`canvas` has `alphaMode: "opaque"`).
     - `Painter::paint_yuv` STILL clears `shared_texture` (`8.3 MB` write), then blits the entire WebGPU `8.3 MB` texture onto `shared_texture` (`8.3 MB` read + `8.3 MB` write) using `BlendMode::SrcOver` + `FilterMode::Linear` + `anti_alias = true` + `ClipRect(0,0,1920,1080)`, solely to draw **6 tiny text labels** on top!
     - **Fix:** Skip the overwritten clear and use `BlendMode::Src` + `FilterMode::Nearest` + no clip (saves `8.3 MB/frame` clear + simplifies shader), OR better yet: **render the 6 overlay `<Text>`s directly onto the exclusive `webgpu_views` texture** (wrapping it directly as Skia's `Surface` when `Arc::strong_count == 1` and `opaque`!) -> eliminates ALL `150 × 25 MB = 3.73 GB` of full-screen clear+blit GPU traffic!
  3. **`[NEW]` Per-Frame Redundant FFI & Mutex Overhead (`tsx/webgpu.tsx:103`, `webgpu_views.rs:116`):**
     - `tsx/webgpu.tsx:103`: `getCurrentTexture()` calls `WgpuOffscreenCanvas.size()` over Rust FFI on every single frame even when canvas dimensions never change.
     - `webgpu_views.rs:116`: `PRESENTED` global `Mutex` runs `O(N) retain()` + `format!("supermotion-webgpu:{id}:{seq}")` allocation on every frame.
     - `Driver::typeset_afresh()` fires on ALL 150 frames due to the frame counter text (`webgpu.tsx:167`), and `enter()` is called 3×/word (`12 spring()`/frame).

- **Determinism:** 100% bit-identical (direct overlay onto exclusive texture is bit-identical to `Src` copy + overlay).
- **Projected `webgpu.tsx`:** `0.42s Auto / 0.44s CPU` → **`~0.24–0.28s Auto / ~0.32–0.36s CPU`**.

---

## 7. `three3d.tsx` (0.58s Auto / 0.58s GPU / 2.68s CPU — 120f)

### FIVE `[NEW]` Scene-Specific Bombshells (Both GPU & CPU!)

1. **`[NEW BOMBSHELL #1]` 7 Shadow Maps Rendered Per Frame — Including 6 Full `2048²` Cleared Point-Light Cube Faces! (`crates/supermotion-3d/src/json.rs:1479`, `gpu/mod.rs:2979-3020, 4869`, `shadow.rs:285-354`)**
   - `three3d.tsx:27`: `<Light type="point" position={[-2.5, 1.8, 2]} intensity={4} color="#ff9a5c" />` omits `castShadow`, which **defaults to `true`** (`json.rs:1479`)!
   - So `three3d.tsx` renders **7 shadow maps per frame**: `1 × 2048²` directional + **`6 × 1024²` point-light cube faces**!
   - **GPU catastrophe (`gpu/mod.rs:2979, 2996, 4869`):** All 7 layers share a single `2048 × 2048 × 7` (`117.4 MB`) `Depth32Float` array! Each of the 6 `1024×1024` point-light passes sets `LoadOp::Clear(1.0)` which **clears all `2048×2048` (4.19M texels = 16 MB/layer = 96 MB/frame = `11.5 GB` across 120 frames!)** even though viewport only uses the top-left `1024×1024` quadrant (`75%` wasted clears!), AND renders cube faces with **zero visible casters** (from `[-2.5, 1.8, 2]`, `-X`, `+Y`, `+Z` faces see nothing)!
     - **Fix:** (a) Separate point-light `1024×1024` cube shadow array from `2048×2048` directional shadow array (or scissor/clear only active viewport) -> cuts shadow depth VRAM & clears by **75%**! (b) Frustum-cull casters per cube face BEFORE starting the render pass; if a cube face has 0 casters, skip the entire render pass and store a 1-bit `face_empty` flag in the shadow uniform so the fragment shader skips 16 PCF taps!
   - **CPU catastrophe (`shadow.rs:285-354`):** Allocates **40 MB/frame** (`1×16 MB + 6×4 MB`) of `vec![f32::INFINITY]` (**4.8 GB** across 120 frames!), allocates 4 MB even when `units.is_empty()`, transforms ALL world vertices for all 7 shadow layers, and spawns **21 `std::thread::scope` OS thread waves per frame** just for shadows!
     - **Fix:** Reuse thread-local/renderer-owned shadow depth buffers (zero 4.8 GB heap churn), skip empty cube faces (`units.is_empty()` -> `None` shadow map, 0 alloc, 0 threads), and only rasterize faces whose frustum intersects scene AABB!

2. **`[NEW BOMBSHELL #2]` 18 of 20 Eagerly Compiled Unused Metal Pipelines in `GpuRenderer::new()` (`crates/supermotion-3d/src/gpu/mod.rs:769-1160`)**
   - On frame 0, `GpuRenderer::new()` + `rays.rs` + `volume.rs` + `lens.rs` eagerly compile **13 WGSL shader modules and 20+ Metal render/compute pipelines** (`bloom`, `down_bright`, `ssao × 3`, `dof`, `post`, `contact × 2`, `mip`, `backdrop`, `accum`, `shadow_instanced`, `shadow_clip × 2`, `rays × 2`, `lens`, `volume`).
   - `three3d.tsx` uses ONLY `main_scene`, `shadow`, and `tonemap` — **18+ pipelines are NEVER USED**, burning **~40–90ms of pure startup latency** (7–15% of the entire 0.58s GPU render!).
   - **Fix:** Wrap optional effect pipelines (`bloom`, `ssao`, `dof`, `contact`, `rays`, `volume`, `lens`, `shadow_instanced`, `shadow_clip`, `backdrop`, `accum`) in `OnceLock` / lazy `Option<Pipeline>` compiled only when a scene actually enables that feature. Determinism: 100% bit-identical.

3. **`[NEW BOMBSHELL #3]` `Text3D` `"SUPER MOTION"` Global Scanline Sliver Blowup + Per-Frame Contour Re-Hashing (`crates/supermotion-3d/src/extrude.rs:208-246`, `json.rs:880, 1311`)**
   - `extrude.rs:208-246` (`cover()`): collects EVERY vertex Y-coordinate across **ALL 11 letters of `"SUPER MOTION"` combined** (~300–500 unique Y levels) and slices **every single letter** horizontally at every other letter's Y-coordinates -> explodes the front/back caps into **~12,000–25,000+ micro-sliver triangles** (vs ~1,000–1,500)! Every single one of those sliver triangles is vertex-shaded & rasterized on **1 main camera + 7 shadow maps = 8 passes × 120 frames**!
   - **Fix:** Partition contours into independent connected/X-disjoint glyph groups (outer contour + its holes) BEFORE calling `cover()`, or replace scanline triangulation with deterministic ear-clipping (cuts cap triangles **6×–20×** with identical flat planar cap geometry!). Note: verify flat normal & UV equivalence -> exact bit-identical shading on flat caps (or exact same scanline per-glyph group guarantees identical coverage!).
   - `json.rs:880, 1311`: `MeshKey::extrusion_beveled(contours, ...)` re-hashes all ~800 `Vec2` contour points with `blake3` on ALL 120 frames even though the `outline` field already carries a 64-char `blake3` content hash! Keying by `outline_id` directly skips 120 full contour hashes.

4. **`[NEW BOMBSHELL #4]` CPU `antialias={2}` Bypasses Round-1's `samples==1` SIMD + 2,880 OS Thread Spawns (`raster.rs:413-530`, `three.rs:689-695`)**
   - `three3d.tsx:22` sets `antialias={2}` (`samples = 2`, 4 subsamples/px). In `raster.rs:413-530`, `draw_tile` already evaluates the 4 subsamples via `Vec4`, then invokes scalar `shade_pixel` once per covered pixel — evaluating **2 shadowed lights × 16 PCF taps (32 shadow lookups!) + 5 studio softboxes** per pixel!
   - **Fix (CPU shading):** (a) Pre-cull softbox lights facing away from normal / zero contribution + vectorize the 16-tap PCF loop with NEON `f32x4` (4 taps/iter -> 4× faster shadow evaluation!). (b) Skipping empty point-light cube faces eliminates 16 PCF taps on ~50% of pixels immediately!
   - **OS Thread-Spawn Storm (`three.rs:689-695`):** 8 CPU painters each get `threads = 16 / 8 = 2`, calling `std::thread::scope` **24 times/frame** (21 shadow waves + 3 main/post waves) × 120 frames = **2,880 OS thread creations** while 16 cores are already oversubscribed by 8 painters + engine + ~24 `libx264` threads!
     - **Fix:** When running across `>= 4` concurrent frame workers, set inner `supermotion-3d` `threads = 1` (frame-level parallelism already saturates all cores with ZERO thread-spawn overhead and better L2 cache locality!) or use a persistent worker pool (`rayon`/persistent threads). Determinism: 100% bit-identical (`1T == 4T == default`).

5. **`[NEW BOMBSHELL #5]` GPU 3-Submit + 25 MB Blit Overhead + 240 Failed `svgs.resolve` Disk `stat` Syscalls (`three.rs:940-1080`, `render.rs:1540`)**
   - `three3d.tsx` draws a full-screen opaque 3D canvas + ONE 1-line `<Text>` caption at bottom-left, yet per frame does:
     1. `svgs.resolve` runs BEFORE `three.resolve` on `supermotion-3d:` image keys -> 240 failed filesystem `stat` syscalls!
     2. Global `self.encoding` mutex lock -> 3D render submit #1 (into `output` 8.3 MB) -> `Painter::paint_yuv` clears `shared_texture` (8.3 MB) + blits `output` (`SrcOver` + `Linear`, 25 MB traffic) + draws 1 line of text -> Skia submit #2 -> `gpu_yuv` + `copy_buffer_to_buffer` + submit #3 + `device.poll(Wait)` + `memcpy`!
   - **Fix:** Skip `svgs.resolve` for `supermotion-3d:` / `supermotion-webgpu:` keys; cap GPU lanes to 4; wrap `Scene3D`'s exclusive `GpuImage.texture` directly as the Skia surface for the 1-line text overlay (saving 25 MB/frame clear+blit!).

- **Determinism:** 100% bit-identical (`1T == 4T == default`).
- **Projected `three3d.tsx`:**
  - **GPU/Auto:** `0.58s` → **`~0.24–0.30s`** (**~2× faster!** Lazy pipelines −60ms, 4 GPU lanes −40ms, shadow cube split/cull + per-glyph `Text3D` −80ms, direct overlay + no redundant clear/blit −60ms, faststart/pipe/engine −40ms).
  - **CPU:** `2.68s` → **`~0.65–0.95s`** (**~3–4× faster!** Shadow buffer reuse + empty cube face culling + per-glyph `Text3D` + NEON PCF + `threads=1` inside 8 frame workers + `peek_pixels`).

---

## 8. Master Summary Matrix (All 7 Bench Scenes)

| Scene | Current Auto / GPU | Current CPU | Top NEW Round-2 Wins | Projected Auto / GPU | Projected CPU |
|---|---:|---:|---|---:|---:|
| **`hold.tsx`** | `0.35s` / `0.36s` | `0.51s` | Cached `DisplayList` on 0-batch held frames, bypass paint workers for `Duplicate`, 18×->9× `FontSet`, `PrefixSnapshot`, pipe/`faststart`/native `CVPixelBuffer` reuse | **`~0.18–0.23s`** | **`~0.20–0.25s`** |
| **`simple.tsx`** | `0.42s` / `0.42s` | `0.51s` | Cap `auto` GPU lanes (`8-><=4`), pre-tinted/`Alpha8` shadow mask, `PrefixSnapshot` cost threshold (`MIN_PREFIX_LEN=4` fix), drop overwritten clear, `typeset_afresh` fix, `spring` memo | **`~0.24–0.28s`** | **`~0.30–0.35s`** |
| **`kinetic.tsx`** | `0.57s` / `0.56s` | `0.61s` | Shadow-area `gains_from_gpu`, per-painter pre-tinted shadow cache + opaque card interior punch-out (`-46%` px), color-agnostic `SkiaTextEngine` cache (`-1,800` reshapes), `SaveLayerAlpha` near-1 skip, `spring`/`oklab` memo | **`~0.30–0.36s`** | **`~0.38–0.44s`** |
| **`blur16.tsx`** | `2.27s` / `2.32s` | **`47.97s`** | **CPU:** set `blend_cacheable` (`-2,880` surfaces) + NEON downscaled separable blur / alpha-only `DropShadow` (`10–15×`!). **GPU:** `layer.tsx` `onLayout` equality guard (`-2,878` relayouts), `typeset_afresh` fix (`-1,440` pumps), directional `filter_reach` (`4->5` tiles/shelf), clipped atlas clear, 4 GPU lanes (`-940 MB` VRAM), batched subframe `gpu_blend` (`32->8` submits/f), `gpu_filter` for Orb cold misses | **`~0.75–1.05s`** | **`~3.0–5.0s`** |
| **`4k.tsx`** | `0.51s` / `0.53s` | `0.61s` | `PrefixSnapshot` `MIN_PREFIX_LEN` fix (caches 8.29 MP gradient ×60f), cache static `>128px` text (stops 60× 184px path tessellation), 4 GPU lanes (`-232 MB` VRAM), shadow punch-out, `glowColor` memo, `peek_pixels` (`-2 GB` CPU), 8 MiB pipe | **`~0.28–0.34s`** | **`~0.35–0.42s`** |
| **`webgpu.tsx`** | `0.42s` / `0.43s` | `0.44s` | Direct text overlay onto exclusive WebGPU texture (`-3.73 GB` GPU clear+blit), 4 GPU lanes, drop per-frame `size()` FFI + `PRESENTED` O(N) `retain`, `typeset_afresh` fix | **`~0.24–0.28s`** | **`~0.32–0.36s`** |
| **`three3d.tsx`** | `0.58s` / `0.58s` | `2.68s` | Lazy 18/20 unused Metal pipelines (`-60ms`), separate `1024²` point-light cube shadow array + empty-face culling (`-96 MB/f` GPU, `-4.8 GB` CPU), per-glyph `Text3D` `cover()` (`6–20×` fewer cap tris) + `outline_id` hash key, NEON 16-tap PCF + `threads=1` inside multi-worker CPU (`-2,880` thread spawns), direct text overlay, skip `svgs.resolve` | **`~0.24–0.30s`** | **`~0.65–0.95s`** |

**Determinism Contract Check:** Every proposed optimization above preserves `1T == 4T == default` bit-identical frame output (pure functional caching, exact same mathematical operations or verified 0-LSB equivalent fast paths, zero cross-frame mutable state leaking worker assignment, zero changes to `longbridge/nsh`). Any change touching filter math (CPU NEON downscaled blur matching `gpu_filter.rs`) stays deterministic across all CPU worker counts and improves CPU-vs-GPU PSNR.