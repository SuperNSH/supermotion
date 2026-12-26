# Performance Audit: `crates/nsh-scene`

**Scope:** Exhaustive line-by-line audit of `tree.rs` (4681 lines), `display.rs` (2265 lines), `shader.rs` (579 lines), `material.rs` (90 lines), and `lib.rs` (7 lines), cross-checked against `nsh-core = 0.11.0` type layouts/implementations and frame-loop callers in `crates/supermotion/src/render.rs` and `crates/nsh-render/src/painter.rs`.

All hot paths below execute synchronously on the **serial engine thread** on every frame — and **16× per frame** in `blur16` (`render.rs:2818-2878`).

---

## Tier S — Highest-Leverage Architectural Wins

### S1. Retained Subtree Caching + Whole-Scene Clean Fast Path (with Deterministic Pre-Serialized Hash Spans)
- **Impact Tier:** **S**
- **Files & Lines:**
  - `tree.rs:71-96` (`Scene`), `341-351` (`apply`), `365-418` (`tick`), `614-652` (`display_list`), `1182-1492` (`paint_node`, `paint_children`)
  - `display.rs:648-789` (`DisplayList`, `DisplayList::hash`)
- **Exact Mechanism:**
  - Every `Scene::display_list()` walks the entire scene graph from root to leaves, re-resolves every transform/radii/border/shadow/gradient/filter/clip/text/image/canvas/shader, allocates a fresh `Vec<DisplayItem>` plus nested `Box`/`Vec`s, and then `DisplayList::hash()` hashes every item from scratch.
  - On held frames (100% static) or motion-blur sub-frames (`blur16` where 1–50 nodes animate out of 500–5,000), 95–100% of subtrees emit bit-identical `DisplayItem` sequences every sub-frame.
- **Concrete Fix:**
  - **Level 1 (Whole-scene clean fast path):** Maintain `scene_dirty: bool` and `last_list: Option<DisplayList>` on `Scene`. Mark `scene_dirty = true` on `set_background`, mutating `apply_item`, `live_ids` stepping, `scroll_ids` stepping, active/unpaused `shader_ids` ticking, sticky-cell animation ticking, or `animator.write_dirty` writing any dirty view. When clean, return `self.last_list.clone()` (O(1) `Arc::clone`, pairs with S3 lazy-CoW resolvers and A4 `OnceLock` hash cache).
  - **Level 2 (Per-subtree dirty-bit caching + pre-serialized hash byte spans):**
    - Add `dirty: bool` to `Node`; propagate `dirty = true` up `parent` on mutation, stopping as soon as an ancestor is already dirty (amortized O(1)).
    - Switch `DisplayItem`'s heap payloads (`ImageItem`, `CanvasItem`, `ShaderItem`, `TextItem`, `LayerFilter` slice, `ClipShape` segments, gradient payloads) to `Arc` so cloning cached `DisplayItem`s is zero-allocation.
    - Cache `(items: Arc<[DisplayItem]>, hash_bytes: Option<Arc<[u8]>>)` on non-trivial clean subtrees (e.g. nodes with `>= 4` emitted items, when not a child of a mirrored `Scroll` whose `at != node.frame`, and when subtree has no unpaused shader / sticky offset).
    - During `display_list()`, clean subtrees append `items.extend_from_slice(&cached.items)` and record their `hash_bytes` span (valid while no `Image` inside the span was mutated by resolvers). `DisplayList::hash()` feeds those exact pre-serialized `&[u8]` spans straight into `blake3::Hasher::update()` (runs at ~4–8 GB/s SIMD vs Rust match-dispatch + pointer chasing).
- **Affected Workloads:** All medium/large scenes (dashboards, code blocks, UI trees, timelines, held frames), multiplied 16× under `blur16`.
- **Determinism & Safety Notes:**
  - **100% history-independent & bit-identical:** Because cached subtrees store the *exact canonical serialized bytes* fed into the single flat `blake3::Hasher` (NOT cache-dependent Merkle boundaries), a frame assembled from cached subtrees produces the **exact same 32-byte digest** as a freshly built tree, regardless of mutation history, worker count, or `NodeId`s.
  - Must invalidate on `LayoutDirection { rtl }` (affects `CanvasItem.rtl`), active/unpaused `ShaderNode`s (depend on `self.now`), `Scroll` views with `sticky` animated offsets (`animator.sticky_views()`), and any `DisplayList` mutation (`push`/`items_mut`/`visit_mut` mutating a span clears that span's `hash_bytes`).

---

### S2. Eliminate Global Mutex Locking in `hash_style()` + Pre-Hash Immutable `AttributedText` & `cv::Drawing` at Mutation Time
- **Impact Tier:** **S**
- **Files & Lines:**
  - `display.rs:366-378` (`TextItem`), `597-604` (`CanvasItem`), `954` (`hash_attributed`), `1054` (`hash_drawing`), `1124-1438` (`hash_drawing`/`hash_canvas_op`/`hash_path_op`), `1563-1706` (`hash_attributed`/`hash_style`), specifically lines `1636` (`family.name()`), `1679` (`font_feature_settings.css()`), `1701-1703` (`font_variation_settings.axes()` + `.css()`)
  - `tree.rs:146-151` (`TextRecord`), `808-821` (`MountItem::Text`), `835-840` (`MountItem::Canvas`), `1340-1393`
- **Exact Mechanism (verified in `nsh-core-0.11.0/src/style.rs:179, 1485, 1619`):**
  1. `FontFamily::name(self)` locks global `FAMILIES: Mutex<Vec<Arc<str>>>` and atomically clones + drops an `Arc<str>` on **every text span** (and `paragraph_strut`) of **every text item** on **every sub-frame**.
  2. `FontFeatureSettings::css(self)` locks global `FEATURES: Mutex` when non-default.
  3. `display.rs:1701-1703` calls `style.font_variation_settings.axes().is_empty()` (locks global `VARIATIONS: Mutex`), then immediately calls `style.font_variation_settings.css()` (locks `VARIATIONS: Mutex` **a second time**).
  4. `hash_attributed()` re-hashes the entire UTF-8 string and all spans (a syntax-highlighted code block easily has 300–600 spans → 9,600 mutex locks + `Arc<str>` atomic inc/dec per `blur16` frame) of an **immutable `Arc<AttributedText>`**.
  5. `hash_drawing()` re-walks and re-hashes every `CanvasOp` and `PathOp` of an **immutable `Arc<cv::Drawing>`** (5,000–50,000 ops on charts/particles/math visuals → up to 800,000 op dispatches/frame in `blur16`) even when only a few `CanvasValue` slots changed or nothing changed.
- **Concrete Fix:**
  - **Phase 1 (Zero hash-format change; keeps `HASH_VERSION = 11` & all golden tests identical):**
    - In `display.rs`, cache `FontFamily -> Arc<str>` in a thread-local `FxHashMap<FontFamily, Arc<str>>` (valid forever: `nsh-core`'s `FAMILIES` table is process-lifetime append-only and never mutated/cleared).
    - Replace `!style.font_variation_settings.axes().is_empty()` at `display.rs:1701` with `style.font_variation_settings != nsh_core::FontVariationSettings::default()` (single `u32 != 0` check, zero mutex lock).
  - **Phase 2 (Bump `HASH_VERSION` 11 → 12; O(1) hashing for unchanged text & canvas drawings):**
    - Define pure helper functions `hash_attributed_digest(&AttributedText) -> [u8; 32]` and `hash_drawing_digest(&cv::Drawing) -> [u8; 32]`.
    - Compute the 32-byte digest ONCE in `MountItem::Text` (on `TextRecord`, skipped if `Arc::ptr_eq(&old.text, text)`) and `MountItem::Canvas` (on `CanvasRecord { drawing, digest }`, skipped if `Arc::ptr_eq`).
    - Store `text_digest: Option<[u8; 32]>` on `TextItem` and `drawing_digest: Option<[u8; 32]>` on `CanvasItem` (0 extra `DisplayItem` bytes once `TextItem` is boxed per S4; `CanvasItem` is already boxed).
    - In `hash_item`, always hash the 32-byte sub-digest: use `Some(d)` directly (2 ns) or compute `hash_*_digest(...)` when `None` (items constructed outside `Scene`).
- **Affected Workloads:** Text-heavy scenes, syntax-highlighted code blocks, captions/subtitles, data tables, `<Canvas>` charts/particles/math visuals, all `blur16` renders.
- **Determinism & Safety Notes:**
  - Computing the exact same sub-digest on `None` guarantees identical hashes whether a `TextItem`/`CanvasItem` came from `Scene` or was built manually (e.g. `studio_edits` or unit tests).
  - Update the 4 hardcoded hashes in `display.rs:2242` (`the_staged_hash_is_the_digest_master_computed_byte_by_byte`) only if Phase 2 bumps `HASH_VERSION`; Phase 1 requires zero test updates.

---

### S3. `DisplayList` Content Flags / Image Indexing + Eliminate `visit_mut` Unconditional `Arc::make_mut(from)` Deep-Clone Storm
- **Impact Tier:** **S**
- **Files & Lines:**
  - `display.rs:648-744` (`DisplayList`, `visit`, `visit_mut`, `visit_top_and_nested_mut`)
  - Callers verified in `crates/supermotion/src/render.rs:2837-2876` (10 `resolve` passes + `has_new_image` + shader check) and `crates/nsh-render/src/painter.rs:549` (`load_pixels`)
- **Exact Mechanism:**
  1. `render.rs:2845-2864` calls **10 separate resolvers** (`remote`, `materialized`, `bake::picture`, `videos`, `sksl`, `lottie`, `svgs`, `three`, `webgpu`, `gpu_views`) via `list.visit_mut` / `visit_top_and_nested_mut`, plus `has_new_image` (`list.visit`), plus `painter.rs:549` (`load_pixels` via `list.visit`). **Every single one** only inspects `DisplayItem::Image` (with `video.rs` also tracking transforms only if video images exist). Without metadata on `DisplayList`, a pure vector/text/canvas scene performs **12+ full `Vec<DisplayItem>` scans per sub-frame** (192 full scans/frame in `blur16`).
  2. **Deep-clone storm on active shader transitions (`display.rs:718-720, 727-729`):** `ShaderNode::layer_item` (`shader.rs:124`) hands out `Some(Arc::clone(&t.from))`, so `from` has `strong_count >= 2`. On EVERY sub-frame, the first `visit_mut` call executes `Arc::make_mut(from)` **unconditionally**, deep-cloning the entire `from` `DisplayList` and its entire `Vec<DisplayItem>` (recursively up to 4 levels deep for nested transitions!) **even when `from` contains zero images or zero matching image keys**.
- **Concrete Fix:**
  - Track compact metadata on `DisplayList` (maintained in `push()` / builder):
    - `flags: u8` (`HAS_IMAGES`, `HAS_SHADERS`, `HAS_SHADER_FROM`, `HAS_CANVAS`)
    - Optionally `image_indices: Vec<u32>` (or `SmallVec` / compact slice of top-level `Image` item indices) so image-only passes touch O(#images) instead of O(#all_items).
  - Expose `has_images(&self) -> bool`, `has_shaders(&self) -> bool`, and `visit_images_if_mut(&mut self, pred: impl Fn(&ImageItem) -> bool, f: impl FnMut(&mut ImageItem))`:
    - O(1) early exit when `!self.has_any_images()`.
    - Probes `pred(image)` read-only on `self.items` and nested `from` **before** calling `Arc::make_mut`, so `Arc::make_mut(&mut self.items)` and `Arc::make_mut(from)` are **never triggered** unless an image actually matches! (This also keeps S1's `last_list` and A4's `from` hash cache intact across all 10 resolvers!)
- **Affected Workloads:** Every composition (especially pure UI/text/vector/canvas scenes with 0–few images, and any scene with active `ShaderTransition`/`ScreenTransition`), multiplied 16× under `blur16`.
- **Determinism & Safety Notes:** Read-only pre-check cannot change mutation order or results; `visit_mut` remains available for generic callers.

---

### S4. Shrink `DisplayItem` from 104 Bytes to 56 Bytes (46% Smaller)
- **Impact Tier:** **S**
- **Files & Lines:**
  - `display.rs:239-275` (`LinearGradient`/`RadialGradient`/`ConicGradient`/`Paint`), `366-378` (`TextItem`), `532-537` (`LayerFilter`), `621-646` (`DisplayItem`), `2256-2257` (size assertion)
- **Exact Mechanism (verified 64-bit struct sizes):**
  - `Paint` is **56–64 bytes** (align 8) because `LinearGradient` (56B), `RadialGradient` (56B), and `ConicGradient` (48B) are stored inline, even though `Paint::Solid(Rgba)` is 4 bytes and dominates >95% of fills.
  - Largest `DisplayItem` variants:
    - `FillRRect { rect(16), radii(20), paint(56..64) }` + tag → **104 bytes** (drives the whole enum!)
    - `FillPath { shape(32), paint(56..64) }` → **96 bytes**
    - `Text(TextItem)` → **80 bytes** (`TextLayout(16) + Arc(8) + Option<Arc>(8) + Point(8) + Size(8) + Option<TextOutline>(12) + 2*f32(8) + Option<Rgba>(5) + bool(1)`)
    - `FillRect { rect(16), paint(56..64) }` → **80 bytes**
    - `StrokeRRect { rect(16), radii(20), stroke(36) }` → **72 bytes**
    - `Concat(Matrix)` → **64 bytes**
    - `BoxShadow(Shadow)` → **60 bytes**
  - Meanwhile, >70% of items in a real `DisplayList` are `Save` (0B), `Restore` (0B), `Translate` (8B), `ClipRect` (16B), and solid `FillRect` (20B) — every one padded to **104 bytes** (spanning 2–3 cache lines), doubling memory bandwidth during `display_list()`, 10× resolver scans, `hash()`, `nsh-render`'s `bounds::layer`, prefix-cache `display_item_eq`, and Skia paint.
  - Additionally, `LayerFilter` (`display.rs:532`) is **84 bytes** because `ColorMatrix([f32; 20])` is unboxed, bloating even single-blur `Vec<LayerFilter>` allocations.
- **Concrete Fix:**
  - Box gradient payloads inside `Paint`: `Linear(Arc<LinearGradient>)`, `Radial(Arc<RadialGradient>)`, `Conic(Arc<ConicGradient>)` (using `Arc` also makes cloning gradients in `push_mask` / `TextFill` / retained caches O(1)). `size_of::<Paint>()` drops from 64B → **16 bytes** (`FillRect` → 32B, `FillRRect` → 52B).
  - Box the rarer/larger `DisplayItem` variants: `Text(Box<TextItem>)` (or `Arc<TextItem>`), `StrokeRRect(Box<StrokeRRectItem>)`, `BoxShadow(Box<Shadow>)`, `Concat(Box<Matrix>)` (pairs with A7 so pure translations emit unboxed `Translate`, not `Concat`!), and `FillPath(Box<FillPathItem>)`.
  - Largest remaining unboxed variant is `FillRRect { rect(16), radii(20), paint(16) }` + 1B tag → **`size_of::<DisplayItem>()` = 56 bytes** (down from 104B), with **zero heap allocations** for all high-frequency items (`Save`, `Restore`, `Translate`, `ClipRect`, `ClipRRect`, `SaveLayerAlpha`, solid `FillRect`, solid `FillRRect`).
  - Tighten `display.rs:2257` assertion to `<= 56`.
- **Affected Workloads:** All compositions (especially large UI/vector/particle/blur16 scenes).
- **Determinism & Safety Notes:** Pure memory-layout change; identical visual output and identical hash stream. Minor pattern-match mechanical updates in `nsh-render` and `supermotion` for boxed variants.

---

### S5. Switch `Scene::display_list()` from `animator.write()` to `animator.write_dirty()` + Clean Up Retained Animation Maps
- **Impact Tier:** **S**
- **Files & Lines:**
  - `tree.rs:76-77` (`animated`, `canvas_values`), `614-634` (`display_list`), `1171-1180` (`canvas_slots`, `anim`), `1558-1569` (`canvas_slot_values`), `1671-1677` (`values_are_default`)
- **Exact Mechanism (verified in `nsh-core-0.11.0/src/animation/animator.rs:504-552`):**
  - `nsh-core`'s own doc comment on `Animator::write` explicitly states: *"Prefer `Animator::write_dirty` on frame loops that retain previous view values and only need updates for views whose bindings changed."*
  - `Scene` already retains `self.animated`, `self.canvas_values`, and `node.shader.words`, yet `tree.rs:618` calls `animator.write(...)` on **every sub-frame**, which:
    1. Re-evaluates the animation graph for **every bound view in the entire scene** even if its animation finished or did not change.
    2. Inserts `values` into `self.animated` (168-byte `AnimValues` copy) even when `values_are_default(&values)` — leaking default entries permanently until node deletion so `self.anim(id)` (`tree.rs:1178`) repeatedly probes `self.animated` and scans all 16 `Option<f32>` transform slots on every paint.
    3. Re-allocates a fresh `Vec<CanvasValue>` via `canvas_slot_values` (`tree.rs:622, 1558`) for every bound canvas on every sub-frame.
    4. Allocates `shader_writes` + `canvas.to_vec()` (`tree.rs:625`) and forces `shader.write(&writes)` (`tree.rs:631`, allocating a new `Vec<u32>` + `Arc<[u32]>`) even when shader uniforms didn't change.
- **Concrete Fix:**
  - Replace `animator.write(...)` with `animator.write_dirty(...)`. (Verified in `nsh-core`'s `Animator::apply`: `Create`, `ViewStyle`, `Canvas`, `Shader`, `GpuView`, `AnimationBindings`, and `Graph` ticks all populate `dirty_views`, and unmounted targets stay in `dirty_views` until mounted.)
  - When `values_are_default(&values)`, execute `animated.remove(&id)` instead of `animated.insert(id, values)`. Then `self.anim(id)` no longer needs `.filter(|v| !values_are_default(v))` on every painted node — or better, store `animated: Option<Box<AnimValues>>` directly on `Node` to eliminate the per-node `self.animated` HashMap probe entirely.
  - Reuse existing `canvas_values` buffer / store `Arc<[CanvasValue]>` (see B4).
- **Affected Workloads:** Any scene using native `Animated` graphs, spring/timing animations, animated canvas slots, or animated shader uniforms — especially scenes with many mounted/finished animated views in `blur16`.
- **Determinism & Safety Notes:** Identical values at every timestamp. Verify `Scene::rekey` (`tree.rs:1135`): rekeyed dying nodes keep their moved `self.animated[new]`/`self.canvas_values[new]`, matching existing behavior since `Animator` only tracks original IDs.

---

## Tier A — High-Impact, Low-Risk Per-Frame / Per-Sub-Frame Wins

### A1. Eliminate Per-Box `Vec<Paint>` Heap Allocation in `paint_box()` (`background_paints`)
- **Impact Tier:** **A**
- **Files & Lines:** `tree.rs:1527-1531` (`paint_box`), `1599-1604` (`background_paints`)
- **Exact Mechanism:**
  - For **every single painted view with a solid `background_color`** (most views in every scene, 16×/frame in `blur16`), `paint_box` calls `background_paints(node, anim, rect, pr)` which `.collect()`s a 1-element `Vec<Paint>` on the heap (64–256B allocation), iterates it once to call `push_fill`, and immediately frees it.
  - A 500-view scene under `blur16` performs **8,000 wasted `malloc`/`free` pairs per frame** just to pass a 4-byte `Rgba`.
- **Concrete Fix:**
  - In `paint_box`, push the solid background directly (`if !color.is_transparent() { push_fill(items, rect, radii, Paint::solid(Rgba::from_color(color))); }`), then loop directly over `effects.background_images.iter().rev()` calling `gradient_paint` + `push_fill` with **zero `Vec` allocation**. Keep `background_paints` only for the rare `clip_to_text` (`TextFill`) path at `tree.rs:1352`.
- **Affected Workloads:** Every composition with solid-background views.
- **Determinism & Safety Notes:** 100% bit-identical output; zero risk.

---

### A2. Build `Vec<DisplayItem>` Directly Instead of `DisplayList::push` (`Arc::make_mut` Atomic Check on Every Push)
- **Impact Tier:** **A**
- **Files & Lines:** `display.rs:733-735` (`DisplayList::push`); `tree.rs:635-725, 1182-1597`
- **Exact Mechanism:**
  - `DisplayList::push` calls `Arc::make_mut(&mut self.items).push(item)`. Every single item emitted in `paint_node`/`paint_box`/`paint_children` (thousands per sub-frame!) executes atomic refcount uniqueness checks on a brand-new `Arc` that `Scene::display_list()` exclusively owns, and pulls `Arc::make_mut`'s cold `Vec::<DisplayItem>::clone` path into every call site, hurting inlining and icache.
- **Concrete Fix:**
  - Pass `&mut Vec<DisplayItem>` (or a stack `DisplayListBuilder { items: Vec<DisplayItem>, flags: u8 }`) through `paint_roots`, `paint_node`, `paint_box`, `paint_children`, `push_fill`, `push_clip`, `push_mask`, `record_screen`, and `record_children`, wrapping into `DisplayList::from_vec(...)` once at the end.
- **Affected Workloads:** Every composition, proportional to total `DisplayItem` count × motion-blur samples.
- **Determinism & Safety Notes:** 100% bit-identical output; zero risk.

---

### A3. Shrink `Node` from ~820 Bytes to ~96 Bytes + Hybrid Dense `NodeTable` Storage
- **Impact Tier:** **A**
- **Files & Lines:** `tree.rs:74` (`nodes: HashMap<u32, Node>`), `120-160` (`Node`, `TextRecord`, `ImageRecord`), `265-287` (`Node::default`)
- **Exact Mechanism (verified against `nsh-core-0.11.0/src/transition.rs` & `mount.rs`):**
  - `Node` currently embeds huge cold fields inline in every `FxHashMap<u32, Node>` slot:
    - `live: Option<Live>`: **~380–420 bytes** inline (`FrameTrack` + `StyleTrack` + `ColorTrack` + `Presence` + `KeyframeRun`, each with a ~48B `Timing`) — `None` for >99% of nodes!
    - `image: Option<ImageRecord>`: **~260+ bytes** inline (`ImageSource` ~96B + `ImageOptions` ~144B including `placeholder: Option<ImageSource>`, `headers: Vec<(String, String)>`, `fade_ms`, `current_color` — **none of which `nsh-scene` ever reads**!).
    - `text: Option<TextRecord>`: **~40 bytes** inline.
  - Total `size_of::<Node>()` is **~820 bytes (~13 cache lines per node)**! A 2,000-node `FxHashMap` table consumes ~3.4 MB (thrashing L1/L2 cache on every tree walk).
  - Furthermore, `nsh-core` allocates dense small `u32` IDs (`2..N`, with dying private IDs at `FIRST_PRIVATE_ID = 0x8000_0001`), yet every `paint_node` and `apply_item` does hash probing into `FxHashMap<u32, Node>`.
- **Concrete Fix:**
  1. Trim `ImageRecord` to only the ~64 bytes actually read (`uri: Arc<str>`, `size: Option<Size<Points>>`, `resize_mode`, `position`, `blur_radius`, `pixelated: bool`, `data`).
  2. Box `TextRecord` (`Option<Box<TextRecord>>`), `ImageRecord` (`Option<Box<ImageRecord>>`), and group rare fields (`live`, `shader`, `scroll`, `input`, `gpu`, `webgpu`) into `rare: Option<Box<NodeRare>>`. `Node` shrinks **~8.5×** from ~820B to **~96 bytes**, and `paint_node` skips checking `gpu`, `webgpu`, `live`, `shader`, `input`, and `scroll` in a **single `node.rare.is_none()` branch** for 95%+ of nodes!
  3. Replace `FxHashMap<u32, Node>` with `NodeTable { dense: Vec<Option<Node>>, sparse: FxHashMap<u32, Node>, len: usize }` (dense slots for `id < DENSE_CAP` e.g. `1 << 20`, spilling `>= FIRST_PRIVATE_ID` or huge test IDs to `sparse`). Lookups become a single bounds-checked array index in contiguous memory.
- **Affected Workloads:** All scenes with >100 nodes; massive L1/L2 cache win during `paint_node`, `apply`, and `tick`.
- **Determinism & Safety Notes:** Pure internal storage change; `Scene` traversal order comes from `roots` and `node.children`, never map iteration order. Note `tree.rs:3433` test `image_bytes_are_retained_once` inspects `record.source` internally — update that unit test if `ImageRecord` fields are trimmed.

---

### A4. Cache `DisplayList::hash()` in `OnceLock<[u8; 32]>` (Critical for `ShaderItem.from` Transitions)
- **Impact Tier:** **A**
- **Files & Lines:** `display.rs:648-758` (`DisplayList`), `1116-1121` (`hash_shader` calling `from.hash()`)
- **Exact Mechanism:**
  - `DisplayList::hash()` recomputes blake3 from scratch on every invocation.
  - During a `ShaderRole::Transition` or `ShaderRole::ScreenTransition`, `ShaderItem.from` holds an `Arc<DisplayList>` snapshot for the entire duration of the transition (e.g. 30 frames × 16 sub-frames = **480 sub-frames**). `hash_shader` calls `from.hash()` on **every single sub-frame**, re-hashing the entire frozen `from` tree (up to 4 nesting levels deep!) 480 times.
  - Also wastes work whenever a retained/cloned `DisplayList` (S1) is re-hashed.
- **Concrete Fix:**
  - Add `hash_cache: OnceLock<[u8; 32]>` to `DisplayList` (`OnceLock` is `Send + Sync + Clone`, preserving `display_list_is_send` and sharing cached hashes on `.clone()`).
  - Clear via `self.hash_cache.take()` in `&mut self` mutators (`push`, `items_mut`, `set_background`, `set_fonts`, `visit_mut`, `visit_top_and_nested_mut`, and `visit_images_if_mut` only when an image actually mutated).
  - In `hash(&self)`, return `*self.hash_cache.get_or_init(|| self.compute_hash())`.
- **Affected Workloads:** All shader transitions / screen transitions, nested transitions, and held/cached frames.
- **Determinism & Safety Notes:** 100% bit-identical; every mutating `&mut self` path clears the cache. Pairs directly with S3 so resolvers don't needlessly mutate/clone `from`.

---

### A5. Eliminate O(N) Full-Scene `self.nodes.iter()` Scans in `Scene::gpu_views()`, `webgpu_views()`, and `gpu_view()`
- **Impact Tier:** **A**
- **Files & Lines:**
  - `tree.rs:460-482` (`gpu_views`, `webgpu_views`), `502-516` (`gpu_view`), `982-984` (`attached`)
  - Verified hot caller: `crates/supermotion/src/render.rs:1188, 2830` (`gpu_views: true` by default!) → `crates/supermotion/src/gpu_views.rs:32` (`scene.gpu_views()` called on **every sub-frame**, even when `!paint`!)
- **Exact Mechanism:**
  - Because `gpu_views: true` is enabled by default for renders, stage, review, and MCP, `views.step` calls `scene.gpu_views()` on **every sub-frame of every composition** (16×/frame in `blur16`).
  - `Scene::gpu_views()` iterates **every node in `self.nodes`** even when there are **0 GPU views** in the composition! For every GPU view it also calls `self.attached(*id)` which re-probes `self.nodes.get(&id)` plus linear `self.roots.contains(&id)`.
  - `Scene::webgpu_views()` and `Scene::gpu_view()` (`tree.rs:503`) similarly scan the entire `self.nodes` map.
- **Concrete Fix:**
  - Maintain `gpu_ids: BTreeSet<u32>` and `webgpu_ids: FxHashSet<u32>` on `Scene` (updated in `MountItem::Create`, `delete`, `rekey`, `gpu_view`, and `component`).
  - When `gpu_ids.is_empty()` (99% of compositions), `gpu_views()` returns `Vec::new()` in **O(1)** (1 branch, 0 iteration). When non-empty, iterate only `gpu_ids` (already sorted if keyed or sort small vec), check `node.parent.is_some() || self.roots.contains(&id)` directly without re-looking up `node`. Same for `webgpu_views()` and `gpu_view()` duplicate-key scan.
- **Affected Workloads:** **Every single render** (especially large compositions with no GPU views under `blur16`).
- **Determinism & Safety Notes:** Identical sorted output; ensure `rekey` (`tree.rs:1135`) transfers `id → new` in `gpu_ids`/`webgpu_ids` and `Create` (recreate) + `delete` remove `id`.

---

### A6. Pack Fixed-Size Writes & Bulk-Slice POD Data in `HashWriter`
- **Impact Tier:** **A**
- **Files & Lines:** `display.rs:760-856` (`HashWriter`), `858-1069` (`hash_item`), `1090-1122` (`hash_shader`), `1495-1518` (`hash_filters`)
- **Exact Mechanism:**
  - `HashWriter` already stages writes into a 4 KiB stack buffer, **but** `update()` (`display.rs:773-784`) is called separately for every 1-byte tag and every 4-byte float/u32 with two bounds checks, a `copy_from_slice` bounds check, and an inline flush path on every call:
    - `FillRect` (solid): 7 `update()` calls for 22 bytes.
    - `BoxShadow`: 14 `update()` calls for 58 bytes.
    - `Concat(Matrix)`: 16 `h.f32()` calls in a loop for 64 bytes.
    - `StrokeRRect`: 18 `update()` calls for 70 bytes.
    - `LayerFilter::ColorMatrix([f32; 20])`: 20 `h.f32()` calls for 80 bytes.
    - `ShaderItem.words`: `words.len()` separate `h.u32()` calls.
- **Concrete Fix:**
  - Mark `#[cold] #[inline(never)] fn flush(&mut self)` and `#[inline(always)] fn reserve(&mut self, n: usize)` so the hot path is a single `staged + n > HASH_STAGE` check and LLVM eliminates bounds checks on consecutive writes.
  - Pack fixed-layout hot items (`Translate`: 9B, `ClipRect`: 17B, solid `FillRect`: 22B, non-continuous solid `FillRRect`: 38B, `BoxShadow`: 58B) into a single `reserve(N)` + contiguous write.
  - On `#[cfg(target_endian = "little")]` (macOS/Linux/Windows x86_64 & aarch64), bulk-write `Matrix([f32; 16])`, `ColorMatrix([f32; 20])`, and `ShaderItem.words(&[u32])` via `bytemuck::cast_slice` (`bytemuck = "1"` is already in workspace `Cargo.toml`) in a single `update()` call.
  - Increase `HASH_STAGE` from `4096` to `8192` so x86_64 AVX2 hits blake3's 8-chunk parallel SIMD lane width (4096 hits 4-chunk NEON on Apple Silicon, 8192 hits both).
- **Affected Workloads:** All compositions, especially scenes with many rects, shadows, transforms, color matrices, or large shader uniform buffers.
- **Determinism & Safety Notes:** **100% bit-identical blake3 digest** (exact same byte sequence; passes `the_staged_hash_is_the_digest_master_computed_byte_by_byte` at `display.rs:2242` with zero changes!). Note: `f32::to_bits().to_le_bytes()` matches in-memory IEEE-754 layout on little-endian targets (`bytemuck::cast_slice` preserves exact bit patterns including `-0.0`/NaN identical to `to_bits()`).

---

### A7. Fast-Path `local_matrix()`: Skip 132-Byte `Transform` Copy on Untransformed Nodes & Emit `Translate` Instead of `Concat(Matrix)` for Pure Translations
- **Impact Tier:** **A**
- **Files & Lines:** `tree.rs:1233, 1242-1249` (`paint_node`), `1679-1713` (`local_matrix`)
- **Exact Mechanism (verified in `nsh-core-0.11.0/src/transform.rs:94-174` & `nsh-render/src/painter.rs:831-846`):**
  1. `Transform` is **132 bytes** (`[TransformOp; 16]` + `u8`). On **every single painted node** (even the ~90% with `ops().is_empty()`!), `local_matrix` (`tree.rs:1686`) calls `node.style.transform.resolve_fractions(frame.size)`, copying 132 bytes onto the stack *before* checking identity!
  2. For pure-translation CSS transforms (`translateX`/`translateY`, the #1 most common React/TSX animation), `local_matrix` currently runs `Transform::matrix()` plus **two full 4×4 `f64` matrix multiplications** (`from_origin.mul(&matrix).mul(&to_origin)` = 128 muls + 96 adds, which cancel out identically for pure translations!), and then `paint_node` emits **`DisplayItem::Concat(Matrix)` (64 bytes, 65 bytes hashed, `matrix.affine()` + `SkMatrix` construction in Skia)** instead of **`DisplayItem::Translate { x, y }` (8 bytes, 9 bytes hashed, direct `canvas.translate` in Skia)**!
  3. Even when an animated `translateX` evaluates to `0.0` on a node with non-zero `frame.origin`, `local.0[12] != 0.0` causes `local.is_identity()` to be `false`, emitting `Concat(Matrix)` instead of `Translate`!
- **Concrete Fix:**
  - Change `local_matrix` to return `enum LocalTransform { None, Translate(f32, f32), Matrix(Matrix) }`:
    1. Immediately check `if node.style.transform.ops().is_empty() && extra.is_none()` → return `Translate(x, y)` or `None` (zero 132B copy, zero `anim.transform` scan!).
    2. If `extra.is_none()` and every op in `node.style.transform.ops()` is `TranslateX | TranslateY | TranslateXFraction | TranslateYFraction`: accumulate `(tx, ty)` directly in `f64` (applying `anim` overrides & `frame.size` fractions), add `frame.origin`, multiply by `pr`, and return `Translate` / `None` — **zero 4×4 matrix math, zero `Concat`, zero `Box<Matrix>` allocation under S4!**
    3. Otherwise, only call `resolve_fractions` when `node.style.transform.has_fractions()` is true.
    4. After computing the general matrix, if it is a pure 2D translation (`m[0]==1, m[5]==1, m[10]==1, m[15]==1`, all other non-tx/ty entries `== 0`), still emit `Translate` / `None`.
- **Affected Workloads:** All compositions (untransformed nodes skip 132B copy; animated translate scenes skip 4×4 matrix math, shrink `DisplayList`, speed up `hash()`, and hit `canvas.translate` in Skia).
- **Determinism & Safety Notes:** Verified in `nsh-render/src/painter.rs:831-846`: `Translate { x, y }` and `Concat(translation_matrix(x, y))` produce identical Skia canvas matrices. Existing `Concat` tests in `tree.rs:2314, 3195, 3222` all use `Rotate`/`RotateY`/`Perspective` (not pure translation) and stay unaffected.

---

### A8. Elide No-Op `Save`/`Restore` Pairs on Untransformed `(0, 0)` Unclipped Nodes (and Optional Empty-Subtree Rollback)
- **Impact Tier:** **A**
- **Files & Lines:** `tree.rs:1241-1250, 1417` (`paint_node`), `1450-1492` (`paint_children` for `Scroll`)
- **Exact Mechanism:**
  - `paint_node` unconditionally pushes `DisplayItem::Save` (`tree.rs:1241`) and `DisplayItem::Restore` (`tree.rs:1417`) even when a node is at `(0, 0)` with identity transform, no `clip_path`, and no unscoped clip (note: `SaveLayerAlpha`, `SaveLayerBlend`, `SaveLayerFilter`, `BackdropFilter`, `SaveLayerShader`, and scoped clips all push/pop their own `Restore`/`RestoreLayer`).
  - Flexbox container wrappers, `<Screen>` roots, stacked full-bleed layers, and centered overlays frequently sit at `(0, 0)` — currently emitting 2 useless items (208 bytes currently) per wrapper node plus Skia C++ `canvas.save()`/`restore()` calls.
  - Also, a transparent container whose children are all hidden (`opacity == 0` / `hidden: true`) or empty still emits `Save` + `SaveLayerAlpha`/`SaveLayerFilter` + `Restore` around zero draw commands (triggering empty GPU offscreen layers in Skia!).
- **Concrete Fix:**
  - Compute `let needs_save = !matches!(local_tx, LocalTransform::None) || has_clip_path || (clips && !scoped);` and only emit the outer `Save` / `Restore` when `needs_save`.
  - For empty-layer pruning (e.g. `SaveLayerAlpha` / `SaveLayerFilter` wrapping zero draws): record `let start = items.len()` and return `drew: bool` from `paint_node`; if `!drew` and no `BackdropFilter`/`ShaderBackdrop`/`SaveLayerShader` and no `ColorMatrix` with non-zero alpha offset (`matrix[19] != 0.0`), `items.truncate(start)`.
- **Affected Workloads:** Deep React/Flexbox UI trees, animated containers fading/hiding subtrees, `blur16`.
- **Determinism & Safety Notes:**
  - Outer `Save`/`Restore` elision when `needs_save == false` is **100% visually bit-identical** and passes every test in `tree.rs` (`a_view_paints_its_frame_in_device_pixels` has `(10, 20)` so `needs_save == true`; `a_display_list_is_sized_for_the_items_of_the_last_frame` drops from 7 to 5 items, still non-power-of-two!).
  - **Test caveats to preserve:**
    - `overflow_hidden_clips_rounded_children` (`tree.rs:2195`) asserts a `ClipRRect` is present on a parent whose single child has no fill — keep `ClipRRect` or update that test if doing empty-subtree rollback.
    - `a_sticky_cell_holds_at_the_start_and_is_pushed_out_at_the_end` (`tree.rs:3824, 3851`) asserts `Translate { x: 0.0, y: -0.0 }` exists in a scroll view at offset `0.0` — do not elide the `Scroll` `Save`/`Translate` at `offset == 0` unless updating that test.
    - **Do NOT** fold `SaveLayerAlpha` into single-rect `Rgba.a`: 8-bit `u8` rounding can differ by 1/255 from Skia's `f32` layer alpha, and 4 unit tests (`tree.rs:2307, 2562, 3651, 3698`) assert `SaveLayerAlpha` exists on single-fill views.

---

## Tier B — Significant Per-Workload & Mutation-Path Wins

### B1. Eliminate Redundant `Arc<[u32]>` / `Vec` Allocations & Dead Ticking in `shader.rs`
- **Impact Tier:** **B**
- **Files & Lines:** `shader.rs:32-65` (`set_layer`), `102-115` (`write`); `tree.rs:367-373` (`tick`), `845` (`MountItem::Shader`), `2096-2098` (`without_from`)
- **Exact Mechanism (verified `ShaderLayer.uniforms: Arc<[u32]>` in `nsh-core-0.11.0/src/shader.rs:1194`):**
  1. `ShaderNode::set_layer` (`shader.rs:38`) calls `next.uniforms.to_vec()` then `words.into()` (**2 heap allocs + full copy**) even though `next.uniforms` is **already an `Arc<[u32]>`** and `!same || next.slots.is_empty()` needs zero modification — and doesn't fast-path `Arc::ptr_eq(a, b)`!
  2. `ShaderNode::write` (`shader.rs:103-114`):
     - Calls `self.layer.clone()` (`Arc` inc + drop) unnecessarily instead of borrowing `self.layer.as_deref()`.
     - Unconditionally executes `self.words.to_vec()` + `words.into()` (**2 heap allocs**) even when `writes` only modifies `PROGRESS_WORD` or when `Arc::get_mut(&mut self.words)` could mutate in-place!
  3. `without_from(item)` (`tree.rs:2096`) calls `item.clone()` (atomically incrementing `item.from: Option<Arc<DisplayList>>`) and immediately drops the cloned `from` (atomic decrement).
  4. `MountItem::Shader { id, layer: None }` (`tree.rs:845`) **still inserts `*id` into `self.shader_ids`** and never removes cleared or idle paused shaders from `shader_ids`, so `Scene::tick()` visits them on every sub-frame forever.
- **Concrete Fix:**
  - In `set_layer`: fast-path `if matches!((&self.layer, &layer), (Some(a), Some(b)) if Arc::ptr_eq(a, b)) { return None; }`; when `!same || next.slots.is_empty()`, do `self.words = Arc::clone(&next.uniforms)` (zero allocs!).
  - In `write`: borrow `self.layer.as_deref()`; only touch `self.words` if any slot has `s.word != PROGRESS_WORD`; try `Arc::get_mut(&mut self.words)` first before allocating.
  - In `without_from`: construct `ShaderItem` directly with `from: None` instead of `..item.clone()`.
  - Remove `id` from `self.shader_ids` when `layer.is_none()` (or `layer.paused`) AND `queued.is_none() && transition.is_none()`.
- **Affected Workloads:** Shader-heavy compositions, animated shader uniforms/progress, backdrop-reading shaders.
- **Determinism & Safety Notes:** Identical uniform words, `time_s`, and `source_revision` reporting (`node.shader` itself stays alive when `revision != 0` so revision dedup is preserved).

---

### B2. Eliminate Full Image Buffer Copy & Accidental PNG Encode/Decode in `MountItem::Image`
- **Impact Tier:** **B**
- **Files & Lines:** `tree.rs:153-159` (`ImageRecord`), `823-832` (`MountItem::Image`); `display.rs:495-510` (`ImageItem`)
- **Exact Mechanism (verified in `nsh-core-0.11.0/src/image.rs:73-128`):**
  - `tree.rs:828` runs `let data = source.as_ref().and_then(|s| s.data.as_ref()).map(|d| Arc::from(d.bytes()));`.
  - `nsh_core::ImageData` is **already `Arc`-shared** (cloning is O(1) zero-copy). `Arc::from(d.bytes())` copies the **entire byte buffer** (potentially megabytes for inline PNG/JPEG/SVG data URIs) on every `MountItem::Image`.
  - Worse: if `ImageData` wraps raw RGBA pixels (`d.rgba()` is `Some`), calling `d.bytes()` **triggers on-the-fly PNG encoding** inside `nsh-core` (`OnceLock`), copies the encoded PNG, and then Skia has to PNG-decode it back to RGBA!
- **Concrete Fix:**
  - Store `Option<ImageBytes>` (wrapping `nsh_core::ImageData` or `Arc<[u8]>` with `Deref<Target = [u8]>`) so inline `ImageData` is retained with O(1) `Arc::clone` and zero byte copy.
  - When `d.rgba()` is `Some((w, h, _))`, route directly into `ImageItem.pixels` (referencing the `ImageData` buffer) instead of calling `d.bytes()` PNG encoding.
- **Affected Workloads:** Inline `data:` URI images, dynamically generated/canvas-exported images, SVG data URIs.
- **Determinism & Safety Notes:** Exact same bytes/pixels; `ImageData` retains bytes once (matching `image_bytes_are_retained_once` at `tree.rs:3421`).

---

### B3. Eliminate `Box<ViewStyle>` Heap Reallocation in `MountItem::ViewStyle` & Lazy Default Style on `Create`
- **Impact Tier:** **B**
- **Files & Lines:** `tree.rs:124` (`Node.style`), `272` (`Node::default`), `791-806` (`MountItem::ViewStyle`)
- **Exact Mechanism (verified in `nsh-core-0.11.0/src/transition.rs:530-551`):**
  - `tree.rs:793` does `let mut next = style.clone()` (allocating a new ~350–400B `Box<ViewStyle>` and freeing the old `Box` on line 805) on **every `MountItem::ViewStyle`** (16×/frame per React-animated view in `blur16`).
  - Verified in `nsh-core/src/transition.rs:537-550`: whenever `style.transition.is_none() && style.animation == node.style.animation` (>99% of updates), `transition::restyle` is guaranteed to return `None` without mutating `style`.
  - Also, `Node::default()` allocates `Box::default()` on every `Create`, even for unstyled wrapper/text/image nodes.
- **Concrete Fix:**
  - In `MountItem::ViewStyle`: fast-path `if style.transition.is_none() && style.animation == node.style.animation`: stop any live style track and call `node.style.clone_from(style)` in-place (0 allocs, 0 frees!).
  - Store `style: Option<Box<ViewStyle>>` on `Node` and return `&*DEFAULT_STYLE` (`LazyLock<ViewStyle>`) when `None` (0 `Box<ViewStyle>` allocs for unstyled views).
- **Affected Workloads:** All compositions animating styles from React/TSX (`useCurrentFrame()`) and scenes with large node counts.
- **Determinism & Safety Notes:** 100% identical state transitions.

---

### B4. Cache Per-Node Derived Assets: `ClipShape`, Gradient `resolve_stops` Single-Alloc, `InputRecord` `AttributedText`, `CanvasValue` `Arc<[CanvasValue]>`, and GPU/WebGPU Keys
- **Impact Tier:** **B**
- **Files & Lines:**
  - `display.rs:553-577` (`ClipShape::rounded`)
  - `tree.rs:1171-1176` (`canvas_slots`), `1305-1310` (GPU/WebGPU `format!`), `1583, 1593` (`push_fill`/`push_clip`), `1614-1650` (`clip_shape`/`inset_shape`), `1847-2050` (`gradient_paint`, `resolve_stops`, `input_text`)
- **Exact Mechanism:**
  1. **`ClipShape::rounded` (`display.rs:560`, `tree.rs:1583, 1593`):** For `continuous_corners: true` (iOS squircles), `ClipShape::rounded` is called **2–4× on the exact same node in the same frame** (background fill + each gradient + content clip + backdrop clip), each time growing a `Vec::new()` from capacity 0 (3–4 reallocations) and re-running cubic Bezier math. Same for `clip_shape()` on `effects.clip_path`.
  2. **`resolve_stops` (`tree.rs:1947-2001`):** Allocates **two `Vec`s** (`Vec<Option<f32>>` + `Vec<GradientStop>`) per gradient per sub-frame (even when view size & gradient didn't change).
  3. **`input_text` (`tree.rs:2003-2050`):** Re-clones `String`, allocates `Vec<TextSpan>`, and creates a fresh `Arc<AttributedText>` on every sub-frame (also defeating `Arc::ptr_eq` in `nsh-render`'s `text_item_eq`!).
  4. **`canvas_slots` (`tree.rs:1171-1176`):** Clones `Vec<CanvasValue>` on every sub-frame for every `<Canvas>`.
  5. **GPU/WebGPU picture keys (`tree.rs:1305-1310`):** `format!("{GPU_VIEW_PREFIX}{key}")` + `Arc::from(String)` performs 2 heap allocations per GPU/WebGPU view per sub-frame.
- **Concrete Fix:**
  - `ClipShape`: pre-size `Vec::with_capacity(20)`, store `segments: Arc<[ClipSegment]>` (or `Arc<ClipShape>`), compute once per node in `paint_node` (or cache on `Node` keyed by `(width, height)`).
  - `resolve_stops`: build `Vec<GradientStop>` directly in one allocation using `f32::NAN` sentinel for unspecified offsets, then interpolate gaps and monotonic-clamp in-place (eliminates `offsets` `Vec`); optionally cache resolved `Paint` on `Node` when `(width, height)` unchanged.
  - `InputRecord`: cache `(color, Arc<AttributedText>)`, invalidated on `Input`/`InputValue` mutations.
  - `CanvasItem.slots` & `Scene.canvas_values`: store `Arc<[CanvasValue]>` (plus static empty `Arc` when `count == 0`) → O(1) `Arc::clone` per sub-frame and `Arc::ptr_eq` fast-path in `nsh-render`.
  - `GpuNode` / `WebGpuCanvas`: pre-build `key: Arc<str>` once on `MountItem::GpuView` / `contextId` update, then `Arc::clone` per sub-frame.
- **Affected Workloads:** Rounded continuous-corner cards, gradient-heavy designs, `<Canvas>` views, `<Input>` views, GPU/WebGPU views, all under `blur16`.
- **Determinism & Safety Notes:** 100% bit-identical geometry, stops, keys, and hashes. (For `resolve_stops` `f32::NAN` sentinel, note CSS `ColorStop` positions are always finite, or check `position.is_some()` via `f32::NAN` safely because `offset.is_nan()` is distinct from any finite offset.)

---

### B5. Eliminate Wasted Lookups, Cycle Walks, Linear `roots.retain`, and Unused `created` HashSet in `Scene::apply` / `insert` / `delete`
- **Impact Tier:** **B**
- **Files & Lines:** `tree.rs:341-363` (`apply`, `pull_back_content`), `755` (`created.insert`), `765-767` (`Frame`), `986-1077` (`insert`, `detach`, `delete`)
- **Exact Mechanism:**
  1. `Scene::apply`: Every `MountItem::Create` inserts into `self.created: FxHashSet<u32>` (`tree.rs:755`), even when the batch contains no `MountItem::LayoutAnimation` (`self.created` is literally never read unless `self.layout.is_some()`!). Initial mount of 5,000 nodes hashes and grows a 5,000-entry `FxHashSet` for nothing.
  2. `MountItem::Frame` (`tree.rs:765-767`): Calls `self.is_navigated(*id)` (2 HashMap probes!) and `self.created.contains(id)` **before** checking `self.layout.and_then(|l| l.update)` (which is `None` 99.9% of the time).
  3. `MountItem::Insert` (`tree.rs:986-1033`):
     - Walks the entire ancestor chain (`while let Some(id) = cursor`) even when `child.children.is_empty()` (a childless node can never be an ancestor of `parent`!).
     - Calls `self.detach(child)` (`tree.rs:1000`) → for every newly created node (`parent == None`), runs `self.roots.retain(|c| *c != id)` (linear scan of `roots`!).
     - Checks `self.created.contains(&parent) || self.is_navigated(child)` before checking `self.layout.and_then(|l| l.create)`.
     - Performs 7+ `self.nodes` lookups instead of 2.
  4. `Scene::delete` (`tree.rs:1062-1077`): Calls `self.detach(child)` and probes `screens`, `scroll_ids`, `shader_ids`, `live_ids`, `animated`, `canvas_values` on every recursive descendant (whose parent was already removed!).
  5. `pull_back_content` (`tree.rs:353`): `std::mem::take(&mut self.content_changed)` frees the `Vec`'s backing buffer instead of split-borrowing + `content_changed.drain(..)`.
- **Concrete Fix:**
  - Check `let has_layout = batch.items.iter().any(|i| matches!(i, MountItem::LayoutAnimation(_)));` once per batch; skip `self.created` completely when `!has_layout`.
  - Guard `is_navigated` / `created.contains` behind `if let Some(transition) = self.layout.and_then(...)`.
  - In `insert`: skip ancestor cycle walk when `child_node.children.is_empty()`; skip `detach(child)` when `!child_node.placed` (newly created node is neither in `roots` nor any parent's `children`).
  - Split `delete(id)` (detaches root once) from `delete_subtree(id)` (no `detach`, and only removes from `scroll_ids`/`shader_ids`/`live_ids`/`gpu_ids`/`screens` when the node actually has those fields!).
- **Affected Workloads:** Initial mount of large trees, dynamic list/particle churn, frequent `Frame` updates.
- **Determinism & Safety Notes:** Mathematically identical invariants (cycle check is only bypassed when `child` has 0 children; `detach` is only bypassed when `!node.placed`, i.e. never inserted into `roots` or any parent).

---

### B6. Track Dirty/Moving Scroll Views to Make `Scene::tick()` Scroll Loop and `take_scroll_events()` O(1) When Idle
- **Impact Tier:** **B**
- **Files & Lines:** `tree.rs:88` (`scroll_ids`), `397-408` (`tick`), `426-428` (`is_animating`), `431-454` (`take_scroll_events`)
- **Exact Mechanism:**
  - `render.rs:2828` calls `report_scrolls` → `scene.take_scroll_events()` on **every sub-frame**, and `scene.tick()` also iterates `scroll_ids` on **every sub-frame**.
  - Both traverse the entire `BTreeSet<u32>` of all scroll views and probe `self.nodes` + build/compare `ScrollEvent`s even when zero scroll views are gliding or changed since the last sub-frame.
- **Concrete Fix:**
  - Maintain `moving_scroll_ids: FxHashSet<u32>` (only scrolls with `moving.is_some()`, pruned via `retain` when glide finishes) and `dirty_scroll_ids: BTreeSet<u32>` (populated on `Create(Scroll)`, `with_scroll`, `Frame` resize of a scroll node, `pull_back_content`, and `scroll.step() == true`, drained in `take_scroll_events()`).
  - `tick()`, `is_animating()`, and `take_scroll_events()` become **O(1)** when no scroll view is moving/dirty.
- **Affected Workloads:** Compositions with scroll views / lists, especially under `blur16`.
- **Determinism & Safety Notes:** `dirty_scroll_ids: BTreeSet<u32>` preserves exact ascending-ID event order.

---

### B7. Eliminate Intermediate `Vec<Filter>` Allocation & Constant ColorMatrix Math in `material.rs`
- **Impact Tier:** **B**
- **Files & Lines:** `material.rs:12-62` (`Material::of`, `glass`, `ios_tint`); `tree.rs:1211, 1256-1259`
- **Exact Mechanism:**
  - On every painted node with glass/macOS/Windows/iOS material, `Material::of` heap-allocates `Vec<Filter>`, then `tree.rs:1257` calls `layer_filters(&material.backdrop, pr)` which allocates a second `Vec<LayerFilter>`, recomputes `Filter::Saturate(const).color_matrix()` (20 floats), and immediately drops `material.backdrop`.
  - Also, `material.rs:37-42` checks `effects.backdrop_filters` and `effects.mask_images` *before* checking `ios_tint(style.backdrop_material)` (whose default `BackdropMaterial::UltraThin` immediately returns `None`).
- **Concrete Fix:**
  - Check `let tint = ios_tint(style.backdrop_material)?;` before inspecting `effects` vectors.
  - Replace `Material.backdrop: Vec<Filter>` with a zero-allocation inline representation (e.g. `enum BackdropSpec { Fixed { blur: f32, saturate: Option<f32> }, Ios }`) and emit directly into `Vec<LayerFilter>` with exact capacity and `const` precomputed saturation color matrices for `1.8`, `1.5`, and `1.15`.
- **Affected Workloads:** UI compositions using `glassEffect`, `macos_backdrop`, `windows_backdrop`, or `backdropMaterial` (and minor branch savings on every node with `effects: Some(...)`).
- **Determinism & Safety Notes:** Compute `const` saturation matrices with the exact same `f32` formula as `Filter::Saturate(s).color_matrix()` so output floats are bit-identical.

---

## Tier C — Focused Micro-Optimizations & Opportunistic Cleanups

### C1. Eliminate Duplicate `effective_borders` Copy, `Radii::fitted` on Zero Radii, and Repeated Node Lookups / Sticky Scans in `paint_children`
- **Impact Tier:** **C**
- **Files & Lines:**
  - `tree.rs:1215, 1540, 1571-1577` (`effective_borders` called twice per node, copying 40B `Borders` twice)
  - `tree.rs:1749-1760` (`resolved_radii`) & `display.rs:149-164` (`Radii::fitted` runs 4-side loop + 4 muls even when all radii are `0.0`)
  - `tree.rs:1420-1492` (`paint_children`: `Stack` looks up each child 2–3×; `Scroll` looks up each child twice and runs `scroll.sticky.iter().find(...)` on every child in both passes → O(children × sticky))
- **Concrete Fix:**
  - Compute `effective_borders` once in `paint_node` (or check visibility without copying when `anim.and_then(|a| a.border_color).is_none()`).
  - Fast-path `resolved_radii` when `border_radius == 0 && corner_radius == all None` → `Radii::default()`, and in `Radii::fitted` return `self` immediately when `factor == 1.0`.
  - Pass `&Node` directly from `paint_children` into `paint_node_ref` (eliminates duplicate lookups for `Stack`/`Scroll`); in `Scroll`, record sticky child indices during pass 0 so pass 1 only visits sticky cells instead of re-scanning all children.
- **Affected Workloads:** Large view trees, scroll lists with sticky headers.
- **Determinism & Safety Notes:** 100% bit-identical.

---

### C2. Minor `DisplayList::hash()` Cleanups: 1-Byte `BlendMode` Tag & Avoid Per-Frame `Any::downcast` on `TextLayout`
- **Impact Tier:** **C**
- **Files & Lines:** `display.rs:955-971` (`text.layout.downcast::<ParagraphLayout>()`), `1520-1528` (`hash_blend`)
- **Exact Mechanism:**
  - `hash_blend` hashes the variable-length CSS string `mode.name()` (length + bytes) instead of a 1-byte enum tag.
  - `hash_item` for `Text` runs runtime `TypeId` `Any::downcast::<ParagraphLayout>()` on every text item per sub-frame.
- **Concrete Fix:**
  - When bumping `HASH_VERSION` (with S2), map `BlendMode` to a 1-byte tag (falling back to string only on future unknown variants if `#[non_exhaustive]`).
  - Extract `wrap_width` / `raised_attachments` hash relevance once in `MountItem::Text` (or cache alongside `text_digest` in `TextRecord`).
- **Affected Workloads:** Blended layers and text-heavy scenes.
- **Determinism & Safety Notes:** Preserve full variant discrimination on `BlendMode`; bump `HASH_VERSION` alongside S2.

---

### C3. Conservative Viewport Culling for Clipped `Scroll` View Children
- **Impact Tier:** **C** (potentially **A** on long virtualized/unvirtualized scroll lists)
- **Files & Lines:** `tree.rs:1443-1492` (`paint_children` for `Scroll`)
- **Exact Mechanism:**
  - Every `Scroll` view clips to `(0, 0, viewport.width, viewport.height)` (`tree.rs:1239`), yet `paint_children` emits `DisplayItem`s for **every** child even if scrolled far outside the viewport.
- **Concrete Fix:**
  - Safely skip a non-sticky child whose scrolled frame is completely disjoint from `[0, viewport]` **only when provably self-contained**: `child.style.overflow_hidden`, `child.style.transform.ops().is_empty()`, no `anim`/`live` transform, no `box_shadow`, no `outline`, no `filters`, and no `Shader` with `overflow > 0`.
- **Affected Workloads:** Long scrolling feeds/lists/timelines with dozens–hundreds of clipped row cards.
- **Determinism & Safety Notes:** Only safe under the exact self-contained conditions above (otherwise a child's unclipped descendant, shadow, outline, or blur filter could bleed into the viewport). Because skipped offscreen items are omitted from `DisplayList`, note that `DisplayList::hash()` becomes slightly tighter (two frames identical inside the viewport won't spuriously differ due to invisible offscreen clipped cards), while remaining 100% deterministic.

---

## Recommended Implementation Order (Fastest ROI First)
1. **Quick, zero-hash-change wins (immediate, passes all existing golden hashes unchanged):**
   - **A5** (`gpu_ids`/`webgpu_ids` O(1) fast path), **A1** (kill `background_paints` `Vec` alloc), **A2** (`Vec<DisplayItem>` builder instead of `Arc::make_mut` per push), **S2 Phase 1** (thread-local `FontFamily` cache + `FontVariationSettings` default check), **A6** (`HashWriter` `reserve`/bulk-slice/8 KiB stage), **S5** (`animator.write_dirty`), **B1** (`shader.rs` zero-alloc `Arc::clone`), **B3** (`ViewStyle::clone_from`), **B5** (`apply`/`insert`/`delete` fast paths), **B6** (`moving/dirty_scroll_ids`), **B7** (`material.rs` zero-alloc), **C1**.
2. **Layout & zero-copy wins:**
   - **A3** (shrink `Node` ~820B → ~96B + hybrid dense `NodeTable`), **A7** (`local_matrix` pure-translate → `Translate`), **A8** (elide no-op `Save`/`Restore`), **S3** (`DisplayList` flags + lazy-CoW `visit_images_if_mut`), **A4** (`OnceLock` hash cache on `DisplayList`), **S4** (shrink `DisplayItem` 104B → 56B), **B2** (zero-copy `ImageData`), **B4** (cache `ClipShape`/`Input`/`CanvasValue`/GPU keys + single-alloc `resolve_stops`).
3. **Deepest serial-thread wins (with `HASH_VERSION` 11 → 12):**
   - **S2 Phase 2** (pre-hashed `AttributedText` & `cv::Drawing` 32-byte digests), **S1** (whole-scene clean cache + per-subtree retained `DisplayItem` & pre-serialized hash byte span caching).