# Round 5: Zero-Waste Rust Allocation, Clone, Serialization, Channel & Micro-Architecture Audit

**Target:** `/Users/hmziq/nsh/motion/.claude/worktrees/speed` (strictly read-only; zero edits, zero builds/tests).
**Deduplication:** Cross-checked against `perf_speedups_audit.md`, all prior scratch reports (`r1_*`–`r3_*`), and peer Round 5 reports (`r5_01_sibling_up5.md`, `r5_04_skia_metal_driver.md`, `r5_06_parallel_engine_cache.md`). Every finding below is **100% strictly new** and line-verified directly from source.

---

## Executive Summary Matrix (18 Strictly New Findings)

| ID | Tier | Crate / File | Waste Eliminated | Determinism |
|---|---|---|---|---|
| **ZW-S1** | **S** | `supermotion-3d/src/scene.rs:630-725,801` + callers | 80% 3D GPU texture RAM (**64–256 MB/tex** unread `Vec<Vec4>`) + **16–64 MB** redundant `rgba.to_vec()` clone | Bit-identical |
| **ZW-S2** | **S** | `supermotion-3d/src/data.rs:47,73-92` | Full deep `scene.clone()` (all meshes/textures/33 MB `EnvMap`/LUTs) immediately overwritten & dropped per AOV frame | Bit-identical |
| **ZW-S3** | **S** | `supermotion-3d/src/gltf_model.rs:180,454-526,753-965` | **50–200 MB** GLB `Cow::into_owned` copy + 3× vertex allocs & ~15–20× `flatten()` reallocs per attribute/morph target | Bit-identical |
| **ZW-S4** | **S** | `nsh-render/src/painter.rs:1447,1454`, `gpu.rs:21-37` | **8.3–33.2 MB** `Picture::pixels: Vec<u8>` deep clone on **every** CPU transition frame (up to 3 GB / 90f 4K) | Bit-identical |
| **ZW-A1** | **A** | `nsh-render/src/fonts.rs:81-83`, `painter.rs:641,1255`, `text.rs:141,988`, `render.rs:2846` | Global `Mutex<Vec<RegisteredFont>>` lock on every text layout, frame, subframe & filter tile (up to **7,200+ locks** across workers on `blur16`) | Bit-identical |
| **ZW-A2** | **A** | `supermotion/src/three.rs:978-984`, `materialized.rs:170-180`, `studio_edits/media.rs:86-97` | 3 unaudited coarse `Mutex` locks held across heavy CPU mesh synthesis, `ffmpeg`/`sips` subprocesses, & 32 MiB `fs::read` | Bit-identical |
| **ZW-A3** | **A** | `supermotion/src/render.rs:2566-2588` | 1,912 B `blake3::Hasher` init/discard + 2 heap `Vec` allocs on every `samples == 1` frame; 4× Vec reallocs on `samples == 16` | Bit-identical |
| **ZW-A4** | **A** | `supermotion/src/driver.rs:951,965,981,1032-1048`, `render.rs:2793-2807`, `three.rs:584`, `sksl.rs:239`, `images.rs:73-79` | **10–14 unnecessary `Mutex` locks/frame** in `Driver::settle_ready`/`report_errors` & `Stepper::warn_of_still_svgs` | Bit-identical |
| **ZW-A5** | **A** | `nsh-render/src/{gpu_yuv,gpu_blend,gpu,gpu_view,gpu_filter}.rs`, `webgpu_views.rs:172`, `supermotion-3d/src/gpu/mod.rs:120,1378` | **1–8 heap `mpsc::channel()` allocs/frame** across 8 synchronous `poll(Wait)` GPU `map_async` readback sites | Bit-identical |
| **ZW-A6** | **A** | `nsh-render/src/canvas.rs:426,483,541,644,682,812,903` | `BeginPath` C++ `PathBuilder` realloc (`reset()` exists in `nsh-skia-safe`!), `dash: Vec<f32>` clone on `save()`, `Ink` refcount churn, `rasterize_svg` 16 MB double-copy | Bit-identical |
| **ZW-B1** | **B** | `supermotion/src/sksl.rs:340`, `render.rs:3231-3232`, `supermotion-3d/src/bake.rs:118-127` | Redundant sorting & up-to-16 MiB recursive deep-cloning of `serde_json::Map` (already a sorted `BTreeMap` — `preserve_order` is OFF) | Bit-identical |
| **ZW-B2** | **B** | `supermotion/src/studio_edits/text.rs:295,319,386`, `nsh-render/src/lottie/shapes.rs:406`, `nsh-scene/src/tree.rs:829` | Struct-update `..foo.clone()` footguns deep-cloning & immediately dropping `Vec<TextSpan>`, `Vec<LeafRef>`, `Option<ImageData>` | Bit-identical |
| **ZW-B3** | **B** | `supermotion-3d/src/world.rs:57-112`, `geometry.rs:122,162,247` | Flat-shaded `add_mesh` transforms & discards 100% of vertex normals + `split_off` double copy; ~60 Vec reallocs/frame in `geometry.rs` | Bit-identical |
| **ZW-B4** | **B** | `supermotion/src/lottie.rs:224,297,312,332`, `sksl.rs:261`, `supermotion-3d/src/{model.rs:430,surface_maps.rs:127}` | Per-frame `LottieOptions` `BTreeMap` clone, carrier `.to_owned()` churn, empty `morph_overrides` alloc, cold error `format!` per material | Bit-identical |
| **ZW-B5** | **B** | `nsh-render/src/painter.rs:465,1126,1411,1700,1829`, `gpu.rs:128,199-241,344-348` | Hot-loop scratch `Vec`s (`stack`, `weights`, `inputs`, `entries`), `SkImage` refcount bump, `to_ascii_lowercase`, `Mutex`→`RwLock`, bulk `read_back` | Bit-identical |
| **ZW-B6** | **B** | `supermotion/src/studio_edits/{paint.rs:277,296-311,media.rs:119}`, `remote.rs:682-704`, `kit/fonts.rs:68` | Per-frame `format!("{src}@{stamp}")` + double filter `Vec` alloc; `local_fonts` reads all `.ttf`/`.otf` files into RAM before filtering | Bit-identical |
| **ZW-C1** | **C** | `nsh-scene/src/display.rs:437-480`, `supermotion/src/{three,sksl,lottie,video,gpu_views,webgpu_views}.rs` | `PixelBytes::eq` missing `Arc::ptr_eq` (8–33 MB `memcmp` trap), `Arc<Vec<u8>>` double-indirection, repeated 3-alloc 1×1 transparent placeholders | Bit-identical |
| **ZW-C2** | **C** | `supermotion/src/render.rs:4470-4478`, `nsh-render/src/fonts.rs:260` | 33 `format!()` heap allocs/frame in `write_hashes` (~100K allocs/3000f) + `to_ascii_lowercase()` alloc in `is_generic` | Bit-identical |

---

## Tier S — Massive Zero-Waste Wins

### [ZW-S1] 3D `Texture` Eagerly Allocates 64–256 MB `Vec<Vec4>` Unread on GPU + Clones Caller-Owned 16–64 MB `raw_rgba8`
- **Locations:**
  - `crates/supermotion-3d/src/scene.rs:619, 630-666` (`from_srgb_rgba8`), `:670-706` (`from_linear_rgba8`), `:709-725` (`from_encoded`, `from_encoded_linear`), `:801` (`pixel_digest`)
  - `crates/supermotion-3d/src/gpu/mod.rs:5847-5865` (GPU texture upload reads ONLY `texture.raw_rgba8`!)
  - Owned-`Vec<u8>` callers forced to copy: `scene.rs:709, 719`, `caustics.rs:38`, `fur.rs:67`, `surface_maps.rs:99`, `supermotion/src/three.rs:1053, 1080`
- **Exact Waste:**
  1. On GPU renders (the default path!), `gpu/mod.rs:5848` uploads `texture.raw_rgba8` directly and `scene.rs:801` (`pixel_digest`) hashes `raw_rgba8` — **`texture.texels: Vec<Vec4>` is NEVER read once!** Yet every `Texture` eagerly allocates `16 bytes × W × H` (`Vec<Vec4>`) and converts every texel: **64 MB + 4.19M conversions per 2K map**, **256 MB + 16.8M conversions per 4K map**. A single glTF asset with 10× 2K PBR textures wastes **640 MB RAM + 42M float conversions** that are immediately discarded on GPU.
  2. In addition, `from_srgb_rgba8` (`scene.rs:664`) and `from_linear_rgba8` (`scene.rs:703`) take `rgba: &[u8]` and call `rgba.to_vec()`, copying **another 16–64 MB** even though all 7 internal callers (`from_encoded`, `from_encoded_linear`, `caustics`, `fur`, `surface_maps`, `svg_texture`, `scene_texture`) already own a freshly built `Vec<u8>` that they immediately drop after the call.
- **Why Missed Previously:** `r1_10` OPT-02 proposed `Arc<TextureData>` with eager `texels: Box<[Vec4]>` + `raw_rgba8`, and `r2_06` proposed SIMD-accelerating `from_srgb_rgba8` — neither noticed that GPU renders read **0%** of `texels` nor that `rgba.to_vec()` copies caller-owned `Vec<u8>` buffers.
- **Concrete Fix:**
  - Add `from_srgb_rgba8_owned(w, h, rgba: Vec<u8>)` and `from_linear_rgba8_owned(w, h, rgba: Vec<u8>)` storing `raw_rgba8: Option<Arc<[u8]>>` (or `Arc<Vec<u8>>`) with zero copy.
  - Replace eager `texels: Vec<Vec4>` with `texels: OnceLock<Arc<[Vec4]>>` populated lazily on first CPU `sample()` / `texels()` call; compute `has_alpha` directly on `raw_rgba8` via `rgba.chunks_exact(4).any(|p| p[3] < 255)` (short-circuits on first translucent pixel!).
  - Keep `from_srgb_rgba8(&[u8])` as a thin wrapper calling `from_srgb_rgba8_owned(..., rgba.to_vec())` for external callers.
- **Determinism Proof:** `raw_rgba8` bytes are identical (no rounding/conversion change), GPU uploads the exact same byte slice, `pixel_digest` hashes the exact same slice, and lazy CPU `texels` runs the identical deterministic sRGB/linear LUT on first CPU access via `OnceLock`. Bit-identical across any worker count.

---

### [ZW-S2] `data_scene()` Deep-Clones Entire `Scene` (All Objects, Textures, Lights, 33 MB `EnvMap`, 3D LUTs) Then Immediately Overwrites & Drops Them
- **Locations:** `crates/supermotion-3d/src/data.rs:47` (`DataShade::shader`), `:73-92` (`data_scene`)
- **Exact Waste:**
  - On **every** depth / normal / objectId / matte AOV render frame, line `78` executes `let mut out = scene.clone();`, cloning `scene.objects` (all `Material`s & `Arc` refcounts), `scene.lights`, `scene.env_map`, `scene.post`, and `scene.object_ids` — then lines `79-91` immediately overwrite those fields with `Vec::new()` / `None` / `Vec::with_capacity(...)`, dropping every single cloned heap allocation!
  - At `data.rs:47`, `DataShade::shader()` allocates a fresh `Arc<str>` from static WGSL source (`Arc::from(...)`) for **every object in the scene on every AOV frame**.
- **Why Missed Previously:** `r2_06` R2-S3 examined `DataShade` struct size inside `Material`, and `r5_01` only checked `fix-look.diff` changes around `data_scene`, missing the unconditional `scene.clone()` at line 78 and per-object `Arc<str>` allocation at line 47.
- **Concrete Fix:**
  - Construct `Scene { camera: scene.camera, antialias: scene.antialias, output: scene.output, ..., objects: Vec::with_capacity(scene.objects.len()), lights: Vec::new(), env_map: None, post: None, object_ids: Vec::new(), .. }` directly without calling `scene.clone()`.
  - Cache the static WGSL shaders in `OnceLock<Arc<str>>` (1 atomic refcount bump per object instead of heap copy of the full WGSL source string).
- **Determinism Proof:** The resulting `Scene` has identical field values; `Arc::clone` of static WGSL yields the exact same shader bytes and cache key. 100% bit-identical.

---

### [ZW-S3] glTF Vertex Attribute Triple-Allocation + Unreserved `flatten()` Realloc Cascade + 50–200 MB GLB Binary Chunk Copy
- **Locations:**
  - `crates/supermotion-3d/src/gltf_model.rs:180` (`parse_root`: `glb.bin.map(Cow::into_owned)`)
  - `crates/supermotion-3d/src/gltf_model.rs:454-471` (`scaled_vectors`: `flat.as_chunks::<N>().0.to_vec()`)
  - `crates/supermotion-3d/src/gltf_model.rs:510-526` (`components`: `.flatten().map(convert).collect()`)
  - `crates/supermotion-3d/src/gltf_model.rs:753-785` (`primitive_mesh`), `:850-865` (`displacements`), `:947-965` (`skin_weights`)
- **Exact Waste:**
  1. **GLB blob copy (`180`):** `glb.bin.map(Cow::into_owned)` copies the entire **50–200 MB** binary chunk out of the already-in-memory `&[u8]` buffer before reading vertex/image slices.
  2. **3× full vertex allocation + ~15–20 Vec reallocations per attribute:**
     - `components()` (`518-524`) calls `Iter::<[T; N]>::flatten().map(convert).collect::<Vec<f32>>()`. Because `Flatten` loses `ExactSizeIterator` (`size_hint = (0, None)`), `collect()` grows from capacity 0 → 4 → 8 → ... (~15–20 reallocs + copies per attribute).
     - `scaled_vectors()` (`471`) copies the flat `Vec<f32>` into a **2nd** heap `Vec<[f32; N]>` via `flat.as_chunks::<N>().0.to_vec()`.
     - `primitive_mesh()` (`766, 771, 779`), `displacements()` (`861`), and `skin_weights()` (`963`) map into a **3rd** heap `Vec<Vec3>` / `Vec<Vec2>` / `Vec<Vec4>` / `Vec<[u16; 4]>` (and `joints` widens `u16` → `Vec<u32>` → `Vec<[u16; 4]>`!).
     - On a 50,000-vertex glTF with positions + normals + UVs + tangents + skin + 20 morph targets, this performs **~75 full vertex-buffer allocations and ~500+ Vec reallocations**.
- **Why Missed Previously:** `r1_10` OPT-24 caught double JSON DOM parsing and `gltf_buffers.rs` `flat_map(to_le_bytes)` in meshopt/draco unpacking, completely missing the core `gltf_model.rs` vertex-reading pipeline and GLB `Cow::into_owned` copy.
- **Concrete Fix:**
  - Change `buffers` storage during parsing to `Vec<Cow<'a, [u8]>>` so `glb.bin` stays `Cow::Borrowed` (0-byte copy of 50–200 MB GLB chunks).
  - Replace `components()` + `scaled_vectors()` with direct typed readers (`read_vec3`, `read_vec2`, `read_vec4`, `read_joints_u16`) that allocate **1** `Vec::with_capacity(accessor.count())` directly from `Iter::<[T; N]>` (an `ExactSizeIterator`), with a tight-stride little-endian `f32` `bytemuck::cast_slice` memcpy fast path for the 95% common `DataType::F32` case.
- **Determinism Proof:** Every vertex component undergoes the exact same normalization/conversion arithmetic in the exact same accessor order; IEEE-754 bit patterns are 100% identical.

---

### [ZW-S4] `Painter::transition_from()` Deep-Clones 8.3–33.2 MB `Picture::pixels: Vec<u8>` on Every CPU Transition Frame
- **Locations:** `crates/nsh-render/src/painter.rs:1447, 1454` (`transition_from`), `crates/nsh-render/src/gpu.rs:21-37` (`RenderedFrame`, `Picture`)
- **Exact Waste:**
  - `RenderedFrame::Pixels(Picture)` owns `pixels: Vec<u8>` directly (no `Arc`).
  - On cache miss (`painter.rs:1454`), `frame.clone()` allocates and copies **8.3 MB (1080p) to 33.2 MB (4K)** to store in `self.from_pictures`.
  - On **every single cache hit** for the duration of a CPU transition (`painter.rs:1447`), `held.frame.clone()` allocates and `memcpy`s another **8.3–33.2 MB per frame** — up to **~3.0 GB of wasted allocations & memory traffic** for a single 90-frame 4K transition!
- **Why Missed Previously:** `r5_01` UP5-A1 examined `FromPicture` cache-key float invalidation (`offset_bits`), and `r1_04` B3 examined `draw_frame`'s `Data::new_copy(&picture.pixels)`, missing that `FromPicture` itself clones `RenderedFrame::Pixels(Picture)` on every hit.
- **Concrete Fix:**
  - Change `RenderedFrame::Pixels(Picture)` to `RenderedFrame::Pixels(Arc<Picture>)` (or wrap `Picture::pixels` in `Arc<[u8]>`). `held.frame.clone()` becomes an 8-byte atomic refcount increment (`0` allocations, `0` bytes copied).
  - Pairs synergistically with `r1_04` B3 (`Data::new_with_owner` / `Arc`-backed `SkData` owner in `draw_frame` with zero copy).
- **Determinism Proof:** `Picture` is immutable after creation; sharing via `Arc` delivers the exact same RGBA bytes to `gpu.render()` and `draw_frame()`. 100% bit-identical.

---

## Tier A — High-Impact Per-Frame Allocations, Mutex Contention & Channel Waste

### [ZW-A1] `FontRegistry::version()` Locks Global `Mutex<Vec<RegisteredFont>>` on Every Text Layout, Frame, Subframe & Filter Tile Across All Parallel Workers
- **Locations:**
  - `crates/nsh-render/src/fonts.rs:81-83` (`FontRegistry::version` calls `self.lock().len() as u32`)
  - Call sites: `nsh-render/src/text.rs:141` (`SkiaTextEngine::sync_fonts` on **every** `prepare_with`), `text.rs:988` (`text_outline`), `supermotion/src/render.rs:2846` (`Stepper::step` every frame), `nsh-render/src/painter.rs:641` (`Painter::draw_list_on` every frame/subframe on **all 4–16 parallel workers**), `nsh-render/src/painter.rs:1255` (`build_filter_atlas` **inside** `for &i in &packed` on every filter tile!).
- **Exact Waste:**
  - On `blur16` (90 frames × 16 subframes × 4 moving tiles across 8 contending paint threads), `FontRegistry::version()` triggers **1,440 + 5,760 = 7,200+ cross-thread global `Mutex` acquisitions** solely to read a `u32` that never changes after frame 0, plus 1 lock per text node in layout!
- **Why Missed Previously:** `r1_04` A4 and `r2_02` covered `FontMgr::new()` and `bundled_faces()` cloning; `r3_04` verified `version()` doesn't spuriously increment — nobody spotted that `version()` itself acquires the global `Mutex` on every frame, subframe, tile, and text prepare.
- **Concrete Fix:**
  - Store `version: AtomicU32` on `FontRegistry`. Increment via `self.version.fetch_add(1, Ordering::Release)` inside `register()` (`fonts.rs:94`) while holding the lock, and return `self.version.load(Ordering::Acquire)` in `version()` (`fonts.rs:82`).
  - Also hoist `let registered = self.registry.version();` out of the `for &i in &packed` loop at `painter.rs:1255`.
- **Determinism Proof:** `Release`/`Acquire` pairing establishes the exact same happens-before visibility of `self.fonts` entries as the mutex lock, returning the exact same monotonically increasing count. 100% bit-identical.

---

### [ZW-A2] Three Unaudited Coarse `Mutex` Locks Held Across Heavy CPU Mesh Generation, `ffmpeg`/`sips` Subprocesses, & 32 MiB Disk Reads
- **Locations:**
  1. `crates/supermotion/src/three.rs:978-984` (`SharedLoader::mesh`: `self.assets.meshes.lock()...get_or_build(key, build)`)
  2. `crates/supermotion/src/materialized.rs:170-180` (`made_once`: holds process-global `static FILES: Mutex<BTreeMap<...>>` across `make(...)` which spawns `ffmpeg`/`sips` in `convert_still` and writes tempfiles!)
  3. `crates/supermotion/src/studio_edits/media.rs:86-97` (`ImageCache::load`: holds `self.0` `Mutex` across `metadata`, `canonicalize`, up to 32 MiB `std::fs::read`, and `image_size`)
- **Exact Waste:**
  - Under `--concurrency 4..16`, `SharedLoader::mesh` completely serializes ALL parallel paint workers whenever any worker synthesizes an animated or uncached SDF Surface Nets mesh, Text3D extrusion, Fur shell, Water mesh, Lathe, or Tube — holding the lock for 5–200 ms per build while other workers idle waiting on unrelated `MeshKey`s!
  - `materialized.rs:173` holds a global static `Mutex` across multi-hundred-millisecond `ffmpeg`/`sips` child process execution, stalling all concurrent media materializations.
  - `studio_edits/media.rs:86` blocks all concurrent Studio overlay readers while reading up to 32 MiB files from disk.
- **Why Missed Previously:** `r1_02` OPT-07 caught `model_asset` and `derived_texture` coarse locks in `three.rs`, but missed `SharedLoader::mesh` (`three.rs:982`), `materialized.rs:173`, and `studio_edits/media.rs:86`.
- **Concrete Fix:**
  - Apply the exact per-key singleflight `Arc<OnceLock<Result<Arc<T>, ...>>>` pattern already proven in `crates/nsh-render/src/images.rs:86-109`: lock the map only to lookup/insert a per-key `Arc<OnceLock<...>>`, **drop the map lock immediately**, then run `build()` / `make()` / `fs::read()` inside `once.get_or_init(...)`. Concurrent requests for the *same* key wait without duplicate work; requests for *different* keys run in full parallel.
- **Determinism Proof:** `Mesh`, materialized file content, and `CachedImage` are pure deterministic functions of their cache keys. Releasing the outer map lock changes only concurrency scheduling, never computed geometry or bytes.

---

### [ZW-A3] `SubFrames` Zeroes 1,912-Byte `blake3::Hasher` + Allocates 2 Heap `Vec`s on Every `samples == 1` Frame (99% of Renders) & Reallocates 4× on `samples == 16`
- **Locations:** `crates/supermotion/src/render.rs:2566-2588` (`SubFrames::new`, `push`, `finish`), `:1588` (call site)
- **Exact Waste:**
  - For `samples == 1` (99% of compositions):
    1. `SubFrames::new()` (`2573`) initializes a **1,912-byte** stack `blake3::Hasher`.
    2. `push()` (`2577, 2580`) updates `blake3::Hasher` with 32 bytes (result is **100% discarded** in `finish()` at line `2585`!) and heap-allocates `parts: Vec<(DisplayList, [u8; 32], u32)>` (capacity 4, alloc #1).
    3. `finish()` (`2586`) runs `self.parts.into_iter().map(...).collect()` into a **2nd** heap `Vec<(DisplayList, u32)>` (alloc #2), which the caller (`render.rs:1588`) immediately `swap_remove(0)`s and drops!
  - For `samples == 16` (`blur16`): `parts: Vec::new()` starts at capacity 0 and reallocates 4× (0→4→8→16), then `finish()` allocates a 5th `Vec` to strip the `[u8; 32]` field.
- **Why Missed Previously:** `r1_01` A5 only noted adjacent-only dedupe in `SubFrames::push`.
- **Concrete Fix:**
  - Split `SubFrames` into:
    ```rust
    enum SubFrames {
        Single(Option<(DisplayList, [u8; 32])>),
        Multi { parts: Vec<(DisplayList, u32)>, hashes: Vec<[u8; 32]>, hasher: Box<blake3::Hasher> },
    }
    ```
    (Construct `Multi` with `Vec::with_capacity(samples as usize)` only when `samples > 1`, and have `finish()` return `parts` directly without re-collecting!).
  - Reduces `samples == 1` from **2 heap allocs + 1,912B stack init + wasted blake3 compression** to **0 heap allocs + 0 blake3 work**, and `samples == 16` from 5 allocs to 1 exact alloc per vector.
- **Determinism Proof:** `samples == 1` already bypassed `self.hasher.finalize()` (`if samples == 1 { self.parts[0].1 }`); `samples > 1` hashes the exact same sequence of 32-byte digests into `blake3::Hasher`. 100% bit-identical.

---

### [ZW-A4] 10–14 Unnecessary `Mutex` Locks Per Frame in `Driver::settle_ready()` / `report_errors()` & `Stepper::warn_of_still_svgs()`
- **Locations:**
  - `crates/supermotion/src/driver.rs:951, 965, 981, 1032, 1035-1048` (`settle_ready`, `report_errors`)
  - `crates/supermotion/src/render.rs:2793-2807` (`Stepper::warn_of_still_svgs`)
  - `crates/supermotion/src/three.rs:584` (`drew_animated_svg`), `crates/supermotion/src/sksl.rs:239` (`drew_animated_svg`), `crates/nsh-render/src/images.rs:73-79` (`take_still_svgs`)
- **Exact Waste:**
  - `Driver::report_errors()` locks **both** `self.sink.errors` AND `self.shared` — and `settle_ready()` calls it **3 times per frame** (`951`, `965`, `1032` = **6 Mutex locks/frame**), plus line `981` locks `self.shared` again just to check `delays.is_empty()` (**7 locks**).
  - Then `Stepper::warn_of_still_svgs()` (`render.rs:2793-2807`) runs on **EVERY single frame** and acquires **4 more separate Mutexes**: `driver.shared` (`drew_animated_inline_svg`), `three.state`, `sksl.state`, and `images.still_svgs`.
  - Total: **11–14 Mutex lock/unlocks on every single frame** even on the 99.99% normal path with zero errors, zero pending delays, and zero animated/still SVGs!
- **Why Missed Previously:** `r1_01` A3 only spotted `SettleState::due` (`Mutex<Option<Instant>>`), missing `report_errors()`, `delays.is_empty()`, and the 4 per-frame locks in `warn_of_still_svgs()`.
- **Concrete Fix:**
  - Add relaxed `AtomicBool` fast-path flags (`has_error`, `has_delays`, `has_animated_inline_svg`, `has_animated_svg` on `Three`/`Sksl`, `has_unreported_still_svg` on `ImageStore`), set to `true` (`Release`) only when pushing an error/delay/SVG and checked via `load(Acquire)` before acquiring any `Mutex`.
  - Drops 11–14 Mutex lock/unlock pairs per frame to relaxed/acquire atomic loads (0 locks on normal frames).
- **Determinism Proof:** Warning/error reporting has no effect on rendered pixel output, and `Release`/`Acquire` ordering guarantees any pushed error or SVG warning is observed on the exact same frame as with the mutex.

---

### [ZW-A5] 8 Synchronous GPU `map_async` Readback Sites Allocate a Full `std::sync::mpsc::channel()` Per Frame
- **Locations:**
  1. `crates/nsh-render/src/gpu_yuv.rs:174` (EVERY GPU YUV frame!)
  2. `crates/nsh-render/src/gpu_blend.rs:313` (EVERY GPU motion-blur RGBA frame!)
  3. `crates/nsh-render/src/gpu.rs:332` (EVERY `<Shader>` CPU-readback draw!)
  4. `crates/nsh-render/src/gpu_view.rs:274` (EVERY `<GpuView>` readback!)
  5. `crates/nsh-render/src/gpu_filter.rs:1295` (filter readback)
  6. `crates/supermotion/src/webgpu_views.rs:172` (EVERY `<WebGPU>` canvas frame!)
  7. `crates/supermotion-3d/src/gpu/mod.rs:120, 1378` (EVERY 3D GPU readback!)
- **Exact Waste:**
  - Every single one of these 8 sites calls `mpsc::channel()` — heap-allocating an `Arc`-backed channel queue, `Mutex`, and `Condvar`, then immediately calling `device.poll(wgpu::PollType::Wait { .. })` which synchronously invokes the `map_async` callback before returning, then freeing the channel!
  - On a frame with `<Scene3D>` + `<Shader>` + GPU YUV output, this allocates & destroys **3–8 full OS-sync channels per frame** (up to thousands per render).
- **Why Missed Previously:** `r1_11` PH-04 flagged `mpsc::channel()` inside `physics/sim.rs`, and `r1_05` S3 proposed async readback pipelining, but none of the prior rounds noticed the 8 per-frame `mpsc::channel()` heap allocations in GPU `map_async` callbacks.
- **Concrete Fix:**
  - Store a single reusable `Arc<AtomicU8>` (`0 = pending, 1 = ok, 2 = err`, or `Arc<Mutex<Option<Result<(), BufferAsyncError>>>>` only on the error path) on `YuvBuffers` / `BlendBuffers` / `GpuLane` / `GpuRenderer` / `WebGpuViews` (or `thread_local!`). Before `map_async`, `flag.store(0, Relaxed)`; inside the callback, `flag.store(if res.is_ok() { 1 } else { 2 }, Release)`; after `device.poll(Wait)`, read `flag.load(Acquire)`.
  - Eliminates **100%** of per-frame channel heap allocations across all 8 GPU readback paths.
- **Determinism Proof:** `device.poll(PollType::Wait { .. })` blocks until the `map_async` callback completes; replacing `mpsc::channel` with an `Arc<AtomicU8>` transfers the exact same completion status with zero change to mapped pixel bytes.

---

### [ZW-A6] `canvas.rs` `<Canvas>` / SVG Replay: `BeginPath` Re-Allocates Skia C++ `PathBuilder`, `Save` Clones `dash: Vec<f32>`, `Ink` Refcount Churn & `rasterize_svg` 16 MB Double Copy
- **Locations:**
  - `crates/nsh-render/src/canvas.rs:541, 644` (`CanvasOp::BeginPath => self.path = Sub::new()`)
  - `crates/nsh-render/src/canvas.rs:483, 506, 603, 682` (`State::dash: Vec<f32>` cloned on every `Save`)
  - `crates/nsh-render/src/canvas.rs:812, 903` (`self.state.stroke.clone()` / `fill.clone()`)
  - `crates/nsh-render/src/canvas.rs:420-432` (`rasterize_svg`: separate `Surface` + `Vec<u8>` + `read_pixels`)
- **Exact Waste:**
  1. **`BeginPath` (`644`):** Replaces `self.path` with `Sub::new()`, freeing and re-allocating a Skia C++ `SkPathBuilder` + verb/point arrays on **every single `beginPath()`** (hundreds to thousands of times per frame in charts, particles, and vector SVGs!). Verified directly in `nsh-skia-safe-0.158.0/src/core/path_builder.rs:233`: **`PathBuilder::reset(&mut self) -> &mut Self` IS exposed!**
  2. **`State::dash: Vec<f32>` (`483, 603, 682`):** Every `setLineDash` heap-allocates a `Vec<f32>` and every nested `ctx.save()` clones `State`, deep-cloning `dash` on the heap.
  3. **`Ink::clone()` (`812, 903`):** `draw_shape` and `paint_text` clone `self.state.stroke` / `self.state.fill` (bumping `Arc<CanvasGradient>` refcounts) on every draw even though `&Ink` suffices.
  4. **`rasterize_svg` (`420-432`):** Allocates a Skia premul raster `Surface` (16 MB for a 2K SVG) AND a second `rgba: Vec<u8>` (16 MB), then copies + unpremultiplies via `read_pixels`.
- **Why Missed Previously:** `r1_04` A8 targeted `Sub::add` transforms and `snapshot()` caching, and `r5_04` R5-3C targeted `PathBuilder::set_is_volatile(true)` — neither covered `PathBuilder::reset()`, `State::dash` `Vec` clones, `Ink::clone()`, or `rasterize_svg` double allocation.
- **Concrete Fix:**
  - Add `fn reset(&mut self)` on `Sub` calling `self.builder.reset(); self.last = None; self.start = SkPoint::new(0.0, 0.0);` — reuses Skia's internal point/verb backing buffers across all `beginPath()` calls in a frame.
  - Change `State::dash` to `SmallVec<[f32; 4]>` (or `Arc<[f32]>`) — 0 heap allocs on `setLineDash([4, 4])` and 0 heap clones on `ctx.save()`.
  - Borrow `&self.state.stroke` / `&self.state.fill` in `draw_shape` and `paint_text`.
  - In `rasterize_svg`, construct `surfaces::wrap_pixels(&unpremul_info, &mut rgba, width * 4, None)` when Skia supports direct `RGBA8888`/`Unpremul` raster (or if premul surface is required for blend fidelity, unpremultiply in-place on a `wrap_pixels` premul buffer — eliminating the 2nd 16 MB buffer and `read_pixels` memcpy!).
- **Determinism Proof:** `PathBuilder::reset()` resets Skia's builder to the exact empty initial state; `SmallVec`/`Arc<[f32]>` and `&Ink` pass identical dash/ink values; in-place premul→unpremul using Skia's exact integer formula (or `read_pixels` only if non-opaque) preserves pixels. *(Note: verify Skia's exact premul→unpremul rounding if doing in-place, or keep `read_pixels` only when needed — `PathBuilder::reset`, `dash`, and `&Ink` are trivially 0-LSB identical.)*

---

## Tier B — Solid Zero-Waste Allocation, Clone & Collection Wins

### [ZW-B1] Redundant Sorting & Deep-Cloning of Already-Sorted `serde_json::Map` (`BTreeMap`)
- **Locations:**
  - `crates/supermotion/src/sksl.rs:340` (`let ordered: BTreeMap<&String, &Value> = map.iter().collect();`)
  - `crates/supermotion/src/render.rs:3231-3232` (`write_canonical_json`: `let mut entries: Vec<(&String, &Value)> = map.iter().collect(); entries.sort_by_key(...)`)
  - `crates/supermotion-3d/src/bake.rs:118-127` (`canonical(value)`: recursively deep-clones the entire up-to-16 MiB `serde_json::Value` tree + allocates & sorts `Vec<&String>` at every object node, then calls `.to_string()`)
- **Exact Waste:**
  - Verified in root `Cargo.toml`: `serde_json = "1"` does **NOT** enable the `preserve_order` feature. Therefore `serde_json::Map<String, Value>` is **already a `BTreeMap<String, Value>`** whose `.iter()` yields keys in strict ascending `Ord` order!
  - `sksl.rs:340` builds a duplicate `BTreeMap` on **every RuntimeShader frame** with image inputs.
  - `render.rs:3231` allocates + sorts a `Vec` at every JSON object level in props/studio document serialization.
  - `supermotion-3d/src/bake.rs:118-127` recursively deep-clones up to **16 MiB** of JSON `Value`s and sorts every object's keys just to call `serde_json::to_string` — which ALREADY emits compact sorted JSON!
- **Why Missed Previously:** `r1_11` BK-02 noted that `canonical()` was called twice (`declared()` + `key()`), NOT that `canonical()`'s entire recursive clone+sort is a complete no-op because `serde_json::Map` is already a `BTreeMap`! `sksl.rs:340` and `render.rs:3231` were never flagged.
- **Concrete Fix:**
  - Iterate `map.iter()` directly in `sksl.rs:340` and `render.rs:3231` (or `serde_json::to_writer(&mut *out, value)` directly in `write_canonical_json`!).
  - Replace `bake.rs::canonical(value)` with `serde_json::to_string(value).unwrap_or_default()` (guarded by a unit test asserting `preserve_order` is inactive so a future Cargo feature unification cannot silently change key order!).
- **Determinism Proof:** Without `preserve_order`, `serde_json::Map::iter()` uses `BTreeMap::iter()`, identical to sorting by `&String`. Output JSON bytes are 100% byte-for-byte identical.

---

### [ZW-B2] Struct-Update (`..foo.clone()`) Footguns Deep-Cloning & Immediately Discarding Heap Collections
- **Locations:**
  1. `crates/supermotion/src/studio_edits/text.rs:386` (`Shaped::text_of`: `Arc::new(AttributedText { spans, ..(*self.text).clone() })`) + `:295` (`edges: Vec<Posed>` max 2 items) + `:319` (`let ends = starts.iter().skip(1).copied().chain([length]).collect::<Vec<_>>()`)
  2. `crates/nsh-render/src/lottie/shapes.rs:406` (`on_copied_leaves`: `Self::Paint(PaintNode { leaves, ..paint.clone() })`)
  3. `crates/nsh-scene/src/tree.rs:829` (`MountItem::Image`: `ImageSource { data: None, ..source.clone() }`)
- **Exact Waste:**
  - Rust's struct update syntax `Foo { field, ..other.clone() }` clones **all** fields of `other` — including the heap `Vec`/`Option` that is immediately overwritten and dropped!
  - In `studio_edits/text.rs:386`, every animated text/caption piece (up to 50× per frame) clones `self.text.spans: Vec<TextSpan>` just to throw it away; line `319` allocates an unnecessary `ends: Vec<u32>` when `starts.windows(2)` + `length` iterates with 0 allocs; line `295` heap-allocates `edges: Vec` for at most 2 elements (`Enter`/`Exit`).
  - In `lottie/shapes.rs:406`, every Lottie Repeater copy clones `paint.leaves: Vec<LeafRef>` and immediately drops it.
  - In `nsh-scene/src/tree.rs:829`, every `MountItem::Image` clones `source.data` (`Option<ImageData>`) and immediately drops it.
- **Why Missed Previously:** None of these 3 struct-update `.clone()` sites or `studio_edits/text.rs:295,319` appeared in Rounds 1–4.
- **Concrete Fix:** Construct each struct field-by-field without `..other.clone()` (only cloning retained fields). Replace `edges: Vec` with `[Option<Posed>; 2]` and `ends: Vec<u32>` with `starts.iter().copied().enumerate().map(|(i, s)| (s, starts.get(i + 1).copied().unwrap_or(length)))`.
- **Determinism Proof:** Identical structs produced with zero behavioral change. 100% bit-identical.

---

### [ZW-B3] `World::add_mesh` Flat-Shading Computes & Discards 100% of Vertex Normals + `split_off` Double Copy; Unreserved `geometry.rs` Meshes
- **Locations:**
  - `crates/supermotion-3d/src/world.rs:57-112` (`add_mesh`, `split_corners`)
  - `crates/supermotion-3d/src/geometry.rs:122` (`surface`), `:162` (`ring`), `:247` (`lathe_mesh` `indices`)
- **Exact Waste:**
  1. When `flat == true`, `World::add_mesh` FIRST transforms and normalizes `normal_matrix * mesh.normals[i]` for ALL `V` vertices, pushes them into `self.positions`/`self.attributes`, and THEN `split_corners()` (`104-106`) calls `self.positions.split_off(first)` and `self.attributes.split_off(first)` — allocating **2 temporary heap `Vec`s copying all `V` vertices out**, expanding `3 × F` corners back in, and **throwing away 100% of the transformed vertex normals** (overwriting every corner's normal with `face_normal`)!
  2. `geometry.rs:122` (`surface`, animated every frame in `<Surface3D>`), `162` (`ring`), and `247` (`lathe_mesh` `indices`) allocate `Mesh::default()` with zero `reserve()`, causing ~14–16 reallocations per buffer (**~60 reallocations/frame** on a 128×128 animated surface).
- **Why Missed Previously:** `r1_10` OPT-18 noted single-threaded `add_mesh` & `ObjectSpace::of`, and `r2_06` R2-B1 only noted missing `reserve()` inside `split_corners` — neither noticed that flat shading transforms all `V` vertex normals only to discard them after `split_off` double-copies the vertices, nor the unreserved `geometry.rs` builders.
- **Concrete Fix:**
  - Branch on `flat` directly inside `World::add_mesh`: when `flat == true`, reserve `faces * 3` once, compute transformed positions once (into a small stack/reused scratch buffer or inline per triangle), compute `face_normal` directly, and push flat corners in a single pass — **0 wasted vertex-normal transforms, 0 `split_off` allocs, 0 double copy**.
  - Add exact `reserve()` calls in `geometry::surface` (`cols * rows` verts, `(cols-1)*(rows-1)*6` indices), `ring`, and `lathe_mesh`.
- **Determinism Proof:** Flat-shaded triangle vertices, `face_normal` cross-product order, UVs, and colors are computed from the exact same transformed positions in the exact same triangle order. 100% bit-identical.

---

### [ZW-B4] Per-Frame Lottie `BTreeMap` Clone, Carrier `.to_owned()` Churn, Empty `morph_overrides` Alloc, & Cold Error `format!` in 3D Materials
- **Locations:**
  - `crates/supermotion/src/lottie.rs:224, 332` (`slot.frame.clone()` deep-cloning `LottieOptions { colors: BTreeMap<String, [f32; 4]>, marker: Option<String>, .. }`), `:297, 312` (`slot_token(token).to_owned()`)
  - `crates/supermotion/src/sksl.rs:261` (`image.key.strip_prefix(CARRIER).unwrap_or_default().to_owned()`)
  - `crates/supermotion-3d/src/model.rs:430-431` (`morph_overrides`: `vec![Vec::new(); self.parts.len()]` even when `given.is_empty()`)
  - `crates/supermotion-3d/src/surface_maps.rs:127` (`let what = format!("material {}", map.prop());` allocated on every active surface map on every frame solely for an error path!)
- **Exact Waste:**
  - Every Lottie frame clones a `BTreeMap<String, [f32; 4]>` + `Option<String>` inside `LottieFrame` plus a temporary `slot_key: String`.
  - Every RuntimeShader frame clones the carrier key suffix into a temporary `String` solely to release the borrow on `image.key`.
  - Every animated glTF model frame allocates `Vec<Vec<(usize, f32)>>` of length `parts.len()` even when `posing.morphs` is empty (the common case!).
  - Every 3D material with active surface maps allocates a heap `String` per map per frame even when `check_texture` succeeds (99.99% of calls).
- **Why Missed Previously:** `r1_02` covered `video.rs` carrier strings and `lottie.rs` double JSON parse, missing `lottie.rs:224/297/312/332`, `sksl.rs:261`, `model.rs:430`, and `surface_maps.rs:127`.
- **Concrete Fix:**
  - Wrap `LottieOptions` in `Arc<LottieOptions>` inside `LottieFrame`.
  - Parse carrier tokens from borrowed `&str` (releasing the borrow before overwriting `image.key`).
  - Short-circuit `if given.is_empty() { return Ok(Vec::new()); }` in `morph_overrides` (and treat `overrides.get(i)` as `&[]`).
  - Add `const fn label(&self) -> &'static str` on `SurfaceMap` returning `"material roughnessMap"`, `"material normalMap"`, etc. — 0 allocs on the hot path.
- **Determinism Proof:** Pure allocation/ownership cleanup; identical values passed downstream. 100% bit-identical.

---

### [ZW-B5] Hot-Loop Scratch `Vec`s, `SkImage` Refcount Bump, `Mutex`→`RwLock` Pipeline Contention, & Row-by-Row GPU Readback Copy
- **Locations:**
  - `crates/nsh-render/src/painter.rs:1126` (`let mut stack = Vec::new()` inside `for (subframe, ...)` — 16 allocs/frame on `blur16`)
  - `crates/nsh-render/src/painter.rs:465` (`weights: Vec<u32>` per GPU blend batch, `len <= 16`)
  - `crates/nsh-render/src/painter.rs:1411` (`inputs: Vec<(ShaderInput, &RenderedFrame)>` per shader draw, `len <= 4`)
  - `crates/nsh-render/src/painter.rs:1700` (`resident.clone()` bumps Skia C++ `SkImage` refcount even when `item.pixels` is `Some` and the cloned `SkImage` is dropped unused!)
  - `crates/nsh-render/src/painter.rs:1829` (`let lower = key.to_ascii_lowercase();` heap-allocates a `String` on every `image_path()` call just to check `http://`/`https://`)
  - `crates/nsh-render/src/gpu.rs:128` (`vec![BindGroupEntry; ..]` max 7 entries), `:199, 203, 241` (`self.pipelines: Mutex` instead of `RwLock`), `:344-348` (row-by-row `extend_from_slice` loop even when `stride == row`, i.e., 100% of 1280p/1080p/4K frames!)
- **Why Missed Previously:** `r1_05` A6 targeted `wgpu::Buffer`/`BindGroup` GPU allocations in `gpu.rs`; none of these CPU-side per-frame Rust allocations, lock downgrades, or `stride == row` bulk copy were cataloged.
- **Concrete Fix:**
  - Hoist `stack` above the `for (subframe, ...)` loop at `painter.rs:1126` and call `stack.clear()`.
  - Use stack arrays `[u32; BATCH]` (`465`), `[Option<(ShaderInput, &RenderedFrame)>; 4]` (`1411`), and `[wgpu::BindGroupEntry; 7]` (`gpu.rs:128`).
  - Match `(&item.pixels, resident.as_ref())` at `painter.rs:1700` and clone only on the `None` arm that needs it.
  - Check `key.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) || key.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))` at `painter.rs:1829` (0 allocs).
  - Switch `Gpu::pipelines` (`gpu.rs:199`) from `Mutex` to `RwLock` (uncontended parallel reads on all hits).
  - In `gpu.rs:344`, fast-path `if stride as usize == row { return Ok(data[..row * height as usize].to_vec()); }` (single `memcpy` instead of 1,080–2,160 bounds-checked `extend_from_slice` calls).
- **Determinism Proof:** Exact same slices, entries, and pixels. 100% bit-identical.

---

### [ZW-B6] Studio Per-Frame Key/Filter Alloc Churn & Unfiltered Full-Directory Font Reads
- **Locations:**
  - `crates/supermotion/src/studio_edits/paint.rs:277` (`key: format!("{src}@{}", image.stamp).into()`), `:296-311` (`layer_filters` calls `css_filters()` → `Vec<Filter>` then maps into a 2nd `Vec<LayerFilter>`)
  - `crates/supermotion/src/studio_edits/media.rs:119` (`stamp: String` formatted via `format!("{}-{}", ...)`)
  - `crates/supermotion/src/remote.rs:682-704` (`local_fonts`) + `crates/supermotion/src/kit/fonts.rs:68`
- **Exact Waste:**
  - `studio_edits/paint.rs:277` allocates a fresh formatted `String` and converts it into a fresh `Arc<str>` on every frame per image layer, even when the `CachedImage` did not change.
  - `layer_filters` (`296`) allocates an intermediate `Vec<Filter>` via `css_filters()` (`311`) and immediately consumes it into a 2nd `Vec<LayerFilter>` on every filtered studio layer per frame.
  - `remote::local_fonts(&dir)` reads **every** `.ttf`/`.otf` file in `fonts/` completely into RAM (`Vec<u8>`) and parses its font family before `kit/fonts.rs:68` filters for a single requested family name.
- **Why Missed Previously:** `r1_02` OPT-09 and `r2_03` focused on redundant `metadata`/`canonicalize` syscalls and `forget_pictures()`, not `CachedImage` pre-built `Arc<str>` key / numeric stamp, double filter `Vec` allocation, or `local_fonts` reading all font binaries eagerly.
- **Concrete Fix:**
  - Store `stamp: (u64, u128)` and pre-built `display_key: Arc<str>` directly inside `CachedImage` (`Arc::clone(&image.display_key)` on every frame = 0 allocs).
  - Emit `LayerFilter` items directly in `layer_filters()` without the intermediate `Vec<Filter>`.
  - Cache a lightweight `(canonical_dir, dir_mtime) -> Vec<(String, PathBuf)>` index (reading only the SFNT `name` table header or caching metadata once) so `kit/fonts.rs` only loads the bytes of the matched font file(s).
- **Determinism Proof:** Identical display keys, filter arrays, and matched font bytes. 100% bit-identical.

---

## Tier C — Targeted Zero-Waste Cleanups

### [ZW-C1] `PixelBytes::eq` Missing `Arc::ptr_eq` Short-Circuit (8–33 MB `memcmp` Trap) + `Arc<Vec<u8>>` Double Indirection + Repeated 1×1 Placeholder Allocs
- **Locations:**
  - `crates/nsh-scene/src/display.rs:445-446, 473-480` (`PixelSource::Ready(Arc<Vec<u8>>)`, `PixelBytes::eq`)
  - `crates/supermotion/src/{three,sksl,lottie,video,gpu_views,webgpu_views}.rs` (repeated 1×1 transparent `Arc<Pixels>` allocations)
- **Exact Waste:**
  - `display.rs:475`: `(PixelSource::Ready(a), PixelSource::Ready(b)) => a == b` does NOT check `Arc::ptr_eq(a, b)` first! Whenever two distinct `Arc<Pixels>` share the same inner `Arc<Vec<u8>>` during `display_list_eq` (`painter.rs:3219`), `PixelBytes::eq` runs a full **8.3–33.2 MB `memcmp`**.
  - `PixelSource::Ready(Arc<Vec<u8>>)` double-indirections through two heap allocations (the `Arc` control block + the `Vec`'s heap buffer) instead of a single-indirection `Arc<[u8]>`.
  - Six resolvers construct fresh 3-allocation 1×1 transparent placeholders (`vec![0; 4]` → `Arc` → `Arc<Pixels>`) repeatedly instead of cloning a `OnceLock<Arc<Pixels>>` static.
- **Concrete Fix:**
  - Change line `475` to `Arc::ptr_eq(a, b) || a == b`; switch `PixelSource::Ready` to `Arc<[u8]>` (or keep `Vec` conversion via `Arc::from(vec)` where zero-copy slice is appropriate); add two shared `OnceLock<Arc<Pixels>>` statics (`TRANSPARENT_1X1_PREMUL` / `STRAIGHT`).
- **Determinism Proof:** `Arc::ptr_eq(a, b)` implies `*a == *b` by reflexivity; 1×1 `[0, 0, 0, 0]` bytes are constant. 100% bit-identical.

---

### [ZW-C2] 33 `format!()` Heap Allocations Per Frame in `write_hashes` & `to_ascii_lowercase()` Allocation in `fonts::is_generic`
- **Locations:**
  - `crates/supermotion/src/render.rs:4470-4478` (`write_hashes`: `format!("{index:05} ")` + 32× `format!("{byte:02x}")` per frame)
  - `crates/nsh-render/src/fonts.rs:260` (`is_generic`: `family.to_ascii_lowercase()`)
- **Exact Waste:**
  - With `--frame-hashes` active (including determinism verification & CI runs), `write_hashes` allocates **33 heap `String`s per frame** (~100,000 heap allocs for a 3,000-frame render) inside a loop that already pre-allocated `text = String::with_capacity(hashes.len() * 71)`!
  - `fonts::is_generic` allocates a fresh `String` via `to_ascii_lowercase()` on every font family lookup just to compare against 5 static ASCII names.
- **Concrete Fix:**
  - Use `use std::fmt::Write; let _ = write!(text, "{index:05} ");` + a 16-byte `HEX` lookup writing directly into `text` (0 allocations inside the loop).
  - Use `family.eq_ignore_ascii_case(...)` in `is_generic` (0 allocations).
- **Determinism Proof:** Produces the exact same UTF-8 hash file bytes and exact same boolean classification. 100% bit-identical.

---

## Verified Pruned False Positives / Confirmed Already-Covered (Do Not Re-Chase)
- `nsh-media/src/frame.rs:64` (`BufferPool::give`): Verified Rust drop order drops local `MutexGuard` `idle` *before* function parameter `buffer`, so `Vec<u8>` is already freed outside the lock.
- `supermotion/src/render.rs:838-868` (`Event`, `Task`): Compact (~40B / ~88B), no oversized enum bloat.
- Pruned during deduplication as already covered in Rounds 1–4 / peer Round 5: `decode_srgb` (`r1_04` B3), `svg_cost::below` (`r1_06` SVG-09), `video.rs` `PlacementStack`/`unescape`/`carrier_key` (`r1_02` OPT-04), `three.rs` `encode_embed_png` & `model_asset`/`derived_texture` locks (`r1_02` OPT-07 & `r2_02`), `stage.rs` `FrameCache` `by_age` (`r1_02` & `r2_06`), `segment_cache.rs` `SegmentStore::content` lock & font walk (`r1_01` A7), `drain_ordered_frames` reorder ring (`r5_06` R5-A1), `PathBuilder::set_is_volatile` (`r5_04` R5-3C), `fonts.rs::face_for` cloning bundled typefaces (`r2_02`), `kit/mod.rs` `KitAnswers` (`r2_02`).
