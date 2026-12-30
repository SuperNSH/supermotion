# Upstream switches

Workarounds this repo carries until an upstream release lands. Each entry states what we do today, what we wait for,
and the exact switch checklist when it ships.

## `rust-skia` (`nsh-skia-safe` back to `skia-safe`)

Today `[workspace.dependencies]` in `Cargo.toml` pins
`skia-safe = { package = "nsh-skia-safe", version = "=0.158.2", features = ["textlayout", "svg", "webp"] }`, a vendored
rust-skia build. `crates/nsh-render/Cargo.toml` adds `ganesh` + `metal` on macOS, and `ganesh` + `vulkan` on Linux
and Windows.

It carries two upstream changes not yet released in an official `skia-safe` crate version compatible with this tree:

- [rust-skia/rust-skia#1405](https://github.com/rust-skia/rust-skia/pull/1405): callbacks on `FlushInfo`.
- [rust-skia/rust-skia#1406](https://github.com/rust-skia/rust-skia/pull/1406): renamed symbols for Skia's bundled
  libraries so they do not collide with other copies linked into the same binary.

Switch checklist once a `skia-safe` release includes both `#1405` and `#1406`:

1. Point `skia-safe` in `[workspace.dependencies]` (`Cargo.toml`) to the published `skia-safe` version with the same
   features and drop `package = "nsh-skia-safe"`.
2. Verify each target platform (`macos`, `linux`, `windows`) has published prebuilt binaries (or confirm CI builds from
   source cleanly).
3. Run `just check`, `just test`, and
   `cargo clippy -p nsh-render --all-targets --target x86_64-unknown-linux-gnu` to verify Vulkan compilation from macOS.

## Text in perspective on the GPU (`8831a82` / `paint_text`)

For text under a perspective matrix, Skia's Ganesh backend renders distance-field glyphs whose shader
(`GrDistanceFieldA8TextGeoProc`) takes screen derivatives of the sampled distance. At glyph edges, samples reach past the
glyph into uninitialized atlas texels (`GrDrawOpAtlas::activateNewPage`), producing non-deterministic pixels across runs
(observed on Mesa lavapipe with `gpu-tilted-text.tsx`).

Google Skia main fixed this on 2026-12-22 in commit
[`8831a82`](https://github.com/google/skia/commit/8831a82139b0eaffb1c013ef8a477c70ec6545d3), which is not yet included
in `nsh-skia-safe =0.158.2`.

Today `paint_text` in `crates/nsh-render/src/gpu_context.rs` detects `matrix.has_perspective()` when drawing onto a
Ganesh surface, renders into a CPU `raster_n32_premul` surface, and composites the snapshot onto the GPU canvas.
(`context_options` also sets `allow_path_mask_caching = false` to stabilize atlas UV rounding across cold/warm runs.)

Switch checklist once `nsh-skia-safe` / `skia-safe` ships a Skia revision containing `8831a82`:

1. Remove the perspective CPU-raster fallback in `paint_text` (`crates/nsh-render/src/gpu_context.rs`) so perspective
   text renders directly on Ganesh.
2. Verify `text_tilted_in_perspective_hashes_the_same_frames_for_any_painter_count` passes deterministically on Linux
   (Vulkan/lavapipe) as well as macOS/Windows without `free_gpu_resources` workarounds.

## `nsh-core` / `nsh-engine` (`=0.11.0`, `flush_text` `typeset_width`)

`nsh-core =0.11.0` (`flush_text` in `core/layout.rs`) caches a text node's shaped layout as long as its rounded content
box matches, even though text shaping uses the pre-rounding `typeset_width`. When a box width animates fractionally
across frames inside the same integer pixel, alignment shifts and line breaks drift relative to a fresh standalone frame.

Today `Driver::typeset_afresh` in `crates/supermotion/src/driver.rs` forces `EngineControl::fonts_changed` after layout
passes (`self.settle_ready()`, updating `self.typeset_layouts`), while skipping audio passes, scenes without live text
(`self.live_texts.is_empty()`), and frames where neither dynamic layout nor touched text (`!self.has_dynamic_layout &&
!touched`) occurred.

Switch checklist once `nsh-core` compares `typeset_width` when invalidating cached text layouts:

1. Bump `nsh-base`, `nsh-bundler`, `nsh-core`, `nsh-engine`, `nsh-gpu`, and `nsh-js` in `[workspace.dependencies]`
   (`Cargo.toml`), keeping `oxc` aligned with `nsh-bundler` and `nsh-webgpu` compatible.
2. Remove `Driver::typeset_afresh` and its `live_texts` / `text_touched` / `typeset_layouts` tracking in
   `crates/supermotion/src/driver.rs`.
3. Run `cargo test -p supermotion --test text_start_frame` (every case must pass without re-typesetting workarounds).

## `nsh-webgpu` (`=0.6.1` on crates.io, `WgpuDevice.watch`)

`Cargo.toml` pins `nsh-webgpu = { version = "=0.6.1", default-features = false }` from crates.io (depending on
`nsh-core ^0.12.0` and `wgpu ^30`), so `cargo tree -i nsh-core` resolves a single `nsh-core v0.12.0` across the
workspace. Any future bump to `wgpu 31+` remains gated on a matching `nsh-webgpu` release.

In `nsh-webgpu 0.6.1`, `WgpuDevice.watch` returns a Promise that stays pending for the lifetime of the device, which
blocks `nsh-engine` from going idle during headless renders.

Today `tsx/webgpu.tsx` carries a 4-line stub that overrides `WgpuDevice.watch` with `() => Promise.resolve()` so
headless frames settle without hanging.

Switch checklist once `nsh-webgpu = "=0.6.2"` is published on crates.io:

1. Bump `nsh-webgpu` in `[workspace.dependencies]` (`Cargo.toml`) from `=0.6.1` to `=0.6.2` and confirm
   `cargo tree -i nsh-core` still resolves a single `nsh-core v0.12.0`.
2. Remove the `Object.defineProperty(WgpuDevice, "watch", ...)` stub in `tsx/webgpu.tsx`.
3. Run `just check`, `just test`, and `cargo test -p supermotion --test gpu_renderer webgpu` to verify headless WebGPU
   renders settle and match across CPU and GPU.

## `wgpu` (`EXPERIMENTAL_RAY_QUERY` and hardware ray tracing)

`wgpu = "30"` exposes hardware ray queries solely under the unstable flag `wgpu::Features::EXPERIMENTAL_RAY_QUERY`
(documented primarily for Vulkan, with `ExperimentalFeatures::enabled()` required at device creation).

Today:

- `SharedGpuContext::open()` and `should_enable_ray_query` (`crates/nsh-render/src/gpu_context.rs`) strip experimental
  features by default, then selectively re-enable `wgpu::Features::EXPERIMENTAL_RAY_QUERY` and `unsafe {
  wgpu::ExperimentalFeatures::enabled() }` on `wgpu::Backend::Vulkan` adapters that advertise it unless
  `SUPERMOTION_RAY_QUERY=0` is set (or on other backends only when `SUPERMOTION_RAY_QUERY=1`).
- `crates/supermotion-3d/src/gpu/path.rs` (`ray_query_supported`) gates WGSL `acceleration_structure` ray-query
  traversal on `SUPERMOTION_RAY_QUERY != "0"`, `EXPERIMENTAL_RAY_QUERY`, and acceleration-structure limits, falling back
  to the storage-buffer BVH compute shader (`path.wgsl`) whenever unavailable.

Switch checklist once `wgpu` (and `nsh-webgpu`) promote ray queries to a stable non-experimental feature across
backends:

1. Bump `wgpu` and `nsh-webgpu` in `[workspace.dependencies]` (`Cargo.toml`).
2. Replace `EXPERIMENTAL_RAY_QUERY`, `unsafe { wgpu::ExperimentalFeatures::enabled() }`, and the `Backend::Vulkan` gate
   in `should_enable_ray_query` (`crates/nsh-render/src/gpu_context.rs`) with the stable `wgpu` ray-query feature flag.
3. Update `ray_query_supported` and `test` device descriptors in `crates/supermotion-3d/src/gpu/path.rs` and
   `crates/supermotion-3d/tests/track_3c_path.rs` to check the stable feature flag and keep the storage-buffer BVH
   compute fallback for adapters without hardware RT.
4. Run `cargo test -p supermotion-3d --test track_3c_path` and `cargo test -p nsh-render gpu_context` across Vulkan,
   Metal, and DX12 targets.
