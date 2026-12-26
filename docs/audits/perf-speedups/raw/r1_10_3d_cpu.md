# Performance Audit: `supermotion-3d` (CPU Renderer, Scene/JSON, Geometry, glTF, Text3D, SDF, Procedural)

Scope: Pure read-only source audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed/crates/supermotion-3d/src/` (and call-site `Assets` contract in `crates/supermotion/src/three.rs`).
Contract verified throughout: CPU 3D output must be bit-identical for any worker count (`threads = 1..N`). Each item explicitly notes whether the fix is bit-exact against current output or changes float rounding/semantics (while remaining worker-count deterministic).

---

## Tier S — Systemic / Multi-Factor Bottlenecks

### OPT-01: Persistent Thread Pool Instead of Per-Pass `std::thread::scope` OS Thread Spawning & `Mutex` Dispatch
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/parallel.rs:8-53` (`map_with` spawns OS threads via `std::thread::scope`, collects per-thread `Vec<(usize, T)>`, merges into `Vec<Option<T>>`, flattens; `for_each` wraps every work item in `Mutex<Option<T>>`!)
  - `src/render.rs:919, 1068, 1152, 1196, 1283, 1463, 1551` (7 separate `std::thread::scope` spawns per frame: `paint`, `apply_dof`, `blur_pass` H+V, `finish`, `apply_post`, `apply_ssao` x2)
  - `src/shadow.rs:343-346` (3 `parallel::*` spawns per shadow layer via `clip_positions`, `Batch::project`, `bands` — 18 OS thread-pool spawns for 1 point light, 48 for 16-sample rectArea!)
  - `src/world.rs:159, 165, 202` (`sphere` x2, `clip_positions`)
  - `src/raster.rs:212` (`Screen::project`)
  - `src/volume.rs:186`, `src/rays.rs:50`, `src/contact.rs:166`, `src/refraction.rs:156` (spawns per mip level!), `src/lens.rs:124` (creates `height` `Mutex`es via `for_each`!), `src/path/denoise.rs:92` (5 passes).
- **Exact Mechanism**: Every single render pass creates and joins `threads` fresh OS threads (`pthread_create` + stack allocation + join) and tears them down. A typical frame with 1 shadow light + bloom + SSAO + post spawns 10–30 thread pools (80–400 OS threads created/destroyed per frame!). Additionally, `parallel::for_each` wraps every item (e.g., 1080 rows in `lens.rs:124` or 64 bands in `shadow.rs:346`) in `Mutex<Option<T>>` and uses `AtomicUsize::fetch_add(1)` per item (high cache-line contention for small items). `map_with` also double-buffers outputs into per-worker `Vec<(usize, T)>` + `Vec<Option<T>>` + final flatten `Vec<T>`.
- **Concrete Fix**:
  1. Replace `std::thread::scope` across `parallel.rs` and all post/shadow/raster passes with a single persistent worker pool (either a lightweight internal condvar/futex scoped work-stealing pool keyed by `threads`, or `rayon::ThreadPool` if adding a dep is allowed — a ~120-line zero-dep persistent scoped thread pool in `parallel.rs` avoids any Cargo.toml change).
  2. Replace `parallel::for_each`'s `Vec<Mutex<Option<T>>>` with `split_at_mut` / disjoint slice chunks or `UnsafeCell`/`Sync` slot-taking via atomic index without locks.
  3. Chunk atomic work-stealing (e.g. claim 4–8 tiles/rows per `fetch_add` or static bands for uniform post-passes) and write directly into preallocated output slices (`&mut [MaybeUninit<T>]` / disjoint `&mut [T]` bands) to eliminate `Vec<Option<T>>` + per-worker `done` + flatten allocations.
- **Affected Workloads**: Every multi-threaded CPU 3D frame, especially high-fps / low-to-mid-res animations, motion blur (4–16x per frame), multi-light shadows, and post-FX chains.
- **Determinism & Safety Notes**: 100% bit-identical across any worker count — every output element (pixel, tile, band, vertex) is computed independently at a fixed index with identical arithmetic order.

---

### OPT-02: Zero-Copy Shared Texture Storage & Cached Linear Views (Eliminating 16–192 MB/Frame Texel Cloning & Re-Conversion)
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/scene.rs:606-623` (`Texture` owns `texels: Vec<Vec4>`, `raw_rgba8: Option<Vec<u8>>`, `unconverted_rgba8: Option<Vec<u8>>` inline instead of behind `Arc`)
  - `src/scene.rs:724-764` (`Texture::as_linear_data` allocates fresh `Vec<Vec4>` + `raw_rgba8` copy and re-converts every pixel u8->f32, also resetting `pixel_digest: Arc::default()`)
  - `src/json.rs:1966-1985` (`texture_field` calls `base.as_linear_data()` or `(*base).clone()` whenever `linear && !base.linear` OR `repeat/offset/rotation/wrap/filter` differ from `base`)
  - `src/json.rs:619` (`decal_map` clones whole `Texture` to change `wrap`), `src/json.rs:1756` (`replace_map` calls `Arc::make_mut` cloning whole `Texture` to change `uv_set`)
  - `src/gltf_material.rs:84-93` (`TextureCache::decoded` stores `Texture` by value and calls `decoded.clone()` on EVERY insert AND every sampler reuse — doubling memory & memcpy time on glTF load!)
  - Call-site confirmation: `crates/supermotion/src/three.rs:902-919` (`SharedLoader::texture` always decodes as sRGB `linear = false`, so `needs_linear` in `json.rs:1960` is **ALWAYS true on every frame** for every `normalMap`, `roughnessMap`, `metalRoughMap`, `aoMap`, and 10/12 `SurfaceMap`s!).
- **Exact Mechanism**: Because `Texture` bundles immutable decoded pixel data (`Vec<Vec4>` = 64 MB for 2048x2048, plus `raw_rgba8` = 16 MB) with lightweight per-use sampler state (`wrap_u/v`, `filter`, `repeat`, `offset`, `rotation`, `uv_set`), ANY sampler override OR ANY linear-map lookup (`normalMap`, `roughnessMap`, `aoMap`, etc.) deep-clones tens of megabytes and/or re-converts every single texel from `u8` to `Vec4` on **every single frame**. For a scene with 3x 2K PBR maps (normal + metalRough + AO), this allocates, converts, and drops ~240 MB of heap memory **every single frame**.
- **Concrete Fix**:
  1. Split `Texture` pixel storage into an `Arc<TextureData>` (holding `width`, `height`, `texels: Box<[Vec4]>`, `has_alpha`, `raw_rgba8`, `unconverted_rgba8`, `pixel_digest`, plus a lazily initialized `linear_data: OnceLock<Arc<TextureData>>` or `cached_linear`!). Keep sampler fields (`wrap_u`, `wrap_v`, `filter`, `repeat`, `offset`, `rotation`, `uv_set`, `linear`) directly on `Texture` so `Texture::clone()` / `with_sampler` / `with_repeat` / `with_offset` / `with_rotation` / `uv_set` is an O(1) `Arc::clone` (~80 bytes, zero texel copy!).
  2. Cache the `as_linear_data()` conversion inside `TextureData::linear_data: OnceLock<Arc<TextureData>>` (or add `Assets::texture_linear` / route through `assets.derived_texture` keyed on `(pixel_digest, "linear")`), so `normalMap`/`roughnessMap`/`aoMap` convert ONCE per asset lifetime instead of ONCE PER FRAME PER MATERIAL.
  3. Store `Arc<TextureData>` (or cheap-clone `Texture`) in `gltf_material.rs` `TextureCache::decoded`.
  4. Also precompute `rot_sin: f32, rot_cos: f32` inside `Texture` whenever `rotation` is set (see OPT-04).
- **Affected Workloads**: Every textured 3D scene (PBR materials, normal/roughness/AO/surface maps, repeated/offset/rotated textures, decals, glTF models).
- **Determinism & Safety Notes**: 100% bit-identical. Note `Texture` has `#[non_exhaustive]` with public `pub texels: Vec<Vec4>` — check if external crates access `.texels` directly; if public API must remain compatible or can be migrated within the workspace, verify callers (`rg "\.texels"` in workspace). Even keeping `Texture` layout internally shared or providing an internal `TextureView`/slice works cleanly.

---

### OPT-03: Rasterizer Inner Loop (`raster.rs` `draw_tile`): 2x2 Quad SIMD for `samples == 1`, Incremental Edge Stepping, Eliminating Redundant Barycentrics, Hi-Z `Occlusion` Fix, and Tile-Triangle Rejection
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/raster.rs:412-540` (`draw_tile`)
  - `src/raster.rs:544-580` (`Occlusion::hides`, `Occlusion::wrote`)
  - `src/raster.rs:365-390` (`Batch::bin`)
- **Exact Mechanism**:
  1. **75% SIMD waste at `antialias == 1`**: At `samples == 1`, `cells = 1, per_cell = 1, lanes = 1` (`raster.rs:422-437`). Every single pixel executes 4-wide `Vec4` edge tests (`inside(0..3)`), `w0`, `w1`, `w2`, and `z` across 4 lanes only to mask out 3 lanes (`lanes & ...`) and iterate `for lane in 0..4`! Processing a 2x2 pixel block per `Vec4` at `samples == 1` quadruples edge-test + depth-test throughput.
  2. **4x shading work at `antialias == 4`**: At `samples == 4`, `cells = 2, per_cell = 2` (`raster.rs:422-423`). Each pixel is visited as FOUR 2x2 sub-quadrants, invoking `shade_pixel` (full PBR + texture sampling + shadows + IBL!) up to **4 TIMES per pixel** (true 4x supersampling of shading, not MSAA!). For scenes using `antialias: 4`, shading cost jumps 4x over `antialias: 2` even inside flat triangle interiors.
  3. **Non-incremental edge & barycentric evaluation + redundant `tri.barycentric()`**: Inside the `cx` inner loop (`raster.rs:463-475`), `xs` is rebuilt from `cx`, and all 3 edges + `w0` + `w1` compute `(xs - origin.x) * step.y` from scratch instead of incremental `e += step_x` (1 FMA per edge). Worse, after already computing `w0, w1, w2` for all covered lanes, `raster.rs:496` sums `centre`, divides by `count_ones()`, and calls `tri.barycentric(...)` — recomputing 2 cross products + 2 multiplies + 4 subtracts! For `samples == 1`, `weights` is literally `[w0[0], w1[0], w2[0]]`; for `samples == 2/4` with all 4 lanes covered (90%+ of pixels), `weights` is simply the mean of the 4 lanes (or `(w[0] + w[3]) * 0.5`).
  4. **Broken `Occlusion` (Hi-Z) write accounting & rescans (`raster.rs:562-580`)**: `occlusion.wrote(area, written)` adds the triangle's TOTAL `written` sample count across the entire tile to EVERY 8x8 block in `area`! So a triangle touching 16 blocks triggers spurious full block rescans (up to `32*32 = 1024` scalar `f32::max` folds per block at `samples == 4`!), AND blocks that still contain `f32::INFINITY` (uncovered background pixels) get rescanned repeatedly only to return `INFINITY` every time. Also, `Occlusion::hides` only culls whole triangles against the tile-clipped AABB, never per-8x8-block inside large triangles.
  5. **Coarse AABB tile binning (`raster.rs:367-388`) & full-AABB scan**: Long diagonal triangles are binned into every tile in their AABB without testing the 3 edge equations against each tile's trivial-reject corner; and `draw_tile` scans the full `[x0..x1]` width on every row instead of tightening the horizontal span or exiting once leaving the triangle.
- **Concrete Fix**:
  1. Specialize `draw_tile` for `samples == 1` (2x2 pixel quad in one `Vec4` for edge + early-Z, shading only active pixels), `samples == 2` (2x2 subpixels per pixel, 1 shade/px), and `samples == 4`.
  2. Step edge equations and `w0, w1` incrementally across `cx` (`e0 += dx0`, `e1 += dx1`, `e2 += dx2`); derive `weights` directly from the covered lane `w0, w1, w2` (fast path when `covered == 0b1111` or `samples == 1`, eliminating `tri.barycentric`).
  3. Track per-8x8-block `written` counts accurately (or track `remaining_empty` per block and only update `farthest[slot]` once all samples in a block have been written at least once, using SIMD `Vec4::max` reduction), and add per-block Hi-Z reject for large triangles.
  4. Add trivial-reject corner test during `Batch::bin` so diagonal triangles don't populate empty tiles; add per-scanline x-span clipping from triangle edges.
  5. *(Optional algorithmic change — verify quality spec)*: At `samples == 4`, test all 16 subpixel samples for a pixel (4 `Vec4`s) and invoke `shade_pixel` ONCE per pixel at the centroid of covered samples (true 16x MSAA instead of 4x SSAA + 4x MSAA) — gives ~3.5x speedup at `antialias: 4`.
- **Affected Workloads**: All rasterized CPU 3D scenes, especially high-resolution (1080p/4K), `antialias: 1` or `4`, high overdraw, and large/diagonal geometry.
- **Determinism & Safety Notes**: Tile-reject, Hi-Z fix, and `samples == 1` 2x2 quad evaluation are 100% bit-exact if edge math keeps identical `(xs - origin.x) * step.y` or matches rounding; incremental stepping (`e += step_x`) may differ by 1 ULP on exact edge boundaries (still 100% worker-count deterministic). Changing `antialias == 4` from 4 shades/px to 1 shade/px (MSAA) changes anti-aliased interior shading of high-frequency textures/normals (still worker-count deterministic, needs visual/test signoff).

---

### OPT-04: Per-Pixel Triangle Tangents, Per-Pixel `sin_cos()` in UV Transform, and `rem_euclid` / `i64` Division in Texture Sampling
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/raster.rs:689-691, 720-749, 861-887` (`perturb_normal` and `uv_tangents` called per pixel — up to 3x per pixel if `normal_map` + `clearcoat_normal` + `anisotropy`!)
  - `src/raster.rs:933-941` (`transform_uv` calls `texture.rotation.sin_cos()` on EVERY pixel for EVERY texture sample!)
  - `src/raster.rs:889-931` (`wrap_nearest` and `wrap_linear` call `f32::rem_euclid(1.0)` (floating-point fmodf!) and `i64::rem_euclid(size_i)` (64-bit signed division!) on EVERY pixel for EVERY texture sample!)
  - `src/raster.rs:661-795` (`shade_pixel` queries `material.surface_map(...)` 10+ times per pixel even when `material.surface_maps.is_none()`, and interpolates `uv1` and `vertex_color` even when unused).
- **Exact Mechanism**:
  1. `uv_tangents(vertices, uvs, normal)` computes `dp1`, `dp2`, `duv1`, `duv2`, `det`, `inv_det`, `raw_t`, `raw_b` **per pixel**, even though every one of those quantities is **constant across the entire triangle**! Only Gram-Schmidt orthonormalization against the interpolated pixel `normal` varies per pixel.
  2. `transform_uv` computes `texture.rotation.sin_cos()` inside the per-pixel sampler even though `texture.rotation` is immutable on `Texture`.
  3. Every `sample_texture` call with default `TextureWrap::Repeat` + `TextureFilter::Linear` executes **2x `f32::rem_euclid(1.0)`** (libm `fmodf`!) and **4x `i64::rem_euclid(size_i)`** (64-bit integer divisions!). On a PBR material with albedo + normal + roughness + AO maps, that's **8 `fmodf` + 16 64-bit divisions per pixel**!
- **Concrete Fix**:
  1. Hoist `(raw_t, raw_b)` per UV set (`uv` / `uv1`) out of the pixel loop in `draw_tile`, computing them lazily once per triangle alongside `vertices` (`let mut tri_tangents = ...`). Per-pixel `perturb_normal` only does Gram-Schmidt `t = (raw_t - n * n.dot(raw_t)).normalize()` + handedness bit.
  2. Precompute `(rot_sin, rot_cos)` on `Texture` (and a `has_uv_xform: bool` flag) when `rotation`/`repeat`/`offset` are mutated, removing `sin_cos()` from `transform_uv`.
  3. Replace `coord.rem_euclid(1.0)` with `coord - coord.floor()` (fast single-instruction `floor` + `sub` — handles negative coords identically for finite floats; guard `if u == 1.0 { 0.0 }`), and replace `i0.rem_euclid(size_i)` with:
     - When `size` is power-of-two (vast majority of textures!): `(i0 as usize) & (size - 1)` — single bitwise AND!
     - General `size`: since `pos = fract(u) * size - 0.5` lies in `[-0.5, size - 0.5)`, `i0` is ALWAYS in `-1..size`, so `i0_wrapped = if i0 < 0 { size - 1 } else { i0 as usize }` and `i1_wrapped = if i0 + 1 >= size { 0 } else { (i0 + 1) as usize }` — **ZERO integer divisions and ZERO `fmodf` calls for ANY texture size!**
  4. Fast-path `material.surface_maps.is_none()` in `shade_pixel` (avoiding 10 `Option` checks/closures per pixel) and skip `uv1` / `vertex_color` interpolation when the part has no `uv1` / uniform white vertex color.
- **Affected Workloads**: All textured, normal-mapped, PBR, glTF, and clearcoat/anisotropic scenes (and `path/mod.rs` which also calls `sample_texture` and `perturb_normal`!).
- **Determinism & Safety Notes**: Precomputing `raw_t`/`raw_b` and `(rot_sin, rot_cos)` is 100% bit-exact. The branch-based `Repeat` wrap (`u - u.floor()` and `i0 == -1` / `i0 + 1 == size`) is mathematically identical for finite coords (verify `-0.0` and `u == 1.0` edge cases with existing unit tests in `raster.rs:966-1025`).

---

### OPT-05: PBR Shader (`shade.rs`) Redundant Passes, Per-Pixel Transcendentals, and Invariant Work Inside Light Loops
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/shade.rs:336-341` (`shade_coated`: when `clearcoat > 0.0 && coat_normal != normal`, calls `shade_lobes` TWICE — re-evaluating EVERY direct light, EVERY shadow map PCF/PCSS lookup, EVERY gobo texture sample, and ALL SH/IBL twice!)
  - `src/shade.rs:49-59` (`Spot::image_uv`: computes `right = axis.cross(stable_up).normalize()`, `up = right.cross(axis)`, and `sqrt(1 - cos_outer^2) / cos_outer` PER PIXEL instead of once in `Lighting::new`!)
  - `src/shade.rs:441-460, 586-607` (`direct_terms` computes `distance2.sqrt()`, `offset / d`, `spot` cone falloff, and `pattern()` BEFORE checking `nl = normal.dot(offset) <= 0.0` or `distance2 >= range * range`!)
  - `src/shade.rs:354, 568, 960-964` (`env_brdf` calls `(-9.28 * nv).exp2()` per pixel, and again for clearcoat)
  - `src/shade.rs:470, 932-936` (`smith(nl, nv, alpha2)` computes `(nv * nv * (1.0 - alpha2) + alpha2).sqrt()` on EVERY light instead of hoisting once per pixel before the light loop!)
  - `src/shade.rs:549-572, 1007-1055` (`sky()` normalizes constant literals `Vec3::new(-0.5, 0.22, -0.8)` and `Vec3::new(0.6, 0.7, -0.35)` and calls `powf` per pixel; calls `studio_softboxes()` `OnceLock` per pixel; evaluates BOTH `env_spec` (5 softboxes or EnvMap sample) AND `irradiance(&self.sh, env_reflected)` even when `roughness == 1.0` (`env_spec` weighted by 0) or `roughness == 0.0`; `rotate_env` runs even when `env_rotation == 0.0`)
  - `src/shade.rs:860-916` (`eval_iridescence` calls `fresnel0_to_ior(base_f0)` (3 `sqrt`s) per light instead of once per pixel; `eval_sensitivity` hits `OnceLock` and runs 8 `cos` + 8 `exp` per call = 16 `cos` + 16 `exp` per light per pixel)
  - `src/shade.rs:644-760` (`shade_rect_area` runs 4–5 `atan2` + 4–5 `normalize` per pixel per rect light, and copies a 150-byte `ShadePoint` struct per light).
- **Exact Mechanism**: `Lighting::shade` is the hottest CPU function in the entire crate (called millions of times per frame). Most egregious is `shade_coated`: any glTF or PBR material with `clearcoat > 0` and a `normalMap` (where `smooth_clearcoat == true`, set automatically in `gltf_material.rs:342`!) pays **2x full lighting + 2x shadow map sampling (including 2x PCSS!)** per pixel! On top of that, every pixel runs redundant `sqrt`s, `exp2`s, `OnceLock` checks, and full direct-light math for backfacing/out-of-range local lights.
- **Concrete Fix**:
  1. **Unify `shade_coated` into a single pass**: compute direct light `to_light`, `radiance`, `pattern`, and `visibility` (shadow map!) ONCE per light, then evaluate both the base BRDF (using `normal`) and the clearcoat BRDF (using `coat_normal`, `coat_nv`, `coat_nl`, `coat_nh`) inside the same light loop, and reuse the IBL diffuse/reflected setup. Cuts shading + shadow cost in half for all clearcoated normal-mapped materials!
  2. **Precompute `Spot` basis** (`right`, `up`, `inv_two_tan_outer`) once in `Lighting::new` (`shade.rs:170`).
  3. **Early-out backfacing & out-of-range `Direct::Local` lights**: check `distance2 >= range * range` and `normal.dot(offset) <= 0.0` (when no coat with different normal) BEFORE `distance2.sqrt()`, spot cone `smoothstep`, `pattern()` gobo texture fetch, and shadow lookup!
  4. **Hoist loop-invariant terms**: compute `nv_term = (nv * nv * (1.0 - alpha2) + alpha2).sqrt()` (and `coat_nv_term`) ONCE before the direct light loop; hoist `base_ior = fresnel0_to_ior(f0)` once when `has_iridescence`; hoist `studio_softboxes()` ref into `Lighting` (and pre-normalize the constant `Sunset`/`Night` sun/moon axes as `const`).
  5. **Skip zero-weight IBL terms**: skip `radiance(roughness)` when `roughness >= 1.0`, skip `irradiance(&self.sh, env_reflected)` when `roughness <= 0.04` (or keep exact check `roughness == 0.0`), add `has_env_rotation: bool` flag to skip `rotate_env` when `env_rotation == 0.0`.
  6. **Specialize the common PBR fast path**: when `!is_toon && !has_sheen && !has_aniso && !has_iridescence && coat == 0.0` (~90% of materials), run a streamlined tight loop with zero feature branches.
  7. Replace `eval_sensitivity`'s `OnceLock` with `const` precomputed `SQRT_VAR` / `SQRT_X` float literals.
- **Affected Workloads**: All lit CPU 3D scenes; massive 2x+ win on glTF car-paint/clearcoat models, multi-light scenes, spot gobos, and studio/sunset/night procedural IBL.
- **Determinism & Safety Notes**: Items 1–5 and 7 are 100% bit-exact (except if `shade_coated` with `coat_normal != normal` evaluates `visibility` using `normal` vs `coat_normal` for shadow normal-offset bias — note: current code calls `self.shadows[slot].factor(position, coat_normal)` on the second call, so verify whether using `normal` for both or keeping exact `coat_normal` check only if different is preferred; even keeping separate shadow lookup only when `coat_nl > 0` still saves all base-light + backfacing + IBL work).

---

### OPT-06: Shadow Map Rasterizer & Sampler (`shadow.rs`): Scalar Full-AABB Rasterizer, Redundant Vertex Transforms per Layer, and PCSS Overhead
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/shadow.rs:598-621` (`rasterize`: scalar pixel-by-pixel loop over full triangle AABB, recomputing `(px - b.x)` non-incrementally, no SIMD, no scanline edge clipping)
  - `src/shadow.rs:342-352` (`ShadowLayer::build`: calls `clip_positions(casters.positions, view_projection, threads)` transforming ALL `world.positions` — including non-shadow-casters and frustum-culled parts — once per layer: 6x for point lights, up to 16x for rectArea!)
  - `src/shadow.rs:313-315` (`Batch::project` calls `pixel_bounds(triangle, size)` TWICE per triangle!)
  - `src/shadow.rs:482-565` (`LightShadow::layer_factor` PCSS does 16 blocker taps + 24 `compare_bilinear` = 112 depth fetches per pixel per light; `compare_bilinear` at lines 567-582 is scalar instead of 4-wide SIMD).
- **Exact Mechanism**: Default directional shadow maps are `2048x2048` (4.2M texels = 16 MB each) and local/point shadow maps are `1024x1024` (6 faces = 6.3M texels). Rasterizing triangles into these depth maps uses a completely scalar, non-incremental loop (`shadow.rs:610-619`) over the full AABB of every triangle — 4–8x slower than SIMD incremental span rasterization. Additionally, `casters.positions` points to `&world.positions` (`render.rs:889`), so `clip_positions` transforms EVERY vertex in the entire world (including non-shadow-casting objects, lines, sprites, background meshes, and frustum-culled objects) for EVERY shadow layer.
- **Concrete Fix**:
  1. **4-wide SIMD + incremental stepping + span bounds in `shadow::rasterize`**: precompute `dw0_dx = -edge0.y * scale`, `dw1_dx = -edge1.y * scale`, `dz_dx = dw0_dx * (a.z - c.z) + dw1_dx * (b.z - c.z)`; compute exact `[x_start..x_end]` per scanline from edge intersections (or exit scanline once leaving triangle); process 4 horizontal texels at a time using `glam::Vec4` (`cmpge` + `cmplt` + `Vec4::select` store).
  2. **Avoid redundant vertex transforms**: in `ShadowLayer::build`, only transform vertices referenced by visible (`!outside`) `CasterPart`s (track per-part vertex range `[first_vert..last_vert]` on `Part`/`CasterPart`, since `World::add_mesh` appends vertices contiguously per part!).
  3. **Remove double `pixel_bounds` call**: compute `pixel_bounds` once in `Batch::project` (`shadow.rs:313-315`) and store `[min_x, min_y, max_x, max_y]` on the projected triangle so `rasterize` doesn't call `pixel_bounds` a THIRD time (`shadow.rs:599`)!
  4. **SIMD `compare_bilinear` & fast PCSS early-out**: vectorize the 4 depth comparisons in `compare_bilinear` with `Vec4`, and in PCSS track `blocker_count == PCSS_BLOCKER_TAPS.len()`? (Note: full-umbra early-out is approximate if penumbra could exceed search radius; safe bit-exact win is SIMD-gathering 4 taps at once in the 16-tap blocker loop and 24-tap PCF loop, plus precomputing `inv_size` and clamping with integer ops).
  5. **Parallelize across shadow layers**: for point lights (6 faces) and rectArea lights (up to 16 layers), schedule layers across the persistent thread pool (OPT-01) instead of 3 barrier-synchronized OS thread spawns per layer.
- **Affected Workloads**: Every CPU 3D scene with `shadows: true`, especially high-poly meshes, point lights (6 layers), rectArea lights (up to 16 layers), and PCSS (`shadowRadius > 0`).
- **Determinism & Safety Notes**: 4-wide SIMD rasterization & `compare_bilinear` are 100% worker-count deterministic. Per-part vertex range transform is 100% bit-exact.

---

### OPT-07: Streaming/Typed Deserialization in `json.rs` (Eliminating Per-Frame `serde_json::Value` DOM Tree & Redundant `format!()` Allocations)
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/json.rs:114-117` (`let root: Value = serde_json::from_str(json)?;` constructs full DOM tree with `BTreeMap<String, Value>`, `Vec<Value>`, and heap `String` keys for the entire scene every frame)
  - `src/json.rs:1545-1735` (`material_over` performs ~55 `BTreeMap::get(&str)` lookups per material)
  - `src/json.rs:1720-1725` (`for map in SurfaceMap::ALL { let what = format!("material {}", map.prop()); ... }` — allocates **12 heap `String`s per material** even when zero surface maps are set!)
  - `src/json.rs:2306` (`format!("panels:{}", Value::Object(fields.clone()))` deep-clones the JSON `Map` and serializes it back to a JSON string every frame!)
  - `src/json.rs:2063-2090, 2110-2175` (`parse_instances`, `parse_custom_mesh`, `points`, `rgba_list`: large numeric arrays parsed first into `Vec<Value>` (24 bytes/element + heap enum overhead) and then converted element-by-element to `f32`/`Vec3`/`Mat4`).
- **Exact Mechanism**: Every rendered frame calls `parse_scene(json, assets)`. `serde_json::from_str::<Value>` allocates a `BTreeMap` node per JSON object key and a 24-byte `Value` per float in instance matrices / point clouds / custom meshes / polylines (e.g., 10,000 instances × 16 floats = 160,000 `Value`s = 3.84 MB + 10,000 `Vec<Value>` allocations just to parse `instances.matrices`!). Then walking the `Value` tree does O(log k) string comparisons for every possible optional field (~55 lookups per material, ~25 per light, ~20 per object) AND unconditionally calls `format!()` 12 times per material in the `SurfaceMap::ALL` loop before even checking `fields.get(map.prop()).is_some()`.
- **Concrete Fix**:
  1. **Immediate zero-risk win**: Move `let what = format!(...)` INSIDE `if let Some(value) = fields.get(map.prop()).filter(|v| !v.is_null())` at `json.rs:1720-1725` (and pass `&'static str` names via a `SurfaceMap::label()` method — zero allocations even when present!). Similarly hash `Panel` structs directly with `blake3` instead of `Value::Object(fields.clone()).to_string()` at `json.rs:2306`.
  2. **Structural fix**: Replace `Value`-based parsing in `parse_scene` with custom `serde::Deserialize` / `DeserializeSeed` visitors (passing `&mut dyn Assets`) so JSON is parsed in a single streaming pass directly into `Scene`, `Light`, `Material`, `Vec<Instance>`, `Vec<Vec3>`, `Mat4` with ZERO intermediate `Value`/`BTreeMap`/`Vec<Value>` allocations and a single `match key` dispatch per present field! (Only fall back to `serde_json::value::RawValue` for nested `scene` texture specs).
- **Affected Workloads**: Every frame of every 3D composition; huge win on scenes with many objects, instanced meshes (1k–100k instances), custom meshes, point clouds, or motion blur (4–16 parses/frame!).
- **Determinism & Safety Notes**: 100% bit-identical (`f64 as f32` conversion identical to `Value::as_f64`). Preserve exact validation error messages by keeping field-level error context in the `DeserializeSeed` visitors.

---

### OPT-08: Missing Per-Frame Caching for Text3D Fonts/Contours, Fur Shells, Decals, Edges, Caustics, Data-URI Assets, and Expensive Cache Keys
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/json.rs:1173-1215, 2228-2279` & `src/text3d.rs:64-135, 189-277` (`text_options` creates a fresh `FontBook::new()` every frame, calls `assets.font(src)` which reads from disk in `three.rs:982`, calls `FontBook::register_bytes` which parses font + blake3-hashes the entire font file, then `text_contours`/`text_glyphs` re-shapes and flattens every bezier glyph contour, then `extruded()` blake3-hashes all contours!)
  - `src/json.rs:527-538` & `src/fur.rs:70-80` (`push_fur` rebuilds all `1..=fur.shells` (default 24, max 64!) shell meshes EVERY FRAME without calling `assets.mesh(...)`, AND `fur.shell()` scans `mesh.uvs.windows(2).all(...)` 24–64x and clones the entire `Mesh`!)
  - `src/json.rs:549-610` & `src/decal.rs:40-89` (`push_decals` re-clips all triangles against every decal box EVERY FRAME without caching; `decal.rs:55-60` allocates **7 `Vec<Vec3>`s on the heap** for EVERY front-facing triangle in the mesh with ZERO bounding-box rejection!)
  - `src/json.rs:1144, 1157` (`edges` runs `geometry::edges(&mesh, threshold)` EVERY FRAME with zero caching!)
  - `src/json.rs:1525` (`with_gobo`: `caustics::texture(time)` is NEVER cached via `assets.derived_texture`!)
  - `src/json.rs:1990-1997, 2321, 2583` (`data:` URIs for textures, env maps, LUTs, and `fontData` base64 are decoded from base64 + PNG/JPEG/WebP/HDR/cube ON EVERY FRAME!)
  - `src/json.rs:395-420` (`subdivided()` blake3-hashes every float of `positions`, `uvs`, `uvs1`, `colors`, `indices`, and `topology` byte-by-byte EVERY FRAME just to compute the cache key!)
  - `src/cache.rs:13, 19-21` (`MeshKey::primitive` allocates a `String` and a `Vec<u32>` on every cache HIT!)
  - `src/json.rs:920-933` (`surface` never caches via `assets.mesh`)
- **Exact Mechanism**: Even when geometry, text, fur, decals, or data-URI assets are completely static across 300 frames of video (e.g., camera orbiting a Text3D title, a furry object, or a decal-covered model), the scene parser repeats expensive disk I/O, font parsing, outline flattening, 24–64x mesh cloning, decal OBB clipping (millions of tiny `Vec` allocations!), edge extraction, and megabyte-scale blake3 hashing on EVERY SINGLE FRAME.
- **Concrete Fix**:
  1. **Text3D caching**: Cache `Text3D` meshes directly by `(text, size, depth, line_height, align, font_family, font_weight, font_src_or_hash, bevel_size, bevel_segments)` in `assets.mesh` BEFORE calling `text_contours` / `text_glyphs` (for `letters == None`; for `letters == Some(...)`, cache per-glyph meshes by `(font_key, glyph_id, size, depth, bevel)`!). Cache font bytes/parsed metadata in `Assets::font` (return `Arc<[u8]>` or keyed cache in `SharedLoader`) and avoid hashing the entire font file in `FontBook::register_bytes` when only 1 font is registered.
  2. **Fur shells**: Check `mesh.uvs` ONCE before the shell loop; cache each shell (or the merged shell set) in `assets.mesh` keyed by `(base_mesh_key_or_ptr, fur.length, fur.shells, level)` — or better, store `Mesh` vertex buffers in `Arc` so only `positions` is allocated per shell while `normals/uvs/uvs1/colors/indices` are shared!
  3. **Decals (`decal.rs`)**:
     - Immediate fix: Add fast OBB AABB reject BEFORE clipping (`let bmin = boxed[0].min(boxed[1]).min(boxed[2]); let bmax = ...; if (bmin.cmpgt(half) | bmax.cmplt(-half)).any() { continue; }`) AND replace `Vec<Vec3>` in `clip()` with stack-allocated `[Vec3; 9]` + `len` (zero heap allocations per triangle!).
     - Cache static decal meshes via `assets.mesh` keyed on `(base_mesh_id, decal_matrix, decal_size, lift)`.
  4. **Edges & Caustics & Data URIs**: Cache `edges` output (or `Arc<[[Vec3; 2]]>`), cache `caustics::texture(time)` via `assets.derived_texture` keyed on `("caustics", time.to_bits())`, and cache `data:` URI textures via `assets.derived_texture(blake3(uri, linear))` (and similarly for `data:` env maps & LUTs).
  5. **`MeshKey` & `subdivided()`**: Change `MeshKey::Primitive` to `{ kind: &'static str, args: [u32; 8], len: u8 }` (zero heap allocs!) and attach a lazily-computed `OnceLock<[u8; 32]>` or monotonic `u64` content ID to `Mesh` (like `Texture::pixel_digest`) so `subdivided()` and `fur` key in O(1) instead of hashing megabytes of floats per frame!
- **Affected Workloads**: All scenes using `Text3D`, `fur`, `decals`, `Edges3D`, `subdivide`, caustics gobos, or inline `data:` assets.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### OPT-09: `extrude.rs` `cover()` Scanline Trapezoidation Generates O(V × Glyphs) Sliver Cap Triangles (10x–100x Blowup on `Text3D`)
- **Impact Tier**: S
- **Files & Exact Lines**:
  - `src/extrude.rs:210-247` (`cover`)
  - `src/extrude.rs:176-200` (`quad`, `triangle` emit unshared duplicate vertices per triangle)
  - `src/extrude.rs:46-54` (`solid_inside` O(L^2 * avg_len) point-in-polygon without AABB pre-check)
  - `src/json.rs:1192-1196` (`text_contours` merges ALL glyphs of a string into one `Vec<Vec<Vec2>>` passed to `extruded`)
- **Exact Mechanism**: `cover(loops)` collects every distinct Y coordinate from EVERY contour across ALL glyphs in a text string, sorts them, and for every horizontal band `[y_i, y_{i+1}]` linearly scans ALL edges (`O(V^2)` time!) and emits two triangles for every pair of crossing edges across the ENTIRE width of the text string! A 20-letter headline with 50 vertices/letter has ~1,000 unique Y levels; every horizontal band slices through ~20–40 other letters' stems/curves, producing **20,000–50,000 sliver cap triangles** (and 3x that many unshared vertices) where a standard ear-clipping / bridge-holes / monotone-polygon triangulator produces ~**2,000 triangles**! This doesn't just slow down extrusion once — it multiplies per-frame vertex transform, triangle binning, rasterization, and shadow-map cost for every `Text3D` object by **10x–25x** on EVERY frame!
- **Concrete Fix**:
  1. Partition `loops` into connected components (outer solid loop + its directly nested hole loops, using per-loop AABB containment pre-check so `solid_inside` is fast and glyphs never interfere with each other!).
  2. Triangulate each component independently using hole-bridging + ear-clipping (or Sweep-Line Monotone Polygon Triangulation, O(V log V)) — emitting at most `V + 2*H - 2` triangles per component with **shared indexed vertices** (eliminating both the 10x–25x triangle explosion AND 3x duplicate cap vertices)!
  3. Share ring vertices along extruded walls/bevels where normals are smooth instead of pushing 4 duplicate vertices per wall quad.
- **Affected Workloads**: Every `Text3D` and `Extrude` scene (both mesh build time and every single rendered frame's rasterization + shadow mapping!).
- **Determinism & Safety Notes**: Changes triangulation topology of flat front/back caps (all triangles lie in the exact same Z plane with identical flat normal `±Z`, so visual appearance is identical except minor 1-ULP edge-rounding along internal diagonals; 100% deterministic across worker counts).

---

## Tier A — High-Impact Pass & Subsystem Bottlenecks

### OPT-10: Per-Tile Heap Allocations, Single-Threaded `compose_tiles`/`snapshot`/`glow`, and Full-Res 33-Tap Bloom `blur_pass`
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/render.rs:918-945` (`paint`: allocates a `Vec<[f32; 4]>` + `Vec<f32>` per tile — 2,040–4,080 heap allocs/frame at 1080p!)
  - `src/render.rs:955-990` (`resolve_tile` / `resolve_tile_depth` allocates per tile, runs nested `chunks_exact` and multiplies by `1.0` even at `samples == 1`)
  - `src/render.rs:1386-1399` (`compose_tiles`: copies all 2,040 tiles into flat framebuffer SINGLE-THREADED!)
  - `src/render.rs:381-403` (`snapshot`: composes sky/backdrop over 2M pixels SINGLE-THREADED!)
  - `src/render.rs:97-115` (`render_scenes` motion-blur accumulation: SINGLE-THREADED + allocates full `snapshot` buffer per shutter sample)
  - `src/render.rs:1181-1186` (`glow`: bright-pass `radiance.iter().map(...).collect()` runs SINGLE-THREADED!)
  - `src/render.rs:1147-1179` (`blur_pass`: full-resolution 33-tap horizontal + 33-tap vertical = 66 taps/px, computes `index % width` and `index / width` per pixel, branches on `horizontal` inside the 33-tap inner loop, and recomputes `(along as f32 + tap as f32 * step).floor()` and `fraction` on EVERY pixel × EVERY tap!)
- **Exact Mechanism**: Even with 16 CPU cores, `compose_tiles`, `snapshot`, `glow`'s bright extraction, and motion-blur accumulation run on 1 core while 15 cores sit idle. Meanwhile `blur_pass` performs 66 bilinear lookups per pixel at full 1080p/4K with integer division/modulo per pixel and `floor()` per tap, even though `tap as f32 * step`'s integer offset `k` and fractional weight `frac` are **completely invariant across every pixel** (since `along` is an integer)!
- **Concrete Fix**:
  1. Preallocate flat `radiance: Vec<[f32; 4]>` (and `depth: Vec<f32>`) ONCE in `paint()`, and have each tile worker write its resolved pixels directly into its non-overlapping tile rows (safe via atomic/disjoint tile-row bands or unsafe disjoint `TileRect` pointers) — eliminates 2,040+ heap allocs AND eliminates `compose_tiles` entirely! Add a `samples == 1` fast path in `resolve_tile` (direct `copy_from_slice` per tile row, zero arithmetic!).
  2. Parallelize `snapshot`, `glow`'s bright extraction, and `render_scenes` accumulation across the persistent thread pool (OPT-01); fold sky inline in `render_scenes` without allocating intermediate `folded: Vec<Vec4>`.
  3. In `blur_pass`:
     - Split `horizontal` and `vertical` into separate loops (no branch inside 33-tap loop, eliminate `index % width` / `index / width` using nested `for y { for x }`!).
     - Precompute the 33 `(offset_i: isize, w0: f32, w1: f32)` tap weights ONCE before the pixel loop (`offset_f = tap * step; off = offset_f.floor() as isize; frac = offset_f - off; w0 = weight * (1 - frac); w1 = weight * frac`), eliminating 66 `floor()` + `lerp` computations per pixel and enabling interior un-clamped loops!
     - *(Optional algorithmic speedup)*: Downsample `bright` 2x before blurring (4x fewer pixels, standard bloom mip approach; note slight visual change vs full-res blur).
- **Affected Workloads**: All CPU renders (especially 1080p/4K), scenes with bloom, refraction, reflectors, or motion blur.
- **Determinism & Safety Notes**: Eliminating `compose_tiles`, parallelizing `snapshot`/`bright`, and hoisting `blur_pass` tap offsets are 100% bit-exact (verify `a*(1-f) + b*f` vs `a + (b-a)*f` if strict 0-ULP parity with old bloom is needed; either way 100% worker-count deterministic).

---

### OPT-11: `env_map.rs` & `refraction.rs`: Unconditional Second Mip Lookup at Integer Levels, `33M` Redundant `sin_cos()` in SH Projection, and `ln()`/`exp()` on Clear Glass
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/env_map.rs:181-188` (`EnvMap::sample_uv`: when `level == 0.0` (e.g. sharp sky backdrop `backgroundBlurriness == 0` or `roughness == 0`), `low = 0.0`, `level - low == 0.0`, yet it STILL executes `self.bilinear(low + 1, u, v)` and lerps by `0.0`!)
  - `src/refraction.rs:73-81` (`Refraction::sample`: EXACT SAME BUG — always executes `self.bilinear(low + 1, uv)` even when `level == low`!)
  - `src/env_map.rs:225-242` (`project`: runs SINGLE-THREADED and calls `((u - 0.5) * TAU).sin_cos()` inside the inner `column` loop `width * height` times — 33.5M `sin_cos()` calls on an 8K HDRI instead of 8,192!)
  - `src/env_map.rs:102-135, 257-273` (`lightformed` and `downsample` run SINGLE-THREADED; `lightformed` computes `direction()` (`sin`+`cos` x2) 16 times per texel in the inner loop)
  - `src/refraction.rs:103-106` (`attenuation`: calls 3x `ln()` + 3x `exp()` per pixel EVEN WHEN `thickness == 0.0` or `attenuation_distance.is_infinite()` (`scale == 0.0`)!)
  - `src/refraction.rs:116-123` (`mip_chain_mode`: always builds ALL 11 mip levels even if every transmissive surface in the scene has `roughness == 0.0` or small roughness).
- **Exact Mechanism**: Every single sky backdrop pixel (`background: "environment"`) and every sharp reflector/refractive pixel pays **2x mip sampling cost** (`sample_uv` / `Refraction::sample` doing a second full bilinear sample + 2x `wrap_linear` with `rem_euclid` only to multiply by `0.0`). On HDRI load, `EnvMap::from_texels` stalls on 1 thread doing tens of millions of redundant `sin_cos()` calls. And every transmissive pixel executes 6 transcendental `ln`/`exp` calls even when `attenuation_distance == INFINITY` (the default!).
- **Concrete Fix**:
  1. In both `EnvMap::sample_uv` (`env_map.rs:184`) and `Refraction::sample` (`refraction.rs:76`): return `color` immediately if `let frac = level - low; frac == 0.0 || low >= self.max_level()`.
  2. In `EnvMap::project`: precompute `[(sin_phi, cos_phi); width]` ONCE before the row loop, and parallelize across rows (reducing deterministic per-row `[Vec3; 9]` sums in row order!). Parallelize `downsample` and `lightformed` similarly.
  3. In `refraction::attenuation`: early-return `Vec3::ONE` when `thickness == 0.0 || material.attenuation_distance.is_infinite()` (or `material.attenuation_color == Vec3::ONE`), eliminating 3 `ln()` + 3 `exp()` per pixel!
  4. In `Refraction::new`: pass `max_roughness` (or `build_mips: bool`) so sharp glass (`roughness == 0.0`) builds 0 mip levels instead of 11.
- **Affected Workloads**: Scenes with HDRI/sky backdrops (`background: "environment"`), specular IBL with `EnvMap`, reflective floors, transmissive/glass materials.
- **Determinism & Safety Notes**: 100% bit-exact (`lerp(a, b, 0.0) == a`; `exp(ln(c) * 0.0) == 1.0`). For parallel SH projection, accumulate per-row `[Vec3; 9]` in parallel and sum rows sequentially in `0..height` order for bit-identical determinism across worker counts.

---

### OPT-12: Volumetric Raymarcher (`volume.rs`): Full-Screen Ray-March Without Screen Bounds, Power-of-Two `rem_euclid(64)` Divisions, and FBM Evaluated Outside Volume Falloff
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/volume.rs:186-210` (`draw`: iterates EVERY pixel of the entire framebuffer, computes `index % width` / `index / width` + `rays.through(uv)` (`normalize`!), and transforms the ray by every volume's `inverse` even when the volume only covers 5% of the screen!)
  - `src/volume.rs:220-233` (`sample`: `(value as i32).rem_euclid(TABLE_SIDE as i32)` and `(texel + 1) % TABLE_SIDE` where `TABLE_SIDE == 64` — signed division/modulo 6x per `sample` × 3 octaves × up to 5 calls/step × 256 steps = **~23,000 integer divisions per pixel**!)
  - `src/volume.rs:244-273` (`Marched::thickness`: calls 3-octave 3D `fbm` BEFORE checking geometric falloff bounds! E.g. `Cloud` evaluates 3D FBM even when `q.length() >= 1.0` where `(1.0 - smoothstep(0.75, 1.0, radius)) == 0.0`; `Smoke` evaluates FBM even when `height <= 0.0 || height >= 1.0` or `sides == 0.0`; `Fire` evaluates FBM when `height <= 0.0 || height >= 1.0` or `sides == 0.0`!)
  - `src/volume.rs:133-141` (`prepare`: constructs an entire `Lighting::new(...)` struct just to extract `sun()` and `fill()`).
- **Exact Mechanism**: `volume::draw` does O(`width * height * num_volumes * steps * 5 * 3`) 3D noise fetches. Replacing `rem_euclid(64)` with `& 63`, early-rejecting zero-falloff samples BEFORE evaluating 3-octave FBM, and projecting each volume's `[-1, 1]^3` local box to a 2D screen-space pixel rect (`[min_x..max_x, min_y..max_y]`) slashes wasted work by 3x–20x!
- **Concrete Fix**:
  1. Replace `wrap(v)` and `(texel + 1) % TABLE_SIDE` with `((v as i32) & 63) as usize` and `(texel + 1) & 63` (plus `debug_assert!(TABLE_SIDE.is_power_of_two())`), and fold `load` bit-shifts `(z << 12) | (y << 6) | x`.
  2. In `Marched::thickness`: compute geometric envelope (`radius` for `Cloud`, `sides`/`ends` for `Smoke`/`Fire`) BEFORE calling `fbm`, returning `0.0` immediately when the envelope is `0.0` (e.g., `Cloud`: `if q.length_squared() >= 1.0 { return 0.0; }`, `Smoke`/`Fire`: `if sides <= 0.0 || height <= 0.0 || height >= 1.0 { return 0.0; }`).
  3. Project the 8 corners of each volume's local `[-1, 1]^3` cube through `view_projection` in `prepare()` (falling back to full screen if any corner has `clip.w <= 0`) to obtain a tight screen-space AABB; in `draw()`, only iterate pixels inside the union/per-volume screen rect using nested `for y { for x }` (no `%`/`/`).
  4. Hoist `extinction = self.extinction()` and `light_ext_step = -extinction * LIGHT_STEP` onto `Marched` instead of matching `self.kind` per step.
- **Affected Workloads**: All `Volume3D` (cloud, smoke, fire) scenes on CPU.
- **Determinism & Safety Notes**: Bitmask `& 63` is 100% bit-identical to `rem_euclid(64)` for all `i32` (assuming `low` fits in `i32` as current code already casts `value as i32`). Early envelope return (`0.0 * fbm == 0.0`) and screen-space AABB culling are 100% bit-exact (except NaN-free finite inputs).

---

### OPT-13: God Rays (`rays.rs`): Full Sample Loop Run Even When `strength <= 0`, Unnecessary Sky Lookups When Occluded (`open == 0`), and 64–256 `sqrt()`s per Pixel
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/rays.rs:42-78` (`Beam::add`)
  - `src/rays.rs:56-65` (inner sample loop of 64–256 iterations per pixel)
- **Exact Mechanism**:
  1. When `self.strength <= 0.0` (light behind camera or outside fade margin), `Beam::add` STILL runs all `self.samples` (64–256) iterations per pixel and STILL allocates `coverage: Vec<f32>`!
  2. Line 58: `(at - light).length()` executes a `sqrt()` on EVERY sample (`64–256 sqrts/pixel`), even though `at = centre + (light - centre) * t`, so `(at - light).length() == dist_to_light * (1.0 - t)` — **ONE `sqrt` per pixel** instead of 64–256!
  3. Line 60-61: `let open = 1.0 - bilinear(coverage, width, at).clamp(0.0, 1.0); sum += backdrop(at / size) * (open * glow * glow * weight);` — calls `backdrop(at / size)` EVEN WHEN `open == 0.0`! When `background: "environment"`, `backdrop` is `sky.at(uv)` which executes `normalize` + `atan2` + `acos` + bilinear EnvMap fetch, only to multiply by `0.0`!
  4. `total` is recomputed via 64–256 multiplies/adds per pixel even though `total = (1 - decay^samples) / (1 - decay)` is constant for the entire frame!
  5. Samples with `glow <= 0.0` (outside `radius`) are still stepped one-by-one instead of computing the starting sample index `first_sample` where `(1.0 - (s + 0.5) / n) * dist < radius`!
  6. `coverage` is built single-threaded (`radiance.iter().map(|p| p[3]).collect()`), and `(index % width, index / width)` runs per pixel.
- **Concrete Fix**:
  1. Early-out when `self.strength <= 0.0`: if `!behind_is_baked`, return immediately without allocating `coverage` or spawning threads! If `behind_is_baked`, only composite backdrop where `alpha < 1.0`.
  2. Precompute `inv_total_strength = self.strength / total` and `weights[sample] = decay.powi(sample)` ONCE before the pixel loop.
  3. Compute `dist = (light - centre).length()` ONCE per pixel; start loop at `first_sample` where `(1.0 - (s + 0.5) / n) * dist < radius`; compute `glow = 1.0 - dist * one_minus_t / radius` with zero `sqrt()`s inside the loop!
  4. Guard `if open > 0.0 { sum += backdrop(at / size) * (open * glow * glow * weight); }`! (Even better: when `backdrop` is constant solid color, hoist `color` completely out of the loop and multiply `sum_scalar * color` ONCE at the end!)
  5. Replace `index % width` / `index / width` with nested `for y { for x }` on the persistent thread pool (OPT-01).
- **Affected Workloads**: All scenes with `godRays` (especially with HDRI sky backdrop or high `samples` 64–256).
- **Determinism & Safety Notes**: Skipping `open == 0.0` and `strength <= 0.0`, and precomputing `total` are 100% worker-count deterministic (identical or ≤1 ULP from exact distance formula).

---

### OPT-14: SSAO & DOF Post-Passes (`render.rs`): Redundant Depth Linearization (32x/px in DOF, 9x/px in SSAO), Per-Pixel `sin_cos()` & `exp()`, and Non-Separable Bilateral Blur
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/render.rs:1053-1114` (`apply_dof`: calls `linearize_depth` + `compute_coc` 32 times per pixel inside the tap loop instead of precomputing `linear_z` and `coc` once per pixel! Also calls `sample_dof_tap` which reads 4 depth values and takes min, then linearizes, plus `index % width`/`index / width` per pixel.)
  - `src/render.rs:1425-1586` (`apply_ssao`: Pass 1 calls `view_pos` up to 5 times per pixel + `(noise * TAU).sin_cos()` per pixel + `index % width`/`index / width`; Pass 2 bilateral 3x3 blur calls `view_z(dn)` 9x per pixel and `(-2.0 * diff * diff).exp()` 9x per pixel!)
- **Exact Mechanism**:
  1. In `apply_dof`, every pixel evaluates 32 taps, calling `linearize_depth` (float division) and `compute_coc` (float division) **32 times per pixel** on neighboring pixels whose linear depth and CoC are evaluated ~32 times each across overlapping neighborhoods!
  2. In `apply_ssao`, `view_z` is computed 1 + up to 4 + 16 + 9 = **30 times per pixel** (each a float division for perspective cameras!), `sin_cos()` is computed per pixel just for a screen-space rotation angle, and Pass 2 calls `f32::exp()` **9 times per pixel** (18M `exp()` calls at 1080p!).
- **Concrete Fix**:
  1. **DOF**: Precompute a parallel `linear_z` + `coc` pass ONCE per pixel (1M–2M evals instead of 64M!), and sample `(radiance, linear_z, coc)` directly (or take min of precomputed `linear_z` for the 2x2 neighborhood). Note: since `linearize_depth` is monotonically increasing in `d`, `linearize_depth(min(d00..d11)) == min(z00..z11)` — **100% mathematically identical**! Also skip the 32-tap loop cleanly and use nested `for y { for x }` (no `%`/`/`).
  2. **SSAO**:
     - Precompute `view_z_buf: Vec<f32>` ONCE in parallel (`width * height` divisions instead of 30×!), storing `0.0` or `f32::INFINITY` for background (`d >= 1.0`).
     - Reconstruct `view_pos` using precomputed `ndc_x[px]` and `ndc_y[py]` tables + `vz`: `Vec3::new(ndc_x_scaled[px] * (-vz), ndc_y_scaled[py] * (-vz), vz)` (2 multiplies, zero divisions!).
     - Replace per-pixel `(noise * TAU).sin_cos()` with a tiny 4x4 or 16x16 precomputed `(cos, sin)` rotation tile (or fast polynomial if exact IGN noise hash must stay bit-exact).
     - In Pass 2 bilateral blur, check `if diff > 2.5 { continue; }` (where `exp(-12.5) < 4e-6`) and use a small 256-entry LUT or fast polynomial for `exp(-2 * diff^2)` (or precomputed `view_z_buf` eliminates the 9 divisions bit-exactly!).
- **Affected Workloads**: All CPU scenes with `dof` or `ssao` enabled (especially 1080p/4K).
- **Determinism & Safety Notes**: Precomputing `linear_z`/`view_z_buf` and `ndc_x`/`ndc_y` is 100% worker-count deterministic and bit-exact (or ≤1 ULP). Replacing IGN `sin_cos()` with a tile changes noise pattern slightly (still worker-count deterministic); keeping exact IGN with fast `sin_cos` preserves pattern.

---

### OPT-15: SDF Meshing (`sdf.rs`): Entirely Single-Threaded Surface Nets, Unpruned Tree Eval, Double `Morph` Eval, O(N²) `Grid2D::build`, and Unbounded Quad Scan
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/sdf.rs:1643-1908` (`sdf_to_mesh` — entire 3D grid evaluation, Surface Nets vertex extraction + Newton projection, quad emission, and `refine_color_seams` run SINGLE-THREADED!)
  - `src/sdf.rs:1791-1834` (quad emission iterates ALL `nx * ny * nz` cells — up to 4.1M cells at `resolution = 160` — instead of iterating only `active_blocks`!)
  - `src/sdf.rs:1762-1772` (evaluates `compiled.gradient(v, grad_eps)` 3 TIMES per surface cell: twice in the 2-iteration Newton loop and a 3rd time right after!)
  - `src/sdf.rs:1505-1623` (`CompiledNode::eval_d` & `eval_color`: `Union`/`Subtract`/`Intersect` have NO child AABB culling despite bounds already being computed in `compile_node`!; `Morph::eval_color` at line 1603 calls `self.eval_d(p)` AND THEN calls `from.eval_color(pa)` and `to.eval_color(pb)` which re-evaluate `from.eval_d` and `to.eval_d` a second time!)
  - `src/sdf.rs:610-650` (`Grid2D::build`: O(`128^2 * total_segs`) = up to 134M segment checks, single-threaded, no 2D spatial grid/BVH)
  - `src/sdf.rs:1910-1988` (`refine_color_seams`: single-threaded, uses `BTreeMap<(u32, u32), _>`, calls `srgb_color` (`powf(2.4)` x3) 5 times per seam edge inside binary search, plus 2 Newton steps + extra gradient).
- **Exact Mechanism**: Animated SDFs (e.g. `Morph` with animated `t`, animated `Transform`/`Twist` children) miss `MeshCache` on EVERY frame, forcing `sdf_to_mesh` to run on EVERY frame on a single core! At `resolution = 96..160`, a single frame of `sdf_to_mesh` takes hundreds of milliseconds to seconds on 1 core.
- **Concrete Fix**:
  1. **Parallelize `sdf_to_mesh`** across the persistent thread pool (OPT-01, passing `threads` or using default pool):
     - Block culling pass (parallel over `bz`).
     - Active vertex `field` evaluation (parallel over `z` slices).
     - Active surface-cell extraction + Newton projection + normal + color (parallel over `bz` slices, deterministic sequential prefix-sum of vertex indices!).
  2. **Iterate only `active_blocks`** during quad emission (`sdf.rs:1791`) instead of scanning all `nx * ny * nz` cells (skips 85–95% of empty space!).
  3. **Store child AABBs on `CompiledNode::Union` / `Subtract` / `Intersect`** (already computed in `compile_node`!): in `Union::eval_d`, skip evaluating a child when `aabb_dist(p, child_lo, child_hi) > d + smooth`!
  4. **Eliminate redundant evals**: In `Morph::eval_color`, compute `from.eval_color(pa)` and `to.eval_color(pb)` ONCE and derive `d` from their returned distances instead of calling `self.eval_d(p)` separately! In `sdf_to_mesh:1762-1771`, reuse the gradient from the final Newton step if `|dv|` is already below threshold (or compute normal only when step moved significantly).
  5. **Accelerate `Grid2D::build`**: parallelize over `gy` rows and use a simple uniform 2D bucket grid (e.g., 16x16 cells) or sort segments by `smin.y` to skip far segments for SVG paths with hundreds/thousands of segments.
  6. **Accelerate `refine_color_seams`**: use `FxHashMap` (sorting keys before vertex creation for determinism) instead of `BTreeMap`, compare seam colors in sRGB space during binary search (eliminating 15 `powf(2.4)` calls per seam edge!), and parallelize midpoint projection/evaluation across the sorted edge list.
- **Affected Workloads**: All `Sdf3D` scenes (especially animated morphs/twists, high resolution `64–160`, complex CSG unions, and `extrudeSvg`).
- **Determinism & Safety Notes**: Parallel field evaluation, active-block quad emission, AABB pruning (`aabb_dist > d + smooth` guarantees `smin(d, dc, smooth) == d`!), and deterministic vertex-index prefix-sum are 100% bit-identical across any worker count.

---

### OPT-16: Skinned & Morphed glTF Posing (`model.rs`): Single-Threaded Vertex Skinning, Per-Frame Cloning of Static Buffers (`uvs`/`indices`), Full `Mat4` Blending, and O(N²) Channel/IK Loops
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/model.rs:902-941` (`skin_mesh` / `skin_mesh_into`: single-threaded, blends full 16-float `Mat4` per vertex in `skin_matrix`, recomputes `skin_joint_matrices` per primitive submesh even when primitives share the same skeleton & `mesh_world`, and `skin_mesh` clones `uvs`, `uvs1`, `colors`, `indices` every frame!)
  - `src/model.rs:944-982` (`MorphTargets::apply`: single-threaded, clones `uvs`, `uvs1`, `colors`, `indices` every frame!)
  - `src/model.rs:344-354` (`Motion::sample`: `samples.iter().position(|(node, _)| *node == channel.node)` — O(channels × nodes) linear scan on every animated frame!)
  - `src/model.rs:590-621, 653-659` (`ModelAsset::turn_node` calls `*world = self.compose(local)` — recomposing the ENTIRE skeleton hierarchy on EVERY IK bone step; `look()` recomputes `rest = self.compose(...)` and `rest[node].inverse()` every frame!)
- **Exact Mechanism**: Every animated frame of a skinned/morphed character clones megabytes of static `uvs`, `uvs1`, `colors`, and `indices` (`Vec` deep copy!) for every primitive, runs single-threaded 4x4 matrix blending (64 multiplies + 48 adds + Mat4 transform + Mat3 normal transform = ~140 FLOPs/vertex), and recomputes joint matrices repeatedly for multi-primitive meshes.
- **Concrete Fix**:
  1. Change `Mesh` (or internal shared buffers) or share immutable `uvs`/`uvs1`/`colors`/`indices` via `Arc<[T]>` (or keep `positions`/`normals` distinct from static topology/UVs) so skinning/morphing ONLY allocates `positions` & `normals` (zero cloning of `uvs`, `uvs1`, `colors`, `indices`!).
  2. Cache `skin_joint_matrices` per `(skin.skeleton, part.node)` within `ModelAsset::pose()`, store as `glam::Affine3A` (3x4 = 12 floats instead of 16, SIMD-aligned), and for vertices with 1–2 non-zero weights transform directly by joint `Affine3A` instead of accumulating a 4x4 `Mat4`! Parallelize `skin_mesh` / `MorphTargets::apply` over chunks when `vertices > 4096`.
  3. In `Motion`: pre-group or index channels by node at load time (or use a `Vec<Option<usize>>` indexed by `channel.node` inside `sample` instead of linear `.position()`).
  4. In `ModelAsset`: cache `rest_world: Vec<Mat4>` (or `OnceLock`) on `ModelAsset`; in `turn_node`, only recompose descendants of `node` (using precomputed subtree range in DFS `order`) instead of all nodes.
- **Affected Workloads**: All animated glTF characters (skeletal skinning, blendshape morph targets, IK `reach`/`lookAt`, motion blur on animated models).
- **Determinism & Safety Notes**: Parallel chunked vertex skinning/morphing is 100% bit-identical across any worker count. `Affine3A` direct transform matches `Mat4` up to ≤1 ULP (or blending `Affine3A` 3x4 matches `Mat4` bit-for-bit since bottom row is `[0,0,0,1]`!).

---

### OPT-17: Noise & Procedural Textures (`noise.rs`, `procedural.rs`): Per-Call TLS `FxHashMap` Lookup + `Rc` Clone/Drop + `rem_euclid`, `format!()` Per Octave, and Single-Threaded Generation
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/noise.rs:114-128, 143, 159` (`permutation_of(seed)` enters `thread_local! RefCell<FxHashMap<u32, Rc<[usize; 512]>>>`, hashes `seed`, and bumps/drops `Rc` refcount on **EVERY SINGLE `noise2d` and `noise3d` call**!)
  - `src/noise.rs:130-132` (`lattice(cell)` calls `cell.rem_euclid(256.0) as usize` — f64 floating-point modulo — 2–3x per noise call!)
  - `src/noise.rs:175, 218-219` (`fbm` calls `hash_text(&format!("{}:{octave}", options.seed))` and `curl3d` calls `format!("{seed}:1")` / `format!("{seed}:2")` — heap-allocating `String`s on EVERY call/octave!)
  - `src/procedural.rs:63-77` (`Procedural::texture` runs SINGLE-THREADED over up to `2048x2048 = 4.2M` pixels × up to 32 `noise2d` calls/pixel = **134M `noise2d` calls**!)
  - `src/noise.rs:188-209` (`noise::table()` initializes `64^3 = 262,144` entries × 8 `noise3d` = **2.1M `noise3d` calls** single-threaded on first `Volume3D` use!)
- **Exact Mechanism**: `procedural.rs` calls `periodic()` -> 4x `noise2d(seed)` per octave per pixel. Every single `noise2d` call locks/borrows TLS `RefCell`, probes `FxHashMap`, clones and drops an `Rc<[usize; 512]>`, and calls `f64::rem_euclid(256.0)` twice. And `noise::fbm` / `curl3d` allocate `String`s on the heap on every invocation.
- **Concrete Fix**:
  1. Add internal `noise2d_with_perm(x, y, perm: &[u8; 512])` / `noise3d_with_perm(x, y, z, perm: &[u8; 512])` (note: `[u8; 512]` is 512 bytes instead of `[usize; 512]` = 4096 bytes — **8x smaller**, fits in L1 cache!). Have `procedural.rs`, `noise::fbm`, `noise::table()`, `curl2d`, `curl3d` fetch the permutation table ONCE per octave/call instead of millions of times!
  2. Replace `lattice(cell: f64)` `cell.rem_euclid(256.0) as usize` with `((cell as i64) & 255) as usize` (exact for all coordinates within `±2^53`).
  3. Eliminate `format!("{seed}:{octave}")` in `fbm` and `curl3d` by feeding the decimal digits of `seed` + `:` + `octave` directly into the FNV-1a UTF-16 hash loop on a stack `[u8; 32]` buffer (zero heap allocations, 100% bit-identical hash!).
  4. Parallelize `Procedural::texture()` across rows and `noise::table()` across Z-slices using the persistent thread pool (OPT-01).
- **Affected Workloads**: Procedural textures (`wood`, `marble`, `brick`, `concrete`), `Volume3D` first-frame startup (`noise::table()`), `scatter` with `clumps`, and any TSX/Rust caller of `noise::fbm` / `curl3d`.
- **Determinism & Safety Notes**: 100% bit-identical to `tsx/noise.ts` (preserves exact f64 operation order noted in `noise.rs:5`!).

---

### OPT-18: `World` Ingestion & Frustum Culling (`world.rs`, `render.rs`, `raster.rs`): Full-World `clip_positions`, Redundant `Mat4::inverse()`, Single-Threaded `add_mesh`, and Redundant `sphere()` Corner Walks
- **Impact Tier**: A
- **Files & Exact Lines**:
  - `src/world.rs:199-208` & `src/raster.rs:210` (`clip_positions` transforms EVERY vertex in `world.positions`, even vertices belonging to frustum-culled parts or parts filtered out by `keep` in reflector passes!)
  - `src/world.rs:64-100` (`World::add_mesh`: runs SINGLE-THREADED; line 97 computes `ObjectSpace::of(matrix)` -> `model.inverse()` for EVERY mesh and EVERY instance in `InstancedMesh` even when `material.triplanar` is `None`!; line 94 scans `mesh.colors.iter().any(|c| c.w < 1.0)` AFTER `casts_shadow` at `render.rs:593` ALREADY scanned `mesh.colors`!)
  - `src/world.rs:150-169` (`World::sphere`: computes shadow bounding sphere by spawning TWO `parallel::map` passes iterating EVERY triangle corner `faces.flatten()`, visiting every vertex ~6 times! The AABB (`low`, `high`) is ALREADY stored on every `part.bounds` — Pass 1 is completely redundant!)
  - `src/raster.rs:226-240` (`Screen::gather`: iterates ALL `self.batches` for EVERY tile — e.g. 2,040 tiles × N batches — and calls `out.sort_unstable()` per tile).
- **Exact Mechanism**: Scenes with large instanced meshes (e.g., 10k trees/particles) or high-poly glTFs spend significant single-threaded time in `World::add_mesh` computing unused `Mat4::inverse()`s and transforming vertices on 1 thread, then `clip_positions` transforms off-screen vertices anyway, and `World::sphere` scans `6 * num_vertices` twice just to find a bounding sphere whose AABB already exists in `part.bounds`.
- **Concrete Fix**:
  1. Store `vertices: Range<usize>` on `Part` (`first..self.positions.len()`). In `Screen::project` and `ShadowLayer::build`, only transform vertex ranges belonging to visible (`!outside && keep`) parts!
  2. Only compute `ObjectSpace::of(matrix)` when `material.triplanar.is_some()` (pass `triplanar: bool` into `add_mesh`, otherwise `ObjectSpace::WORLD`). Compute `has_translucent_vcolor` once per `Mesh` (or cache on `Mesh`).
  3. Parallelize `World::add_mesh` vertex transform + bounds calculation for large meshes (`mesh.positions.len() >= 16384`) and across instances of `InstancedMesh` (pre-sizing `world.positions`/`attributes`/`corners` from total counts and filling disjoint slices!).
  4. In `World::sphere`: compute `[low, high]` in O(`parts.len()`) directly from `part.bounds` (eliminating Pass 1 completely!), and compute `reach` over unique vertex ranges `part.vertices` instead of `faces.flatten()` (~6x fewer distance checks!).
  5. Track per-batch tile bounds (`min_tile_x..max_tile_x, min_tile_y..max_tile_y`) or compact non-empty batches per tile so `Screen::gather` skips batches that don't touch `tile`.
- **Affected Workloads**: High-poly scenes, `InstancedMesh` (1k–100k instances), shadow-enabled scenes, reflector passes, scenes with many off-screen objects.
- **Determinism & Safety Notes**: 100% bit-identical across any worker count (`max` over `part.bounds` and unique vertices produces the exact same bounding sphere `[low, high]` and `reach`).

---

## Tier B — Localized High-Value Optimizations

### OPT-19: Animated `Water::mesh` (`water.rs`): Single-Threaded 5.15M `sin_cos()`/Frame & Loop-Invariant Wave Terms
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/water.rs:80-135` (`Water::mesh`: single-threaded over `(segments + 1)^2` up to `401^2 = 160,801` vertices × up to `32` waves = 5.15M `f64::sin_cos()` calls every frame since animated `time` misses `MeshCache`!)
  - `src/water.rs:87-125` (no `.reserve()` on `positions`, `normals`, `uvs`, `colors`, `indices`; lines 96–108 recompute `wave.number * wave.x`, `wave.number * wave.z`, `pinch * wave.amplitude`, `wave.amplitude * wave.number`, `wave.x * wave.x`, `wave.x * wave.z`, `wave.z * wave.z` 160k times per wave!).
- **Exact Mechanism**: Every animated frame of `Water3D` builds a fresh mesh (up to 320k triangles) on 1 thread, repeatedly reallocating all `Mesh` vectors and recomputing 8+ wave constants and `wave.z * rest_z + wave.shift` inside the inner `column` loop.
- **Concrete Fix**:
  1. Precompute `kx = number * x`, `kz = number * z`, `pa = pinch * amplitude`, `pan = pa * number`, `an = amplitude * number`, `xx = x*x*pan`, `xz = x*z*pan`, `zz = z*z*pan` in `Wave`.
  2. Hoist `z_phase = kz * rest_z + shift` outside the `column` loop.
  3. Pre-allocate all `Mesh` vectors with exact capacity `(steps+1)^2` and `steps^2 * 6`, and parallelize row generation across the persistent thread pool (OPT-01).
- **Affected Workloads**: Animated `Water3D` scenes.
- **Determinism & Safety Notes**: Parallel row generation + hoisting `z_phase` and wave constants is 100% worker-count deterministic (≤1 ULP in f64 -> virtually bit-exact after cast to f32).

---

### OPT-20: Contact Shadows (`contact.rs`): Duplicate World Transform & Per-Instance `local_bounds` Re-Scan
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/contact.rs:78-108` (`Contact::depth_below`: re-transforms every shadow-casting mesh and instance into world space from scratch even though `render_radiance` ALREADY built `World` with transformed `positions`, `corners`, and `bounds`!)
  - `src/contact.rs:83, 98, 111-123` (`add` calls `local_bounds(mesh)` which iterates ALL `mesh.indices` — and for `InstancedMesh`, line 98 calls `add` inside the `for instance` loop, scanning ALL indices of `mesh` **ONCE PER INSTANCE**! 10,000 instances × 1,000 indices = 10M wasted iterations!)
- **Exact Mechanism**: `ContactMap::paint` runs right after `world` has already been populated (`render.rs:312`), yet `depth_below` ignores `world`, re-walks `scene.objects`, re-runs `casts_shadow` (scanning `mesh.colors` again!), re-computes `local_bounds(mesh)` per instance, and re-transforms every vertex into a fresh `positions` buffer!
- **Concrete Fix**:
  1. Pass `&World` and `&[Material]` into `ContactMap::paint`: each `world.parts` entry ALREADY has `casts_shadow`, world-space `bounds`, `corners`, and `material.clip_plane`! Test `self.catches_world(part.bounds)` directly against `part.bounds` using `self.to_plane` — ZERO vertex re-transforms, ZERO `positions`/`corners` allocation, ZERO `local_bounds` scans!
  2. Replace `contact::blur`'s `std::thread::scope` and `at % side`/`at / side` with nested row/col loops on the persistent pool (OPT-01).
- **Affected Workloads**: Any scene with `ContactShadows3D`, especially with `InstancedMesh` or high-poly models.
- **Determinism & Safety Notes**: Using `world.positions` / `world.corners` directly is 100% bit-exact (uses identical `matrix.transform_point3` vertices; verify `catches_world` on world AABB is conservative superset of local OBB test, so identical visible casters enter `shadow::depth_map`).

---

### OPT-21: Equirectangular 360° Rendering (`equirect.rs`): 6x Redundant `World` + Shadow Map Rebuilds & Single-Threaded `join()` with 8M `sin_cos()` Calls
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/equirect.rs:58-74` (`equirect::render` invokes full `render(&face, side, side, threads)` 6 times sequentially — cloning the entire `Scene` and rebuilding `World` AND rasterizing ALL shadow maps **6 TIMES**, even though `World` and `LightShadow` maps are 100% camera-independent!)
  - `src/equirect.rs:76-97` (`join`: runs SINGLE-THREADED over `width * height` pixels and calls `(TAU * ...).sin_cos()` INSIDE the inner `x` loop `width * height` times instead of `width` times!).
- **Exact Mechanism**: For a 4096×2048 equirectangular render with shadows, shadow maps are rasterized 6 times instead of once, `World` is rebuilt 6 times, and `join` stalls on 1 thread doing 8.4M `sin_cos()` calls.
- **Concrete Fix**:
  1. Split `render_radiance` into a camera-independent setup (`World`, `materials`, `LightShadow`s, `Lighting`, `ContactMap`s) and per-view projection/painting; share `World`, `Lighting`, and `LightShadow`s across all 6 cube faces!
  2. Precompute `[(lon_sin, lon_cos); width]` ONCE before the `y` loop in `join()`, and parallelize `join()` across rows using the persistent thread pool (OPT-01).
- **Affected Workloads**: All 360° (`projection: "equirect"`) CPU renders.
- **Determinism & Safety Notes**: 100% bit-identical across any worker count.

---

### OPT-22: Tone Mapping & Post-FX Inner Loops (`render.rs` `finish`, `encode_pixel`, `agx`, `apply_post`)
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/render.rs:1374-1384` (`encode_pixel` calls `srgb_curve()` (`OnceLock::get_or_init`) on EVERY SINGLE PIXEL!)
  - `src/render.rs:1639-1646` (`agx` calls 3× `log2()` and 3× `powf(2.2)` per pixel — 12M transcendentals at 1080p!)
  - `src/render.rs:1270-1357` (`apply_post`: spawns a separate `std::thread::scope` after `finish`, reads `u8` and divides by `255.0` 3× per pixel instead of `* (1.0 / 255.0)` or LUT, calls `sqrt` per pixel for `vignette` even when `radius` can be compared/checked against `0.35`, and runs `if` branches for all 7 post-FX features on every pixel).
- **Exact Mechanism**: `finish` runs on every single rendered frame. Hoisting `srgb_curve()` once outside the pixel loop removes 2M–8M atomic loads per frame; fusing `apply_post` or hoisting feature flags/constants eliminates an extra full-framebuffer read/write pass (~8–32 MB memory traffic) when chromatic aberration and halation are off!
- **Concrete Fix**:
  1. Hoist `let curve = srgb_curve();` once before the pixel loop in `finish()` and pass `curve: &[u8]` into `encode_pixel`.
  2. When `chromatic_aberration == 0.0 && halation == 0.0`, fuse `contrast`, `saturation`, `lut`, `vignette`, and `grain` directly into `finish()` (avoiding a second full-image allocation + read/write pass!).
  3. In `apply_post`: precompute `inv_255 = 1.0 / 255.0` (or `[f32; 256]` LUT); in `vignette`, skip `smoothstep` when `r2 <= 0.35 * 0.35 * 2.0` (avoids `sqrt` inside the un-vignetted center ~25% of pixels!).
  4. For `agx`, check fast polynomial/LUT approximation only if non-bit-exact is acceptable; bit-exact win is still skipping `encode_pixel` work on repeated pixels (already partially done via `plain && pixel == last.0` at line 1207 — extend run-caching to skip `tone_map` when `rgb` matches `last` even with bloom/post? Mostly helpful for flat backgrounds).
- **Affected Workloads**: Every CPU 3D render (`finish`), especially `toneMapping: "agx"` and `post` chains.
- **Determinism & Safety Notes**: Hoisting `srgb_curve()`, fusing point-wise `apply_post` stages (converting via exact u8 quantization boundary if parity with separate pass is required), and vignette `r2` early-out are 100% worker-count deterministic and bit-exact.

---

### OPT-23: Lens Distortion (`lens.rs`): Full-Screen Map Allocation, `Scene::clone()` per Motion-Blur Subframe, and `height` `Mutex`es
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/lens.rs:84-90` (`Bent::new` allocates a `width * height * 8` byte `Vec<[f32; 2]>` = 16 MB at 1080p / 64 MB at 4K, filled SINGLE-THREADED!)
  - `src/lens.rs:94-112` (`Bent::widen` calls `scene.clone()` for every motion-blur sample, deep-cloning `Vec<Object>` including all `InstancedMesh` `instances: Vec<Instance>`!)
  - `src/lens.rs:124-138` (`Bent::remap` uses `parallel::for_each` over `rows` -> creates `height` `Mutex`es and calls `texel()` with `f32::clamp` + `as usize` 4× per pixel!).
- **Exact Mechanism**: For radial distortion (`1 + r2 * (k1 + r2 * k2)`), evaluating `curve.source(at)` on the fly inside `remap()` takes ~5 FLOPs — far faster than writing and reading 16–64 MB of RAM through `Bent.map`!
- **Concrete Fix**:
  1. Remove `Bent.map` completely and evaluate `curve.source(Vec2::new(x, y) - reach) + middle` directly inside `remap()` in parallel across rows on the persistent thread pool (OPT-01) — saves 16–64 MB allocation + single-threaded build pass + RAM bandwidth!
  2. In `render_bent`, avoid cloning all `Scene.objects` if only camera/bloom/dof change (or share `objects` via `Arc` / borrow override struct in `render_radiance`).
- **Affected Workloads**: All scenes using `lens` (`radial` / `panini`), especially with `motionBlur`.
- **Determinism & Safety Notes**: 100% bit-identical.

---

### OPT-24: glTF Loader Overhead (`gltf_model.rs`, `gltf_buffers.rs`, `gltf_material.rs`)
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/gltf_model.rs:64-72, 160-163` (parses JSON into `serde_json::Value`, mutates it, then runs `serde_json::from_value(root)` into `gltf::json::Root` — double full JSON deserialization + full DOM clone/alloc!)
  - `src/gltf_material.rs:58-59, 84-93` (`TextureCache` uses `std::collections::HashMap` instead of `FxHashMap`, and clones the full `Texture` on insert into `self.decoded` even when only referenced once!)
  - `src/gltf_material.rs:213` (`document.textures().nth(index)` — O(N) linear iterator walk per surface map)
  - `src/gltf_model.rs:665` (`document.materials().nth(material)` — O(N) walk per variant)
  - `src/gltf_buffers.rs:48, 114, 117` (clones entire `primitive` and extension `Value` subtrees during meshopt/draco unpacking; lines 102–105 serialize `u32`/`u16` index vectors byte-by-byte via `flat_map(to_le_bytes)` instead of `bytemuck`/direct slice copy).
- **Exact Mechanism**: Loading large glTF/GLB models with many textures or Draco/Meshopt compression spends substantial CPU & peak RAM cloning textures and round-tripping JSON DOM trees.
- **Concrete Fix**:
  1. Share `TextureData` via `Arc` (OPT-02) so `TextureCache::decoded` never clones texel arrays; switch `TextureCache` maps to `FxHashMap`.
  2. Collect `textures: Vec<gltf::Texture>` / `materials: Vec<gltf::Material>` once (or slice index) instead of `.nth(index)`.
  3. Parallelize image decoding (`Texture::from_encoded*`) across distinct `gltf::Image`s in a model (deterministic because each image decodes independently!).
  4. In `gltf_buffers.rs`, avoid `.clone()` on `primitive` by taking/mutating in place, and write decoded index buffers via pre-sized `Vec::with_capacity` + `extend_from_slice(&val.to_le_bytes())`.
- **Affected Workloads**: First-frame load / cold cache of complex glTF/GLB assets (especially multi-texture, Draco, or Meshopt models).
- **Determinism & Safety Notes**: 100% bit-identical.

---

### OPT-25: Analytical Generators (`sky.rs`, `caustics.rs`, `fur.rs`): Redundant Trig (`cos(acos(x))`), `sqrt` in Voronoi Loops, and Single-Threaded Generation
- **Impact Tier**: B
- **Files & Exact Lines**:
  - `src/sky.rs:42-55, 82, 142` (`Sky::map` is single-threaded; calls `direction()` (`sin`/`cos` x2) per texel instead of precomputing per-row `theta` and per-column `phi`; line 142 computes `let sun_angle = view.dot(sun).clamp(-1.0, 1.0).acos();` and then `Perez::at` at line 82 computes `sun_angle.cos().powi(2)` — computing **`cos(acos(x))` THREE TIMES PER TEXEL**!)
  - `src/caustics.rs:29-57` (`caustics::texture` is single-threaded; `brightness()` computes 9 `at.distance()` (`sqrt`) + 36 `rem_euclid(6)` per pixel over 65,536 pixels!)
  - `src/fur.rs:39-68` (`Fur::coat` is single-threaded over up to `2048x2048 = 4.2M` pixels; computes 9 `distance()` (`sqrt`) + 18 `rem_euclid` + 3 `linear_to_srgb` (`powf`) per pixel!).
- **Exact Mechanism**: Procedural texture generators do unnecessary transcendentals inside 2D pixel loops on a single core.
- **Concrete Fix**:
  1. `sky.rs`: pass `cos_sun = view.dot(sun).clamp(-1.0, 1.0)` directly into `Perez::at(cos_view, sun_angle, cos_sun)` using `cos_sun * cos_sun` instead of `sun_angle.cos().powi(2)`; hoist row `theta` & precompute column `phi` trig; parallelize rows.
  2. `caustics.rs`: track `nearest_d2` and `second_d2` with `distance_squared` (0 `sqrt`s in the 3×3 loop, only 2 `sqrt`s at the end!), replace `rem_euclid(CELLS)` with simple `if x < 0 { x + CELLS } else if x >= CELLS { x - CELLS } else { x }` (since `x` is in `-1..=CELLS`!), and parallelize rows (plus cache via `derived_texture`, OPT-08).
  3. `fur.rs`: in `coat()`, replace `rem_euclid(density)` with branch wrap (`cell_x` is always in `-1..=density`), pre-reject neighbors where `d2 >= HAIR_RADIUS * HAIR_RADIUS` before calling `sqrt`, use the `srgb_curve()` LUT (`render.rs:1363`) instead of 3× `linear_to_srgb` (`powf`), and parallelize rows!
- **Affected Workloads**: Dynamic/animated skies, animated caustics gobos, and `fur` initialization.
- **Determinism & Safety Notes**: 100% worker-count deterministic; `caustics`/`fur` branch-wrap and `distance_squared` comparisons are bit-exact (except `sqrt(d2)` vs `Vec2::distance` which IS `distance_squared().sqrt()`!). `cos_sun * cos_sun` vs `acos().cos().powi(2)` is more accurate and ≤1 ULP.

---

## Tier C — Targeted & Secondary Optimizations

### OPT-26: Geometry Helpers (`geometry.rs`): `acos()` Per Edge in `edges()`, `sqrt()` in `weld()`, and Unreserved Hash Maps
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `src/geometry.rs:689` (`edges()`: `a.dot(b).clamp(-1.0, 1.0).acos().to_degrees() >= threshold_degrees` calls `acos()` on every interior edge instead of comparing `a.dot(b) <= cos_threshold`!)
  - `src/geometry.rs:825-849` (`weld()`: calls `positions[other].distance(position) <= near` (`sqrt`) instead of `distance_squared <= near * near`, and doesn't reserve `cells`!)
  - `src/geometry.rs:942, 978` (`split()` in Loop subdivision: `FxHashMap` `known` and `middles` created without `with_capacity_and_hasher`)
  - `src/geometry.rs:280-327` (`polygon()` ear clipping: no AABB quick-reject in `point_in_tri` and rescans all vertices instead of only reflex vertices).
- **Exact Mechanism**: Minor per-call CPU waste in mesh utility functions; `edges()` in particular is called every frame until OPT-08 caches it.
- **Concrete Fix**:
  1. Precompute `let cos_thresh = threshold_degrees.to_radians().cos();` once in `edges()` and test `a.dot(b) <= cos_thresh` (zero `acos()` calls!).
  2. Compare `distance_squared <= near * near` in `weld()` and pre-size `FxHashMap`s in `weld()` and `split()`.
  3. Track reflex vertex bitset/list in `polygon()` so ear testing only checks reflex vertices against the triangle AABB + `point_in_tri`.
- **Affected Workloads**: `Edges3D`, `subdivide`, `Polygon` primitives.
- **Determinism & Safety Notes**: 100% deterministic; `a.dot(b) <= cos_thresh` matches `acos().to_degrees() >= threshold` up to float boundary precision.

---

### OPT-27: CPU Path Tracer (`path/bvh.rs`, `path/denoise.rs`, `path/photons.rs`, `path/mod.rs`)
- **Impact Tier**: C (Tier A specifically for `quality: { mode: "path" }` scenes!)
- **Files & Exact Lines**:
  - `src/path/bvh.rs:78-107` (`Bvh::closest`: calls `node.entry(...)` on BOTH children (`first`, `first+1`) to order them, pushes BOTH unconditionally EVEN IF ONE OR BOTH MISSED (`None`), and then calls `node.entry(...)` AGAIN on pop! Literally **2x redundant ray-AABB tests** on every BVH traversal!)
  - `src/path/denoise.rs:90-143` (`denoise::filter`: allocates `height` `Vec<Value>`s + `.concat()` 5 times across 5 à-trous passes, spawns OS threads 5 times, calls `exp()` and `powi(64)` 25× per pixel × 5 passes = 125 `exp()`s per pixel, and runs pre/post normalization loops single-threaded!)
  - `src/path/photons.rs:34, 96-101` (`Photons::cells` uses `std::collections::HashMap` with SipHash instead of `FxHashMap` for **27 hash lookups per bounce** inside `gather()`!)
  - `src/path/mod.rs:116-143` (`Tracer::render` allocates `height` `Vec<Pixel>`s + `rows.concat()` + final `.collect()`; `point()` calls `perturb_normal` -> triangle-constant `uv_tangents` per ray hit!).
- **Exact Mechanism**: BVH traversal is the #1 hot spot of CPU path tracing; testing every child AABB twice and pushing missed children onto the stack wastes ~30–40% of traversal time. SipHash on 27 `[i32; 3]` lookups per bounce heavily penalizes caustic photon gathering.
- **Concrete Fix**:
  1. In `Bvh::closest`: only push children where `entry(child)` is `Some(t)` (pushing the farther one first with its `t` stored on the stack so pop checks `t <= reach` in 1 float compare without re-running `node.entry()`!). Also add `any_hit` (early-exit shadow ray traversal) for opaque shadow rays in `Tracer::transmittance`!
  2. Switch `Photons::cells` from `std::collections::HashMap` to `rustc_hash::FxHashMap` (already a crate dependency!).
  3. In `denoise::filter`: ping-pong two preallocated flat `Vec<Value>` buffers across the 5 passes (zero per-row `Vec` allocs or `.concat()`), run on the persistent thread pool (OPT-01), and precompute the 25-entry `distance` + `KERNEL[|dx|] * KERNEL[|dy|]` table!
  4. In `Tracer::render`: write directly into a preallocated `Vec<Pixel>` slice per row band (no `rows.concat()`).
- **Affected Workloads**: All CPU path-traced scenes (`quality: { mode: "path" }`), especially with `denoise: true` or `caustics: true`.
- **Determinism & Safety Notes**: All 4 fixes are 100% bit-identical across any worker count.

---

### OPT-28: Duplicate Validation & Miscellaneous Allocations (`scene.rs`, `render.rs`, `data.rs`, `obj.rs`, `icc.rs`)
- **Impact Tier**: C
- **Files & Exact Lines**:
  - `src/json.rs:1828` & `src/render.rs:150` (`ShaderMaterial::check` runs full WGSL comment-stripping + lexer TWICE per frame — once in `json.rs` and again in `render_radiance`!)
  - `src/data.rs:223-241` (`data::encode` runs single-threaded over 2M–8M pixels)
  - `src/obj.rs:54-65, 161` (`joined_lines` allocates a fresh `String` for EVERY line of an OBJ file even when no line ends with `\`, and `words` allocates a `Vec<&str>` on every line!)
  - `src/icc.rs:7-13` (`to_srgb` creates an ICC `ColorProfile` transform TWICE — once for the 216-pixel probe and a second time for the full image!).
- **Exact Mechanism**: Redundant work during parsing/loading and AOV data-pass encoding.
- **Concrete Fix**:
  1. Avoid re-allocating `String` in `obj::joined_lines` by returning `Cow<'_, str>` (`Cow::Borrowed(line)` when `!line.ends_with('\\')`) and parsing words directly via iterator / stack `[&str; 8]` for `v`/`vt`/`vn`/`f`.
  2. In `icc::to_srgb`, create the `moxcms` transform ONCE and reuse it for both `probe` and `rgba`.
  3. Parallelize `data::encode` across bands on the persistent thread pool (OPT-01).
- **Affected Workloads**: OBJ loading, ICC-tagged textures, AOV outputs (`depth`/`normal`/`objectId`/`matte`), custom shader validation.
- **Determinism & Safety Notes**: 100% bit-identical.

---

## Quick Prioritization Matrix (Highest ROI Implementation Order)

1. **OPT-01** (`parallel.rs` persistent thread pool + lock-free `for_each` + direct-write bands) — lifts *every* multi-threaded CPU frame immediately.
2. **OPT-02** (`Texture` `Arc<TextureData>` + cached `as_linear_data`) — eliminates 50–250 MB/frame allocations/conversions on every textured/PBR scene.
3. **OPT-04** (hoist triangle `uv_tangents`, precompute `Texture` `sin_cos`, division/fmod-free `wrap_linear`/`wrap_nearest`) + **OPT-05** (single-pass `shade_coated`, `Spot` basis precompute, early `nl`/range light cull, loop-invariant `smith` `nv_term`, skip zero-weight IBL) — massive per-pixel speedup across all shaded frames.
4. **OPT-03** (`raster.rs` `draw_tile` 2x2 quad at `samples==1`, incremental edges/barycentrics, Hi-Z `Occlusion` fix, tile-triangle reject) + **OPT-06** (`shadow.rs` SIMD incremental span rasterizer + visible-part-only `clip_positions`).
5. **OPT-08** + **OPT-09** (per-frame caching for Text3D/fur/decals/edges/caustics/data-URIs, stack-clipped AABB-culled decals, per-component ear-clip/monotone `extrude::cover`) — 10x–50x wins on Text3D, fur, decals, and static-geometry animations.
6. **OPT-10** + **OPT-11** + **OPT-12** + **OPT-13** + **OPT-14** (direct-write tiles, single-mip skip at integer levels, volume OBB/bitmask/envelope, god-rays early-out/linear dist, precomputed DOF/SSAO linear depth).
7. **OPT-07** (streaming `serde` `DeserializeSeed` in `json.rs`), **OPT-15** (parallel `sdf_to_mesh` + AABB pruning), **OPT-16** (shared static `Mesh` buffers + parallel `Affine3A` skinning), **OPT-17** (TLS-free `noise2d_with_perm` + parallel `procedural`), **OPT-18**–**OPT-28**.
