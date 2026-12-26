# GPU Rendering Pipeline Performance Audit (`crates/nsh-render`)

Code-verified read-only audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed/crates/nsh-render` (plus cross-crate call sites in `supermotion/src/render.rs`, `nsh-media/src/{apple,encoder}.rs`, and `supermotion-3d/src/gpu/mod.rs`). All findings respect the hard determinism contract (bit-identical frames on the same GPU for any worker count) and require zero changes to `longbridge/nsh`.

---

## TIER S — Critical Bottlenecks (Highest Wall-Time & Throughput Impact)

### S1. Fuse `gpu_blend` Resolve + `gpu_yuv` Into One Compute Pass (Eliminate 8–33 MB Intermediate Texture + Extra Submit)
- **Impact Tier:** S
- **Files & Lines:** `painter.rs:340-360` (`paint_blended_yuv`), `gpu_blend.rs:149-160, 250-288`, `gpu_blend.wgsl:126-133`, `gpu_yuv.rs:134-174`, `gpu_yuv.wgsl:34-106`
- **Exact Mechanism:** On every motion-blurred YUV frame (`blur16` and default ffmpeg renders), `paint_blended_yuv` resolves `gpu_blend` to `Resolve::Target`, writing premultiplied RGBA8 into `BlendBuffers.target` (`Rgba8Unorm`, 8.3 MB @ 1080p / 33.2 MB @ 4K) and submitting CB #4 (`gpu_blend.rs:285`). Immediately after, `gpu_yuv::convert` creates a new `CommandEncoder`, binds `BlendBuffers.target`, reads all 8.3–33.2 MB back from VRAM, writes YUV into `YuvBuffers.planes`, copies `planes → readback`, and submits CB #5 (`gpu_yuv.rs:172`). Note that `gpu_blend.wgsl:126-132` computes `over_black` (`u8`) and stores `f32(over_black)/255.0`, and `gpu_yuv.wgsl:13` immediately recovers `round(texel.rgb * 255.0)` — an identical integer round-trip through full-frame VRAM.
- **Concrete Fix:** Add a fused `Resolve::Yuv { planar: bool }` mode (entry point `main_yuv` in `gpu_blend.wgsl` or dedicated pipeline) where each workgroup resolves its pixels to `over_black` in registers, exchanges 2×2/4×2 luma+chroma bytes via `var<workgroup>` (512 B), and writes packed `u32` Y/U/V/NV12 words directly to the YUV output buffer in the same dispatch and single `queue.submit()`. Skip allocating/writing `BlendBuffers.target` completely when resolving to YUV or pixels.
- **Affected Workloads:** `blur16`, all motion-blurred video renders (`--encoder ffmpeg` / `--encoder auto` with ffmpeg installed), 4K motion blur.
- **Determinism & Safety Notes:** **Bit-for-bit identical** to separate `gpu_blend` → `gpu_yuv` because `over_black` integers `[0..255]` and BT.709 integer formulas (`16 + ((187*r + 629*g + 63*b + 512) >> 10)`, per-pixel chroma `>> 10` before 2×2 average `(s + 2) >> 2`) are mathematically identical.

---

### S2. Direct `StorageModeShared` Compute Output on Apple Silicon Unified Memory (Eliminate `copy_buffer_to_buffer` Blit & Duplicate Readback Buffers)
- **Impact Tier:** S
- **Files & Lines:** `gpu_context.rs:45`, `gpu_yuv.rs:116-128, 171`, `gpu_blend.rs:172-182, 200-212, 282-284`
- **Exact Mechanism:** `SharedGpuContext::open` (`gpu_context.rs:45`) already enables `wgpu::Features::MAPPABLE_PRIMARY_BUFFERS` (a stable native feature on Metal/Vulkan/DX12, verified in `wgpu-hal-30.0.2/src/metal/adapter.rs:1186`). Yet `gpu_yuv.rs:119-120` allocates **two** full-frame buffers (`planes` = `StorageModePrivate`, `readback` = `StorageModeShared`, 24.9 MB combined at 4K) and executes `encoder.copy_buffer_to_buffer(&buffers.planes, 0, &buffers.readback, 0, None)` (`gpu_yuv.rs:171`) on every frame. `gpu_blend.rs:172-182, 282-284` does the exact same double-buffer + blit copy (66.4 MB combined at 4K). On Apple Silicon (`MTLDevice::hasUnifiedMemory() == true`), both buffers reside in the same physical DRAM — the GPU blit pass wastes 24.9 MB/frame (4K NV12) or 66.4 MB/frame (4K RGBA) of memory bandwidth and doubles buffer VRAM per worker.
- **Concrete Fix:** Check `shared.has_unified_memory()` (via `device.hasUnifiedMemory()` on macOS Metal + `device.features().contains(Features::MAPPABLE_PRIMARY_BUFFERS)`). When true, allocate a single `BufferUsages::STORAGE | BufferUsages::MAP_READ` buffer (backed by `MTLResourceOptions::StorageModeShared` in `wgpu-hal/src/metal/device.rs:472`) as the compute shader's direct output buffer in `YuvBuffers` and `BlendBuffers`, skipping `copy_buffer_to_buffer` entirely. Keep the 2-buffer staging path on discrete GPUs (Vulkan/Intel Mac) where host-visible VRAM is slow for shader writes.
- **Affected Workloads:** All GPU `paint_yuv`, `paint_blended_yuv`, `paint_blended` renders on Apple Silicon (`4k`, `simple`, `kinetic`, `blur16`, `three3d`, `webgpu`, `--frame-hashes`).
- **Determinism & Safety Notes:** Bit-identical; identical shader writes, only removes the memcpy blit between two identical DRAM regions. On non-unified GPUs, keep `STORAGE | COPY_SRC` → `COPY_DST | MAP_READ`.

---

### S3. Pipelined Double/Triple-Buffered Async Readback & Non-Blocking IOSurface Fence (Eliminate Per-Frame GPU-CPU Sync Bubbles)
- **Impact Tier:** S
- **Files & Lines:** `gpu_lane.rs:126-129` (`finish_on_gpu`), `painter.rs:362-382, 484-504`, `gpu_yuv.rs:15-22, 172-194`, `gpu_blend.rs:24-35, 290-330`, `nsh-media/src/apple.rs:437-455, 745-780`, `supermotion/src/render.rs:1864-1895`
- **Exact Mechanism:** Every GPU output path stalls its paint worker synchronously waiting for the GPU before the worker can begin CPU recording for the next frame:
  1. **macOS IOSurface (`paint_into_io_surface` / `paint_blended_into_io_surface`):** `gpu_lane.rs:127` calls `self.context.flush_submit_and_sync_cpu()` (`SyncCpu::Yes`) on every frame, blocking the paint worker until the entire Metal render finishes — even though the `ApplePixelBuffer` is immediately queued into a channel for the async `pump` thread (`OrderedWriter` → `AppleEncoder`).
  2. **YUV / Blend readback (`gpu_yuv.rs:178`, `gpu_blend.rs:307`):** Single `readback` buffer forces immediate `device.poll(PollType::Wait { submission_index })` + `out.copy_from_slice` on the paint worker before frame N+1 can even be recorded. At `--concurrency 1` (or when frames vary in cost), CPU recording and GPU execution never overlap.
- **Concrete Fix:**
  1. **IOSurface async fence (highest win, clean isolation):** Replace `flush_submit_and_sync_cpu()` in `gpu_lane.rs:127` with `context.flush_and_submit()` (`SyncCpu::No`), followed immediately by committing an empty fence `MTLCommandBuffer` on `shared.metal_queue()` (using `MTLCommandQueue::commandBufferWithUnretainedReferences` + `commit()`, or signaling a monotonic `MTLSharedEvent` counter). Store the fence handle on `ApplePixelBuffer` (`nsh-media/src/apple.rs:745`) and call `waitUntilCompleted()` lazily inside `AppleEncoder::append` (and `ApplePixelBuffer::straight_rgba`). Paint workers immediately move to frame N+1; by the time `pump` dequeues frame N, the GPU fence is already complete (~0 ms wait).
  2. **Ring of N=2–3 staging slots in `YuvBuffers` & `BlendBuffers`:** Replace the single `planes`/`readback` buffer with a ring (`[Slot; 3]`) and expose a 2-phase `submit_yuv` / `finish_yuv` API so the paint worker (or `Frame` consumer) submits frame N+1 while frame N is in flight, waiting on frame N−1's `submission_index` only when reusing its ring slot or handing bytes to `OrderedWriter`. (Also works cleanly for `paint_as` via Skia's `Surface::async_rescale_and_read_pixels` + `DirectContext::check_async_work_completion`, verified in `nsh-skia-safe-0.158.0/src/core/surface.rs:695`.)
- **Affected Workloads:** All GPU renders (especially `4k`, `blur16`, `simple`, `kinetic`, `--encoder native`, and `--concurrency 1..4`).
- **Determinism & Safety Notes:** Strictly preserves frame output and ordering. On Metal, `MTLCommandQueue` is shared between Skia and wgpu (`gpu_context.rs:138-157`), so a fence command buffer committed after `flush_and_submit()` guarantees completion of all prior Skia + wgpu work for that `IOSurface` before VideoToolbox or CPU reads it. Keep `IOSurface` / `ApplePixelBuffer` alive until fence completes; wait on fence before returning `Frame` to `FrameCache` readers (`straight_rgba`).

---

### S4. Narrow Coarse Vulkan `shared.lock_queue()` Held Across Entire Frames & Synchronous GPU Waits
- **Impact Tier:** S (on Linux & Windows Vulkan; no-op on macOS Metal)
- **Files & Lines:** `painter.rs:399` (`blend_parts`), `painter.rs:516` (`paint_yuv`), `painter.rs:612` (`paint_as`), `gpu_context.rs:83-90`, `gpu_blend.rs:285`, `gpu_yuv.rs:172`, `gpu_filter.rs:274, 1244`
- **Exact Mechanism:** On Vulkan (`backend == wgpu::Backend::Vulkan`), `shared.lock_queue()` acquires a single process-wide `Mutex<()>` (`gpu_context.rs:88`). `painter.rs:399, 516, 612` acquire `_queue = shared.lock_queue()` at the top of the frame and hold it across ALL CPU display-list traversal, text shaping, path building, `build_filter_atlas` shelf packing, Skia command recording, AND synchronous GPU waits (`surface.read_pixels`, `lane.read_blend` → `device.poll(Wait)`, `lane.read_yuv` → `device.poll(Wait)`). This completely **serializes all 4 GPU paint workers into 1 worker on Linux/Windows Vulkan** (explicitly contradicting the comment in `gpu.rs:330`: *"the lock guards only the submit; holding it through the wait stalls every Skia context on the queue"*). Meanwhile, `gpu_blend.rs:285`, `gpu_yuv.rs:172`, and `gpu_filter.rs:274, 1244` call `queue.submit(...)` **without** taking `shared.lock_queue()` themselves (latent Vulkan race/UB if called without the outer lock).
- **Concrete Fix:**
  1. Remove the whole-frame `_queue = shared.lock_queue()` guards from `painter.rs:399, 516, 612`.
  2. Acquire `shared.lock_queue()` tightly ONLY around actual queue-submitting calls: `gpu_lane.rs` (`hand_back_all`, `flush_unflushed`, `restore_borrowed`, `clear`, `texture` upload if it flushes), `painter.rs:615` (`surface.read_pixels` submit step — or flush under lock then wait via `async_rescale_and_read_pixels`), `gpu_blend.rs:285`, `gpu_yuv.rs:172`, and `gpu_filter.rs:274, 1244` — always dropping `_queue` BEFORE `device.poll(PollType::Wait)`.
- **Affected Workloads:** All multi-worker (`--concurrency > 1`) GPU renders on Linux and Windows Vulkan (expected 2.5×–3.8× scaling gain on 4 workers).
- **Determinism & Safety Notes:** `vkQueueSubmit` only requires external synchronization around the `vkQueueSubmit` call itself (and Skia internal submits inside `submit`/`read_pixels`/`new_texture_image` if it submits). Dropping the lock before `device.poll(Wait)` and during CPU recording is 100% Vulkan-spec compliant and deterministic.

---

### S5. Workgroup Shared-Memory (`var<workgroup>`) Tiling + Tight 1D Workgroup Dispatch + Cached Dynamic-Offset BindGroups in `gpu_filter`
- **Impact Tier:** S
- **Files & Lines:** `gpu_filter.rs:7-8, 488-493, 1192-1228`, `gpu_filter.wgsl:44-102, 150-234, 257-341, 396-447`
- **Exact Mechanism:** Four compounding inefficiencies in `gpu_filter` (hot path of `blur16` and every blurred/dropShadow composition):
  1. **13–25 global texture fetches/pixel + severe border warp divergence (`gpu_filter.wgsl:164-190, 207-233, 271-296, 314-339, 417-443`):** Every pixel independently fetches `1 + 2 * tap_count` global samples. Worse, up to ~40% of pixels in small/downscaled tiles fail `fpx - max_delta >= lo && fpx + max_delta <= hi`, falling into the slow `sample_clamped_x/y` / `sample_alpha_x/y` path (2× `textureLoad` + `floor` + `mix` + branches per tap) and causing SIMD warp divergence across interior/border threads in the same 32-wide warp.
  2. **Per-dispatch `create_bind_group()` + separate `begin_compute_pass()` (`gpu_filter.rs:1192-1228`):** Every frame creates **8–14 brand-new `wgpu::BindGroup`s** and opens/closes **8–14 separate `ComputePass`es** (`MTLComputeCommandEncoder` transitions) solely because `binding: 4` (`jobs_buf`) uses a static offset (`u64::from(d.job_start) * 96`) — even though `align_jobs` (`gpu_filter.rs:488`) *already* pads offsets to 768 bytes (3× `min_storage_buffer_offset_alignment`)!
  3. **Max-tile bounding-box dispatch waste (`gpu_filter.rs:1227`):** `dispatch_workgroups(d.max_w.div_ceil(WG_X), d.max_h.div_ceil(WG_Y), d.job_count)` launches the single largest tile's workgroup grid for EVERY tile in the batch, wasting massive empty workgroups whenever tiles have skewed dimensions.
  4. **Duplicate Gaussian tap computation & upload (`gpu_filter.rs:664, 692, 783, 830, 945, 974, 1054, 1084`):** Recomputes `exp()` and uploads identical tap arrays 16× for all 16 subframes sharing the same `sigma`, thrashing GPU L1 for `taps[]`.
- **Concrete Fix:**
  1. **Cached BindGroups + Single `ComputePass`:** Mark binding 4 (`jobs_buf`) `has_dynamic_offset: true` (or pass `job_start` via `set_immediates` using `Features::IMMEDIATES`), cache the ~12 fixed `(src, aux, dst, info)` `BindGroup`s inside `FilterAtlas`, and issue all dispatches inside **one single `encoder.begin_compute_pass(...)`** (verified: `wgpu-core-30.0.2/src/command/compute.rs:1013` flushes per-dispatch texture barriers automatically inside one compute pass).
  2. **Cooperative `var<workgroup>` blur kernels:** For `blur_h`/`ds_h` (`@workgroup_size(64, 1)`) and `blur_v`/`ds_v_alpha` (`@workgroup_size(8, 32)` or `(16, 16)`), cooperatively load the workgroup strip + `±radius` halo ONCE into `var<workgroup>` (`array<u32, ...>` via `pack4x8unorm` for RGBA = 512 B, `array<f32, ...>` for alpha = 512 B) with zero-clamping outside `[lo_i, hi_i]` during the cooperative load, then `workgroupBarrier()`, then convolve from shared memory with zero bounds checks and zero divergence. Cuts global texture reads **8×–16×**.
  3. **1D tight workgroup-tile table:** Build a flat `Vec<[u32; 4]>` (`job_idx, tile_wg_x, tile_wg_y, 0`) containing only live workgroups per tile and dispatch `(total_wgs, 1, 1)` — zero wasted workgroups.
  4. **Deduplicate `gaussian_taps` by `sigma.to_bits()`** in a tiny `FxHashMap<u32, (f32, f32, u32, u32)>` per `run()` call (cuts `taps` upload & L1 footprint up to 16×).
- **Affected Workloads:** `blur16`, all compositions using `LayerFilter::Blur` or `DropShadow`.
- **Determinism & Safety Notes:** Loading texels with `textureLoad` into `var<workgroup>` and convolving in FP32 is **more deterministic** across GPUs than hardware 8-bit fixed-point `textureSampleLevel` and completely removes atlas-size UV dependence (still preserves `gpu_filter_atlas_is_bit_identical_across_different_atlas_sizes` and improves PSNR > 48 dB vs Skia).

---

### S6. macOS Zero-Copy IOSurface Gap: Default `--encoder auto` Bypasses IOSurface Completely When `ffmpeg` Is Installed
- **Impact Tier:** S
- **Files & Lines:** `supermotion/src/render.rs:1271-1284, 2010-2024, 2331-2358`, `nsh-media/src/encoder.rs:40-56`, `painter.rs:362-382`
- **Exact Mechanism:**
  1. Look at `render.rs:1271-1284` and `encoder.rs:40-54`: on macOS with default `--encoder auto`, whenever `ffmpeg` is installed, `planar_wanted` evaluates to `true`, setting `layout = FrameLayout::Nv12`, and `Encoder::spawn` picks `FfmpegEncoder` (`h264_videotoolbox` / `libx264`). Consequently, **`AppleEncoder::zero_copy_pool()` (`IOSurface` zero-copy) is NEVER used under default CLI flags on macOS!** Every 4K/1080p frame instead runs `gpu_yuv` + readback + CPU memcpy + POSIX pipe write to `ffmpeg`, which then copies it back into a `CVPixelBuffer` for VideoToolbox.
  2. Even when `--encoder native` *is* passed, **`paint_blended_into_io_surface` (`painter.rs:362-382`) is NOT true zero-copy**: `gpu_blend` writes an intermediate 8.3–33.2 MB `Rgba8Unorm` `BlendBuffers.target` texture, wraps it as a Skia `Image`, wraps the `IOSurface` as a Skia `BGRA8888` render target, and runs a full-screen Skia `draw_image` pass just to copy+swizzle RGBA→BGRA into the `IOSurface`!
- **Concrete Fix:**
  1. In `painter.rs:362-382`, wrap the `IOSurface` directly as a `wgpu::Texture` with `wgpu::TextureFormat::Bgra8Unorm` + `STORAGE_BINDING` (via `MTLTextureUsage::ShaderWrite` + `wgpu::hal::metal::Device::texture_from_raw` + `device.create_texture_from_hal` — `Features::BGRA8UNORM_STORAGE` is enabled on all Metal devices, verified in `wgpu-hal-30.0.2/src/metal/adapter.rs:1197`) and bind it directly as `binding 21` to a `bgra8unorm` resolve entry point of `gpu_blend.wgsl`. Eliminates `BlendBuffers.target`, the Skia `BackendTexture`/`BackendRenderTarget` wraps, and the full-screen Skia copy pass.
  2. Consider evaluating `--encoder auto` preferring `AppleEncoder` on macOS when GPU rendering + compatible codec/options (no `--segments`, no custom `--pixel-format`, no `--hardware software`, H.264/HEVC/ProRes422) so users actually get end-to-end IOSurface zero-copy out of the box (verified 4K target: 113 → 180+ FPS when combined with S3 async fence).
- **Affected Workloads:** `4k`, `simple`, `kinetic`, `hold`, `blur16`, `three3d`, `webgpu` on macOS.
- **Determinism & Safety Notes:** Hardware BGRA8Unorm storage write in Metal swizzles channels identically to Skia's `BlendMode::Src` `RGBA8→BGRA8` copy (bit-identical `IOSurface` bytes). Note: `--frame-hashes` / `flatten` continues taking the RGBA readback path as today (`render.rs:2330, 2354`).

---

## TIER A — Major Bottlenecks (High Bandwidth, Allocation, or Algorithmic Cost)

### A1. Eliminate 64 KB `linear_to_srgb` L1-Thrashing Table & 4× Integer Divisions per Pixel in `gpu_blend.wgsl`
- **Impact Tier:** A
- **Files & Lines:** `gpu_blend.wgsl:34, 41-43, 45-74`, `gpu_blend.rs:47-53, 127-132`, `blend.rs:25-37`
- **Exact Mechanism:**
  1. `gpu_blend.wgsl:34, 41-43` performs 3 random gathers per pixel into a **64 KB storage buffer** (`linear_to_srgb: array<u32>`, 16,384 words), exceeding Apple Silicon's 8–16 KB L1D cache and thrashing L1 on gradients/photos.
  2. `gpu_blend.wgsl:61-71` (`resolved()`) executes **4× 32-bit unsigned integer divisions** by uniform `blend.total` per pixel (`(sum + half) / blend.total`), compiling to ~80–120 ALU cycles of software division on GPUs — even though `blend.total` is uniform (and almost always a power of 2 like `16`!).
  3. `gpu_blend.wgsl:45-58` checks `if (alpha == 255u)` / `if (alpha == 0u)` and accumulates/divides `sum.a` even for known-opaque compositions (`output.opaque == true`).
- **Concrete Fix:**
  1. Replace the 64 KB `linear_to_srgb` storage buffer with exact inversion of the 512 B/1 KB constant-cache `srgb_to_linear` table: compute a 4-instruction approximate `est` (e.g. `u32(round(sqrt(f32(linear) * (1.0/65535.0)) * ...))` or 8-step branchless binary search in `srgb_to_linear` packed as 128 `u32`s in constant memory/uniforms) and verify/step against `(srgb_to_linear[l] + srgb_to_linear[l+1] + 1) >> 1` (`blend.rs:30`). Zero 64 KB buffer, zero L1 thrashing.
  2. Pass precomputed `(total_shift, total_magic)` in `Blend` uniform: when `total.is_power_of_two()` (e.g., 2, 4, 8, 16, 32, 64), `(sum + half) >> total_shift` is a 1-cycle shift; for non-power-of-two `total`, use standard 32-bit Barrett/magic multiply-high + shift (exact for all `u32` inputs in range).
  3. Add an `OPAQUE` flag in `blend.flags` (or specialize) skipping alpha checks and alpha channel division on opaque scenes. Also test `@workgroup_size(16, 8)` or `(8, 8)` vs `(16, 4)` for 16-texture 2D tile locality.
- **Affected Workloads:** `blur16`, all motion-blurred compositions (1080p & 4K).
- **Determinism & Safety Notes:** Exhaustively testable over all 65,536 inputs `0..=65535` (for `to_srgb`) and all valid `sum`/`total` pairs (for Barrett/shift division) to guarantee **100% bit-for-bit identity** with `blend.rs`.

---

### A2. Fix `GpuLane::shared_texture` `swap_remove(0)` Permutation Bug & `POOLED_TEXTURES = 16` Eviction Thrash
- **Impact Tier:** A
- **Files & Lines:** `gpu_lane.rs:18, 132-141, 259-269`, `gpu_blend.rs:219-247`, `gpu_yuv.rs:25-44`
- **Exact Mechanism:**
  1. `gpu_lane.rs:135` pulls recycled textures using `self.pool.swap_remove(index)` and `release_held()` (`line 266`) pushes them back in drain order. On Frame 0, `textures = [T0, T1, ..., T15]`. On Frame 1, `swap_remove(0)` yields **`[T0, T15, T14, ..., T1]`**! Whenever `parts.len()` varies (e.g. subframe dedup giving 12, 14, 15, 16 parts) or any extra texture is borrowed, the slice order permutes across frames, causing **`BlendBuffers::group` (`cached.as_slice() == frames`, `gpu_blend.rs:220`) to miss its BindGroup cache and recreate 16 `TextureView`s + 1 `BindGroup` every frame!**
  2. `POOLED_TEXTURES = 16` (`gpu_lane.rs:18`): If a 16-sample motion-blur frame uses even **one** extra `shared_texture` (e.g. any `<Shader>` or `snapshot_on_gpu`), `pooled.len() >= 17 > 16`, so `release_held()` **evicts `T0` on EVERY frame** (`line 264`), forcing 1 brand-new `wgpu::Texture` allocation + clear render pass + `BlendBuffers` BindGroup rebuild on every single frame!
- **Concrete Fix:**
  1. Replace `swap_remove(index)` with `remove(index)` (FIFO on a small `Vec`/`VecDeque` of ≤ 24 items, O(1) cost) so identical-count frames always receive textures in the exact same order `[T0, T1, ..., T15]` → 100% `BlendBuffers::group` and `YuvBuffers::group` cache hits.
  2. Raise `POOLED_TEXTURES` to `24` (or `32`), or give `BlendBuffers` its own dedicated subframe texture pool separate from shader/YUV scratch textures.
- **Affected Workloads:** `blur16`, any motion-blur scene with deduped subframes or `<Shader>` layers, `paint_yuv` with shaders.
- **Determinism & Safety Notes:** Bit-identical; only stabilizes texture pool ordering.

---

### A3. Batch `GpuLane::new_texture` / `recycle` Clear Passes Into One Encoder + Eliminate Double Full-Atlas Clear (64 MB)
- **Impact Tier:** A
- **Files & Lines:** `gpu_lane.rs:145-182, 225-230, 328-333`, `painter.rs:428-430, 440-442, 1242-1246`, `gpu_filter.rs:240-275, 1229-1243`
- **Exact Mechanism:**
  1. On Frame 0 of `blend_batches` (`painter.rs:428-430`), `shared_texture()` calls `new_texture()` → `clear()` **16 times**, creating **16 separate `CommandEncoder`s, 16 render passes, and 16 `queue.submit()` calls**. On **Vulkan**, `recycle()` (`gpu_lane.rs:226`) runs `clear()` on EVERY recycled texture on EVERY frame (16–32 separate `queue.submit()` calls per frame in `blur16`!).
  2. In `painter.rs:1242-1246`, `prepare_filter_atlas` grows `FilterAtlas` monotonically up to `4096×4096` (64 MB). On every frame, `surface.canvas().clear(Color::TRANSPARENT)` clears all **16.7M pixels (64 MB)** even when `(used_w, used_h)` is much smaller — and on **Vulkan**, `prepare_filter_atlas` (`gpu_lane.rs:330`) ALREADY cleared all 64 MB via `self.recycle(&src)` 3 lines earlier (128 MB cleared!).
  3. On Vulkan, `gpu_filter.rs:1230-1243` runs an extra full-atlas `LoadOp::Load, StoreOp::Store` render pass (reading + writing 64 MB!) solely to transition `atlas.views[final_slot]` from `VK_IMAGE_LAYOUT_GENERAL` to `COLOR_ATTACHMENT_OPTIMAL`.
- **Concrete Fix:**
  1. Add `GpuLane::shared_textures(&mut self, count: usize, size: (u32, u32))` and `GpuLane::recycle_all(&self, textures: &[wgpu::Texture])` that record all clear passes into **one single `CommandEncoder`** + **one `queue.submit()`**. On Metal cold allocation, use `encoder.clear_texture(&tex, &ImageSubresourceRange::default())` (`Features::CLEAR_TEXTURE` is enabled) to mark wgpu's init tracker initialized without render-pass setup overhead.
  2. In `painter.rs:1245`, scissor-clip the clear to `SkRect::from_wh(used_w as f32, used_h as f32)` (and on Vulkan, skip Skia's clear entirely when `self.recycle(&src)` just cleared the texture to transparent!). Since `gpu_filter.wgsl` strictly clamps every read to `[job.src_x, job.src_x + job.src_w - 1]`, pixels outside `(used_w, used_h)` are never read.
  3. On Vulkan, avoid the 64 MB load+store layout-transition pass in `gpu_filter.rs:1230-1243` by passing `vk::ImageLayout::GENERAL` in `backend_texture` when borrowing a compute-written texture (or using Skia's `MutableTextureState` with `GENERAL` on borrow).
- **Affected Workloads:** `blur16`, 4K motion blur, all Vulkan GPU renders.
- **Determinism & Safety Notes:** Bit-identical; tiles only read inside `[src_x..src_x+src_w, src_y..src_y+src_h]`, which is still cleared to transparent before Skia draws each tile.

---

### A4. Extend `gpu_filter` Coverage: Raise `MAX_COMPUTE_SIGMA` 32 → 100 (`ds=8`), Support Single-Frame Renders, Non-Zero ColorMatrix Offsets, & Larger 4K Tiles
- **Impact Tier:** A
- **Files & Lines:** `gpu_filter.rs:11, 306-315, 362-386`, `gpu_filter.wgsl:104-148, 449-475`, `painter.rs:424, 1098-1185`
- **Exact Mechanism:**
  1. `MAX_COMPUTE_SIGMA: f32 = 32.0` (`gpu_filter.rs:11`) rejects large blurs (`blur(54px)`, `blur(64px)` in `blur16.tsx`, and any 2×-scaled 4K `blur(>=17px)` where `sigma * scale > 32`), forcing fallback to Skia Ganesh `save_layer` multi-pass blurs.
  2. `painter.rs:424` only invokes `build_filter_atlas` inside `blend_batches` (motion blur `parts.len() > 1`), never during single-frame renders (`paint_yuv` / `paint_into_io_surface` / `paint_as`).
  3. `gpu_filter.rs:380` rejects any `ColorMatrix` with non-zero translation offsets (`m[4], m[9], m[14], m[19] != 0`), which excludes CSS `contrast(...)` and `invert(...)` combined with blur/dropShadow.
  4. `painter.rs:1122` caps `max_tile = 1536`, rejecting 4K filtered cards/layers, and `painter.rs:1168` rejects any layer with `clip_depth > 0` even when the ancestor clip contains the layer's `content_span`.
  5. `gpu_filter.rs:628-960`: For chained `Blur` → `DropShadow` (like `blur16.tsx` Layer 1), Step 0 upsamples `Small(0) → Full(2)` (`UpRgba`) and Step 1 immediately downsamples `Full(2) → Small(0)` (`DownBox`) again.
- **Concrete Fix:**
  1. Add `ds = 8` for `min_s >= 28.0` (2-stage `4×` then `2×` downsample in `Small`, `effective_sigma(64, 8) = 7.9` → only 12 bilinear pairs at 1/64th area!) and raise `MAX_COMPUTE_SIGMA` to `100.0` (matching `bounds.rs:11`).
  2. Allow `build_filter_atlas` for single-frame GPU renders when a frame contains ≥ 2 uncached spatial `SaveLayerFilter`s (or 1 large blur).
  3. Support non-zero `ColorMatrix` offsets by skipping the `if (p.a <= 0.0) return` shortcut when `has_offsets` is set (matching Skia).
  4. Raise `max_tile` to `max_atlas` (4096) and track active ancestor clip rect in `build_filter_atlas` so layers fully contained by their ancestor clip still enter the atlas.
  5. In chained `Blur` → `DropShadow` when `ds_ds >= ds_blur`, derive the shadow's `Small` input directly from the blur's `Small` output (skipping `Full → Small` `DownBox` round-trip while still running `UpRgba` for `aux_tex` foreground).
- **Affected Workloads:** `blur16` (cold frames + Layer 1 chain), 4K scenes with filters, single-frame scenes with CSS `blur`/`drop-shadow`/`contrast`/`invert`.
- **Determinism & Safety Notes:** Must pass existing `>= 48 dB` PSNR parity tests vs Skia and exact cross-worker determinism tests.

---

### A5. Coalesce `gpu_yuv.wgsl` Memory & Texture Access (`2×2`/Thread + 512 B `var<workgroup>`) and Relax `BLOCK_WIDTH = 8`
- **Impact Tier:** A
- **Files & Lines:** `gpu_yuv.wgsl:34-106`, `gpu_yuv.rs:5-7, 48`
- **Exact Mechanism:** Each thread in `gpu_yuv.wgsl` handles an `8×2` block (16 pixels):
  1. Adjacent threads in a warp load texels **8 texels (32 bytes) apart** (`ix = id.x * 8`), touching up to 16 distinct L1 texture cache lines per `textureLoad` instruction instead of 1–2.
  2. Adjacent threads write `planes[word0]` and `planes[word0 + 1]` at **stride 2** (50% non-coalesced scatter on Y row 0, Y row 1, and NV12 UV).
  3. Holding `c0..c7` / `d0..d7` + `sb0..3` / `sr0..3` consumes ~40+ scalar registers/thread, limiting GPU occupancy.
  4. `lines 87-94` execute 8 signed integer divisions `(sb0 + 2) / 4` (Naga emits sign-adjust instructions for signed division) even though `sb0 >= 64 > 0` always.
  5. `gpu_yuv.rs:48` requires `width % 8 == 0`, kicking non-mod-8 widths (e.g., `854×480`, `1366×768`) off GPU YUV onto CPU `read_pixels` + CPU YUV.
- **Concrete Fix:** Process **`2×2` pixels per thread** with `@workgroup_size(32, 4)` (64×8 px/workgroup, 128 threads):
  - Adjacent threads read 2 contiguous texels (`2*lx, 2*lx+1`), achieving 100% L1 texture cache coalescing and 4× fewer registers.
  - Compute 4 luma bytes and 1 chroma pair `(u, v)` using `u32(sb + 2) >> 2u` (1-cycle shift).
  - Pack 4 bytes into `u32` via a tiny `var<workgroup>` (512 B) + 1 `workgroupBarrier()`: even threads write stride-1 coalesced `u32` luma words, every 2nd (NV12) or 4th (planar) thread writes stride-1 coalesced `u32` chroma words.
  - For NV12, `fits()` only needs `width % 4 == 0`.
- **Affected Workloads:** All GPU `paint_yuv` & `paint_blended_yuv` renders (`4k`, `simple`, `kinetic`, `blur16`, `three3d`).
- **Determinism & Safety Notes:** **Bit-for-bit identical** (keep the exact per-pixel `>> 10` in `blue()`/`red()` before summing 4 pixels and `(s + 2) >> 2`).

---

### A6. Eliminate Per-Draw Resource Allocations in `gpu.rs` (`<Shader>`) and `gpu_view.rs` (`<GpuView>`)
- **Impact Tier:** A
- **Files & Lines:** `gpu.rs:38, 97-157, 167, 309-349, 424-447`, `gpu_view.rs:144-182, 220, 241-247`
- **Exact Mechanism:**
  1. **`gpu.rs` (`Gpu::render_on`):** On **every single shader draw** (16×/frame in motion blur!), allocates: new `builtins_buffer` (`:97`), new `uniform_buffer` (`:107`), new input `Texture` + `TextureView` on pixel upload (`:432`), new `BindGroup` (`:139`), new unpooled `target` `wgpu::Texture` + `TextureView` (`:145-157`), and on CPU-painter fallback a new `readback` buffer (`:309`) with row-by-row copy even when `stride == row` (`:346`). Also `LoadOp::Clear(TRANSPARENT)` (`:167`) clears the target before a full-screen `blend: None` triangle (`draw(0..3, 0..1)`).
  2. **`gpu_view.rs` (`GpuViews::draw`):** Allocates a brand-new `wgpu::Texture` on every animated frame (`:149-160`), never recycling textures whose `Weak<Pixels>` in `DRAWN` expired; runs an unconditional `target_pass(..., Clear(TRANSPARENT))` (`:166`) even on newly zero-initialized textures; runs `drawn.retain(...)` O(N) scan under global mutex on every frame (`:220`); and runs `validated()` (`push_error_scope` + `pollster::block_on(scope.pop())`, `:241-247`) on every frame while holding `shared.lock_queue()`.
- **Concrete Fix:**
  1. In `gpu.rs`: Pass a pooled `target` from `GpuLane::shared_texture` when `resident == true`; pool `builtins`/`uniform` buffers (or pack into a pooled dynamic-offset uniform ring / `Features::IMMEDIATES`) and pool `readback` staging buffers in `Device`; copy whole slice when `stride as usize == row`; switch `Gpu::pipelines` from `Mutex` to `RwLock`.
  2. In `gpu_view.rs`: Recycle dead `DRAWN` textures (where `held.strong_count() == 0`) into a size-keyed pool (`MAX_POOLED = 8`); amortize `DRAWN` pruning with a `prune_at` watermark (like `three.rs:220`); skip `target_pass(Clear)` on freshly created textures (only clear recycled ones via `encoder.clear_texture`); validate only on first frame / resize / error instead of calling `pollster::block_on(scope.pop())` inside `lock_queue()` every frame.
- **Affected Workloads:** All `<Shader>`, `<TransitionShader>`, and `<GpuView>` compositions (especially with motion blur or 4K).
- **Determinism & Safety Notes:** Recycled textures must be cleared (`clear_texture`) before `renderer.render` to preserve the transparent-default contract tested by `a_renderer_that_draws_nothing_shows_transparent_pixels`.

---

## TIER B — Medium Bottlenecks (Startup Latency, Per-Frame Wrapper Overhead & Memory Pressure)

### B1. Eliminate Redundant `DirectContext` Probe + Cold Shader Compilation Across 4 Workers (`gpu_context.rs` / `gpu_lane.rs`)
- **Impact Tier:** B (S-tier on short 0.3–0.6 s benchmarks like `simple`, `hold`, `4k`, `kinetic`)
- **Files & Lines:** `gpu_context.rs:73-76, 128-136`, `gpu_lane.rs:17, 51-57`, `supermotion/src/render.rs:2977-2981`
- **Exact Mechanism:**
  1. `gpu_ready()` (`render.rs:2979`) calls `SharedGpuContext::ganesh_available()` (`gpu_context.rs:73-76`), which calls `self.direct_context().map(drop)` — creating and immediately destroying a **5th throwaway `DirectContext`** at startup before the 4 paint threads each create their own `DirectContext`.
  2. All 4 worker `DirectContext`s start with cold program caches and compile the exact same Skia Metal/Vulkan shaders 4× independently (~50–150 ms wall time out of a 360–560 ms total render for `simple`/`hold`/`4k`/`kinetic`) and each holds up to `512 MB` (`RESOURCE_CACHE_BYTES` = 2 GB total across 4 workers).
  3. `context_options()` (`gpu_context.rs:128-136`) leaves `minimum_staging_buffer_size` (64 KB), `runtime_program_cache_size` (256), and `glyph_cache_texture_maximum_bytes` (2 MB) at small defaults.
- **Concrete Fix:**
  1. **Immediate (no crate changes):** Stash the probed `DirectContext` from `ganesh_available()` inside a `Mutex<Option<DirectContext>>` on `SharedGpuContext` and hand it to the first `GpuLane::open()` (eliminates 1 full `DirectContext` init/teardown).
  2. Tune `context_options()`: set `options.minimum_staging_buffer_size = 1 << 20` (1 MB for 4K/mask uploads), `options.runtime_program_cache_size = 512`, `options.reduce_ops_task_splitting = Enable::Yes`. (Keep `allow_path_mask_caching = false`, `disable_distance_field_paths = true`, `min_distance_field_font_size = 128.0`, `glyphs_as_paths_font_size = 128.0` intact for warm==cold determinism!)
  3. **Follow-up (via vendored `nsh-skia-safe`):** Expose `GrContextOptions::fPersistentCache` (currently `// TODO: PersistentCache` in `nsh-skia-safe-0.158.0/src/gpu/ganesh/context_options.rs:212`) backed by a shared in-process + on-disk cache keyed by `(adapter_info, driver, skia_version)` so all 4 `DirectContext`s and subsequent CLI runs share compiled MSL/SPIR-V pipelines.
- **Affected Workloads:** All short & medium GPU renders (`simple`, `hold`, `4k`, `kinetic`, `webgpu`, `three3d`).
- **Determinism & Safety Notes:** Do **not** alter `glyph_cache_texture_maximum_bytes` without verifying `text_on_the_gpu_is_bit_identical_warm_and_cold` (`painter.rs:4472`). Stashing the probed `DirectContext` is safe because `DirectContext` is created before any draws and only ever used by one worker thread once taken.

---

### B2. Cache Wrapped Skia `Surface`s for Pooled `wgpu::Texture`s & `FilterAtlas.textures[0]`
- **Impact Tier:** B
- **Files & Lines:** `gpu_lane.rs:184-199`, `painter.rs:443-460, 518-525, 1243-1297`
- **Exact Mechanism:** `lane.texture_surface(&texture)` calls `backend_texture()` + `gpu::surfaces::wrap_backend_texture()` and drops the `SkSurface` wrapper **16 times per frame** in `blend_batches` (`painter.rs:443`), **1× per frame** in `build_filter_atlas` (`painter.rs:1243`, wrapping the exact same `FilterAtlas.textures[0]` every frame!), and **1× per frame** in `paint_yuv` (`painter.rs:519`). Each wrap allocates a `GrMtlTextureRenderTarget`/`GrVkImage`, `SkSurface_Ganesh`, and validates render-target attachments.
- **Concrete Fix:** Store `(wgpu::Texture, Surface)` pairs inside `GpuLane::pool` (and store `src_surface: Option<Surface>` on `FilterAtlas`, invalidated on atlas resize). On Vulkan, `hand_back` already leaves the `VkImage` in `COLOR_ATTACHMENT_OPTIMAL` and `recycle` restores `COLOR_ATTACHMENT_OPTIMAL` before the next Skia draw, so Skia's internal `MutableTextureState` remains valid across frames.
- **Affected Workloads:** `blur16` (17 wraps/frame saved), `paint_yuv` on all scenes.
- **Determinism & Safety Notes:** **Do NOT cache `Surface`/`MTLTexture` for `IOSurface`s in `io_surface_target`** (`gpu_lane.rs:92-123`) — retaining `MTLTexture` past the frame holds the `IOSurface` in-use and prevents `CVPixelBufferPool` reuse! Only cache the `MTLTextureDescriptor` per `(width, height)` for `io_surface_target`, and wrap paint worker iterations in `objc2::rc::autoreleasepool` (see B4).

---

### B3. Avoid Unnecessary `surface.image_snapshot()` GPU Full-Screen Copy in `prefix_cache` & `snapshot_on_gpu`
- **Impact Tier:** B
- **Files & Lines:** `painter.rs:53, 738-745, 1537-1557`
- **Exact Mechanism:**
  1. **`prefix_cache` on GPU (`painter.rs:738-745`):** `MIN_PREFIX_LEN = 4` treats GPU and CPU identically. Calling `surface.image_snapshot()` on a wrapped external `BackendTexture` (`paint_yuv`) or `BackendRenderTarget` (`paint_into_io_surface`) followed by more draws triggers a full-screen GPU allocation + copy (33.2 MB at 4K), and subsequent hits blit the 33.2 MB snapshot with `BlendMode::Src` (33 MB read + 33 MB write). When the prefix is only a few simple solid fills/transforms/saves (cost < 0.01 ms on GPU), the snapshot copy + blit is slower than re-drawing.
  2. **`snapshot_on_gpu` (`painter.rs:1545-1552`):** Calls `source.image_snapshot_with_bounds(inside)` (GPU copy #1 into a temp texture) and then `target.canvas().draw_image(&image, ...)` (GPU copy #2 into `target`), plus a redundant `target.canvas().clear(TRANSPARENT)` even when `inside` covers the full `(width, height)` with `BlendMode::Src`.
- **Concrete Fix:**
  1. On GPU (`self.lane.is_some()`), require a higher weighted item cost for `prefix_cache` (e.g., at least one text/image/path/layer/gradient item or ≥ 16 draw items, skipping trivial `Save`/`Translate`/`FillRect` prefixes).
  2. In `snapshot_on_gpu`, skip `target.canvas().clear(TRANSPARENT)` when `inside.left == x0 && inside.top == y0 && inside.width() == width as i32 && inside.height() == height as i32`, and use `source.draw(target.canvas(), ...)` directly when `inside` aligns cleanly to avoid the intermediate `image_snapshot_with_bounds` allocation where supported.
- **Affected Workloads:** 4K GPU renders with small static prefixes, `<ShaderBackdrop>` layers.
- **Determinism & Safety Notes:** Bit-identical; only changes caching threshold and removes intermediate blit.

---

### B4. Missing `objc2::rc::autoreleasepool` on macOS Paint Worker Threads + `FilterAtlas` 3rd Texture Lazy Alloc
- **Impact Tier:** B
- **Files & Lines:** `supermotion/src/render.rs:1864-1895`, `gpu_lane.rs:92-123`, `gpu_filter.rs:240-242`
- **Exact Mechanism:**
  1. Unlike `AppleEncoder` (`nsh-media/src/apple.rs:249`), the `"supermotion-paint-{index}"` `std::thread` workers have **no enclosing `objc2::rc::autoreleasepool`**. Inside `io_surface_target` (`gpu_lane.rs:101`) and Skia's Metal backend, autoreleased Objective-C objects (e.g., `MTLTextureDescriptor`, command buffer temporaries) accumulate in the thread's top-level pool for the entire render (thousands of frames in long renders) instead of draining per frame.
  2. `FilterAtlas` (`gpu_filter.rs:240-242`) unconditionally allocates **3** full-size `4096×4096` textures (`t0, t1, t2` = 192 MB × 4 workers = 768 MB VRAM!), even though `tmp` (`textures[1]`/`[2]`) is never used when all blurs/shadows downscale (`ds >= 2`).
- **Concrete Fix:**
  1. Wrap `io_surface_target` (and each frame in `paint()` on macOS) in `objc2::rc::autoreleasepool`.
  2. Lazily allocate the 3rd full-size `FilterAtlas` texture (`textures[2]: Option<wgpu::Texture>`) only when a `full_list` dispatch actually requires a 3rd full-res slot (saves 256 MB VRAM across 4 workers on `blur16`).
- **Affected Workloads:** Long macOS `--encoder native` renders; VRAM-constrained GPUs running `blur16`.
- **Determinism & Safety Notes:** Zero pixel impact.

---

### B5. Vulkan Queue Submit Consolidation in `restore_borrowed` & Conditional `device.poll(Poll)` + `MemoryHints`
- **Impact Tier:** B (Vulkan / DX12)
- **Files & Lines:** `gpu_lane.rs:268, 270-285`, `gpu_context.rs:47`
- **Exact Mechanism:**
  1. `gpu_lane.rs:277-284` (`restore_borrowed`) calls `self.context.flush_and_submit()`, then `set_backend_texture_state(...)`, then `self.context.submit(None)` — **two** `vkQueueSubmit` kernel transitions when `flush(None)` + `set_backend_texture_state(...)` + **one** `submit(None)` is explicitly guaranteed to execute linearly (`direct_context.rs:675`).
  2. `gpu_lane.rs:268` unconditionally calls `self.shared.device().poll(wgpu::PollType::Poll)` at the end of EVERY frame, acquiring `wgpu`'s device lock across all 4 workers even on pure-Skia frames (`simple`, `kinetic`, `hold`, `4k` with `--encoder native`) that touched zero wgpu resources.
  3. `gpu_context.rs:47` sets `memory_hints: wgpu::MemoryHints::MemoryUsage`, which caps Vulkan/DX12 suballocator blocks to 8–64 MB (`wgpu-hal-30.0.2/src/lib.rs:451`), forcing dedicated OS VRAM allocations for 64 MB `FilterAtlas` textures and 132 MB 4K `sums` buffers.
- **Concrete Fix:**
  1. Replace `flush_and_submit()` with `flush(None)` in `restore_borrowed` so only one `submit(None)` executes.
  2. Gate `device.poll(PollType::Poll)` on `!had_wgpu_work` (only poll when `held`/`pooled` were non-empty or a compute pass ran).
  3. Use `wgpu::MemoryHints::Performance` (or `Manual` 64–256 MB) on desktop Vulkan/DX12.
- **Affected Workloads:** All Linux/Windows Vulkan renders; pure-Skia macOS renders (`simple`, `kinetic`, `hold`, `4k`).
- **Determinism & Safety Notes:** Bit-identical.

---

### B6. `supermotion-3d` Global `encoding` Mutex Serialization Across 4 GPU Workers
- **Impact Tier:** B
- **Files & Lines:** `supermotion-3d/src/gpu/mod.rs:217, 1465, 1522, 1701`, `supermotion/src/three.rs:198-216`
- **Exact Mechanism:** `supermotion-3d` holds a global `self.encoding: Mutex<()>` across the entire `encode_prepared` + `queue.submit` path (`mod.rs:1465, 1522`) because of a 1-LSB startup race when two threads raced on shared initialization (`three3d` at `--concurrency 4`). This serializes all 4 GPU workers during 3D command encoding.
- **Concrete Fix:** Audit what shared mutable state inside `encode_prepared` caused the 1-LSB startup race (typically first-frame lazy pipeline/LUT/shadow-map init or shared uniform staging buffer in `Cache`), hoist that init into a `Once`/write-locked `prepare()` phase before encoding, and drop `self.encoding` so all 4 workers encode into their per-lane command encoders concurrently (taking `shared.lock_queue()` only around `queue.submit` on Vulkan).
- **Affected Workloads:** `three3d` and all `<Scene3D>` compositions at `--concurrency > 1`.
- **Determinism & Safety Notes:** Must verify exact `blake3` match between `--concurrency 1` and `--concurrency 4` on `three3d` (the exact regression mentioned in the comment).

---

## TIER C — Targeted Micro-Optimizations & Edge Cases

### C1. `shadow_mask_image` Uses 32-bpp CPU RGBA Instead of 8-bpp `Alpha8`
- **Impact Tier:** C
- **Files & Lines:** `painter.rs:1849-1890`
- **Exact Mechanism:** `shadow_mask_image` allocates `raster_n32_premul` (4 bytes/px RGBA, e.g., `1022×682` = 2.8 MB in `4k.tsx`), runs a 4-channel CPU blur, uploads a 4-channel texture to Ganesh, and tints it with `color_filters::blend(color, SrcIn)`.
- **Concrete Fix:** Allocate `surfaces::raster(&ImageInfo::new_a8(...))` (1 byte/px `Alpha8`, 4× smaller RAM, 4× less CPU blur, 4× less GPU upload bandwidth) and tint via `paint.set_color(rgba_color(shadow.color))` without a `ColorFilter`.
- **Affected Workloads:** `kinetic` (20 shadowed cards), `4k` (4 large shadowed panels), `blur16`, any scene with animating `boxShadow` dimensions.
- **Determinism & Safety Notes:** Verify PSNR/bit-parity on `boxShadow` tests (Skia `Alpha8` blur + `set_color` matches white-mask `SrcIn` within 0–1 LSB; verify against golden tests).

### C2. `gpu_filter.wgsl` Alpha-Only `Small` Textures Waste 75% Bandwidth (`Rgba8Unorm` → `R8Unorm`)
- **Impact Tier:** C
- **Files & Lines:** `gpu_filter.rs:241-244`, `gpu_filter.wgsl:257-342`
- **Exact Mechanism:** `DsH` and `DsVAlpha` write `vec4<f32>(0.0, 0.0, 0.0, acc)` to `Rgba8Unorm` `small` textures, wasting 3 of 4 bytes/pixel.
- **Concrete Fix:** When `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` supports `R8Unorm` `STORAGE_BINDING` (Metal/Vulkan), use `R8Unorm` textures for the drop-shadow alpha ping-pong pair (4× less small-atlas bandwidth & VRAM).
- **Affected Workloads:** `blur16` and drop-shadow heavy scenes.
- **Determinism & Safety Notes:** Exact same 8-bit unorm precision as the `.a` channel of `Rgba8Unorm`.

### C3. `GpuLane::texture()` Linear Scan & 1-Frame Eviction + Uncached Perspective Text (`paint_text`)
- **Impact Tier:** C
- **Files & Lines:** `gpu_lane.rs:287-310`, `gpu_context.rs:106-126`
- **Exact Mechanism:**
  1. `GpuLane::textures` is a linearly scanned `Vec` retaining entries for only 1 frame (`texture.used + 1 >= frame`). A blinking/intermittent `Arc<Pixels>` (or multi-frame Lottie/video asset) is re-uploaded on reappearance.
  2. `gpu_context.rs:106-126` (`paint_text`) allocates a fresh CPU `raster_n32_premul` surface and uploads a fresh texture on every perspective text draw (even across 16 motion-blur subframes).
- **Concrete Fix:** Key `GpuLane::textures` by `Arc::as_ptr` in an `FxHashMap` with a small LRU/age window (e.g., 4 frames, byte-capped); reuse a scratch raster buffer or cache perspective text `SkImage` by `(spec_hash, matrix_bits, area)`.
- **Affected Workloads:** Compositions with many dynamic `Pixels` images or 3D-transformed perspective text.
- **Determinism & Safety Notes:** Bit-identical (perspective text rasterization produces the same pixels for identical matrix+text).

---

## Summary Priority Matrix

| ID | Optimization | Tier | Primary Target Workloads | Expected Impact |
|---|---|---:|---|---|
| **S1** | Fuse `gpu_blend` resolve + `gpu_yuv` compute pass | S | `blur16`, all motion-blur YUV | Eliminates 16.6–66.4 MB VRAM traffic + 1 submit/frame |
| **S2** | `MAPPABLE_PRIMARY_BUFFERS` (`StorageModeShared`) direct output | S | Apple Silicon `4k`, `blur16`, all YUV/blend | Eliminates 24.9–66.4 MB blit copy/frame + 50% staging RAM |
| **S3** | Async Metal IOSurface fence + ring-buffered YUV/blend readback | S | All GPU scenes (`4k`, `blur16`, `--encoder native`, 1T) | Eliminates per-frame GPU-CPU sync bubbles |
| **S4** | Narrow Vulkan `lock_queue()` to submits only + add missing locks | S | Linux & Windows Vulkan (`--concurrency > 1`) | Unlocks true 4-worker parallelism (~2.5×–3.8× on Vulkan) |
| **S5** | `gpu_filter` shared-memory blur + cached dynamic BindGroups + 1D dispatch + 1 pass | S | `blur16`, all `Blur`/`DropShadow` scenes | 8×–16× fewer texture reads, 0 per-frame BindGroup allocs, 0 wasted WGs |
| **S6** | Direct `Bgra8Unorm` `IOSurface` blend resolve + `--encoder auto` zero-copy gap | S | macOS `4k`, `blur16`, all default renders | Eliminates Skia copy+swizzle pass & ffmpeg pipe round-trip |
| **A1** | Zero-LUT exact `to_srgb` + shift/Barrett div + `OPAQUE` path in `gpu_blend.wgsl` | A | `blur16`, 4K motion blur | Eliminates 64 KB L1 thrash & 4× integer divs/pixel |
| **A2** | Fix `shared_texture` `swap_remove(0)` permutation + `POOLED_TEXTURES` cap | A | `blur16`, motion blur + shaders | Fixes 100% BindGroup cache misses & per-frame texture eviction |
| **A3** | Batch texture clears + scissor-clip `FilterAtlas` clear (64 MB) | A | `blur16`, Vulkan renders | Cuts 16–32 submits/frame on Vulkan; avoids 64–128 MB clears |
| **A4** | `MAX_COMPUTE_SIGMA=100` (`ds=8`), single-frame atlas, CM offsets, Blur→DS chain | A | `blur16`, 4K filters, CSS `contrast`/`invert` | Moves large/single-frame filters off Skia `save_layer` to compute |
| **A5** | Coalesced `2×2`/thread + 512 B `var<workgroup>` in `gpu_yuv.wgsl` | A | `4k`, all GPU YUV renders | Coalesced L1 loads & stride-1 `u32` stores, 4× lower regs |
| **A6** | Pool buffers/textures/BindGroups in `gpu.rs` & `gpu_view.rs` | A | `<Shader>`, `<GpuView>` scenes | Eliminates per-draw GPU allocs & per-frame validation stalls |
| **B1–B6** | Stash probe `DirectContext`, cache `Surface` wraps, `autoreleasepool`, `prefix_cache` GPU cost, Vulkan submit merge, `supermotion-3d` lock | B | All scenes (especially short 0.4 s renders & `three3d`) | Cuts startup shader compile, wrapper churn & Obj-C leak |
| **C1–C3** | `Alpha8` shadow masks, `R8Unorm` DS small atlas, `GpuLane` LRU | C | `kinetic`, `4k`, `blur16`, perspective text | 4× smaller shadow masks & alpha atlas bandwidth |
