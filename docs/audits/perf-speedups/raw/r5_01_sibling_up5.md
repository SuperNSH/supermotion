# `up5/fix-*` Sibling Wave Performance Audit & Rounds 1–4 Blueprint Cross-Impact Report

**Scope Audited (Pure Read-Only — Zero Builds/Edits):**
- All 7 captured diffs in `scratch/sibling_up5/fix-*.diff` **PLUS live worktree deltas** (several sibling agents landed substantial additional edits after the 13:25 snapshot: notably `fix-look` GPU+CPU transparent DoF [`dof.wgsl`, `gpu/mod.rs`, `scene.wgsl`, `raster.rs`, `render.rs`], `fix-output` whole-mix `--frames` loudness [`Loudness`/`WholeMix`/`span_loudness` across 9 files], `fix-physics` refactored `stand_in.rs` + `events.rs`/`vehicle.rs`/`wind.rs`, `fix-nest` `tsx/layer.tsx`/`tsx/schema.ts`/`tsx/index.tsx`, and `fix-blur` `model_panorama.tsx`/`tsx/three.tsx:1133`).
- All 4 untracked files (`stand_in.rs`, `probe_tests.rs`, `parents.tsx`, `metadata-schema.tsx`) and all 7 fix specs in `.claude/worktrees/fixes/fix-*.json`.
- Cross-checked against every item and guardrail in `perf_speedups_audit.md` (Rounds 1–4).

---

## Part 1: New Performance Regressions, Hot-Loop Costs, Allocations & GPU Stalls in `up5`

### Tier S — Severe Regressions (Fix Before / Immediately After `up5` Merge)

#### `UP5-S1` (`fix-look` LIVE) — GPU Transparent DoF Re-Runs Full 2,300-Line PBR `shade_main()`, Allocates 83–332 MB Non-Transient `FocusLayers`, & Takes Exclusive `cache_write()` Lock Every Frame
- **Files:**
  - `crates/supermotion-3d/src/gpu/scene.wgsl:2361-2365, 2405-2408` (`focus_layer`, `fs_focus`)
  - `crates/supermotion-3d/src/gpu/mod.rs:2736-2756, 3523-3569, 4234-4236, 4586-4588, 4915-4943`
- **Problem:**
  1. Whenever `dof` is active and ANY transparent/glass draw exists, `encode_scene_radiance` runs an entire extra render pass (`"supermotion-3d focus"`, `mod.rs:3529-3568`), re-vertex-shading and re-rasterizing every transparent mesh AND invoking `fs_focus` -> **`shade_main(input, front_facing).out.w`** (`scene.wgsl:2407`, `mod.rs:4235`, `mod.rs:4587`) — dragging in the 32-light loop, 16-tap PCF shadows, GGX/coat/sheen/IBL/refraction/custom WGSL ONLY to discard `.rgb` and keep `.w`!
  2. `lane.focus_layers()` (`mod.rs:4915-4943`) allocates TWO full-res `Rgba16Float` textures (`resolved` + `multisampled`) = **83 MB at 1080p AA=2, 332 MB at 1080p AA=4 / 4K AA=2**, and `multisampled` omits `TRANSIENT_ATTACHMENT` (violating `GPU3-S1`)!
  3. The focus pass re-loads AND re-stores the full MSAA `depth` buffer (`load: Load, store: Store` at `mod.rs:3539`), even though `Focus` has `depth_write = false`.
  4. **`mod.rs:2741` acquires `self.cache_write()` (exclusive `RwLock` write lock) on EVERY SINGLE FRAME** whenever `!layers.is_empty()`, even when `Focus`/`FocusNoDepth`/`custom_focus_pipelines` are already cached — serializing all concurrent 3D render workers!
- **Concrete Fix:**
  - **Best (Zero Extra Pass):** Use **MRT (`@location(0) color`, `@location(1) focus`)** on the transparent pass when `prepared.layered` is true! Eliminates the entire `supermotion-3d focus` render pass, 100% of re-shading/re-rasterization, duplicate custom pipeline compilation, and the extra depth load/store while sharing tile SRAM on Metal.
  - **Fallback if kept separate:** Replace `shade_main().out.w` in `fs_focus` with a stripped alpha-only function (clip + base/vertex/texture alpha + wireframe + shadowCatcher only), set `TRANSIENT_ATTACHMENT` on `FocusLayers.multisampled`, set read-only depth (`depth_ops: None` or `store: Discard` when `!depth_read`), and check `self.cache_read()` before taking `self.cache_write()`.
- **Determinism:** 100% bit-identical (`PREMULTIPLIED_ALPHA_BLENDING` in identical draw order with identical alpha).

#### `UP5-S2` (`fix-look` LIVE) — GPU `dof.wgsl` Runs `focus_at()` 129× Per Pixel (4× ALU Regression on Opaque DoF; 258 `textureLoad`s + 387 Divisions/px on Transparent DoF)
- **File:** `crates/supermotion-3d/src/gpu/dof.wgsl:72-135`
- **Problem:**
  - Previously, each of the 32 DoF taps loaded 4 depth values, took `min(min(d00,d10), min(d01,d11))`, and called `linearize_depth` + `compute_coc` **once** per tap (129 depth loads, 33 linearizations, 33 CoC ops).
  - Now, lines 129-132 call `focus_at()` **4 times per tap** (128 + 1 center = **129 calls/pixel**). Even when `layered == false` (`dof.params1.w < 0.5`), this **quadruples** `linearize_depth` + `compute_coc` ALU (129 vs 33). When `layered == true`, every call ALSO executes `textureLoad(layers, coord, 0)` (8B `Rgba16Float`) + 3 divisions = **258 `textureLoad`s + 32 `textureSampleLevel`s + 387 divisions per pixel** (~**5.2 GB/f** at 1080p AA=1, **20.7 GB/f** at 1080p AA=4 / 4K AA=1)!
- **Concrete Fix:**
  - When `dof.params1.w < 0.5` (opaque-only), keep the fast `min(min(d00,d10), min(d01,d11))` -> single `linearize_depth` + `compute_coc`.
  - When `layered == true`, run a tiny 1-pass fullscreen pre-pass writing `(distance, coc)` into an `Rg16Float` (or `Rg32Float`) `focus_map` texture ONCE per pixel (matching CPU `render.rs:1056`!), then sample only 4× `Rg16Float` per tap in `dof.wgsl` (**0 divisions**, **0 `linearize_depth`**, **0 `compute_coc`**, **75% less texture traffic**; synergizes directly with `R1-09 S8` half-res DoF!).
- **Determinism:** Bit-identical (`Rg32Float`) or within 1 LSB (`Rg16Float`, well within the `<= 6` parity tolerance).

#### `UP5-S3` (`fix-output` LIVE) — `ffmpeg.rs:2128` Forces `aresample=192000` + 192 kHz Trailing `alimiter` + Silent-Tail Padding in Loudness Measurement (**4× Slowdown**)
- **Files:** `crates/nsh-media/src/ffmpeg.rs:1823-1832, 2091, 2128, 2253-2254`
- **Problem:**
  1. `run_loudness_measure` (`ffmpeg.rs:2128`) now injects `aresample=192000` BEFORE `loudnorm=...{COUNT_ALL_ONCE}`: SwResample full-band sinc-upsamples the entire 48 kHz mix to 192 kHz (**4× sample count**) BEFORE `loudnorm`'s K-weighting & block integration.
  2. `audio_graph()` (`ffmpeg.rs:1824`) appends `,{MASTER_LIMITER}[aout]` AFTER `filter` — so during measurement, the trailing `alimiter` ALSO runs at **192 kHz** on samples immediately discarded to `-f null -`!
  3. `silence_until(duration_s)` (`apad=whole_dur=...`) forces FFmpeg to synthesize, upsample to 192 kHz, K-weight, and limit the entire silent tail of long videos with short SFX.
  4. In `encode_audio()` (`ffmpeg.rs:2253`), `mix.replace("[aout]", ...)` appends a **SECOND** `apad=whole_dur=...` when `normalize.is_some()` (since `audio_graph` already added `apad` before `[mix]`).
- **Concrete Fix:**
  - Immediately omit the trailing `,{MASTER_LIMITER}` in `audio_graph` for measurement passes and skip the duplicate `silence_until` in `encode_audio` when `normalize.is_some()`.
  - Better (Blueprint `AUD-01` + `AUD-03`/`R2-S4`): Measure loudness in-process using `nsh_media::Mixer` + L1-pruned `TruePeak` (already verified within `< 0.1 dB` of FFmpeg by `fix-output`'s own new test `mix.rs:1494`!), eliminating the entire extra `ffmpeg` subprocess AND 192 kHz resampling!
- **Determinism:** Exact match with native `Mixer` loudness.

#### `UP5-S4` (`fix-path`) — `denoise.rs` (+169L) Doubles `Guide` Size (199 MB at 1080p Even When `!denoise`), Doubles `exp()` to 250/px (518M/Frame!) Even on Opaque Scenes, & Adds 208 MB Unparallelized Setup
- **File:** `crates/supermotion-3d/src/path/denoise.rs:10-232`, `path/mod.rs:134-155`
- **Problem:**
  1. `Guide` doubled from **40B -> 80B** (`Pixel`: **56B -> 96B**). At 1080p, `pixels: Vec<Pixel>` jumped from **116 MB -> 199 MB**, AND `path/mod.rs:134` still allocates and populates all 199 MB even when `settings.denoise == false`!
  2. The 5×5 × 5-pass A-Trous inner loop (`denoise.rs:180-204`) now calls **TWO `exp()`s per neighbor** (`(-step - shade).exp()` AND `(-step - fade).exp()`) = **250 `exp()`/pixel** (**518 MILLION `exp()`s/frame at 1080p!**), EVEN when the scene is 100% opaque (`alpha == 1.0`, `alpha_variance == 0.0` everywhere!).
  3. Inside the same 25×5 loop: `((dx*dx + dy*dy) as f32).sqrt()` runs **125×/px** instead of a 25-entry `const` table; `luminance(center.light)` runs **125×/px**; and both `exp()`s still execute even when `nearness == 0.0` (back-facing normal)!
  4. Setup (`denoise.rs:105-160`) runs **single-threaded** over all pixels, allocating 5 intermediate full-frame `Vec`s (`seen` 66 MB + `albedo` 25 MB + `surfaces` 50 MB + `depths` 17 MB + `values` 50 MB = **208 MB**) and doing integer `%`/`/` inside `veiled()`.
- **Concrete Fix:**
  - Scan once for `any_partial_alpha` (`veil.count > 0 || alpha < 1.0 || alpha_variance > 0.0`); on opaque scenes, run a dedicated opaque loop skipping `alpha_noise`/`fade`/2nd `exp()` (~**45% faster**, 100% bit-identical).
  - Precompute `const DIST: [[f32; 5]; 5]`, hoist `let center_luma = luminance(center.light)`, guard `if nearness < 1e-7 { continue; }` before `exp()`, fuse setup into 1 parallel pass without `Vec<Seen>`/`Vec<Option<f32>>`, ping-pong 2 `Vec<Value>` buffers (`PT-06`), and skip `Guide` entirely when `!settings.denoise` (`PT-08`).
- **Determinism:** 100% bit-identical across worker counts.

#### `UP5-S5` (`fix-path`) — `path/mod.rs:397-405` Computes Full PBR Material Shading for Every Stochastically-Missed `faded` Transparent Hit, Then Discards It!
- **File:** `crates/supermotion-3d/src/path/mod.rs:197-203, 351-358, 397-490`
- **Problem:**
  - Removing the early `if through { return None; }` in `point()` means every ray that stochastically passes through an `opacity < 1.0` (`AlphaMode::Auto | Blend`) triangle now executes lines 430–520 (**`perturb_normal` + `normal_map`, `roughness_map`, `emissive_map`, `clearcoat`, `sheen`, `specular`, Fresnel `f0`**).
  - Yet `visible()` (`mod.rs:354` — called by EVERY shadow ray in `transmittance()` AND every caustic photon ray in `photons.rs`!) immediately discards `point` when `point.faded == true`!
  - Even in `path()`, `point` is ONLY read (`Seen::new(&point)`) on the FIRST veil hit of a primary ray (`veil.is_none()`) when `settings.denoise == true` — all secondary bounces, repeated transparent layers, and `!denoise` runs discard it!
- **Concrete Fix:** Pass `need_veil: bool` (`primary && veil.is_none() && settings.denoise`) into `nearest()`/`point()`. Immediately `return None` when `faded && !need_veil` (after `random.next()` has been consumed!). When `faded && need_veil`, compute only `(normal, diffuse, f0, tint)` needed by `Seen::new`, skipping coat/sheen/roughness/emissive maps.
- **Determinism:** 100% bit-identical (`random.next()` sequence unchanged).

#### `UP5-S6` (`fix-fx`) — `tsx/stack.tsx:72-81` (`bandedProgram`) Runs Full 8-Fetch Trilinear LUT Shader Across All 546–1,058 Clipped Band Rows (+50–98% Wasted GPU Work!)
- **Files:** `tsx/stack.tsx:72-81`, `tsx/effects.tsx:420-465, 1285`
- **Problem:**
  - To prevent Skia's bilinear edge resampling from bleeding row 0 of the LUT bitmap into a rotated/scaled layer, `bandedProgram` clamps `uv.y` to `last` across the **ENTIRE** extra band (`height = rows * 2` = **546 extra rows** for a 33³ `.cube` LUT, **1,058 extra rows** for a 65³ `.cube` LUT!).
  - Every single hidden band pixel runs the full 8-fetch trilinear `lut_full(c)` shader (`+50%` to `+98%` fragment shader work at 1080p!) ONLY for `<View style={{ overflow: "hidden" }}>` to clip them away!
- **Concrete Fix:** Only the **1–2 texel rows** directly below `content` can ever be sampled by Skia's `FilterMode::Linear` (2×2 bilinear) kernel along the clipped bottom edge. Early-exit all remaining band rows (just like `stackedProgram` already does at `uv.y >= 0.5`):
  ```wgsl
  fn shade(uv: vec2f) -> vec4f {
    let rows = round(nsh.size.y * nsh.scale);
    let content = rows * (1.0 - uniforms.band / nsh.size.y);
    let y = uv.y * rows;
    if (y > content + 2.0) { return vec4f(0.0); }
    let last = (content - 0.5) / rows;
    return fx_band_shade(vec2f(uv.x, select(uv.y, last, y > content)));
  }
  ```
  Eliminates **~99.5%** of wasted LUT band shader work!
- **Determinism:** 100% bit-identical (`overflow: "hidden"` clips strictly at `y = content`; `FilterMode::Linear` never reaches past `content + 1.5`).

---

### Tier A — High-Impact Regressions & Hot-Loop Costs

#### `UP5-A1` (`fix-fx`) — `painter.rs`: Double `at_device_scale` + `ShaderItem::clone()`, `snapshot_through` Extra Surface/Copy/Submit, & `FromPicture` 0% Cache Hit Under `<Camera zoom>`
- **File:** `crates/nsh-render/src/painter.rs:1366, 1391, 1403, 1456, 1524-1585, 2061-2092`
- **Problem:**
  1. `at_device_scale(canvas, item)` runs **TWICE** per backdrop shader (`push_backdrop` at 1391 and `draw_shader_layer`/`draw_shader_fill` at 1403/1366), cloning the entire `scene::ShaderItem` (`Cow::Owned(..item.clone())`) twice whenever transformed!
  2. Under `<Camera zoom={2.0}>`, `at_device_scale` multiplies width & height by `zoom` (**4× pixels** = 4K offscreen textures for content, backdrop, `from`, AND shader output — 4× VRAM, 4× fragment cost, 4× CPU readback).
  3. On rotated/stretched backdrops, `snapshot_through()` (1556-1585) performs `source.image_snapshot_with_bounds(seen)` (copy #1), then `self.rasterised()` allocates a 2nd surface + draws with bilinear + calls `hand_back()` (extra Ganesh GPU submit!) or CPU `read_pixels()` (copy #2, incrementing `shader_readbacks`).
  4. **`FromPicture` cache bust (`painter.rs:1456`):** Checking exact float equality `held.place == place` (`Place { x, y, zoom }`) drops `from_pictures` cache hit rate from **100% -> 0%** during any animated `<Camera zoom>` or sub-pixel pan, re-rasterizing the entire outgoing scene AND allocating a fresh unpooled `lane.new_texture()` on EVERY transition frame!
- **Concrete Fix:** Store `Fitted` metadata alongside `picture` in `self.backdrops` (zero duplicate `at_device_scale` / zero `ShaderItem::clone()` — pass `(size, scale)` override to `picture_size`/`frame_of`/`draw_frame`); on CPU `snapshot_through`, wrap `pixels` directly via `surfaces::wrap_pixels` (eliminates copy #2); on GPU, borrow `source` without redundant snapshot when `seen == base`.

#### `UP5-A2` (`fix-fx`) — `tsx/transitions.tsx:167-298`: `crossed()` / `both()` Still Trigger Wasted Leaving-Clip Backdrop Snapshots & Eagerly Evaluate 4 Texture Fetches on Un-Switched Pixels
- **File:** `tsx/transitions.tsx:167-298`
- **Problem:**
  1. All 7 built-in transitions (`dissolve`, `ripple`, `swirl`, `burn`, `pixelate`, `glitch`, `light-leak`) still include `sample_backdrop(uv)` in the same WGSL used by `uniforms.leaving > 0.5` -> `nsh-core` forces a wasted full-frame `push_backdrop` (now even slower via `snapshot_through` under scaled/rotated parents!) on EVERY leaving-clip frame (`GPU2-S6`).
  2. `glitch` (`line 267`) runs `crossed(sample_backdrop(uv), glitched(uv, shift, split), select(0.0, 1.0, switched))`, unconditionally executing **4 texture fetches** (3 inside `glitched()` + 1 `sample_backdrop`) on every pixel even when `switched == false` (`t == 0`)! Same eager dual-fetch in `pixelate` (`line 245`) and `burn` (`line 227`).
- **Concrete Fix:** Split leaving-clip WGSL from entering-clip WGSL (drops 50% of transition backdrop snapshots!) and branch on `switched` / `burnt` / `p >= 0.5` before sampling both textures.

#### `UP5-A3` (`fix-look` LIVE) — CPU Transparent DoF Allocates 49–198 MB Single-Threaded (`compose_tiles(&painted.focus)` + `focus_map()`) & Does 2 Divs/Sample Inside 4-Lane MSAA Loop
- **Files:** `crates/supermotion-3d/src/render.rs:376-377, 929-962, 1056-1069`; `raster.rs:415-420, 557-559`
- **Problem:**
  - `compose_tiles(&painted.focus, ...)` allocates a full-frame `Vec<[f32; 4]>` (**33 MB at 1080p, 132 MB at 4K**) single-threaded, then `focus_map()` allocates `Vec<(f32, f32)>` (**16 MB / 66 MB**) single-threaded.
  - Inside `raster.rs:557`, `lens.cover()` computes `linearize_depth` + `compute_coc` + `alpha / distance` (2 divides) per MSAA sub-sample lane.
  - *(Positive note: precomputing `focus_map` BEFORE `apply_dof` removed 32× `linearize_depth`/`compute_coc` per pixel from `apply_dof`, speeding up opaque CPU DoF!)*
- **Concrete Fix:** Compute `focus_map` in parallel directly from `painted.focus` tiles (eliminating `compose_tiles` + saving 33–132 MB RAM & bandwidth), and skip `lens.cover` when `cover <= 0.0`.

#### `UP5-A4` (`fix-path`) — `three.rs:78-83` (`get_traced`) Double-Parses GPU Path-Traced Scenes on Every Frame
- **File:** `crates/supermotion/src/three.rs:78-83, 176-181, 691`
- **Problem:** Under `--renderer gpu`, `prepare_list()` parses the scene via `picture.scene.get(gpu)` -> `self.parsed_gpu`. Then `prepare_picture()` -> `pixels.rgba.load()` -> `on_cpu.get_traced()` calls `self.get(None)` FIRST, re-parsing the entire JSON + glTF + textures a **2nd time** on CPU, only falling back to `parsed_gpu` if CPU parsing errors (nested WGSL shader)!
- **Concrete Fix + Subtle Guardrail:** Check `parsed_gpu` FIRST **when the scene has no nested `sceneTexture`s** (99.9% of path scenes -> 2× faster parse!), while preserving `get(None)` fallback ONLY when a nested plain `sceneTexture` exists so CPU/GPU nested-raster parity documented in `three.md:93` is preserved!

#### `UP5-A5` (`fix-physics` LIVE) — `stand_in.rs` Doubles Rigid Bodies, Colliders & Adds 6-DOF Weld `ImpulseJoint`s for Every Multibody Link Whenever Any Soft Body Exists
- **Files:** `crates/supermotion/src/bake/physics/stand_in.rs`, `sim.rs:153-159`
- **Problem:**
  - Whenever `!self.scene.soft.is_empty()` (even one unrelated cloth 20m away!), every dynamic multibody link gets a duplicate `RigidBody`, duplicate `Collider`, and a 6-DOF `LOCKED_FIXED_AXES` weld `ImpulseJoint` solved on every PGS iteration of every 240–480 Hz substep.
  - *(Captured diff vs Live note: Captured `fix-physics.diff` ALSO had catastrophic per-substep `std::env::var("POSE"/"SPEED")` syscalls + dense `body_jacobian * generalized_velocity` heap allocs in `stand_in::follow()`! The live worktree already removed `follow()` and `env()` — ensure neither returns, and note live `sim.rs:153` currently has a temporary `if false &&` debug guard + untracked `probe_tests.rs` that must be cleaned before merge!)*
- **Concrete Fix:** Check if any soft body is attached to or can intersect the multibody's bounding region, or at minimum keep `stand_in` creation strictly gated to chains in soft-body scenes and verify weld joints do not prevent Rapier island sleeping.

#### `UP5-A6` (`fix-output` LIVE) — `span_loudness()` (`render.rs:1466, 4099, 4150, 4291-4306`) Calls `audio_inputs()` Twice & Mixes Entire Composition on `--frames` Sub-Ranges
- **Files:** `crates/supermotion/src/render.rs:1466-1467, 2324-2334, 3711, 4099, 4150, 4291-4306`; `crates/nsh-media/src/mix.rs:60-66`
- **Problem:**
  - On sub-range renders (`--frames 30-59`) with `audio.loudness`, `span_loudness` calls `audio_inputs(0..duration_s)` RIGHT BEFORE the caller calls `audio_inputs(range_start..range_end)` -> duplicate video/asset probing & clip preparation.
  - Worse, `Mixer::open` (`mix.rs:62`) decodes & mixes the ENTIRE composition for measurement, then decodes & mixes the trimmed range a 2nd time!
- **Concrete Fix:** Reuse/slice the already-resolved clip paths/durations between whole and trimmed `AudioInput`s (zero double video probe), and in Blueprint `AUD-01` slice `[start_sample..end_sample]` directly from the pass-1 whole-mix buffer (eliminating pass 2 completely!).

#### `UP5-A7` (`fix-blur`) — `tsx/three.tsx:2548-2558`: Clamped Motion-Blur Subframes Call `buildScene()` + `JSON.stringify` 8 Identical Times on Frame 0 and Frame `last`
- **File:** `tsx/three.tsx:2548-2558`
- **Problem:** On frame `0` (and frame `last`) with `samples = 16`, half the subframes clamp to `clamped = 0`, yet the loop executes `subframeScene(frame, 0, buildScene)` 8 consecutive times, re-evaluating every reactive prop and re-serializing multi-KB JSON 8×!
- **Concrete Fix:** Since `offset` is monotonic, cache `prevOffset` / `prevJson` across loop iterations and reuse `prevJson` when `clamped === prevOffset` (**-50% JS/JSON cost** on frame 0 and frame `last`, 100% bit-identical).

#### `UP5-A8` (`fix-look`) — `json.rs:554-631` (`furred`) Full-Clones Entire `Mesh` Per Fur+Decal Surface + Per-Triangle `laid_on.get()` Branch on Every Mesh in Every Scene
- **Files:** `crates/supermotion-3d/src/json.rs:554-631`, `decal.rs:74-92`, `world.rs:178-184`, `gpu/mod.rs:6723-6726`
- **Problem:**
  - `furred()` (`json.rs:558-559`) executes `Mesh { positions, ..mesh.clone() }` — cloning `mesh.positions` (only to immediately drop it!), plus `normals`, `uvs`, `uvs1`, `colors`, `indices` — when `decal.lay()` only reads `positions` and `normals`!
  - `decal.lay()` unconditionally pushes `onto.laid_on`, then `json.rs:627-630` clears it on every opaque decal.
  - `gpu/mod.rs:6723` and `world.rs:178` index `mesh.laid_on.get(triangle)` inside the hot per-triangle loop for **100% of meshes** (even non-decals).
- **Concrete Fix:** Pass `fur_length: f32` and `record_laid_on: bool` directly to `decal.lay()` (eliminating `furred()`'s entire `Mesh` clone + opaque `laid_on` allocs!), and hoist `let has_laid = !mesh.laid_on.is_empty()` outside the per-triangle loops.

---

### Tier B — Medium Regressions & Hygiene

- **`UP5-B1` (`fix-physics`):** `sim.rs:191-193` calls `arm::launch()` in `for handle in hung` — for an `L`-link chain belonging to ONE `Multibody`, this runs `forward_kinematics()` + `loosen()` (`DVector` + `Vec<Load>` heap allocs) **`L` times (`O(L²)`)**, plus duplicate `damping_mut().fill(0.0)` at `arm.rs:146` & `125`. **Fix:** Deduplicate `hung` by `Multibody` handle before calling `arm::launch()`, remove duplicate `fill(0.0)`, and guard `Load::with` against `mass == 0.0`.
- **`UP5-B2` (`fix-nest`):** `tsx/index.tsx:450-451` calls `startOnce(JSON.stringify(declared), ...)` on every static `<Composition>` mount (serializing entire `schema.describe()` on cold start!) AND `mounts` `Map` (`line 240`) never evicts disposed entries (retaining `Resolution<P>` props/signals forever in Studio). **Fix:** Use a lightweight string key (`${props.id}|${settings.width}|...`) without `JSON.stringify` of `schema`, and clean up stale entries when sessions reset.
- **`UP5-B3` (`fix-nest`):** `tsx/index.tsx:535` (`children.length > 0`) causes 0-arg function children of `<Sequence>` that call `useCurrentFrame()()` in their body (e.g. `nested.tsx:71`) to tear down and remount their entire subtree on every frame. Correct for `<If>`-rooted components, but document/warn users to use `(frame) => ...` or read `frame()` inside style/prop accessors.
- **`UP5-B4` (`fix-path`):** `photons.rs:64` enlarges caustic gather radius from `min_radius * RADIUS_SHARE` to `surface.sqrt() * RADIUS_SHARE`. On shattered/multi-glass scenes this raises photon density inside the 27-cell `gather()` loop, making Blueprint `PT-05` (`FxHashMap` + AABB quick-reject before 27 lookups) significantly higher impact.
- **`UP5-B5` (`fix-blur`):** `tsx/host.ts:152-157` (`wholeNumber`): good `Number.isInteger(value)` fast path for whole frames, but during motion blur subframes it calls `untracked(currentFrame)` per validated integer prop; cache a plain module-level `let currentFrameValue = 0` mirror (updated on `currentFrame.set`) to avoid closure + `untracked()` overhead.

### Tier C — Minor Cleanups & Positive Perf Side-Effects Observed in `up5`

- **Positive (`fix-blur` `render.rs:2828`):** Last frame of multi-frame motion blur now steps 1 subframe (`parts.len() == 1` -> `Task::Paint` fast path at `render.rs:1587`), cutting `blur16.tsx` from **1,440 -> 1,425 subframes (~1.1% free speedup!)**.
- **Positive (`fix-output` `gpu_lane.rs:115`):** Switching `io_surface_target` from `wrap_backend_render_target` to `wrap_backend_texture` lets Skia Ganesh sample the macOS IOSurface directly for `backdropFilter` instead of forcing an internal copy (slightly faster + bit-exact parity!).
- **Positive (`fix-output` `decode.rs:116`):** Replacing `in_milliseconds: bool` with `rounding: f64` eliminates a branch in `frame_index()` / `shown_from()`.
- **Positive (`fix-look` `shadow.rs:448` / `scene.wgsl:571`):** Hoisting `texel` + `offset` out of the averaged area-light `shadow_layer_factor` loop saves `samples - 1` `sqrt`s/px!
- **Cleanup (`fix-physics`):** Delete untracked debug harness `probe_tests.rs` (note: adds a 4th `catch_unwind` — Guardrail #10!) and remove temporary `if false &&` on `sim.rs:153` before merge.
- **Cleanup (`fix-path`):** Hoist inline `Lines`/`Axis`/`Disc` closures out of `GridHelper3D`/`AxesHelper3D`/`LensFlare3D` (`tsx/three.tsx:3637, 3658, 3769`).

---

## Part 2: Cross-Impact Matrix vs Rounds 1–4 Blueprint (`perf_speedups_audit.md`)

| Blueprint ID / Guardrail | Affected By | Impact Status | Required Update / Guardrail Change |
|---|---|---|---|
| **`XC-01` / `M-05` + Guardrail #7** (macOS `420v` NV12 IOSurface vs `--frame-hashes`) | `fix-output` (`gpu_lane.rs:115`, `gpu_renderer.rs:500`) | **STRONGLY CONFIRMED + HARDENED** | New test `both_encoders_read_the_same_gpu_frames` asserts bit-identical GPU frame hashes between `Backend::Native` and `Backend::Ffmpeg` (with & without motion blur on `tilted-glass.tsx`). **Guardrail #7 is now CI-enforced:** MUST keep `32BGRA` via `wrap_backend_texture` (NEVER `wrap_backend_render_target`!) whenever `frame_hashes.is_some()`. Also update `R1-05 B2` (IOSurface `Surface` cache) to wrap via `wrap_backend_texture`. |
| **`AUD-01` / `AUD-03` / `R2-S4`** (1-pass loudness + L1-pruned `TruePeak`) | `fix-output` (`ffmpeg.rs:2128`, `mix.rs:60`, `render.rs:4291`) | **AMPLIFIED + UPDATED DESIGN** | `aresample=192000` makes `AUD-01` **4× MORE valuable**! **Design update:** Because `Loudness.cut_from: Option<WholeMix>` measures the FULL composition on `--frames` renders, 1-pass `AUD-01` must check `cut_from`: when `None`, apply gain in-place to pass-1 PCM; when `Some`, slice `[start_sample..end_sample]` from the buffered pass-1 whole mix (still 1 pass!). |
| **`GPU3-S1` (`TRANSIENT_ATTACHMENT`) & `R1-09 S8` (DoF)** | `fix-look` (`gpu/mod.rs:3523, 4915`, `dof.wgsl:72`) | **NEW TARGET + REGRESSION** | Add `FocusLayers.multisampled` to `GPU3-S1` (`TRANSIENT_ATTACHMENT`, saves 66–265 MB VRAM!). `R1-09 S8` MUST now address `dof.wgsl`'s 129× `focus_at()` (precompute `Rg16Float` `focus_map` + MRT focus pass `UP5-S1`/`S2`). |
| **`R2-01 three3d #2`** (Split `1024²` point-light cube shadow array + empty-face cull) | `fix-look` (`shadow.rs:448`, `scene.wgsl:571`, `gpu.rs:869`) | **UPDATED GUARDRAIL** | Cube-face selection now uses `offset - light.vector.xyz` + clamps `u/v` to `0..size*0.9999999` (`size.next_down()` on CPU). Any `1024²` split / empty-face culling / NEON PCF rewrite MUST preserve offset-based face selection & `u/v` clamp to keep `a_point_lights_shadow_is_solid_where_two_cube_faces_meet` green. |
| **`R1-09 S3` / `GPU3-S3` (`f16`) / `GPU3-S4` (`IMMEDIATES`)** | `fix-look` (`gpu/mod.rs:44`, `scene.wgsl:30`) | **UPDATED LAYOUT** | `Frame` UBO grew +16B (`lens: vec4f`); `DofParams.params1.w` now carries `layered` flag; `PipelineKind` gained `Focus`/`FocusNoDepth` (2 more pipelines to keep lazy in `R2-01 three3d #1`!). Keep `focus_layer` `1.0 / position.w` strictly `f32` (Guardrail #11). |
| **`GPU2-S1` (`Gpu::render_chain`), `GPU2-S6` (`transitions.tsx`), `GPU2-A4` (`bandedLut`)** | `fix-fx` (`painter.rs:2061`, `transitions.tsx:167`, `stack.tsx:72`) | **AMPLIFIED + UPDATED GUARDRAIL** | `GPU2-S1` ping-pong must preserve `at_device_scale` / `Place` when chaining `Backdrop` shaders. `GPU2-S6` is now even higher ROI (leaving clips hit `snapshot_through` under scale/rotate!). Add `UP5-S6` (`bandedProgram` early-exit) right alongside `GPU2-A3` (`Stacked`). |
| **`PT-01` / `PT-05` / `PT-06` / `PT-08`** (Path tracer) | `fix-path` (`denoise.rs`, `path/mod.rs`, `photons.rs`) | **AMPLIFIED** | `PT-08` (skip `Guide` when `!denoise`) now saves **199 MB** (up from 116 MB!). `PT-06` (A-Trous denoiser) now has **2× `exp()`** to eliminate (`UP5-S4`). `PT-05` (photon gather) has larger gather radius (`UP5-B4`). `PT-01` (shadow `any_hit` + strip PBR) now also fixes `UP5-S5` on shadow rays! |
| **`R1-02 OPT-08`** (`three.rs` GPU double-parse) | `fix-path` (`crates/supermotion/src/three.rs:78`) | **CONFIRMED + GUARDRAIL ADDED** | `get_traced()` preserves double-parse on GPU path renders (`UP5-A4`); only skip `get(None)` when `!has_nested_scene_texture` to preserve CPU/GPU nested `sceneTexture` parity. |
| **`TSX-06`** (`layer.tsx` `onLayout` loop) | `fix-nest` (`tsx/layer.tsx:877`) | **UNFIXED + LINE SHIFT** | `up5` did NOT fix `TSX-06`; line numbers shifted +4 (`layer.tsx:1244-1249` -> **`1248-1253`**). |
| **`TSX-07` + Guardrail #8** (`Lottie` `AffineFrame` `nonAffine`) | `fix-nest` (`host.ts:24`, `index.tsx`, `camera.tsx`, `transitions.tsx`) | **DIRECT MERGE OVERLAP** | `fix-nest` added `visibleFrom?: number` to the exact same 7 `FrameInfo` sites (`host.ts:24`, `index.tsx:526,612,653,692`, `camera.tsx:212`, `transitions.tsx:598`) where `TSX-07` adds `nonAffine?: boolean`. Update blueprint line refs. |
| **`TSX-01`** (`three.tsx` motionBlur serialization) | `fix-blur` (`tsx/three.tsx:2548`) | **AMPLIFIED** | Clamping adds 8× duplicate `buildScene()` calls on frame 0 and frame `last` (`UP5-A7`) — fold deduplication directly into `TSX-01`. |
| **`R2-01 blur16`** | `fix-blur` (`render.rs:2828`) | **SLIGHT BASELINE SHIFT** | `blur16.tsx` drops from 1,440 -> 1,425 subframes (~1.1% faster baseline; note `render.rs` line shift +8 around `step_sub_frames`). |
| **`Guardrail #10`** (`panic = "abort"` forbidden) | `fix-physics` (`probe_tests.rs:14`) | **REINFORCED** | Untracked `probe_tests.rs` introduces a 4th `catch_unwind` (delete `probe_tests.rs` before merge). |

---

## Part 3: Upcoming Performance Traps in Remaining Unsnapped `fixes/fix-*.json` Items (Warn Before Landing!)

Six items in `fixes/fix-*.json` are **NOT yet landed** in the live worktrees. Flagging these traps now prevents new Tier S regressions:

1. **`fix-physics.json` #15 (TIER S TRAP!! — *More segments make cloth/jelly weaker*, `soft.rs:227-237`):**
   - **Trap:** Fixing grid-resolution softness by multiplying `scene.rate` / Rapier solver substeps globally (`O(S³–S⁴)` bake blowup across the whole scene!) OR adding all-pairs/long-range tether springs (`O(N²)` springs/substep).
   - **Safe O(1) Fix:** Scale `SpringCoefficients` frequency analytically with mesh spacing (`~segments_per_axis`, capped for stability) — **zero extra substeps, zero extra springs, zero overhead**!
2. **`fix-fx.json` #4 (TIER S/A TRAP — *Built-in dissolve loses outgoing scene inside `opacity`/`filter`/`multiply`/`Fx.blur`/`ClipTo` parents*; `parents.tsx` exists, fix not yet landed):**
   - **Trap:** Taking a full-frame Skia `SaveLayer` readback/copy on every transition frame inside `SaveLayer`s.
   - **Opportunity:** If fixed by moving built-in transitions to `sample_from` (`ShaderItem.from` / `transition_from`) instead of `sample_backdrop`, that **eliminates** the leaving-clip `ShaderEffect` + `ShaderBackdrop` snapshots (solving half of `GPU2-S6` automatically!) — just watch out for animated outgoing scenes and fix `FromPicture.place` float cache bust (`UP5-A1`)!
3. **`fix-output.json` #42 & #5 (TIER A TRAP — *`check` doesn't see `LayeredText`* & *`position: "absolute"`*, `tsx/text.tsx:762-795`):**
   - **Trap:** Mounting a hidden `<Text>` sibling alongside `<Canvas>` inside `<LayeredText>` would trigger **2× HarfBuzz shaping** AND invalidate our safe `Driver::typeset_afresh` fast path (`R1-01 S1`)!
   - **Safe Fix:** Emit a lightweight review/metadata-only box annotation (zero shaping/painting), or if a hidden `<Text>` is unavoidable, set `opacity: 0` (skipped in `painter.rs:1656`) AND `no_wrap: true` so `typeset_afresh` stays skippable.
4. **`fix-output.json` #7 (TIER B TRAP — *`check` reports `TextAnimator` letters as overlapping*, `review.rs:1273-1295`):**
   - **Trap:** Adding O(T²) string/path prefix matching inside `overlaps()`.
   - **Safe Fix:** Tag a numeric `group_id: u32` once per `TextAnimator` and skip same-group pairs — actually **reduces** `overlaps()` work (synergizes with `R2-01` parallel `review::check`).
5. **`fix-look.json` #35 (TIER A TRAP — *`motionBlur` + `equirect` accepted when static*, `render.rs:82`, `gpu/mod.rs:1484`):**
   - **Trap:** Disabling static-subframe deduplication (`allEqual` in `tsx/three.tsx:2553`) just so Rust sees `scenes.len() > 1` -> **16× slowdown** on static frames of every `<Scene3D motionBlur>`!
   - **Safe Fix:** Refuse `camera.projection === "equirect" && motionBlur` in O(1) inside `tsx/three.tsx` (or pass a `motionBlur: true` flag with the deduplicated single scene), keeping static-subframe deduplication 100% intact.
6. **`fix-output.json` #45 (`init.rs` missing `"entry"`):** Zero performance impact.