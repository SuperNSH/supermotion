# Path tracing on the graphics card

Not started; listed in [weak-spots.md](../weak-spots.md). `<Scene3D quality={{ mode: "path" }}>` traces on the CPU only, with `--renderer gpu` too, so a card's ray
tracing cores are not used. An 8 second scene at 1280x720 was estimated at about 26 minutes on a Ryzen 5 5600H laptop.
The code is `crates/supermotion-3d/src/path/`: the tracer, its BVH, the denoiser and the photons for caustics.

Steps, each usable on its own:

1. A WGSL compute tracer that walks our own BVH from storage buffers, for Metal, Vulkan and DX12. It draws what the CPU
   tracer draws, with the same seed, samples and bounces. A scene it cannot draw goes to the CPU as today.
2. Hardware ray queries where the device has them (`Features::EXPERIMENTAL_RAY_QUERY` in wgpu 30, which documents Vulkan
   only), with step 1 as the fallback.

To watch:

- WGSL has no 64-bit integers in its core, and the CPU tracer seeds its random numbers with a `u64`.
- Windows resets a card after about 2 s of one submission, so samples and rows need several submissions.
- Frames stay the same for any worker count, and close to the CPU's picture by the limit the raster renderers are held to.
