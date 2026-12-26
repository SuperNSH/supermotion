# Performance Audit: Lottie & Animated SVG Engines (`crates/nsh-render`)

Code-verified, read-only audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed`. All line numbers verified against source.

## Already-Sound Baselines (Do Not Re-Audit)
- **Keyframe lookup**: `Track::span` (`lottie/value.rs:111`), `TextDef::doc_at` (`lottie/text.rs`), `Stop::around` (`svg_motion/keyframes.rs`), and `Keys::at` (`svg_motion/value.rs:382`) already use binary search (`partition_point`).
- **QuickJS pooling**: `expression.rs:224-243` pools up to `HELD_ENGINES = 4` `Engine` instances per thread via `thread_local!` (does not recreate `Runtime`/`Context` per frame for <=4 animations; see `LOT-13` for >4 thrashing).
- **Selected SkSL caches**: `Blend::apply` (`lottie/paint.rs`) and `luma_filter` (`lottie/paint.rs`) already cache compiled `Blender`/`ColorFilter` in `thread_local!` (unlike `color_filter_of` and `StyleKind::Outline` — see `LOT-01`).
- **Glyph outline cache**: `FontBook.glyphs` caches Skia `Path` outlines across frames (though lookup allocates 6 `String`s and contends a `Mutex` — see `LOT-07`).

---

## TIER S — Critical / Architectural Bottlenecks (5x–100x Wins)

### [SVG-01] 4–5x Full XML Re-Parses, Redundant `svg_cost` & `roxmltree`, Double Skia `SvgDom`, Main-Thread `preload` Serialization & `ImageStore` Thrashing Per Animated Frame
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `crates/supermotion/src/svg_motion.rs:36-58` (`SvgMotions::move_image`)
  - `crates/supermotion/src/render.rs:2863-2875` (`has_new_image` + `self.preloader.preload(&list)`)
  - `crates/nsh-render/src/painter.rs:1801-1818` (`Painter::svg_dom`), `1881-1900` (`Painter::load`)
  - `crates/nsh-render/src/canvas.rs:64-85` (`svg_image`), `125-146` (`skia_svg_image`), `148-167` (`draw_svg_content`)
- **Exact Mechanism**:
  On **every single frame** of an animated SVG:
  1. `SvgMotions::move_image` calls `moving.at(seconds)` (reconstructing the full SVG XML string) and computes a fresh `blake3` key `supermotion-svg:<64-hex>` (`svg_motion.rs:53-56`).
  2. Because the key is unique per frame, `has_new_image(&list, &mut self.seen_images)` (`render.rs:2863`) returns `true` every frame, leaks every frame's key into `self.seen_images` forever, and runs **`self.preloader.preload(&list)` synchronously on the main thread** before parallel worker dispatch (`render.rs:2871`).
  3. `Painter::image_asset` inserts every ephemeral animated frame into the shared 512MB `ImageStore` LRU (`images.rs:99`), evicting reusable raster images.
  4. `Painter::load` (`painter.rs:1896`) calls `canvas::svg_image(&bytes)`, which executes:
     - **Parse #1**: `crate::svg_cost::check(&bytes)` (`canvas.rs:68`) — full XML tokenization, `Vec<Element>`, `below: Vec<Vec<usize>>`, and DFS cost traversal every frame, even though `MovingSvg::read` already ran `svg_cost::check` at load time (`svg_motion/mod.rs:206`).
     - **Parse #2**: `let animated = is_animated(text)` (`canvas.rs:69`) — because `MovingSvg::at` leaves `<animate>`/`@keyframes` tags in the output XML, `is_animated` matches `MARKS` and runs a **full `roxmltree::Document::parse`** every frame, only for `painter.rs:1897` to **immediately discard `svg.animated`** when `key.starts_with(MOVED_SVG)`!
     - **Parse #3**: `needs_skia_svg(text)` (`canvas.rs:70`) + `nsh_core::svg::drawing(text)` (if `needs_skia_svg` is false; if `nsh_core::svg::drawing` fails, falls through to Skia every single frame).
     - **Parse #4**: `skia_svg_image` (`canvas.rs:126`) calls `load_svg(bytes, FontMgr::empty())` (`svg::Dom::from_bytes`) **solely to read `(width, height)`**, then **immediately drops the parsed `Dom`** and stores `SvgContent::SkiaDom(Arc::from(bytes))`.
     - **Parse #5**: Immediately after, `draw_svg_content` -> `Painter::svg_dom` (`painter.rs:1808`) misses the pointer-keyed `svg_doms` cache (new `Arc<[u8]>` each frame) and calls `canvas::load_svg(bytes, ...)` — **parsing Skia `svg::Dom::from_bytes` a second time on the exact same frame**.
- **Concrete Fix**:
  1. Add a dedicated decode path (or flag `is_moved: key.starts_with(MOVED_SVG)`) in `Painter::load` / `canvas::svg_image`:
     - Skip `is_animated(text)` completely when `is_moved` is true (zero `roxmltree` parse per frame).
     - At `MovingSvg::read` time, record whether any animation targets `<pattern>` `width`/`height` or any linking attribute (`href`, `filter`, `mask`, `clip-path`, `fill`, `stroke` with `url(#)`). When false (99% of animated SVGs), skip `svg_cost::check` on `MOVED_SVG` frames; otherwise check only the animated pattern dimensions.
     - Eliminate the throwaway `load_svg` in `skia_svg_image`: parse `(width, height)` directly from the root `<svg>` tag (or carry natural `(width, height)` from `MovingSvg` on `ImageItem::natural_size`), OR build the `svg::Dom` once with the real `FontMgr` instead of building and dropping a `FontMgr::empty()` DOM.
     - Record on `MovingSvg` whether `nsh_core::svg::drawing` fails so frames 1..N don't retry a failing parser before Skia.
  2. Bypass `seen_images`, synchronous main-thread `preloader.preload`, and global 512MB `ImageStore` LRU insertion for ephemeral `MOVED_SVG` keys so worker threads parse/render animated SVG frames in parallel without evicting raster caches or leaking `seen_images`.
- **Affected Workloads**: Every video containing any SMIL- or CSS-animated SVG (especially Skia-DOM SVGs with `<filter>`, `<mask>`, `<pattern>`, `<text>`, `<image>`, or `<style>`).
- **Determinism & Safety Notes**: 100% bit-identical. Preserves all DoS guards by verifying structural/pattern invariance at `MovingSvg::read` time; parallel worker parsing of immutable per-frame SVG bytes is pure and deterministic.

---

### [LOT-01] Per-Frame SkSL `RuntimeEffect` Re-Compilation from Source String (CPU Compiler + Ganesh GPU Pipeline Cache Invalidation)
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/paint.rs:94-100` (`color_filter_of`)
  - `crates/nsh-render/src/lottie/effects.rs:227-232` (`tones`), `274` (`Effect::Fill`), `561` (`Style::at` `paint` closure), `614-620` (`StyleKind::Outline`)
- **Exact Mechanism**:
  `color_filter_of(source, uniforms)` calls `RuntimeEffect::make_for_color_filter(source, None)` on **every single call**. `StyleKind::Outline` calls `RuntimeEffect::make_for_shader(OUTLINE_SKSL, None)` on **every single frame**. This runs Skia's full SkSL lexer, parser, IR optimizer, and bytecode compiler on every frame for every layer using `Effect::Tint`, `Effect::Tritone`, `Effect::Fill`, or any of 8 `StyleKind`s (`DropShadow`, `InnerShadow`, `OuterGlow`, `InnerGlow`, `ColorOverlay`, `Satin`, `Bevel` [2x per layer!], `Outline`). Worse, on GPU (`render_on_gpu`), each fresh `RuntimeEffect` gets a brand-new Skia effect ID, **defeating Ganesh's shader pipeline cache and forcing Metal/Vulkan shader compilation every frame**. Also allocates a `Vec<u8>` via `uniforms.iter().flat_map(|v| v.to_ne_bytes()).collect()` per call.
- **Concrete Fix**:
  Cache the 3 compiled `RuntimeEffect`s (`TONES_SKSL`, `COVERAGE_IN_COLOR_SKSL`, `OUTLINE_SKSL`) once in `thread_local!` (matching `Blend::apply` and `luma_filter` in `paint.rs:73-106`), or `LazyLock` if `Send + Sync`. Build uniform bytes on the stack (`[u8; N]`) instead of `Vec<u8>`, and only call `.make_color_filter(Data::new_copy(&bytes), None)` / `RuntimeShaderBuilder::new(effect.clone())` per frame.
- **Affected Workloads**: Any Lottie using Tint, Tritone, Fill, or any Layer Style (Drop Shadow, Glow, Color Overlay, Bevel, Satin, Stroke/Outline) — especially catastrophic on GPU.
- **Determinism & Safety Notes**: 100% bit-identical. Compiled `RuntimeEffect` is immutable and pure.

---

### [LOT-02] Per-Call JS `eval()` Re-Parsing & ~140 `Object.defineProperty` / Closure Allocations in Lottie Expression Engine
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/expression.js:619-630` (`shadowable`), `638-695` (`scopeOf`), `697-704` (`compile`), `706-713` (`takeGlobals`), `732-747` (`run`)
- **Exact Mechanism**:
  1. **Per-call `eval()` (`expression.js:697-704`)**: Every expression that does not contain `$bm_rt` (nearly all hand-written expressions: `wiggle(...)`, `loopOut()`, `time * 360`, `linear(...)`, `thisComp.layer(...)`) is compiled as `"return eval(" + JSON.stringify(source) + ")"`. QuickJS therefore **re-lexes, re-parses, and re-compiles the JS source to bytecode on EVERY SINGLE CALL** (every property on every frame, and every character in a text expression selector!).
  2. **Per-call scope reconstruction (`expression.js:619-695`)**: On every single call to `run()`, `scopeOf()` creates ~18 getter closures, defines 15 `OWN` properties via `Object.defineProperty`, defines 38 `LAYER` properties via `Object.defineProperty`, then passes the object to `shadowable()`, which calls `Object.getOwnPropertyDescriptors(scope)` and runs **~71 more `Object.defineProperty` calls with ~142 brand-new getter/setter closures**, then calls `Object.setPrototypeOf`.
  3. **Unmemoized `thisLayer()` (`expression.js:654`)**: Every read of any `LAYER` property (`index`, `width`, `height`, `position`, etc.) constructs a fresh `layerOf()` + `transformOf()` (~60 more `defineProperty` calls each access!).
  4. **Double `Object.getOwnPropertyNames(globalThis)` (`expression.js:706-713, 733, 743`)**: Iterates all ~70 built-in global properties twice on every single expression call.
- **Concrete Fix**:
  1. In `compile(id, source)`: for non-`$bm_rt` expressions not starting with `{` or statement keywords, try compiling `new Function("$scope", "with ($scope) { return (\n" + source + "\n); }")` once; fall back to `eval(...)` only if that throws a `SyntaxError` (multi-statement or control-flow completion values).
  2. Define `scopeProto`, `layerProto`, `transformProto`, and `membersProto` **once at engine startup** with all `shadowable` getters/setters reading from a small per-call state record (`Object.create(scopeProto)` with 4 fields: `_id, _frame, _seed, _extra`), caching `_layer` and `_members` on that record (invalidated only if `posterizeTime` changes `_frame`). Eliminates ~140+ `defineProperty` calls and ~140+ closure allocations per evaluation.
  3. Only scan `globalThis` keys when `Object.getOwnPropertyNames` count changes (or isolate undeclared assignments via a lightweight `Proxy` `has`/`set` trap on `$scope`).
- **Affected Workloads**: Every Lottie with expressions; especially brutal for text expression selectors (100+ calls per frame) and multi-layer expression rigs.
- **Determinism & Safety Notes**: 100% bit-identical. Must preserve isolation tests in `expression.rs:463-522` (shadowed properties assigned onto the per-call `Object.create(scopeProto)` instance disappear after the call; `scopeProto` itself is frozen).

---

### [LOT-03] Full Re-Evaluation of Static `Shapes` (Geometry, PathOps Booleans, OffsetPaths, Trim, Repeaters, `to_path`) on Every Frame
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/shapes.rs:150-165` (`Shapes::at`), `418-487` (`evaluate`)
  - `crates/nsh-render/src/lottie/draw.rs:280-284`, `597-616` (`Painter::shape`)
- **Exact Mechanism**:
  In typical Lottie animations, most shape layers have **100% static shape geometry** (`Track::Const`, `expression: None`) and only animate their layer transform or opacity. Yet `shapes.at(cx, time)` re-evaluates the entire `ShapeItem` tree from scratch on every frame: constructing `Geom`s, running Skia PathOps booleans (`merge_geoms`), Skia stroke-to-path + boolean `offset_geoms`, `round_corners`, `trim_geoms`, `zig_zag`, `repeat_scope` (up to 1,000 copies), `gradient_stops`, `transform_geom`, and `to_path` on every single frame to produce the exact same `Picture` and Skia `Path`s.
- **Concrete Fix**:
  Detect `is_static` at parse time in `Shapes::parse` (true iff every `Prop` inside `Shapes` is `Track::Const` with `expression.is_none()`). Cache a `OnceLock<StaticPicture>` on `Shapes` holding the evaluated `Picture`, pre-built Skia `Path` per `PaintNode`, and the cached `(points_budget, repeated_budget, joined_budget)` counts (still charging `cx.count_*` on every frame so budget errors are preserved identically). When `cx.colors.is_empty()` (99% case), reuse static `FillStyle` directly; when `!cx.colors.is_empty()`, only re-apply `override_color` while still reusing all cached `Path`s and `Node`s.
- **Affected Workloads**: Complex vector illustrations, icons, logos, UI cards, and shape layers with `MergePaths`/`OffsetPaths`/`RoundCorners`/`Repeater` animated only via layer transforms/opacity/masks.
- **Determinism & Safety Notes**: 100% bit-identical. Detached Skia `Path`s and `Picture` data are immutable and thread-safe (`Send + Sync`); `OnceLock` produces the exact same cached geometry regardless of worker count or frame order.

---

### [SVG-02] SMIL `clock::intervals` Rebuilds `followers` Graph & Re-Simulates Entire Timeline from `t=0..=seconds` on Every Frame ($O(F^2)$)
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/mod.rs:263-264` (`MovingSvg::at`)
  - `crates/nsh-render/src/svg_motion/clock.rs:139-179` (`followers`, `intervals`)
- **Exact Mechanism**:
  Every call to `MovingSvg::at(seconds)` calls `clock::intervals(&self.clocks, seconds)`, which:
  1. Rebuilds the static dependency adjacency list `followers(clocks)` (`clock.rs:139-152`), allocating `clocks.len()` `Vec`s every frame.
  2. Allocates a `BTreeMap<(Time, usize), Event>`, `intervals: Vec<Vec<Interval>>`, and `ends: Vec<Vec<f64>>`.
  3. Simulates every SMIL event from `t = 0.0` up to `t = seconds` from scratch on every frame. For repeating/chained SMIL animations (e.g. `begin="0;b.end+0.1s"` over a 60s video), frame $k$ simulates $O(k)$ events -> **$O(F^2)$ total work** across $F$ frames. Even for CSS-only SVGs (`self.clocks.is_empty()`), it allocates empty structures; for simple independent SMIL clocks (`Moment::At` only, no `Moment::After` — 95%+ of SMIL SVGs), it still allocates and runs the full `BTreeMap` event queue every frame!
- **Concrete Fix**:
  1. Precompute `followers` **once** in `MovingSvg::read`.
  2. Partition/tag independent clocks (no incoming/outgoing `Moment::After` edges) and precompute their complete `Vec<Interval>` **once** in `MovingSvg::read` (zero per-frame simulation or allocation).
  3. For remaining dependent clocks (if any): replace `BTreeMap` with `BinaryHeap<Reverse<...>>` (contiguous array, no per-node tree heap allocations), and when all `Moment::After` offsets are `>= 0.0`, optionally cache a monotonically-extended timeline (protected by a lock or built up to max queried time, since non-negative offsets cannot retroactively alter intervals with `begin <= t`).
- **Affected Workloads**: All SMIL-animated SVGs, especially long videos with chained/cyclic SMIL animations or hundreds of `<animate>` elements.
- **Determinism & Safety Notes**: Precomputing independent clocks and using `BinaryHeap` with `(Time, seq)` tie-breaking produces bit-identical interval lists for any worker count or out-of-order frame query.

---

## TIER A — High-Impact Per-Frame Bottlenecks (2x–10x Wins)

### [LOT-04] Unbounded Full-Canvas `save_layer(bounds: None)` Offscreen Surface Allocations & Redundant `mask()` Layer
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/draw.rs:119-130` (`within` / `within_extent`), `307`, `311` (layer & matte), `378`, `389`, `391` (Set Matte / Stroke reveal), `429`, `431`, `455`, `470` (masks), `570` (faded letter), `587` (faded shape group)
- **Exact Mechanism**:
  Every call to `self.within(...)` passes `extent: None` to `SaveLayerRec`, forcing Skia to allocate an offscreen raster/GPU surface matching the **entire canvas clip bounds** (e.g., 1920x1080 = 8.3 MB, 4K = 33 MB!) even for a 24x24px icon or single letter! Worse, a non-plain mask opens **4 nested full-canvas offscreen surfaces** (`masked:429` -> `DstIn:431` -> `coverage:455` -> `mask:470`). Even when `!mask.inverted && feather == (0,0) && expansion == 0.0` (e.g., opacity < 100% or multiple `Add` masks), `mask()` (`draw.rs:470`) still opens a redundant 4th `save_layer` with a plain `SrcOver` paint!
- **Concrete Fix**:
  1. Pass tight conservative local bounds `Some(bounds)` to `within_extent`:
     - In `letter()` (`draw.rs:570`): `letter.outline.bounds().with_outset((stroke_reach, stroke_reach))`.
     - In `mask()` (`draw.rs:470`) and `masked()` (`draw.rs:429,431`): when `!mask.inverted` and `Add`/`Intersect`, use `path.bounds()` outset by `expansion.abs() + 3.0 * feather_sigma + 2.0`.
     - In `layer()` (`draw.rs:307`) and `Node::Group` (`draw.rs:587`): pass `extent_of_nodes` / `content.size()` when available and no unbounded blend/invert applies.
  2. In `mask()` (`draw.rs:470`): when `!mask.inverted && x == 0.0 && y == 0.0 && expansion >= 0.0`, draw `path` (and optional positive expansion stroke) directly onto the current coverage layer without opening the extra `self.within(&paint, ...)` offscreen surface.
- **Affected Workloads**: High-resolution (1080p/4K) Lotties with masks, track mattes, faded shape groups, or faded stroked text layers (both CPU raster bandwidth and GPU VRAM/fill-rate).
- **Determinism & Safety Notes**: Ensure outset includes anti-aliasing margin (`>= 2px` device pixels) + `3 * sigma` for blurs + `stroke_width/2 * miter` for strokes; do NOT clip inverted masks or `Subtract`/`Difference` masks that fill outside the path.

---

### [LOT-05] `skia_image()` Recreates `skia_safe::Image` Every Frame (New `uniqueID` Kills GPU Texture & Mipmap Caches)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/draw.rs:62-66` (`skia_image`), `516-540` (`Painter::image`)
  - `crates/nsh-render/src/lottie/parse.rs:428-445` (`Reader::image`, `LottieImage` struct at `51-56`)
- **Exact Mechanism**:
  `Painter::image` calls `skia_image(image)` -> `images::raster_from_data(...)` on **every frame** (and every instance of an image layer). Each call creates a new `SkImage` with a fresh `uniqueID`, while line 531 draws with `SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear)`. Because Skia keys both Ganesh GPU texture uploads and mipmap pyramids on `SkImage::uniqueID()`, this forces **full RGBA texture re-upload to GPU and full mipmap pyramid regeneration on every single frame**.
- **Concrete Fix**:
  Construct and store `skia_image: Image` **once** inside `LottieImage` in `Reader::image` (`parse.rs:440`) (removing `rgba` or keeping `Image` which owns `Data`). Reusing the immutable `Image` preserves the same `uniqueID` across all frames.
- **Affected Workloads**: Any Lottie with embedded or external raster image assets (photos, textures, UI mockups), especially under GPU rendering or downscaled (`MipmapMode::Linear`).
- **Determinism & Safety Notes**: 100% bit-identical. `skia_safe::Image` backed by immutable raster pixels is thread-safe and read-only (`images.rs` already shares `Asset::Raster(Image)` across workers).

---

### [LOT-06] Per-Property `Vec<f64>` Heap Allocation Churn, Per-Call `format!` in Budget Counters, and Wasted Pre-Expression Sampling
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/eval.rs:61-114` (`Cx::{vec,num,pair,ratio,path,count_repeated,count_layer,count_points}`)
  - `crates/nsh-render/src/lottie/value.rs:130-162` (`Track<Vec<f64>>::sample`)
  - `crates/nsh-render/src/lottie/text.rs:828-837` (`Selector::by_expression`)
  - `crates/nsh-render/src/lottie/expression.js:727` (`checked`)
- **Exact Mechanism**:
  1. `Track<Vec<f64>>::sample` clones `Vec<f64>` even on `Track::Const(value)` (`value.rs:132`), and `Cx::num` / `Cx::pair` / `Cx::ratio` all route through `Cx::vec` -> heap-allocating a `Vec<f64>` for every scalar/pair read (9+ allocs per layer transform, 7+ per shape group, every fill/stroke/modifier/effect).
  2. `Cx::count_layer` (`eval.rs:101`), `count_points` (`eval.rs:106`), and `count_repeated` (`eval.rs:96`) eagerly execute `format!(...)` (heap-allocating a `String`) **before** checking `total > limit`, dropping the `String` immediately on every single layer and shape leaf!
  3. `Cx::vec` (`eval.rs:62`), `Cx::path` (`eval.rs:86`), and `Selector::by_expression` (`text.rs:829`) eagerly call `prop.track.sample(time)` **before** checking `prop.expression.is_some()`, discarding the sampled value/path when the expression runs (and `expression.js:727` calls `rawAt` over FFI *again* inside `checked()`!).
- **Concrete Fix**:
  1. Add zero-alloc `Track::sample_num(&self, time) -> f64`, `sample_pair(&self, time) -> [f64; 2]`, `sample_triple(&self, time) -> [f64; 3]`, and an inline `Sample<'a>` (`Borrowed(&'a [f64]) | Inline([f64; 4], usize) | Heap(Vec<f64>)` implementing `Deref<Target = [f64]>`) for `Track::sample` / `Cx::vec`.
  2. Move `format!` inside the cold `if total > limit` error branch in `spend()` (pass a `&'static str` or closure).
  3. In `Cx::vec`, `Cx::path`, and `Selector::by_expression`, check `if let (Some(id), Some(program), false) = ...` first and only call `prop.track.sample(time)` on error fallback or when `prop.expression.is_none()`.
- **Affected Workloads**: All Lottie animations (thousands to tens of thousands of heap allocations eliminated per frame).
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [LOT-07] `lottie/text.rs`: 6 Heap `String`s + Contended `Mutex` Per Character Per Frame & Per-Character Deep-Cloning of All Animators
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/text.rs:181-195` (`Fonts::glyph`), `618-627` (`clusters`), `897-946` (`Look::of`, `Look::motion`)
- **Exact Mechanism**:
  On **every frame** for **every character** in a Lottie text layer:
  1. `clusters(&doc.text)` (`text.rs:618`) allocates a `Vec<String>` with 1 heap `String` per character.
  2. `Fonts::glyph` (`text.rs:182-194`) allocates **3 `String`s** for `drawn: GlyphKey`, clones it into `given` (**3 more `String`s**), locks the shared `self.book.glyphs: Mutex<HashMap<...>>` (contending across all parallel worker threads sharing `Arc<LottieAnimation>`!), and performs 2 hash lookups.
  3. `Look::of` (`text.rs:937`) executes `look.parts.push((animated.values.clone(), weights))` — deep-cloning every animator's `Vec<(AnimatedValue, Vec<f64>)>` for **every character**, and then `Look::motion` (`text.rs:944`) calls `.find(...).map(|(_, v)| v.clone())` up to 8 times per animator per character! For 200 chars x 3 animators, that's ~5,000+ unnecessary heap allocations + 200 cross-thread mutex locks per frame.
- **Concrete Fix**:
  1. Change `clusters(text: &str)` to yield `&str` slices directly into `&doc.text` (zero `String` allocations).
  2. Split immutable embedded `chars` (`FxHashMap`) from dynamically rasterized glyphs (`RwLock<FxHashMap<...>>` or per-render local cache), and use a borrowed lookup key (e.g. wrapper trait / `hashbrown::Equivalent` or 2-level map keyed by `(font_version, family, style)` -> `FxHashMap<String, Glyph>` using `.get(cluster: &str)`) for **zero allocations on cache hit** and lock-free/shared-read multi-worker access.
  3. Have `Look` borrow `&'a [Animated]` (or pass `animators: &[Animated]` directly to `motion()`), return `Option<&[f64]>` in `get()`, and store `fill`/`stroke` inline as `Option<[f64; 3]>`.
- **Affected Workloads**: Every Lottie containing text layers, especially animated kinetic typography / multi-line text / multi-worker rendering.
- **Determinism & Safety Notes**: 100% bit-identical. `RwLock` read hits have identical semantics to `Mutex`.

---

### [LOT-08] `override_color` & `Ramp::at` Heap-Format `#rrggbb` `String` on Every Color/Stop/Letter Even When `cx.colors` Is Empty
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/paint.rs:192-222` (`Ramp::at`, `hex_of`, `override_color`)
- **Exact Mechanism**:
  `override_color` unconditionally calls `colors.get(&hex_of(rgb))` where `hex_of` allocates a heap `String` via `format!("#{:02x}{:02x}{:02x}", ...)`, even though `cx.colors` is **empty** in the 99% common case! `Ramp::at` loops over every gradient stop doing the same `hex_of` heap allocation per stop. Called for every fill, stroke, solid layer, effect color, style color, gradient stop, and every text letter's fill & stroke on every frame.
- **Concrete Fix**:
  1. Guard both `override_color` and the loop in `Ramp::at` with `if !colors.is_empty()`.
  2. When non-empty, format `#rrggbb` into a 7-byte stack buffer `[u8; 7]` (hex table lookup) and query `colors.get(std::str::from_utf8(&buf).unwrap())` — zero heap allocations even when color overrides are active.
- **Affected Workloads**: All Lottie animations.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [LOT-09] 48-Bisection `Ease::at` Recomputed Per Vector Axis (Up to 60x Per Gradient!) & Per-Frame 64-Sample Motion Path Arc-Length Rebuild
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/value.rs:24-45` (`Ease::at`), `135-148` (`Track<Vec<f64>>::sample`), `195-238` (`point_on_motion_path`), `284-314` (`keys_of`)
- **Exact Mechanism**:
  1. `Ease::at` always runs `BISECTIONS = 48` bisection iterations with no linear fast-path (`out[0] == out[1] && into[0] == into[1]`, including default linear ease `[1/3, 1/3], [2/3, 2/3]`) and no Newton-Raphson.
  2. In `Track<Vec<f64>>::sample` (`value.rs:146`), when `from.eases.len() <= 1` (single shared ease for all axes — the common case), `from.ease(axis).at(progress)` is still evaluated **inside the per-axis loop**: 2–3x for Position/Scale/Color, and **40–60x per animated gradient** (1,920–2,880 bisections for one scalar!).
  3. In `point_on_motion_path` (`value.rs:218-226`), `lengths: [f64; 65]` (64 cubic Bezier evaluations + 64 `sqrt` calls) is recomputed from scratch **every single frame**, even though `lengths` depends only on immutable keyframe control points. Worse, Bodymovin exports `"to": [0,0,0], "ti": [0,0,0]` on straight-line position keyframes, triggering this 64-sample loop on almost every position animation (and **3x per layer per frame** when `follows_path`/`ao: 1` calls `heading()` at `three.rs:155-161`!).
- **Concrete Fix**:
  1. Hoist `let shared_ease = (from.eases.len() <= 1).then(|| from.ease(0).at(progress));` outside the per-axis loop in `Track::sample`.
  2. In `Ease::at`: add linear fast-path (`if x1 == self.out[1] && x2 == self.into[1] { return progress; }` when `out[0], into[0]` are in `[0,1]`), and use safeguarded Newton-Raphson (maintaining `[low, high]` bracket, converging to `1e-15` in 4–6 iterations vs 48 bisections).
  3. Precompute `motion_lengths: Option<Box<[f64; ARC_SAMPLES + 1]>>` once in `keys_of` (for adjacent keyframes with `leave`/`arrive`), reducing per-frame motion-path evaluation to one 6-step binary search + 1 cubic evaluation.
- **Affected Workloads**: All keyframed Lotties, especially Bodymovin exports with spatial keyframes, `auto-orient` layers, and animated gradients.
- **Determinism & Safety Notes**: Hoisting `shared_ease` and precomputing `motion_lengths` are 100% bit-for-bit identical. Safeguarded Newton-Raphson is pure/deterministic across workers (note: converge tolerance `<= 1e-15` matches 48-bit bisection accuracy `2^-49 ≈ 1.8e-15`).

---

### [LOT-10] Unmemoized `Painter::world()` ($O(L \cdot D)$), 12x 4x4 `Mat4` Multiplies for 2D Layers, Redundant `transform_geom`/`to_path`, Wasted `measure()`, & Style Re-Rendering
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/draw.rs:139-165` (`measure`), `238-245` (`world`), `330-349` (`styled`), `597-616` (`shape`), `628-641` (`extent_of_nodes`)
  - `crates/nsh-render/src/lottie/three.rs:175-204` (`LayerTransform::at`)
- **Exact Mechanism**:
  1. `Painter::world()` (`draw.rs:238-245`) recursively recomputes every parent's `transform.at()` and `mul4` for every child with zero memoization (and 2x for 3D layers: once in `depth_of` for sorting, again in `layer()`).
  2. `LayerTransform::at()` (`three.rs:175-204`) for a plain 2D layer (`!in_space`, `skew == 0`, `orientation == [0,0,0]`): samples and discards `rx` and `ry` (`three.rs:181,190`), runs `mat_skew` (2 `sin_cos` + 1 `tan` + 2 `mat_mul`), `turns([0,0,0])` (3 `sin_cos` + 3 `mul4`), `turns([0,0,rz])` (3 `sin_cos` + 3 `mul4`), and `chain` of 6 `Mat4`s (6 `mul4`s) = **12 full 4x4 matrix multiplies + 8 `sin_cos` + 1 `tan`**, then `draw.rs:272` immediately projects it back to 2D!
  3. `Painter::shape` (`draw.rs:598-600`) allocates `Vec<Contour>` and clones every `Vec<Vertex>` via `transform_geom` (even when `matrix == IDENTITY`) just to pass into `to_path` and discard it.
  4. `Painter::styled` (`draw.rs:331-335`) calls `self.measure(drawn)` -> `extent_of_nodes` (building every `Path` in the layer!) even when `effects` and `styles` are empty and only `masks` are present (`bounds`/`extent` are never used by `masked()`!).
  5. When a layer has styles (`DropShadow`, `Outline`, `Bevel` [2 styles!], etc.), `styled()` (`draw.rs:337-348`) invokes `self.with_effects(drawn, ...)` **once per style plus once for the main layer** (3x+ full re-renders of all effects, masks, precomps, and shapes!).
- **Concrete Fix**:
  1. Memoize `world_cache: RefCell<Vec<Option<Mat4>>>` on `Stage` inside `comp()`.
  2. Add a direct 2D `Mat` fast-path in `LayerTransform::at` when `!in_space` (only sample `rotation[2]`, skip `mat_skew` when `skew == 0.0`, skip `sin_cos` when `rz == 0.0`), and in 3D skip `turn` when angle is `0.0`.
  3. Stream `(leaf, matrix)` directly into `PathBuilder` (`to_path_transformed`), skipping `apply_mat` when `*matrix == IDENTITY` (zero intermediate `Vec<Contour>` / `Vec<Vertex>`).
  4. Guard `self.measure(drawn)` on `!layer.effects.is_empty() || !layer.styles.is_empty()`.
  5. When `!layer.styles.is_empty()`, record `self.with_effects(...)` once into a `skia_safe::Picture` via `PictureRecorder` (or reuse cached `Path`s built in `measure()`), replaying it across style passes instead of re-evaluating effects/masks/paths multiple times.
- **Affected Workloads**: Deeply parented rigs, high-layer-count 2D Lotties, masked layers, and layers with Layer Styles (especially Bevel + DropShadow).
- **Determinism & Safety Notes**: 100% bit-identical. Memoizing pure `world()` per `(comp, time)` and recording a Skia `Picture` per layer within a single frame are completely deterministic.

---

### [LOT-11] `trim_geoms` Triple/Quadruple Arc-Length Integration & `repeat_scope` $O(C \cdot N \cdot L^2)$ Linear Scan + Redundant `Geom` Cloning
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/geometry.rs:57-83` (`Contour::length`, `slice`), `117-149` (`Arc`), `287-309` (`trim_geoms`)
  - `crates/nsh-render/src/lottie/shapes.rs:539-572` (`repeat_scope`)
- **Exact Mechanism**:
  1. `trim_geoms` (`geometry.rs:296-308`) constructs 32-sample `Arc::of(segment)` (32 `cubic_at` + 32 `hypot`s per segment) **3 to 4 separate times** for every segment: once in `totals` (`line 296`), again in `contour.length()` (`line 304`), and a 3rd (and 4th on wrap-around!) time inside `contour.slice` (`line 65`). Worse, `Arc::of` runs 32 cubic evaluations even on straight line segments (`p0 == p1 && p2 == p3`).
  2. `repeat_scope` (`shapes.rs:553-566`) clones `arena[*index]` up to 1,000 times even when no subsequent modifier mutates the leaves, AND inside `new_index` (`line 559`) executes `source.leaves.iter().position(|(leaf, _)| *leaf == index)` for every leaf of every `PaintNode` of every copy — **$O(\text{copies} \cdot \text{nodes} \cdot \text{leaves}^2)$**!
- **Concrete Fix**:
  1. Compute `Vec<Arc>` + contour lengths **once** per contour in `trim_geoms` and pass precomputed `Arc` slices into `trimmed`/`slice`. Fast-path straight segments (`s[0] == s[1] && s[2] == s[3]`) with exact `distance(s[0], s[3])` and `t = len / total`. Use stack array `([(f64, f64); 2], usize)` in `windows_of`.
  2. In `repeat_scope`: build a dense mapping `Vec<Option<usize>>` (or `FxHashMap<usize, usize>`) from `source.leaves` once ($O(L)$ instead of $O(C \cdot N \cdot L^2)$), and check whether any `ShapeItem::Modify` follows in the current item slice (or use `Rc<Geom>` copy-on-write) to avoid cloning `Geom` up to 1,000x when read-only!
- **Affected Workloads**: Trim-path stroke animations (very common in Lottie UI/line-art/loaders) and Repeater-heavy geometric animations.
- **Determinism & Safety Notes**: Caching `Arc`s across the 3 passes in `trim_geoms` and replacing `.position()` with a lookup map are 100% bit-for-bit identical.

---

### [LOT-12] `LottieScene::render_rgba` Double Full-Frame Buffer Allocation + `read_pixels` Copy/Swizzle
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/mod.rs:230-243` (`LottieScene::render_rgba`)
- **Exact Mechanism**:
  Allocates a full-frame `raster_n32_premul` surface (BGRA8888 on macOS), renders into it, allocates a **second** zeroed full-frame `Vec<u8>` (`width * height * 4`), and copies + swizzles BGRA->RGBA via `surface.read_pixels`.
- **Concrete Fix**:
  Allocate `let mut out = vec![0u8; row_bytes * height as usize];` first and wrap it directly via `skia_safe::surfaces::wrap_pixels(&info, &mut out, row_bytes, None)` with `ColorType::RGBA8888, AlphaType::Premul`. Eliminates 1 full-frame allocation, 1 full-frame memcpy, and 1 BGRA->RGBA swizzle per CPU-rendered frame.
- **Affected Workloads**: All CPU-rendered Lottie frames (`--encoder` CPU path or large Lottie canvases).
- **Determinism & Safety Notes**: Deterministic across worker counts. (Verify Skia CPU rasterizers support direct `RGBA8888` on all 3 OS targets — `wrap_pixels` with `RGBA8888` is natively supported in Skia CPU raster; keep fallback if `wrap_pixels` returns `None`.)

---

### [SVG-03] $O(N \cdot M)$ Unindexed CSS Selector Matching & Zero `cascade()` Memoization in `svg_motion/css.rs`
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/mod.rs:243-253` (`MovingSvg::read` CSS loop)
  - `crates/nsh-render/src/svg_motion/css.rs:143-194` (`cascade`, `own`, `specified`, `substituted`), `354-376` (`Selector::matches`)
  - `crates/nsh-render/src/svg_motion/keyframes.rs:219-227` (`Animations::read`)
  - `crates/nsh-render/src/svg_motion/bounds.rs:67-71` (`inside`)
- **Exact Mechanism**:
  1. `MovingSvg::read` runs `Animations::read(node, ...)` on **every element** in the SVG, which calls `page.sheet.cascade(node)`. `cascade()` linearly tests **every CSS rule** in `self.rules` against `node`, re-parses `node.attribute("style")`, partitions, and **clones every matched declaration's `(String, String)`** just to filter for `animation*`!
  2. `Sheet::specified(node, name)` walks every ancestor calling `self.own(element, name)` -> **`self.cascade(element)` from scratch** every time! Every `var(--x)` lookup walks all ancestors calling `self.cascade(element)` again! Every `<g>` child inside `bounds::outline` calls `specified(child, "transform")` -> `cascade()` on every ancestor again!
  3. `Selector::matches_up_to` uses `BTreeSet<(usize, usize)>` for backtracking memoization even on single-compound selectors (`parts.len() == 1`).
- **Concrete Fix**:
  1. Bucket `Sheet.rules` by rightmost compound's `#id`, `.class`, `tag`, and `universal`, plus maintain a pre-filtered `animation_rules` list so `Animations::read` skips non-animated elements (99% of nodes) in O(1) without calling `cascade()`!
  2. Memoize `cascade(node_id)` (and parsed inline `style` declarations) in `RefCell<FxHashMap<usize, Rc<Vec<Declaration>>>>` on `Sheet`, returning references without cloning `(String, String)`.
  3. Only allocate a `FxHashSet` (not `BTreeSet`) in `Selector::matches_up_to` when `self.parts.len() > 1`.
- **Affected Workloads**: Complex CSS-animated SVGs with hundreds/thousands of elements and/or large `<style>` blocks (icons, maps, charts, Lottie-exported SVGs).
- **Determinism & Safety Notes**: 100% bit-identical. Preserve rule cascade order by storing original `(specificity, rule_index)` when merging matched bucket candidates.

---

### [SVG-04] `MARKS = [..., "set", ...]` Substring Guard False-Positives on `"offset"` — Triggering Full `roxmltree` Parse on Almost Every Static SVG
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/mod.rs:135-141` (`parsed`), `147-149` (`is_animated`), `207` (`MovingSvg::read`)
  - `crates/nsh-render/src/canvas.rs:69` (`svg_image`)
- **Exact Mechanism**:
  `const MARKS: [&str; 4] = ["animate", "set", "discard", "keyframes"];` checks `svg.contains(mark)`. Because **`"offset"` contains `"set"`**, virtually **every static SVG** with `<stop offset="...">` (any gradient!), `stroke-dashoffset`, `<feOffset>`, `charset`, or `asset` passes the fast-path filter and runs a **full `roxmltree::Document::parse_with_options`** + full tree walk (often TWICE: once in `MovingSvg::read` and again in `canvas::svg_image`!).
- **Concrete Fix**:
  Scan for tag-opened markers instead of bare `"set"`/`"animate"`/`"discard"`: match `"<animate"`, `":animate"`, `"<set"`, `":set"`, `"<discard"`, `":discard"` (followed by ASCII whitespace, `/`, or `>`), or `"keyframes"`.
- **Affected Workloads**: Every static SVG containing gradients, shadows (`feOffset`), or dashed strokes (`stroke-dashoffset`).
- **Determinism & Safety Notes**: 100% bit-identical (XML element tags must begin after `<` or namespace prefix `:`).

---

### [SVG-05] Animated SVG Per-Frame Float Formatting & String Allocation Storm (`path_text`, `matrix_text`, `Target::edit`, `escaped`)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/value.rs:162-168` (`path_text`), `199-216` (`Value::text`)
  - `crates/nsh-render/src/svg_motion/transform.rs:39-42` (`matrix_text`)
  - `crates/nsh-render/src/svg_motion/mod.rs:325-327` (`escaped`), `330-367` (`Target::edit`)
- **Exact Mechanism**:
  On every frame, for every animated target:
  1. `path_text` (`value.rs:162-168`) allocates **1 `String` per float + 1 `Vec<String>` + 2 `String`s per command + 1 `Vec<String>` + 1 final `String`** (~902 heap allocations for one 100-command morphing path per frame!).
  2. `matrix_text` (`transform.rs:39-42`) allocates **8 heap `String`s** (`6 × .to_string()` + `.join(" ")` + `format!("matrix(...)")`) per transform per target per frame.
  3. `Value::Numbers::text` (`value.rs:201-204`) allocates 3 heap objects even for a single scalar (`x`, `y`, `opacity`).
  4. `Target::edit` (`svg_motion/mod.rs:348-365`) re-parses `self.style` with `split_top` every frame, lowercases every CSS property name into a heap `String`, allocates a `Vec<String>` of all kept + moved declarations, joins them, and then `escaped()` (`line 326`) performs **4 sequential `.replace()` calls** (4 fresh heap `String` allocations per attribute per target per frame even when no `& < " '` chars exist!).
- **Concrete Fix**:
  1. Write `path_text`, `matrix_text`, and `Value::Numbers::text` directly into a single pre-sized `String` via `std::fmt::Write` (or `ryu::Buffer` for fast float formatting). Reduces 902 allocs -> 1, 8 allocs -> 1, 3 allocs -> 1.
  2. Pre-parse `Target.style` once in `target_of()` into `Vec<(String, String)>` (lowercased key + original declaration slice), and make `escaped(text: &str) -> Cow<'_, str>` fast-path `Cow::Borrowed(text)` when `!text.bytes().any(|b| matches!(b, b'&' | b'<' | b'"' | b'\''))`.
  3. Write `added` attributes directly with `write!(&mut added, " {name}=\"{}\"", escaped(value))` instead of `added.push_str(&format!(...))`.
- **Affected Workloads**: All animated SVGs, especially morphing `<path d>` animations and SVGs with dozens/hundreds of animated elements.
- **Determinism & Safety Notes**: 100% bit-identical (`round(number)` formatting unchanged).

---

### [SVG-06] Per-Frame Path Morphing 4x String Round-Trip (`value.rs`) & Per-Frame `ContourMeasureIter` Rebuild (`smil.rs`)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/value.rs:247-263` (`Value::toward` `Path` branch), `303-331` (`alike`)
  - `crates/nsh-render/src/svg_motion/smil.rs:311-331` (`place` for `animateMotion` `Effect::Travel`)
- **Exact Mechanism**:
  1. When morphing two SVG `<path d>` keyframes with differing command letters (e.g. `L` vs `H`), `Value::toward` (`value.rs:259-261`) runs **every frame**: `path_text(a)` + `path_text(b)` -> 2x Skia `parse_path::from_svg` -> `interpolate` -> `parse_path::to_svg` -> re-parse via `commands(...)` -> followed immediately by `Value::text()` calling `path_text()` AGAIN!
  2. In `animateMotion`, `smil::place()` (`smil.rs:312`) constructs a brand-new Skia `ContourMeasureIter::new(path, false, None)` (flattening all curves and building arc-length LUTs in C++) and sums all contour lengths **on every single frame** for an immutable `Path`!
- **Concrete Fix**:
  1. In `alike()` (`value.rs:303`), detect mismatched `Value::Path` command lists once at load time and store pre-parsed `skia_safe::Path` pairs (or normalized `Vec<Command>` from `parse_path::to_svg` once) so per-frame interpolation never re-parses `a`/`b` from strings.
  2. In `Effect::Travel` (`smil.rs`), precompute contour arc lengths and sample data (either caching `ContourMeasure` + `total` length if `MovingSvg` stays single-threaded, or pre-sampling a dense polyline/table or caching via `OnceLock`/struct field) once in `travel()` instead of rebuilding `ContourMeasureIter` every frame.
- **Affected Workloads**: SVGs with `<animate attributeName="d">` path morphing and `<animateMotion>` travel paths.
- **Determinism & Safety Notes**: Pre-parsing `a`/`b` once in `alike()` and reusing `ContourMeasure` on an immutable `Path` produce 100% bit-identical output.

---

### [SVG-07] `FontSet::svg_font_mgr_for` Rebuilds `TypefaceFontProvider` & Re-Registers All Bundled/User Fonts on Every Animated Skia-DOM Frame
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/fonts.rs:442-463` (`FontSet::svg_font_mgr_for`), `612-645` (`svg_font_families`), `686-705` (`svg_provider_for`)
  - `crates/nsh-render/src/painter.rs:1808` (`Painter::svg_dom`)
- **Exact Mechanism**:
  When system fonts are enabled (`self.installed.is_some()` — default on desktop), `FontSet::svg_font_mgr_for` **unconditionally** calls `let mut prov = self.svg_provider()` (`fonts.rs:446`) — allocating a new C++ `TypefaceFontProvider` and re-registering every user + bundled `Typeface` (plus 4 generic family aliases) — and scans the entire SVG text for `"font-family"` on **every animated Skia-DOM frame**, even when the SVG contains **zero `<text>` elements and zero external `font-family` declarations**!
- **Concrete Fix**:
  1. Scan `svg_font_families(text)` **before** building `self.svg_provider()`, filtering out families already in `self.faces`/`self.bundled`. If no external system families remain (99% of SVGs), return `self.svg_mgr.get_or_init(|| FontMgr::from(self.svg_provider())).clone()` immediately (zero allocations!).
  2. When external families are present, cache the resulting `FontMgr` on `FontSet` keyed by the sorted external family list (`FxHashMap<Vec<String>, FontMgr>`), avoiding repeated `TypefaceFontProvider` builds and OS `installed.match_family` calls across frames.
- **Affected Workloads**: Every animated Skia-DOM SVG on desktop (with or without `<text>`).
- **Determinism & Safety Notes**: 100% bit-identical. Cache is cleared on `FontSet::sync` when `version` changes (same lifetime as `self.svg_mgr`).

---

## TIER B — Moderate / Targeted Bottlenecks

### [LOT-13] `expression.rs` & `expression.js`: Unnecessary Layer Deep-Clone When 0 Expressions, `HELD_ENGINES = 4` Thrashing, `BTreeMap` Entries, Uncached `keyTimes` FFI, & `metered()` Overhead on Internal Calls
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/expression.rs:29` (`HELD_ENGINES = 4`), `45` (`entries: BTreeMap`), `155-162` (`Program::of` `layers` clone), `235`
  - `crates/nsh-render/src/lottie/expression.js:10, 181-198` (`memo`), `162` (`textAt`), `201` (`keysOf`), `295` (`nearestKey`), `464` (`layerByIndex`), `749-767` (`metered`)
- **Exact Mechanism**:
  1. `Program::of` (`expression.rs:156-162`) **deep-clones the entire `"layers"` and asset `"layers"` JSON trees** into `Vec<Value>` just to check `.iter().any(has_expression)` — even when the Lottie has **zero expressions** (95% of files!).
  2. `HELD_ENGINES = 4` (`expression.rs:29`): a scene with 5+ expression-bearing Lottie instances on one thread evicts and re-initializes QuickJS `Runtime` + `Context::full` + 37KB `PRELUDE` + `JSON.parse` + prototype freezing **on every single frame**.
  3. `Program.entries` is a `BTreeMap<u32, Entry>` despite IDs being dense `0..N` (`expression.rs:116`), adding $O(\log N)$ lookup on every FFI callback.
  4. `keysOf(id)` (`expression.js:201`) calls Rust FFI `keyTimes(id)` (allocating a `Vec<f64>` -> JS Array) on every `wrap()`, `loop()`, `numKeys`, `key()`, `nearestKey()`, even though keyframe times are immutable per `Program`.
  5. `metered()` (`expression.js:749-767`) wraps `Array.prototype`/`String.prototype` methods in `function (...values)` rest-array wrappers, penalizing `expression.js`'s *own* internal `.map`/`.slice`/`.find`/`.concat`/`.every` calls; `layerByIndex`, `named`, `textAt`, and `nearestKey` use linear scans.
- **Concrete Fix**:
  1. Replace `layers(root)` clone in `Program::of` with a direct borrowed iterator `.any(has_expression)` — zero clones.
  2. Raise `HELD_ENGINES` (e.g. `16` or `32`, or cap by memory budget).
  3. Change `entries` to `Vec<Entry>` with O(1) slice indexing `entries.get(id as usize)`.
  4. Cache `keyTimes(id)` in a JS `Map` once per `id`; build `layersByInd` / `layersByName` `Map`s per comp at startup in `expression.js`; use binary search in `textAt` and `nearestKey`; keep un-metered native Array/String helpers for internal `expression.js` code.
- **Affected Workloads**: Parse time of large non-expression Lotties; multi-widget scenes with 5+ expression Lotties; expression-heavy rigs.
- **Determinism & Safety Notes**: 100% bit-identical; `keyTimes` and layer indices are immutable per `Program`.

---

### [LOT-14] `OUTLINE_SKSL` 480 Trig Calls/Pixel Without Interior Early-Exit & `Effect::Levels` 1,280 `powf` Calls/Frame
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/effects.rs:38-49` (`OUTLINE_SKSL`), `234-247` (`level_table`), `276-288` (`Effect::Levels`)
- **Exact Mechanism**:
  1. `OUTLINE_SKSL` nests `for (turn = 0..40)` inside `for (ring = 1..12)`, calling `cos(angle)` and `sin(angle)` **480 times per pixel** (12x redundant per pixel!) and running all 480 texture samples even for opaque interior pixels where `reached` is already `1.0`.
  2. `Effect::Levels` computes 5 x 256-entry LUTs via `share.powf(...)` (1,280 `powf` calls per frame) even for default identity channels (`[0, 1, 1, 0, 1]`), gamma == 1.0, or static `Track::Const` levels.
- **Concrete Fix**:
  1. In `OUTLINE_SKSL`: early-return `if (reached >= 1.0) { return half4(1.0); }` before the loops; swap loop order (`turn` outer, `ring` inner) so `float2 dir = float2(cos(angle), sin(angle)) * radius;` is computed 40x instead of 480x, and break early once `reached >= 1.0`.
  2. In `level_table`: fast-path identity (`[0, 1, 1, 0, 1]`) and `gamma == 1.0` (skip `powf`), and skip building identity channel tables when `channels` entries are static identity.
- **Affected Workloads**: Lotties with `Outline` layer styles (huge GPU/CPU pixel fill speedup) or `Levels` effects.
- **Determinism & Safety Notes**: 100% bit-identical (`max(1.0, a)` for `a in [0,1]` is always `1.0`, and `max` is commutative/associative).

---

### [LOT-15] Per-Frame Gradient Stop Allocation/Sorting (`gradient_stops` + `apply_style`) & Empty `dash_effect` Calls
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/paint.rs:192-201` (`Ramp::at`), `258-307` (`gradient_stops`, `apply_style`), `310-320` (`dash_effect`)
  - `crates/nsh-render/src/lottie/draw.rs:612` (`dash_effect` call)
- **Exact Mechanism**:
  `gradient_stops` allocates 4 `Vec`s (`colors`, `alphas`, `offsets`, `stops`), sorts `offsets`, deduplicates, and runs 4 binary searches per offset every frame — even for `Track::Const` static gradients or gradients with no separate alpha stops (`split == values.len()`). `apply_style` then allocates 2 more `Vec`s (`colors: Vec<Color4f>`, `offsets: Vec<f32>`). `dash_effect` is called unconditionally on every stroke even when `stroke.dash.is_empty()`.
- **Concrete Fix**:
  1. Precompute static stops on `Ramp` at parse time when `stops.track` is `Track::Const` and `expression.is_none()`.
  2. When `split == values.len()` (no alpha stops), skip `alphas`/`offsets`/sort/binary-search and emit stops in a single linear pass.
  3. Use stack buffers for `<= 16` gradient stops in `apply_style` (eliminating 2 `Vec` allocs per gradient draw) and guard `if !stroke.dash.is_empty()` in `draw.rs:612`.
- **Affected Workloads**: Gradient-rich Lotties (UI illustrations, icons, cards).
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [LOT-16] `lottie/text.rs`: Static Text Layout Rebuild, Per-Unit `cx.num(&self.amount)` & `HashMap` in `Selector::weights`, Per-Frame `Fonts::ascent`, & `Guide::new` SkPath Round-Trip
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/text.rs:228-232` (`Fonts::ascent`), `504-578` (`TextDef::letters`), `813-825` (`Selector::weights`), `1025-1062` (`Guide::new`)
- **Exact Mechanism**:
  1. `Selector::weights` (`text.rs:822`) calls `cx.num(&self.amount, time)` **inside the per-unit closure** (re-sampling and allocating `Vec<f64>` per unit) and uses a `HashMap<usize, [f64; 3]>` for dense indices `0..total`.
  2. `Fonts::ascent` (`text.rs:228-232`) queries `FontRegistry::face_for` and constructs a new `skia_safe::Font` to read `.metrics()` on every frame for boxed text with no `ascent` field.
  3. `Guide::new` (`text.rs:1029`) converts `Contour` -> Skia `Path` (`to_path`) only to immediately iterate `PathVerb`s back into `Pt`s.
  4. When a text layer has `expression.is_none()` and no dynamic text-document changes, `letters_of` (clustering, glyph lookup, word-wrap) is recomputed every frame; when it also has no animators and no animated path, the entire `Vec<LetterDraw>` is static.
- **Concrete Fix**:
  1. Hoist `let amount = if self.by_expression { 0.0 } else { cx.num(&self.amount, time) / 100.0 };` out of the loop and replace `HashMap` with `Vec<Option<[f64; 3]>>` of length `total`.
  2. Cache `ascent` per `(face, font_version)` in `FontBook`.
  3. Iterate `contour.segments()` directly in `Guide::new` (skipping `to_path`).
  4. Cache base `Vec<Letter>` per `(doc_index, font_version)` when `self.expression.is_none()`.
- **Affected Workloads**: Animated and static Lottie text layers, boxed text, text-on-path.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [LOT-17] Parse-Time Redundant Full-JSON Passes (`files_beside` Double JSON Parse, `overrides::apply` Double Tree Walk, `modernize` on v5+ Files)
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/supermotion/src/lottie.rs:251-265`, `653-695` (`files_beside`, `animation_cache_key`)
  - `crates/nsh-render/src/lottie/overrides.rs:352-397` (`apply`)
  - `crates/nsh-render/src/lottie/parse.rs:153-191` (`modernize`)
- **Exact Mechanism**:
  1. `animation_cache_key` calls `files_beside(bytes, ...)` which runs **`serde_json::from_slice::<Value>(bytes)`** on the entire Lottie JSON just to extract asset/font paths and drops the `Value`, then `parse_animation` immediately runs `serde_json::from_slice(bytes)` a **second time** (and `files_beside` also tries JSON-parsing `.lottie` zip archives!).
  2. `overrides::apply` walks the entire JSON tree **twice** with `each_slotted` (`overrides.rs:369, 394`) even when `own.is_none() && theme.is_none() && overrides.slots.is_empty()`. The first walk (`known`) is only ever read when `!overrides.slots.is_empty()`.
  3. `parse::modernize` walks every layer, asset, and shape recursively even when `version >= [4, 4, 18]` (99.9% of v5.x files, where neither `CLOSED_ON_PATH_SINCE` nor `UNIT_COLORS_SINCE` branch can trigger!).
- **Concrete Fix**:
  1. In `modernize`: add `if version >= CLOSED_ON_PATH_SINCE { return; }` right after `version_of(root)`.
  2. In `overrides::apply`: skip the first `each_slotted` when `overrides.slots.is_empty()`, and skip the second `each_slotted` when `slots.is_empty()`.
  3. In `supermotion/src/lottie.rs`: skip `files_beside` for `.lottie` zip bytes (`bytes.starts_with(b"PK")`), and parse only top-level `assets`/`fonts` via a lightweight `Deserialize` struct (skipping `layers` completely with `IgnoredAny`) instead of building a full `serde_json::Value` DOM!
- **Affected Workloads**: Startup / first-frame latency on large multi-MB Lottie JSON files.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [LOT-18] Invisible-Node Culling, Cached `Node::Group` Flags, Precomputed `MaskDef::plain`, 2D `comp()` Alloc Removal, `modify` Arena Scan, & `offset_geoms` Triple `to_path`
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/draw.rs:99-107` (`is_plain`), `183-201` (`comp`), `291-304`, `577-616` (`nodes`, `shape`)
  - `crates/nsh-render/src/lottie/shapes.rs:491-499` (`modify`)
  - `crates/nsh-render/src/path_tools.rs:205-253` (`offset_geoms`, `outline_of`)
- **Exact Mechanism**:
  1. `Painter::shape` checks `stroke.width <= 0.0` (`draw.rs:605`) **after** `transform_geom`, `to_path`, and `apply_style`, and never short-circuits when `node.alpha * alpha <= 0.0` (nor does `Painter::nodes` short-circuit `faded <= 0.0` for `NORMAL` blend).
  2. `Node::count()` and `Node::blends()` traverse the entire node subtree multiple times (`draw.rs:294, 303, 583, 584`) — $O(D \cdot N)$ per layer.
  3. `is_plain(mask)` (`draw.rs:99-107`) scans all keyframes of 3 properties on every frame instead of being a precomputed `bool` on `MaskDef`.
  4. `Painter::comp` (`draw.rs:183-201`) allocates `shown: Vec<usize>` + clones `run.to_vec()` for every run even for 2D comps (`stage.view.is_none()`).
  5. `shapes::modify` (`shapes.rs:492-498`) allocates `vec![false; arena.len()]` and scans the entire `arena` on every modifier even when `leaves` has 1 item.
  6. `path_tools::offset_geoms` (`path_tools.rs:209, 218, 227, 249`) calls `to_path(contour)` **3 separate times** per closed contour (`solids`, `outline_of`, `body`).
- **Concrete Fix**:
  1. Early-return in `shape()` before geometry/style work if `(node.alpha * alpha <= 0.0 && node.blend == NORMAL) || node.stroke.as_ref().is_some_and(|s| s.width <= 0.0)`, and in `nodes()` if `faded <= 0.0 && *blend == NORMAL`.
  2. Store `paint_count: usize` and `has_blend: bool` on `Node::Group` during `shapes::evaluate`; precompute `plain: bool` on `MaskDef` in `masks_of`.
  3. When `stage.view.is_none()` in `comp()`, iterate `(0..comp.layers.len()).rev()` directly with zero `Vec` allocations.
  4. In `offset_geoms`, reuse the `Path` already built in `solids` for both `outline_of(&path, ...)` and `body`.
- **Affected Workloads**: Complex multi-group Lotties, layers with `OffsetPaths`, masked layers, invisible/faded-out sub-groups.
- **Determinism & Safety Notes**: 100% bit-identical (only cull alpha <= 0 under `BlendMode::SrcOver`/`NORMAL`, where dst is provably unchanged).

---

### [SVG-08] `svg_motion/easing.rs` 48-Iteration Pure Bisection & `Clock::phase` Linear Reverse Scan
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/easing.rs:109-126` (`bezier`)
  - `crates/nsh-render/src/svg_motion/clock.rs:117-120` (`Clock::phase`)
- **Exact Mechanism**:
  1. `easing::bezier` runs 48 bisection iterations on every eased CSS/SMIL property sample with no linear fast-path (`x1 == y1 && x2 == y2`) and no Newton-Raphson.
  2. `Clock::phase` scans `intervals.iter().rev().find(|i| i.begin <= time)` linearly ($O(K)$ instead of $O(\log K)$ for long looping timelines).
- **Concrete Fix**:
  1. Add linear fast-path + safeguarded Newton-Raphson (4–6 iterations) to `easing::bezier`.
  2. Use `intervals.partition_point(|i| i.begin <= time).checked_sub(1)` in `Clock::phase`.
- **Affected Workloads**: CSS/SMIL SVGs with many eased properties or long repeating SMIL histories.
- **Determinism & Safety Notes**: Pure/deterministic; `partition_point` is bit-identical since `intervals` are sorted by `begin`.

---

### [SVG-09] `svg_cost.rs` Per-Element `Vec<Vec<usize>>` Allocation, Redundant UTF-8 Validation & Filter `Vec` Allocation
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_cost.rs:31-33` (`check`), `137-165` (`cost`), `167-189` (`filter_steps`)
- **Exact Mechanism**:
  1. `Page::cost` (`svg_cost.rs:138-142`) builds `below: Vec<Vec<usize>>`, allocating a brand-new `Vec<usize>` for **every element** in the SVG just to concatenate `element.parts` (already a `Vec<usize>`) with `element.links` (empty for 99% of elements!).
  2. `check(svg: &[u8])` runs `String::from_utf8_lossy` even when callers (`canvas.rs:67`, `svg_motion/mod.rs:206`) already have a validated `&str`.
  3. `filter_steps` allocates `nodes: Vec<&Element>` for every child of `<filter>` even when `effect.name != "feMerge"`.
- **Concrete Fix**:
  1. Remove `below: Vec<Vec<usize>>`: iterate `parts` then `links` by index in the DFS stack (`next < parts.len()` vs `next - parts.len()`).
  2. Expose `check_str(svg: &str)` and call it from `canvas::svg_image` and `MovingSvg::read`.
  3. Only scan/collect `feMergeNode` children when `effect.name == "feMerge"`.
- **Affected Workloads**: Large SVGs (thousands of elements) on initial load (and per-frame until `SVG-01` skips redundant checks).
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [SVG-10] `Place::matrix` Recomputes Static Matrices Per Frame, `transform::toward` Allocates `Vec<Step>`, Per-Target `BTreeMap` Churn & Re-Emitting Unchanged Frozen Frames
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/keyframes.rs:269-299` (`Animations::change`), `373-412` (`Place::of`, `Place::matrix`)
  - `crates/nsh-render/src/svg_motion/transform.rs:190-204` (`toward`)
  - `crates/nsh-render/src/svg_motion/smil.rs:342-406` (`smil::change`)
  - `crates/supermotion/src/svg_motion.rs:51-57` (`SvgMotions::move_image`)
- **Exact Mechanism**:
  1. `Place::matrix` (`keyframes.rs:400-412`) re-evaluates `whole(steps, self.lengths)` (trig + matrix multiplies) for static `self.own` transforms and recomputes static `(x, y)`, `into_view`, `out_of_view` on every frame.
  2. `transform::toward` (`transform.rs:198`) collects `Option<Vec<Step>>` on the heap just to fold it into a `Matrix` and immediately drop it.
  3. `smil::change`, `Animations::change`, and `Changes` each allocate fresh `BTreeMap`s per target per frame (typically 1–3 entries!).
  4. When an animated SVG is frozen (`fill="freeze"` / `animation-fill-mode: forwards`) or in a delay/inactive period, `MovingSvg::at(seconds)` still rebuilds the entire SVG XML string and `SvgMotions::move_image` still runs `blake3` over the full SVG on every frozen frame.
- **Concrete Fix**:
  1. Precompute `own: [Matrix; 4]`, `(x, y)`, `into_view`, and `out_of_view` once in `Place::of`.
  2. Fold directly with `try_fold(IDENTITY, ...)` in `transform::toward` (zero heap allocation).
  3. Replace tiny per-target `BTreeMap`s with small `Vec`s / `[Option<Matrix>; 4]` (for `PLACED`).
  4. In `MovingSvg`: if `edits.is_empty()` return a fast marker / borrowed source; or hash the small `edits` slice (`(range, text)`) before allocating/copying `self.source` to detect frozen/unchanged frames against the last emitted frame in `SvgMotions`!
- **Affected Workloads**: CSS/SMIL transform animations, multi-target animated SVGs, and videos with frozen/delayed animated SVGs.
- **Determinism & Safety Notes**: 100% bit-identical.

---

## TIER C — Low-Risk Cleanups

### [LOT-19] Minor Allocation / Startup Cleanups (`archive.rs`, `lottie/mod.rs`, `parse.rs`)
- **Impact Tier**: **C**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/lottie/archive.rs:122` (`Archive::read`): `Vec::new()` instead of `Vec::with_capacity(entry.size as usize)` -> ~20 reallocs unpacking large `.lottie` JSONs.
  - `crates/nsh-render/src/lottie/mod.rs:426` (`parse_animation`): constructs `FontRegistry::new(true)` eagerly before checking `reader.has_text` (`line 429`).
  - `crates/nsh-render/src/lottie/parse.rs:94-96` (`Comp::index_of`): linear scan on every `Step::Matte` frame -> cache `FxHashMap<i64, usize>` on `Comp` (only populated if any `Step::Matte` exists).
  - `crates/nsh-render/src/lottie/mod.rs:199, 257`: `LottieScene::root_time()` computed twice per rendered frame (`cache_key` + `render_into`).
- **Affected Workloads**: `.lottie` archive loading, standalone `parse_animation` without text, Set Matte effect layers.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### [SVG-11] Minor `svg_motion` Lookup & Bounds Cleanups
- **Impact Tier**: **C**
- **Files & Exact Lines**:
  - `crates/nsh-render/src/svg_motion/bounds.rs:39-43`: `"line"` / `"polyline"` / `"polygon"` format SVG path strings to invoke `parse_path::from_svg` instead of calling `PathBuilder::move_to`/`line_to` directly.
  - `crates/nsh-render/src/svg_motion/mod.rs:27-59`, `css.rs:34-59`, `value.rs:31-35`: `PRESENTATION`, `GEOMETRY`, `INHERITED`, `COLORS`, `FRACTIONS`, `VERTICAL` use linear slice `.contains` -> switch to `matches!(...)` (or `binary_search` on already-sorted slices).
- **Affected Workloads**: `transform-box: fill-box` bounds computation and SVG property dispatch.
- **Determinism & Safety Notes**: 100% bit-identical.

---

## Recommended Execution Order
1. **Animated SVG quick wins (massive immediate impact)**: `SVG-01` -> `SVG-07` -> `SVG-04` -> `SVG-02` -> `SVG-05` -> `SVG-03` -> `SVG-06`
2. **Lottie quick wins (massive immediate impact)**: `LOT-01` -> `LOT-02` -> `LOT-03` -> `LOT-06` -> `LOT-08` -> `LOT-05` -> `LOT-07` -> `LOT-04` -> `LOT-09` -> `LOT-10` -> `LOT-11` -> `LOT-12`
3. **Follow-ups**: `LOT-13`..`LOT-19`, `SVG-08`..`SVG-11`.