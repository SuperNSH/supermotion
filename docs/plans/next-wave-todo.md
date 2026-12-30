# Next Performance Wave & Remaining Caveats

Persisted tracker of Neon-verified optimization opportunities, deferred compatibility items, known test/environment caveats, and false positives to avoid re-investigating. Last updated after `v0.2.1` (`578700ae`).

## Completed Baseline (`v0.2.0` / `v0.2.1`)

- Headless Linux `.init_array` NVIDIA Vulkan ICD hook (`nsh-render/src/vulkan_icd.rs`, `supermotion-3d/src/gpu/icd.rs`).
- `gpu_yuv.rs` AB-BA deadlock fix (`lock_queue()` before `decode_upload_pool()`).
- `ssao.wgsl` Naga `enable subgroups;` crash fix (`gpu/mod.rs` passes `use_subgroups = false`).
- `supermotion-3d/src/gpu/`: **S4** (`OpaqueNoCoat*`, uniform-safe `dpdx`/`dpdy` gate, `wrapped_index`/`sample_placed`, `shadow_mask` early exit, `roughness == 1.0` sky skip), **S5** (`blake3` static `Bvh`, geometry buffer, and RT `BLAS`/`TLAS` cache), **S8** (pooled `rays`/`volume` BGs, analytic `lens.wgsl`, hoisted `dof.wgsl`, `volume.wgsl` pre-`fbm` early-outs + bitwise wraps), **S14** (Vulkan-only `samples > 1` `unclipped_fs_entry` + `scene_clipped` key fix).
- `nsh-render`: macOS `LottieScene::render_on_gpu` Metal canvas lock + `flush_surface_submit()`, `Shape::WorldPath`, cached Lottie `RuntimeEffect`s, bounded cross-frame `skia_resident` LRU (`32`), `expression.js` prototype getters + `new Function`, `text.rs` O(1) ASCII `utf16_slice` + `hash_attributed` + `ShapedCache` LRU, bounded `LayoutTracker` (`256`) + `MAX_CACHED_SEMAPHORES` (`128`), derived `skia_vk_version`.
- `nsh-media` & `bake`: Linux `/dev/dri` QSV/VAAPI auto-probe gate, bounded `Converter`/`ToneCurve` caches + persistent `WorkerPool` + `ROW_SCRATCH`, single-buffer strided RGBA-to-NV12 (`yuv.rs`), `gridSim` persistent `GridPool` + `smoke.rs` row/interior fast paths + buffer swaps, `physics` reused `mpsc` channels + `WindScratch`/`ArmScratch`.
- Compatibility & showcases: 30+ glTF/OBJ/STL/PLY fixes, `svg_motion` (#23/#25 CSS geometry & `rrect`/#26/#27/#28), `review`/`mcp` `--fps` overrides, `captions` speaker bridge / Windows-1252 / VTT message, `timespec` digit/date scene names, `chamferBox` + 4-scene artistic overhaul (`ripples`, `sakura`, `mecha`, `oil-painting`), CI clippy/typecheck/fixture fixes.

---

## Next Performance Wave (To-Do)

### A. GPU & 3D (`supermotion-3d`, `nsh-render`)

- [ ] **S2 — Fuse `gpu_blend` resolve into zero-copy targets:** Write Y/U/V or BGRA directly into macOS 420v/BGRA IOSurface storage textures and Linux Blackwell pitched external NV12 buffers instead of resolving into RGBA8 `BlendBuffers.target` and running a second compute pass (`painter.rs`, `gpu_lane.rs`, `gpu_blend.rs`, `gpu_yuv.rs`).
- [ ] **S6 — Wire existing GPU compute skin/morph pipelines:** `gpu/mod.rs` already has compute skinning/morph code unused in production poses (`model.rs` allocates fresh `Arc::new(mesh)` per posed frame and `water.rs` rebuilds per time). Key geometry cache by content/pose digest or update persistent dynamic vertex buffers in place.
- [ ] **S15 — 1-pass GPU equirect stitcher & ring-slice motion-blur batching:** Replace N+1 submits/copies in equirect and motion-blur ring-slice paths.
- [ ] **S1 — Narrow `three.rs` `lock_queue` to submit-only:** Release `shared.lock_queue()` before CPU prepare and `read_image`/poll waits while preserving lock order (`metal_canvas_lock` -> `lock_ganesh_queue`). Root-cause 1-LSB startup drift before changing `GpuRenderer::encoding` mutex.
- [ ] **S7 / S16 — Expand `gpu_filter` & optimize filter atlas / shared layer cache:** Enable `gpu_filter` for single-frame animated filtered layers (currently blend-only), bucket filter jobs by size, cache filter plans, lift `max_delta > 39` shared-memory cutoff where safe, pre-hash `SharedLayerCache`, and avoid full-size export/materialize copies + redundant clears. Investigate whether Vulkan `hand_back_readonly` `SyncCpu::Yes` can be replaced safely with timeline/per-consumer sync.
- [ ] **S3 — Optimize `gpu_blend.wgsl` hot kernel:** Replace 64 KB `linear_to_srgb` random gather with an exact compact 2-level table preserving byte parity; precompute reciprocal for `blend.total` and specialize opaque/alpha-255.
- [ ] **S8 (deferred) — Fuse point-only `post` into `tone`:** Skip `post_source` when only point ops (contrast/saturation/vignette/grain/LUT) are active (note `TONE_BYTES` is already 128 B and `tone.wgsl` is concatenated into `rays.wgsl`). Also convert LUT upload to `Rgba16Float` with branchless tetrahedral fetch, add `Rgba8UnormSrgb` view for halation, use `textureGather` in `dof.wgsl`, hardware bilinear in `rays.wgsl`, hardware 3D sampler (`R16Float`) + projected AABB scissor in `volume.wgsl`, and precompute contact-blur weights.
- [ ] **S5 (remaining) — Path-tracer traversal & atlas:** Shrink `path.wgsl` traversal stack (`BVH_STACK_CAP = 64`) to reduce local-memory spills on NVIDIA, move atlas/env lookups to hardware-sampled `texture_2d_array`, and batch >128 samples per encoder where safe.
- [ ] **S10 / S11 — Pipeline cache & IOSurface texture caching:** Debounce/async-save Vulkan `wgpu::PipelineCache` writes; cache IOSurface-backed `MTLTexture` imports with pool-safe eviction on macOS.
- [ ] **S4 (remaining) — `sample_placed` hardware filtering:** Evaluate `Rgba8UnormSrgb` views / `textureSampleLevel` where parity holds.

### B. CPU Scene Stepping & Bundle Analysis (`supermotion`, `nsh-render`)

- [ ] **Cache `Bundle` analysis with `OnceLock`:** Compute `user_code_regions`, `bundle_can_parallel_step`, `bundle_has_dynamic_layout`, and `TimelinePlan` once per `Bundle` instead of re-cloning and re-parsing OXC per `Driver`/worker.
- [ ] **AST/scope-aware parallel disqualifiers & `TimelinePlan`:** Replace raw substring checks (`Promise`, `async`, `playbackRate`, `onLayout`, `premountFor`, `Scene3D`, `RuntimeShader`, `Lottie`) and shadowed-local `PurityScan` false hits with scope-aware AST checks (preserve `_$cond`/temporal guards).
- [ ] **`driver.rs` per-frame overhead:** Filter non-layout `ViewStyle` mutations before triggering `typeset_afresh` / `work_counts()`; cache `spring_settle_seconds` and return `Color::rgba` directly in `eval_color_spec`; replace `SettleState` mutex with atomics and reuse `work_counts` slot; gate `control.frame()` on `sink.frame_wanted`; borrow `CompositionMeta` instead of deep-cloning per frame; recycle pending/sink batch `Vec`s; combine `StepWindow` mutex ops.
- [ ] **Re-tune `parallel_driver_count`:** Revisit `(cores / 4).clamp(4, 8)` cap on 8–16+ core machines once `step_ms` profiling is updated.

### C. CLI Startup, Remote Assets & Materialization (`supermotion`)

- [ ] **Share `Arc<Bundle>` per CLI command:** Compile once across `run_render`, `run_still`, `run_frames`, `studio_document`, `timespec`, and `review` (currently up to 5× rolldown/oxc compiles).
- [ ] **Single pre-bundle graph walk:** Merge `check_legacy_threejs`, `tailored_index`, and `gl_transition_use` into one traversal with borrowed `Token<'a>` slices; avoid extra full-code copies in `wrap_audio_pass_imports`; spill raw source map to scratch until first error.
- [ ] **Lean CLI startup:** Parse `Cli::parse()` on the main thread and defer `Extensions::default()` / `nsh_base::registry()` / `nsh_webgpu` module init + 16 MiB engine thread spawn to commands that need them (keep `prepare_vulkan_icd()` pre-thread-spawn via `.init_array`). Reuse parsed `nsh.json` across `runner::delegate` and compile.
- [ ] **Shared `ureq::Agent` & DNS cache (`remote.rs`):** Reuse one agent across downloads/retries, dedupe `get`/`get_bytes`, parallelize independent image/font fetches, and cache validated DNS resolutions keyed `host:port`. **Security invariant:** keep `.proxy(None)`, `.max_redirects(0)`, per-hop `check_address`, and cap `Content-Length` preallocation (e.g. 256 KiB).
- [ ] **Cache indexing & font discovery:** Build a key->path index per media cache dir (avoid `read_dir().find(...)` per URL); parse only font `name` tables + cache family->path index instead of reading full `.ttf`/`.otf` bytes; return `&'static` slice from `bundled_faces()` and deduplicate by hash; defer system `FontMgr` creation in `FontSet::new` until first lookup/fallback.
- [ ] **Materialized & asset tracking:** Add generator version to `sfx_file` key and skip WAV synthesis on hit; memoize `resolve_stills` by path+stamp+params; optimize `Reads::note` (skip `std::path::absolute` when already absolute, use `HashSet`/`RwLock`).
- [ ] **Concurrent `doctor` probes:** Run `ffmpeg`/`ffprobe`/encoder/filter probes concurrently and avoid full GPU context creation just for adapter info.
- [ ] **Image cache RSS accounting (`nsh-render/src/images.rs`):** Account for parsed SVG DOM/render memory and enforce a shared/global byte budget across stores.

### D. Media & Bake Remaining (`nsh-media`, `supermotion/src/bake`)

- [ ] **Specialize `bake/grid.rs` `record`:** Match `ParsedRule` outside the cell loop to eliminate per-cell `dyn Rule::level` calls.
- [ ] **`planes.rs` & `apple/video.rs`:** Vectorize `tone_mapped_row` (AVX2/NEON) and reuse `CVPixelBuffer` plane scratch / expose zero-copy biplanar path.
- [ ] **Native zero-copy auto-selection (`encoder.rs`):** Prefer native Apple/NVENC zero-copy when renderer supplies GPU frames and codec/container match, with explicit fallback.
- [ ] **Apple VT passthrough (`apple.rs`):** Make H.264 `pskip_state` parsing lazy/cached without copying full sample `Vec`; attach buffer tags once per pool buffer; replace sleep-polling with readiness notification; reuse `apple/pcm.rs` scratch.
- [ ] **NVENC direct (`nvenc_direct.rs`):** Convert RGBA fallback directly into pitched scratch (skip temp `nv12` `Vec` copy), embed slot lease without extra `Arc`, reuse `completed_slots`, `write_vectored` for IVF header+payload, keep CUDA context bound per worker thread, fast atomic `Ready` check in `wait_gpu`.
- [ ] **Audio mix (`mix.rs`, `duck.rs`, `master.rs`, `stretch.rs`):** Open each `Source` once across shape + loudness measurement + render; specialize no-FX blocks and compute per-block gain/ramps in `duck.rs`; hoist/SIMD resampler taps; avoid `clear+resize` zero-fill before copy.
- [ ] **Decode & physics misc:** Cache configured HW `VideoSource` per reader/path in `decode.rs` and add mid-stream HW->CPU retry on failure; preallocate `physics.rs` point buffer and cache tear topology/IDs until a tear event; reuse `gstreamer.rs` bytes buffer; replace `windows.rs` sleep-polls with event/condvar; enlarge Linux pipe capacity check in `ffmpeg.rs`.

### E. Upstream-Audit Safety & Debt

- [ ] **`webgpu_views.rs:125`:** Route lazy readback `device.queue.submit` through `SharedGpuContext::lock_queue()`.
- [ ] **macOS WebGPU `Bgra8Unorm` zero-copy:** Support `Bgra8Unorm` borrowing in `webgpu_views.rs` / `gpu_lane.rs` (currently `Rgba8Unorm`-only).
- [ ] **`PRESENTED`/`DRAWN` cleanup:** Replace raw pointer keys with unique monotonic IDs and evict VRAM entries cleanly.
- [ ] **`fonts.rs:367` & ICC:** Handle `PathVerb::Conic` in curve flattening; walk PNG/WebP/JPEG chunks in `embeds_icc_profile`.
- [ ] **Refresh `docs/plans/upstream-switches.md`:** Record `PersistentCacheHandle`/`vk_pipeline_cache`, derived `skia_vk_version` (verified on A100 Vulkan), `.init_array` pre-main ICD setup, and the future `nsh-webgpu` Vulkan queue-lock hook.

---

## Remaining Caveats, Polish & Deferred Items

### Visual & Determinism Caveats
- [ ] **`oil-painting` GPU 1T vs 4T determinism (`crates/supermotion/tests/golden_bench.rs`):** Currently `#[ignore]`d on live frame-0 hash divergence (`e17a7526` vs `1b5d1c72`). Root-cause and re-enable.
- [ ] **`oil-painting` lighthouse placement (`examples/showcase/oil-painting.tsx`):** Shift `lhX` slightly right (`0.82` -> `~0.855`) so the tower base sits squarely on the grassy cliff meadow instead of meeting the horizon just left of the peak.
- [ ] **`mecha` multi-angle visual check:** Verify `Extrude3D`/`Lathe3D`/`Tube3D` intersections and volumetric plume brightness from rear/side azimuth extremes and on hardware RT/NVENC GPUs (Blackwell/macOS).

### Deferred Compatibility Items
- [ ] **`svg_motion` #24 (`transform.rs`, `value.rs`):** Wire `UnitContext { viewport, font_size, root_font_size }` on `Page` to resolve `em`/`ex`/`rem`/`vw`/`vh`/`ch` cleanly in transforms and mixed-unit interpolation.
- [ ] **`svg_motion` #25 (`bounds.rs`):** `<text>`/`<tspan>`/`<textPath>` tight bounds (requires font access passed into `MovingSvg::read`).
- [ ] **glTF/material clamps #1 & #14 (`gltf_material.rs`, `gltf_model.rs`, `scene.rs`):** Decide whether to move the `0.04` GGX roughness floor into shaders and relax spot `outerConeAngle` `89°` clamp / reject `inner >= outer` (update matching expectations in `tests/gltf/materials.rs` and `tests/refraction.rs`).
- [ ] **glTF/material #11 (`scene.rs`):** `Material::check` keeps `ior`/`thickness`/`attenuationDistance` gated on `transmission != 0.0` because `tests/refraction.rs:267-272` explicitly asserts unused volume fields are accepted; validation runs on the glTF loader path.

### Test & Environment Caveats
- [ ] **`golden_bench.rs:209` on no-NVENC GPUs (A100/H100/H200):** Fails 3/7 on A100 because `Hardware::Auto` logs the expected `"no NVENC-capable GPU detected... falling back to software encoder"` warning. Decide whether to pass `Hardware::Software` for timing-schema tests or allow that specific non-NVENC notice.
- [ ] **`install.rs` as `root` (Colab):** 4/11 fail when running as `root` because `install.sh` installs to `/usr/local/bin/supermotion` instead of `$HOME/.local/bin/supermotion` (passes on non-root hosts/CI).
- [ ] **`registry.rs` (`follow_card_keeps_an_emoji_initial_whole` & 3 heavy matrix tests):** Fails emoji comparison on containers without a system color emoji font (both `🚀` and `🐱` render identically as `.notdef`); 3 matrix tests exceed 300s in debug mode.
- [ ] **`find.rs` (`an_exact_name_ranks_first`):** Runs every entry name through unoptimized debug `Finder::find` and exceeded 300s on Colab `a100`.
- [ ] **Local macOS verification (post-battery):** `v0.2.0`/`v0.2.1` ran full tests + `clippy -D warnings` on Linux `a100` and pushed to GitHub CI, but local macOS `just test` and `cargo clippy` were skipped while on battery (especially verify `#[cfg(target_os = "macos")]` `LottieScene::render_on_gpu` lock/`flush_surface_submit` and NEON `yuv.rs`).

---

## Invariants (Do Not Break)

- `remote.rs` SSRF protections: keep `.proxy(None)`, `.max_redirects(0)`, per-hop `check_address`, and cap `Content-Length` preallocation.
- `prepare_vulkan_icd()`: keep single-threaded pre-main `.init_array` + `Threads == 1` check (never call `set_var` after threads spawn).
- Lock order: `metal_canvas_lock` -> `lock_ganesh_queue` -> `decode_upload_pool`.
- Code comments: zero banned comments; only single-line lowercase `why:` for external facts and machine-read lines (`// SAFETY:`). Zero added `#[allow(...)]`.

## Filtered False Positives (Do Not "Fix")

- `PRESENTED`/`DRAWN` pointer-key ABA race (`Weak` keeps `ArcInner` alive — still worth switching to monotonic IDs for cleanliness).
- `gpu_view.rs` staging buffer device-key bug (singleton device).
- `apple.rs` scalar fill on Apple Silicon (already NEON).
- `gpu_blend` subgroup packing (overstated / hazard).
- Replacing `linear_to_srgb` lookup table with `pow` (breaks byte parity).
- Removing `GpuRenderer::encoding` mutex blindly (1-LSB startup drift).
- Lifting `samples == 1` guard for `unclipped_fs_entry` on Metal (quad-diagonal drift).
- `svg_motion` #29 `dur="0s"` becoming `indefinite` (matches SVG 1.1 / SMIL spec).
