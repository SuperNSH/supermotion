# Path tracing on the graphics card

Built in `3db08e82`; what is left is listed in [weak-spots.md](../weak-spots.md). `<Scene3D quality={{ mode: "path" }}>` under `--renderer gpu`
runs a WGSL compute tracer (`crates/supermotion-3d/src/gpu/path.rs` and `path.wgsl`) that walks our own BVH from storage
buffers, or uses hardware ray queries where the device has `Features::EXPERIMENTAL_RAY_QUERY`. The CPU tracer in
`crates/supermotion-3d/src/path/` is the reference and draws every scene the GPU tracer cannot.

`PathFallbackReason` in `gpu/mod.rs` names why a frame went to the CPU. `SUPERMOTION_STRICT_GPU=1` turns that into an error.
Still on the CPU:

- `caustics`, a `lens`, light maps (gobos) and `LightProbe3D`.
- A `Light` with `only` or `except`. The mask would have to move into `path.wgsl`.
- Materials with `aoMap`, `alphaMap` or the extra surface maps, and with `anisotropy`, `iridescence` or `dispersion`.
- Frames larger than the device's storage buffer limit.

To watch:

- WGSL has no 64-bit integers in its core, and the CPU tracer seeds its random numbers with a `u64`.
- Windows resets a card after about 2 s of one submission, so samples and rows need several submissions.
- Frames stay the same for any worker count, and close to the CPU's picture by the limit the raster renderers are held to.
