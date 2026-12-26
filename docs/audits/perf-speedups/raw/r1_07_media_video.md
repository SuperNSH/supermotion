# `crates/nsh-media` Performance Audit Report

Code-verified, read-only audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed/crates/nsh-media`. All line numbers verified directly against current source.

---

## Tier S — Highest Impact (2x–20x on hot paths)

### M-01 [S] `apple.rs`: 1ms `isReadyForMoreMediaData` sleep polling & synchronous audio mixing stall VideoToolbox
- **Files & Lines**: `apple.rs:72`, `apple.rs:257-273` (`write_frame_body`), `apple.rs:324-337` (`drain_audio`); `apple/audio.rs:64-95` (`AudioFeed::feed`)
- **Exact Mechanism**:
  1. `POLL = Duration::from_millis(1)` (`apple.rs:72`). Whenever `self.video.isReadyForMoreMediaData()` returns `false` under backpressure, `write_frame_body` executes `thread::sleep(POLL)` (`apple.rs:270`). macOS timer coalescing turns a 1ms sleep into ~1.2–2.0ms, losing an entire frame period at 300–600+ fps and capping high-FPS native encodes.
  2. `write_frame_body` calls `self.feed_audio()` (`apple.rs:261`) synchronously on the video writer thread *before* every video frame. `AudioFeed::feed` loops while `self.input.isReadyForMoreMediaData()` is true, running `Mixer::next_block`, allocating `CMBlockBuffer`, and copying PCM (`apple/audio.rs:64-95`, `116-155`). At encode start, AVAssetWriter accepts seconds of audio up front, blocking frame 0 video submission, and serializes CPU audio mixing with video `fill()` + VideoToolbox submission throughout.
- **Concrete Fix**:
  1. Switch `AVAssetWriterInput` feeding to event-driven `requestMediaDataWhenReadyOnQueue:usingBlock:` on dedicated GCD serial queues (video queue + audio queue) backed by bounded `Mutex<VecDeque>` + `Condvar` (wakes in ~10–50µs when VideoToolbox frees a slot, and lets audio mix/encode concurrently without blocking video).
  2. If retaining synchronous `write_frame` without GCD pull inversion, replace fixed 1ms `POLL` with short `spin_loop()` (~10µs) → `thread::yield_now()` → exponential sub-ms backoff (`50µs -> 100µs -> 250µs -> 1ms`), and move `Mixer::next_block` onto a background producer thread feeding a small `sync_channel` of PCM blocks.
- **Affected Workloads**: All macOS `--encoder native` renders, especially 300–600 fps simple/kinetic/hold renders, 4K native encodes, and any native encode with audio.
- **Determinism & Safety**: Video frames still carry exact `CMTime` PTS (`frame_time`) and append in strict index order; zero change to encoded pixel inputs or audio sample timing.

### M-02 [S] `planes.rs`: Zero SIMD in YUV→RGBA + per-frame `std::thread::scope` OS thread spawning (even for tiny mip levels)
- **Files & Lines**: `planes.rs:239-256` (`Converter::convert`), `planes.rs:266-299` (`convert_samples`), `planes.rs:301-366` (`chroma_row`), `planes.rs:368-386` (`plain_row`), `planes.rs:436-454` (`box_row`)
- **Exact Mechanism**:
  1. **100% scalar pixel math**: `box_row`, `chroma_row` (vertical lerp + horizontal 2-tap upsampling), and `plain_row` (4 `i32` muls + 3 shifts + 3 clamps + `biases[x % 8]` per pixel) have zero NEON or AVX2 SIMD. Every scanline also widens 8-bit samples to three `Vec<i32>` row buffers (`luma`, `cb`, `cr`) + `scratch` (`planes.rs:274-275`), allocating 4 heap `Vec<i32>`s *per thread per frame* (320 KB/frame at 4K across 6 threads).
  2. **Per-frame OS thread churn**: `Converter::convert` spawns up to `MAX_THREADS = 6` brand-new OS threads via `std::thread::scope` on *every decoded video frame* (`planes.rs:248-255`), while the calling thread sits idle instead of processing stripe 0 (~200–400µs pthread create/join per frame on macOS; multiplies across concurrent `read_ahead` clip threads).
  3. **Mip-level thread bug**: Line 243 computes `threads` from full-res `self.planes.width * self.planes.height / PIXELS_PER_THREAD`, ignoring `level`! A 4K clip decoded at `level = 3` (480×270) or `level = 4` (240×135 = 32K pixels) still spawns 6 OS threads.
- **Concrete Fix**:
  1. Add NEON (aarch64) & AVX2 (x86_64) SIMD paths for `plain_row` (specializing the only two `shift` values `18` and `20` from `planes.rs:195`: NEON `vsubq_s32`/`vmulq_n_s32`/`vmlaq_n_s32`/`vshrq_n_s32::<SHIFT>`/`vqmovn_s32`/`vqmovun_s16`/`vst4q_u8` 16 px/iter; AVX2 `_mm256_mullo_epi32`/`_mm256_srai_epi32`/`_mm256_packs_epi32`/`_mm256_packus_epi16` 8–16 px/iter), plus vectorized `chroma_row` and `box_row` (`vshll_n_u8`, `vpaddlq_u8`/`vpadalq_u8`). Expected **6x–12x** speedup.
  2. Replace per-frame `thread::scope` with a small persistent static worker pool (or reuse `MAX_THREADS - 1` workers + run stripe 0 on the calling thread) with persistent per-worker `luma`/`cb`/`cr`/`scratch` buffers.
  3. Base `threads` on actual scaled work (e.g., output pixels + weighted box-read pixels) so `level >= 2` doesn't fan out unnecessarily.
- **Affected Workloads**: Every composition containing video clips (especially 4K, 10-bit, multi-clip, and scaled picture-in-picture clips).
- **Determinism & Safety**: Exact `i32` arithmetic (`(luma - luma_zero) * m.luma + bias`, `>> 18` or `>> 20`, saturating clamp `0..=255`) is **100% bit-identical** between scalar, NEON, AVX2, and any thread count (already tested by `a_picture_split_over_threads_is_the_same_as_one_done_by_rows` at `planes.rs:614`).

### M-03 [S] `ffmpeg.rs`: NV12→YUV420p→NV12 double conversion roundtrip on VideoToolbox!
- **Files & Lines**: `ffmpeg.rs:784-791` (`arguments_with`), `ffmpeg.rs:1690-1695` (`video_filter`); caller `crates/supermotion/src/render.rs:2485-2489` (`yuv_layout`)
- **Exact Mechanism**: For `Hardware::VideoToolbox` (`h264_videotoolbox` / `hevc_videotoolbox`), `render.rs:2485-2489` intentionally produces `FrameLayout::Nv12` frames because VideoToolbox consumes NV12 natively. However, `ffmpeg.rs:1694` emits `-vf setparams=...,format=yuv420p` and `ffmpeg.rs:786` emits `-pix_fmt yuv420p`. This forces ffmpeg to insert a CPU `swscale` filter converting every NV12 frame into planar YUV420p, and then `videotoolboxenc` converts YUV420p *back* to NV12/CVPixelBuffer!
- **Concrete Fix**: When `hardware == Hardware::VideoToolbox && self.input == FrameLayout::Nv12 && pix_fmt == PixelFormat::Yuv420p`, pass `-pix_fmt nv12` (instead of `yuv420p`) and emit only `TAGS` (`setparams=...`) without `,format=yuv420p` (or pass input color tags `-color_primaries bt709 -color_trc bt709 -colorspace bt709 -color_range tv` before `-i pipe:0` and skip `-vf` entirely when `input` matches output pix_fmt).
- **Affected Workloads**: All macOS ffmpeg VideoToolbox encodes (`hevc_videotoolbox`, `h264_videotoolbox` on <8-core Macs or `--hardware videotoolbox`), especially 4K.
- **Determinism & Safety**: Eliminates a lossless-format-repack `swscale` node; VideoToolbox receives the exact same Y/Cb/Cr sample values directly. (Update test `nv12_input_is_declared_to_ffmpeg_and_only_tagged` at `ffmpeg.rs:3446` to distinguish software `yuv420p` vs VideoToolbox `nv12`).

### M-04 [S] `yuv.rs`: Major untapped bit-exact NEON & AVX2 SIMD speedups (especially AVX2 planar stack-bounce & NEON 3→2 chroma multiply)
- **Files & Lines**: `yuv.rs:195-296` (`simd_neon`), `yuv.rs:320-430` (`simd_avx2`)
- **Exact Mechanism**:
  - **NEON (`yuv.rs:195-296`)**:
    1. `chroma_8` (`yuv.rs:266-286`) executes 12 widening multiply-accumulates (`vmlal_n_s16`) per 8 pixels (= 48 per 32-pixel loop iter). Because `-103 - 347 + 450 == 0` and `450 - 409 - 41 == 0`, exact algebraic identities hold:
       - `-103*r - 347*g + 450*b == 103*(b - r) + 347*(b - g)` (2 MACs instead of 3!)
       - `450*r - 409*g - 41*b == 409*(r - g) - 41*(b - r)` (2 MACs instead of 3, reusing `b - r`!)
    2. Uses `vget_high_s16` + `vmlal_n_s16` instead of `vmlal_high_n_s16` (`smlal2`) and `vmovl_u8(vget_high_u8(..))` instead of `vmovl_high_u8`, adding ~24 redundant register-move instructions per 32 pixels.
    3. `vcombine_s16(vmovn_s32(vshrq_n_s32::<10>(lo)), vmovn_s32(vshrq_n_s32::<10>(hi)))` (`yuv.rs:261, 284-285`) is 5 instructions each (60/iter) where `vshrn_high_n_s32::<10>(vshrn_n_s32::<10>(lo), hi)` is 2 instructions (24/iter — saves 36 insts/iter!).
    4. Folding `+16 << 10` into luma bias (`16896`) allows `vmovn_high_u16(vmovn_u16(y16_0), y16_1)`, removing `vqmovun_s16`, `vadd_u8(16)`, and `vcombine_u8`. Folding `+128 << 10` into chroma bias (`131584`) keeps Cb/Cr positive (`16..=240`) so `vrshrn_n_u16::<2>` eliminates `chroma_sum_bias` adds (and optionally narrowing `t.cb`/`t.cr` to `uint8x16_t` + `vpaddlq_u8`/`vpadalq_u8` cuts live register pressure across `eval_16(bot_px)` from 5 to 3 registers).
    5. `OVER_BLACK == true` (`yuv.rs:240-248`) has **no opaque fast-path**: runs 36 premul mul/shift ops per 32 pixels even when `vminvq_u8(vandq_u8(top_px.3, bot_px.3)) == 255`.
  - **AVX2 (`yuv.rs:320-430`)**:
    1. **Severe bug on default software path (`ChromaRow::Planar`, `yuv.rs:361-368`)**: Software H.264/HEVC/VP9/AV1 uses `FrameLayout::Yuv420p` (`PLANAR = true`). For *every 8 pixels*, AVX2 stores `chroma_bytes` to stack `[0u8; 8]` and loops byte-by-byte with scalar `chroma.put`! A single `_mm_shuffle_epi8` with `[0,2,4,6, 1,3,5,7, ...]` splits U and V in 1 cycle for direct 32-bit (or 64-bit at 16 px/iter) stores.
    2. Loop processes only **8 pixels/iter** (`yuv.rs:336`) with 64-bit stores and 7 slow `_mm256_hadd_epi32` (3 uops each) per 8×2 block, plus `pack_8_u8` permutes per 8 pixels. Widening to **16 pixels/iter** uses full 128-bit stores for luma/interleaved chroma, 64-bit stores for planar U/V, halves `packs`/`permute4x64` overhead, and enables the 2-multiply chroma identity + folded `+16 << 10` bias + `_mm256_movemask_epi8` opaque fast path for `OVER_BLACK == true`.
- **Concrete Fix**: Apply all bit-exact NEON & AVX2 transformations above; verify against the existing exhaustive `simd_matches_scalar_across_widths_and_color_ramps` and `planar_yuv420p_is_nv12_with_its_chroma_split_into_planes` tests.
- **Affected Workloads**: All CPU renders (1080p/4K), simple/kinetic/hold, Windows native, GStreamer native, and ffmpeg YUV piping on both Apple Silicon and x86_64.
- **Determinism & Safety**: Every transformation is an exact integer identity (verified: `cb + 131072 >= 16834 > 0`, `shrn #10` extracts exact bits `[25:10]` for both signed and unsigned, `vrshrn_n_u16::<2>` computes exact `(sum + 2) >> 2` for `sum >= 64`). **Do NOT** average RGB across the 2×2 block before matrix multiply, because per-pixel `>> 10` truncation happens before the 2×2 average in the reference contract.

### M-05 [S] `apple.rs` & `encoder.rs`: Feed native `420v` (NV12) to `AppleEncoder` instead of `32BGRA`
- **Files & Lines**: `apple.rs:614-640` (`pixel_attributes`), `apple.rs:433-457` (`append`), `apple.rs:220-226` (`zero_copy_pool`); `encoder.rs:81-94`, `encoder.rs:153-162` (`reject_ffmpeg_only`)
- **Exact Mechanism**: `apple.rs:634` always creates the `CVPixelBufferPool` with `kCVPixelFormatType_32BGRA` (4 B/px = 33.2 MB/frame at 4K), and `encoder.rs:154` rejects `FrameLayout::Nv12` for native encoders. On every non-zero-copy path (CPU renders, `flatten=true`, or when GPU zero-copy is off), `AppleEncoder::append` writes 33.2 MB of BGRA single-threaded on the writer thread, and then VideoToolbox's `VTCompressionSession` must run an internal `VTPixelTransferSession` BGRA→NV12 pass before hardware H.264/HEVC encoding. Even on GPU zero-copy, Skia/Metal renders `32BGRA`, still incurring VideoToolbox's BGRA→NV12 conversion.
- **Concrete Fix**:
  1. Allow `FrameLayout::Nv12` in `encoder.rs` for `AppleEncoder` when `codec` is `H264 | Hevc` (`Alpha::Opaque`).
  2. When `config.input == FrameLayout::Nv12` (or on CPU path for `Alpha::Opaque`), configure `pixel_attributes` with `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` (`420v`), lock the buffer, and copy/convert directly into plane 0 (`CVPixelBufferGetBaseAddressOfPlane(0)`) and plane 1 (`CVPixelBufferGetBaseAddressOfPlane(1)`), honoring each plane's `CVPixelBufferGetBytesPerRowOfPlane`. Cuts pixel-buffer write bandwidth by **2.67x** (12.4 MB vs 33.2 MB at 4K), skips VideoToolbox's internal RGB→NV12 pass, and lets painter worker threads convert RGBA→NV12 in parallel (or via GPU `paint_yuv`).
  3. *(GPU zero-copy extension)*: Since `kCVPixelBufferMetalCompatibilityKey = true` supports bi-planar `420v` IOSurfaces (`newTextureWithDescriptor:iosurface:plane:0/1` as `R8Unorm`/`RG8Unorm`), `nsh-render`'s existing `gpu_yuv` shader can write NV12 directly into a `420v` IOSurface—achieving *both* zero CPU readback AND zero VideoToolbox CSC!
- **Affected Workloads**: macOS `--encoder native` H.264/HEVC (CPU & GPU, especially 4K).
- **Determinism & Safety**: Uses the exact BT.709 limited-range NV12 equations already tested in `yuv.rs` (`420v` = video range 16–235 / 16–240), matching `attach_tags` BT.709 metadata. Keep `32BGRA` for `HevcAlpha` and `ProRes4444`.

### M-06 [S] `decode.rs`: 4K read-ahead collapses to synchronous rendezvous (`sync_channel(0)`) + un-enlarged decoder stdout pipes
- **Files & Lines**: `decode.rs:36`, `decode.rs:1047`, `decode.rs:1395-1399` (`read_ahead_frames`); `decode.rs:835-895` (`Decoder::open`, `read_into`)
- **Exact Mechanism**:
  1. **Zero read-ahead on 4K & multi-clip 1080p**: `READ_AHEAD_BYTES = 32 MiB` (`decode.rs:36`). For a 4K YUV420p clip, `held_len` (`decode.rs:728-733`) is `12.4 MiB (raw) + 33.2 MiB (RGBA) = 45.6 MiB`. `read_ahead_frames` computes `(32 MiB / 45.6 MiB) = 0`! Similarly, 3 concurrent 1080p clips compute `32 MiB / 11.4 MiB / 3 = 0`! `mpsc::sync_channel(0)` (`decode.rs:1047`) is a **synchronous rendezvous channel**: the `read_ahead` thread blocks completely on `sender.send` and cannot decode or YUV→RGBA convert frame `k+1` while the consumer renders frame `k`.
  2. **Tiny OS stdout pipe**: `Decoder::open` (`decode.rs:845`) uses raw `Stdio::piped()` with NO pipe buffer enlargement (16–64 KB on macOS/Linux, 4 KB on Windows), even though `ffmpeg.rs:1181-1237` already enlarges encoder stdin pipes! Reading a 4K raw frame (12.4–33.2 MB) over a 64 KB pipe triggers **200–520 `read`/`write` context switches per frame**.
- **Concrete Fix**:
  1. Clamp `read_ahead_frames` to `.max(1)` whenever `self.ahead > 0`, and raise `READ_AHEAD_BYTES` (e.g., 128–192 MiB) so 4K gets 2–3 frames of async decode+develop overlap.
  2. Share `ffmpeg.rs`'s large-buffer IPC helper (macOS `UnixStream::pair` with 4 MiB `SO_SNDBUF`/`SO_RCVBUF`, Linux `F_SETPIPE_SZ`, Windows `CreatePipe(4 MiB)`) for `Decoder::open`'s stdout pipe.
- **Affected Workloads**: All 4K video-clip compositions and 3+ multi-clip 1080p compositions.
- **Determinism & Safety**: Pure pipelining/IPC buffering; decoded frame bytes are 100% identical.

### M-07 [S] `apple/video.rs`: Byte-by-byte scalar `Side::copy` reads bi-planar chroma 2× and ProRes 4444 4×
- **Files & Lines**: `apple/video.rs:97-131` (`Side::copy`), `apple/video.rs:211-266` (`copy_picture`, `sides_of`)
- **Exact Mechanism**:
  1. For the 95% unrotated case (`Turn { swap: false, flip_x: false, flip_y: false }`), `Side::copy` copies every pixel via a byte-by-byte bounds-checked scalar iterator (`*out = self.bytes[at]`, `apple/video.rs:117`) instead of `copy_from_slice` (`memcpy`) for contiguous 8-bit luma/alpha planes (8.3M scalar iterations per 4K frame).
  2. `sides_of` (`apple/video.rs:256-260`) registers Plane 1 (interleaved NV12/P010 CbCr) **twice** with `step = 2*sample` and `offset = 0` / `offset = sample`, reading the entire chroma plane twice in scalar strided loops instead of a single-pass NEON `vld2q_u8` / `vld2q_u16` deinterleave.
  3. For `kCVPixelFormatType_4444AYpCbCr16` (ProRes 4444, `apple/video.rs:246-252`), it scans the entire 64-bit-per-pixel buffer **four separate times** in scalar byte loops instead of single-pass NEON `vld4q_u16` + `vshrq_n_u16::<4>`.
- **Concrete Fix**: Add an unrotated (`!turn.swap && !turn.flip_x && !turn.flip_y`) fast path in `copy_picture`:
  - Contiguous 8-bit plane (`step == 1, shift == None`): row-wise `copy_from_slice` (or single `copy_from_slice` when `stride == width`).
  - Contiguous 10-bit plane (`step == 2, shift == Some(6)`): NEON `vld1q_u16` + `vshrq_n_u16::<6>` + `vst1q_u16` (8 samples/iter).
  - Bi-planar 8-bit/10-bit chroma: single-pass NEON `vld2q_u8` → `vst1q_u8(cb)` + `vst1q_u8(cr)` (and `vld2q_u16` + `vshrq_n_u16::<6>` for 10-bit).
  - `4444AYpCbCr16`: single-pass NEON `vld4q_u16` + `vshrq_n_u16::<4>` → 4 planar stores.
  - *(Longer term)*: let `planes.rs` read bi-planar NV12/P010 directly from locked `CVPixelBuffer` to skip the intermediate planar copy entirely.
- **Affected Workloads**: All macOS native video decoding (`apple/video.rs`, used when ffmpeg is absent or via `VideoSource::open_native`).
- **Determinism & Safety**: Exact byte/shift rearrangement; 100% bit-identical to current `Side::copy`.

---

## Tier A — High Impact (20%–500% on key workloads)

### M-08 [A] `apple.rs`, `windows.rs`, `gstreamer.rs`: Cache converted buffers across held/duplicate frames via `Arc::ptr_eq`
- **Files & Lines**: `frame.rs:99-105`; `apple.rs:433-457` (`append`); `windows.rs:292-298` (`write_video`); `gstreamer.rs:403-424` (`write_frame`)
- **Exact Mechanism**: `Frame` is immutable and wraps `Arc<FrameBacking>` (`frame.rs:102`). Duplicate/held frames from `render.rs:3385` (`pixels.clone()`) share the exact same `Arc`. Yet:
  - `AppleEncoder::append` (CPU/`Bytes` path) checks out a new `CVPixelBuffer`, locks it, reconverts 8–33 MB via `fill()`, unlocks, and re-attaches 3–4 CF tags on every held frame!
  - `WindowsEncoder::write_video` and `GStreamerEncoder::write_frame` reconvert all pixels via `yuv::nv12()` on every held frame!
- **Concrete Fix**: Add `pub(crate) fn shares_backing(&self, other: &Self) -> bool { Arc::ptr_eq(&self.pixels, &other.pixels) }` on `Frame`.
  - In `AppleEncoder`: store `last: Option<(Frame, CFRetained<CVPixelBuffer>)>`. If `last` matches `frame.shares_backing()`, skip `new_pixel_buffer`, `fill()`, and `attach_tags()` and append the cached immutable `CVPixelBuffer` directly (already proven safe by test `apple.rs:1203-1204`).
  - In `GStreamerEncoder`: store `last: Option<Frame>` alongside a reusable `scratch: Vec<u8>` NV12/I420 buffer; if `shares_backing()`, skip conversion and write `scratch` directly.
  - In `WindowsEncoder`: store `last: Option<(Frame, IMFMediaBuffer)>` (or cached NV12 `Vec<u8>`) to skip RGBA→NV12 reconversion.
- **Affected Workloads**: Hold-heavy compositions, kinetic typography, slides, pauses, and low-FPS-source videos on native encoders.
- **Determinism & Safety**: Holding `Frame` in `last` prevents ABA pointer reuse via `BufferPool`; output pixels are bit-identical.

### M-09 [A] `yuv.rs`, `windows.rs`, `gstreamer.rs`: Eliminate triple allocation/copy in `yuv::nv12` & skip GStreamer `videoconvert`
- **Files & Lines**: `yuv.rs:66-87` (`nv12`); `windows.rs:292-298`, `windows.rs:714-741` (`sample_from`); `gstreamer.rs:175-182`, `gstreamer.rs:403-424`; `encoder.rs:81-94`, `encoder.rs:153-162`
- **Exact Mechanism**:
  1. `yuv::nv12(frame, stride)` (`yuv.rs:66-87`) allocates + zero-fills `packed = vec![0; 1.5*W*H]`, converts RGBA→NV12, then allocates a *second* `out = Vec::with_capacity(1.5*stride*H)` and copies every row even when `stride == width` (true for *all* Windows frames and all width%4==0 GStreamer frames!).
  2. `WindowsEncoder::write_video` then calls `sample_from(&bytes)` (`windows.rs:714-741`), which allocates an `IMFMediaBuffer` and does a *third* full-frame `copy_nonoverlapping`!
  3. `GStreamerEncoder` converts RGBA→NV12 on CPU, pipes NV12 to `gst-launch-1.0`, and for all software encoders (`x264enc`, `x265enc`, `vp9enc`, `openh264enc`) inserts `videoconvert ! video/x-raw,format=I420` (`gstreamer.rs:175-182`)—making GStreamer do another full-frame NV12→I420 copy!
  4. `encoder.rs:84, 154` blocks `FrameLayout::Nv12`/`Yuv420p` on Windows & Linux native encoders, forcing single-threaded conversion on the writer thread instead of parallel painter threads / GPU `paint_yuv`.
- **Concrete Fix**:
  1. Add `nv12_into_strided(rgba, width, height, stride, out)` (and `yuv420p_into_strided`) writing directly to caller-supplied memory + filling only `[width..stride]` with padding bytes.
  2. On Windows: lock `IMFMediaBuffer` *first* and run `nv12_from_straight` directly into the locked buffer (0 intermediate allocs, 0 extra copies!), and accept `FrameLayout::Nv12` directly.
  3. On GStreamer: reuse one persistent `scratch: Vec<u8>` buffer on `GStreamerEncoder`; for software encoders feed `format=i420` directly via `yuv420p_into_strided` (or `FrameLayout::Yuv420p`) and drop `videoconvert` from the pipeline!
- **Affected Workloads**: All Windows Media Foundation and Linux GStreamer native encodes (especially 1080p/4K).
- **Determinism & Safety**: Exact same Y/U/V bytes; removes ~25–50 MB/frame of redundant memory traffic at 4K.

### M-10 [A] `still.rs`: Unbuffered `std::fs::File` in `write_jpeg` and `write_png` causes massive syscall overhead
- **Files & Lines**: `still.rs:22-25` (`png_file`), `still.rs:39-44` (`write_jpeg`)
- **Exact Mechanism**: Both `png_file` and `write_jpeg` pass a raw `std::fs::File` directly to `png::Encoder::new(file, ...)` and `jpeg_encoder::Encoder::new(file, ...)`. `jpeg_encoder` writes markers and Huffman-coded bytes in tiny chunks (down to 1–2 bytes per `write_all`!), triggering tens to hundreds of thousands of `write()` syscalls per JPEG image. `png` also issues dozens–hundreds of unbuffered writes per file.
- **Concrete Fix**: Wrap `file` in `std::io::BufWriter::with_capacity(256 * 1024, file)` in both `png_file` and `write_jpeg`, and explicitly call `writer.flush()` (or `into_inner()`).
- **Affected Workloads**: All JPEG and PNG still exports, `ImageSequence::jpeg`, `ImageSequence::png`, review/QA snapshots. Expected **5x–20x** speedup on `write_jpeg`.
- **Determinism & Safety**: Output bytes are 100% bit-identical.

### M-11 [A] `still.rs`: `flatten_over_black` is scalar, uses `/ 255` division 3×/px, allocates unpooled `Vec`, and copies opaque frames needlessly
- **Files & Lines**: `still.rs:72-82` (`flatten_over_black`); hot callers `crates/supermotion/src/render.rs:901, 912, 918, 3375`, `crates/supermotion/src/stage.rs:540`
- **Exact Mechanism**: `flatten_over_black` unconditionally runs `frame.data().to_vec()` (allocating & copying 8–33 MB unpooled) and then loops scalar over every pixel executing `((u32::from(*channel) * alpha + 127) / 255)` 3 times per pixel. Even when every pixel has `alpha == 255` (the overwhelming majority of frames!), it performs a full allocation, full copy, and 25M divisions at 4K.
- **Concrete Fix**:
  1. Add a fast SIMD alpha scan (`vminvq_u8` on NEON / `_mm256_movemask_epi8` on AVX2) checking if all pixels have `alpha == 255`. If all opaque, return `Ok(frame.clone())` immediately — **zero allocation, zero copy, zero math**!
  2. When any translucent pixel exists, allocate once (avoid double touch by reading `frame.data()` directly into a new/pooled `Vec<u8>`) and run NEON/AVX2 exact `(c * a + 128 + ((c * a + 128) >> 8)) >> 8` premultiply with `alpha = 255` (same proven exact identity as `apple.rs:957-962` and `yuv.rs:240-248`).
- **Affected Workloads**: All JPEG stills/sequences, live preview JPEG frames (`stage.rs`), and `--alpha-background` / `flatten=true` video renders.
- **Determinism & Safety**: Exact mathematical identity for all 65,536 `(u8, u8)` pairs; opaque `Frame`s are immutable `Arc`s so `frame.clone()` is 100% safe and bit-identical.

### M-12 [A] `frame.rs` & `decode.rs`: `BufferPool::take` 20.8 MB zero-fill ping-pong & unnecessary zero-init
- **Files & Lines**: `frame.rs:43-66` (`BufferPool`), `decode.rs:1104-1127`, `picture.rs:88-96`
- **Exact Mechanism**:
  1. `Decoders` shares a single `BufferPool` (`decode.rs:1192`) for *both* raw YUV buffers (12.4 MB at 4K) and RGBA `Picture` buffers (33.2 MB at 4K) plus scaled mip buffers. When `take(12.4 MB)` misses exact `len` and falls back to `capacity >= len` (`frame.rs:51`), it grabs a 33.2 MB RGBA buffer and shrinks its `len` to 12.4 MB. When a subsequent `take(33.2 MB)` reclaims that buffer via `capacity >= 33.2 MB`, `buffer.resize(33.2 MB, 0)` (`frame.rs:58`) **memsets 20.8 MB of zeros** on every frame!
  2. On every fresh miss (`frame.rs:54`), `vec![0; len]` faults and zeroes up to 33.2 MB even when the caller immediately overwrites 100% of bytes (`read_into`, `paint`, `nv12_from_*`, `Converter::convert`).
  3. `POOL_IDLE_BUFFERS = 16` (`frame.rs:43`) can thrash under high worker concurrency + multi-clip decoding.
- **Concrete Fix**:
  1. Bucket `BufferPool` by exact size (or prefer exact `capacity`, or never shrink a much-larger buffer for a smaller request — e.g. only reuse if `capacity <= len + len / 4`, or give `Decoders` separate `raw_pool` and `rgba_pool`).
  2. Add an internal `take_uninit` / `take_dirty` (or set length after `spare_capacity_mut` write / `resize` only on initial alloc without re-zeroing recycled buffers of matching capacity) for callers that overwrite every byte.
- **Affected Workloads**: All video-clip decoding (especially 4K & mixed mip levels) and multi-worker renders.
- **Determinism & Safety**: Every internal caller (`read_into`, `Converter::convert`, `nv12_from_*`, `paint`) overwrites `[0..len]` completely; keep public `BufferPool::take` zeroed if external callers rely on it, and use an internal `take_uninitialized` / exact-size bucketing inside `nsh-media`.

### M-13 [A] `apple.rs`: `simd_neon::convert_row` uses slow `vld4q`/`vminvq`/`vst4q` on opaque pixels; `straight_from_premultiplied_bgra` is scalar with 3× `/ alpha`
- **Files & Lines**: `apple.rs:911-947` (`simd_neon::convert_row` `Opaque | Premultiplied`), `apple.rs:780-791` (`straight_from_premultiplied_bgra`), `apple.rs:793-827` (`fill`)
- **Exact Mechanism**:
  1. In `Alpha::Opaque | Alpha::Premultiplied` (`apple.rs:915-930`), even when 100% of pixels are opaque (`alpha == 255`), the loop runs `vld4q_u8` (4-way deinterleave) + `vminvq_u8(px.3)` (horizontal vector reduction + SIMD→GPR transfer + branch every 16 pixels!) + `vst4q_u8` (4-way interleave store). On Apple Silicon, `ld4`/`st4` + `uminv` is ~2–3× slower than the `vld1q_u8`×4 + `vqtbl1q_u8`×4 + `vst1q_u8`×4 loop already used right above for `Alpha::Straight` (`apple.rs:888-902`).
  2. `straight_from_premultiplied_bgra` (`apple.rs:780-791`, invoked whenever `Frame::data()` is read on an `ApplePixelBuffer`, e.g., hashing/still/fallback) runs scalar 3× integer division `/ alpha` per pixel with **no `alpha == 255` fast path** and no NEON SIMD.
- **Concrete Fix**:
  1. In `Alpha::Opaque | Alpha::Premultiplied`: load 4 vectors via `vld1q_u8`, compute `let a_and = vandq_u8(vandq_u8(p0, p1), vandq_u8(p2, p3))`, check only the 4 alpha bytes in `a_and` (e.g. `vorrq_u32(vreinterpretq_u32_u8(a_and), vdupq_n_u32(0x00FF_FFFF))` all `0xFFFF_FFFF` — or scan 64 pixels at once). On opaque chunks (99%+), run 4× `vqtbl1q_u8(pi, BGRA_SHUFFLE)` + 4× `vst1q_u8` directly! Only take the `vld4q`/`premul_16`/`vst4q` slow path on chunks with translucent pixels.
  2. In `straight_from_premultiplied_bgra`: add NEON fast path (`vld1q_u8` + `vqtbl1q_u8` when `alpha == 255`), plus an `alpha == 255` branch and a 256-entry exact fixed-point reciprocal LUT for translucent pixels instead of integer division.
- **Affected Workloads**: macOS native CPU-path encodes (`apple.rs::fill`) and `ApplePixelBuffer` readback (`--hashes`, stills from zero-copy frames).
- **Determinism & Safety**: 100% bit-identical to `convert_row_scalar` and `straight_from_premultiplied_bgra`; verified by existing 65,536-pair exhaustive tests.

### M-14 [A] `ffmpeg.rs`: Child wait sleep polling (1–10ms per process) + stdin pipe sizing (macOS 1 MiB, Windows 4 KB, GStreamer 64 KB)
- **Files & Lines**: `ffmpeg.rs:1147-1163` (`FfmpegProcess::wait`), `ffmpeg.rs:1592-1603` (`run_cancellable`), `ffmpeg.rs:1181-1237` (`open_socket_stdin`, `enlarge_linux_pipe`), `gstreamer.rs:380-390`
- **Exact Mechanism**:
  1. `FfmpegProcess::wait` sleeps `1ms -> 2ms -> 4ms -> 8ms -> 10ms` polling `try_wait()` (to avoid holding `Mutex<Child>` while blocking `kill()`), and `run_cancellable` sleeps `5ms` per poll (`ffmpeg.rs:1598`). Every `ffprobe`, `FfmpegEncoder::finish`, segment encode, `Decoder::finish`/`Drop`, and `read_ffmpeg` pays 1–10ms of artificial sleep latency (adds up fast across 16-segment renders or multi-clip probing/seeking!).
  2. macOS `open_socket_stdin` uses `SOCKET_BUF_BYTES = 1 MiB` (`ffmpeg.rs:1186`)—smaller than even one 1080p YUV420p frame (3.1 MiB) or 4K frame (12.4 MiB). macOS `kern.ipc.maxsockbuf` defaults to 8 MiB, so probing `4 MiB -> 2 MiB -> 1 MiB` gives up to 8 MiB send+recv kernel buffering (full 1080p frame fits in one non-blocking write).
  3. **Windows** `FfmpegEncoder` has NO pipe sizing (stuck at Windows' 4 KB default anonymous pipe = 800–8,500 kernel transitions per frame!).
  4. **Linux** `GStreamerEncoder` never calls `enlarge_linux_pipe` on `gst-launch-1.0` stdin (stuck at 64 KB).
- **Concrete Fix**:
  1. On Unix: for `wait(None)`, wait with `waitid(P_PID, pid, WEXITED | WNOWAIT)` (blocks with zero polling and zero mutex held so `kill()` still works immediately!), then briefly lock `Mutex<Child>` to reap via `child.wait()`. On Windows, wait on the raw child `HANDLE` (`WaitForSingleObject` / `WaitForMultipleObjects` with a cancel Event).
  2. Probe `4 MiB -> 2 MiB -> 1 MiB` in `open_socket_stdin` (macOS) and `enlarge_linux_pipe` (Linux); call `enlarge_linux_pipe` in `gstreamer.rs`; on Windows create stdin pipe via `CreatePipe` with `nSize = 4 * 1024 * 1024` (the `windows` crate is already a dependency).
- **Affected Workloads**: Segmented encodes, short/fast encodes, multi-clip video renders, all Windows ffmpeg encodes, and Linux GStreamer encodes.
- **Determinism & Safety**: Pure OS IPC/wait mechanics; zero impact on encoded bytes. Keep PID reap serialized under `Mutex<Child>` so PID reuse cannot race with `kill()`.

### M-15 [A] `decode.rs` & `apple/video.rs`: Eliminate double `ffprobe` spawns in `probe_source` & ObjC per-frame scan in `Clip::times`
- **Files & Lines**: `decode.rs:397-452` (`probe_source`, `frame_times`), `apple/video.rs:397-435` (`Clip::times`), `apple/video.rs:641-650`
- **Exact Mechanism**:
  1. `probe_source` (`decode.rs:397-414`) spawns **`ffprobe` #1** (`probe_shape_in`: `-show_streams -show_format`) and then spawns **`ffprobe` #2** (`frame_times`: `-show_entries packet=pts_time,duration_time,flags`), plus `#3` if any packet lacks `pts_time`. That's 2–3 full process spawns + container opens (~60–150ms) per video clip!
  2. On macOS native (`apple/video.rs:397-435`), `Clip::times` creates an `AVAssetReader` and iterates *every single compressed frame* of the file via ObjC `copyNextSampleBuffer` + `CFArray`/`CFDictionary` sync lookup inside a per-frame `autoreleasepool` (50–300ms on long clips), even though `mp4.rs` already reads the entire `moov` box on line 647!
- **Concrete Fix**:
  1. For MP4/MOV clips (vast majority of inputs): parse `stts`, `ctts`, `stss`, and `elst` directly from the `moov` box already loaded by `mp4.rs` in pure Rust (<0.5 ms!), completely eliminating `ffprobe` #2 on ffmpeg builds and `Clip::times` on macOS native!
  2. For non-MP4 containers (WebM, MKV, MPEG-TS): combine `probe_shape_in` + `frame_times` into a single `ffprobe` invocation (`-show_streams -show_format -show_entries packet=stream_index,pts_time,duration_time,flags -of json` or compact), filtering packets by the selected video stream index in Rust.
- **Affected Workloads**: Composition startup / `VideoSource::open` on multi-clip timelines and long video assets.
- **Determinism & Safety**: Exact same `pts`, `keys`, and `last_duration` vectors; verify edit-list (`elst`) and B-frame (`ctts` v0/v1 signed offsets) handling against `ffprobe` in tests, falling back to `ffprobe` / `Clip::times` for fragmented MP4 (`mvex`/`moof`) or non-standard atoms.

### M-16 [A] `ffmpeg.rs`: Encoder selection & threading gaps (`prores_videotoolbox`, VP9 `VP9_THREADS=4`, AV1 `-tiles`, `scale` `-filter_threads`, VT `--draft`)
- **Files & Lines**: `ffmpeg.rs:507`, `ffmpeg.rs:904-1035` (`push_codec_args`, `push_prores`), `ffmpeg.rs:784`, `ffmpeg.rs:1690-1703`
- **Exact Mechanism**:
  1. **ProRes (`ffmpeg.rs:962-966, 1028-1030`)**: Always uses CPU `prores_ks`, even on macOS where `prores_videotoolbox` uses Apple Silicon's dedicated ProRes hardware engine (**5x–20x faster**, supports Proxy/LT/422/HQ/4444 with alpha!). Also omits `self.push_threads(args)`.
  2. **VP9 (`ffmpeg.rs:507, 945-951`)**: Hardcodes `VP9_THREADS = 4` and `-tile-columns 2` when `self.threads` is `None`, capping 12–32 core CPUs at 4 threads!
  3. **AV1 (`ffmpeg.rs:953-965`)**: `libaom-av1` sets `-row-mt 1` without `-tiles` (e.g., `-tiles 2x2`), preventing scaling past ~2–3 threads.
  4. **RGBA→YUV `scale` filter (`ffmpeg.rs:1697-1701`)**: For 10-bit (`yuv420p10le`), 4:4:4, ProRes, and `HevcAlpha`, ffmpeg's `scale` filter runs `swscale` single-threaded unless `-filter_threads` is passed (10–20ms/frame bottleneck at 4K!).
  5. **VideoToolbox `--draft` (`ffmpeg.rs:907-925`)**: `self.draft` is ignored for `h264_videotoolbox` / `hevc_videotoolbox` (missing `-prio_speed 1` / `-bf 0`).
- **Concrete Fix**:
  1. On macOS with `Hardware::Auto | Hardware::VideoToolbox`, prefer `prores_videotoolbox` when present in `ffmpeg_encoders()` (mapping profiles 0..4); pass `self.push_threads(args)` for `prores_ks`.
  2. Scale VP9 default `-threads` with available cores (e.g., `cores.clamp(4, 16)`) and use `-tile-columns 3` for ≥1440p/4K; add `-tiles 2x2` (or `4x2` at 4K) for `libaom-av1`.
  3. Pass `-filter_threads` (e.g., `self.threads` or `cores.min(8)`) when `self.input == FrameLayout::Rgba` runs `scale=...`.
  4. For VideoToolbox when `self.draft` is true, pass `-prio_speed 1` and `-bf 0`.
- **Affected Workloads**: ProRes exports on Apple Silicon, VP9/AV1 encodes on multi-core CPUs, 10-bit/4:4:4/HevcAlpha 4K encodes, and VideoToolbox `--draft` renders.
- **Determinism & Safety**: Note that changing `prores_ks` → `prores_videotoolbox` or changing tile counts changes the compressed bitstream (while staying deterministic for any fixed config & worker count); `swscale` horizontal-band `-filter_threads` is bit-identical across thread counts (verify in tests); VP9 `-row-mt 1` is deterministic for fixed `-tile-columns`.

---

## Tier B — Solid Targeted Wins (10%–100% on specific paths)

### M-17 [B] `picture.rs`, `tone.rs`, `planes.rs`: Lazy HDR converters, bounds-check-free `Table::at`, SIMD `tone_mapped_row`, opaque `straight()` fast path
- **Files & Lines**: `picture.rs:57-69` (`Developer::new`); `tone.rs:30-43` (`Table`), `tone.rs:59-118` (`ToneCurve::new`, `map`); `planes.rs:388-408` (`tone_mapped_row`, `straight`)
- **Exact Mechanism**:
  1. `Developer::new` (`picture.rs:64-68`) eagerly constructs **4 `Converter`s** (3 full `ToneCurve`s = 12–16 × 4098-entry `powf`/`bt2390` LUTs, including building the unused BT.2390 `gain` table for `Aces` and `Neutral`!) on every HDR `VideoSource::open`, even when only `ToneMapping::Auto` is used.
  2. `Table(Vec<f32>)` (`tone.rs:30-42`) has runtime length, causing ~7–8 bounds checks per pixel (~58M checks per 4K frame) in `ToneCurve::map`.
  3. `tone_mapped_row` (`planes.rs:388-401`) and `ToneCurve::map` (`tone.rs:96-118`) are scalar, running **5–6 scalar `sqrt()` instructions per pixel** and recomputing `dither` from `BAYER` inside the pixel loop (unlike `plain_row` which hoists `[i32; 8]`).
  4. `planes::straight` (`planes.rs:403-407`) runs 3 integer divisions `/ alpha` per pixel with no `alpha == 255` fast path.
- **Concrete Fix**:
  1. Make `Developer::others` lazy (`[OnceLock<Converter>; 3]`), skip building `gain` in `ToneCurve::new` when `operator.is_some()`, and share immutable `Transfer`-only `linear`/`encode`/`hlg_system_gain` tables via `OnceLock<Arc<Table>>` (~10x faster HDR clip open).
  2. Change `struct Table(Box<[f32; STEPS + 2]>)` and clamp `let index = (scaled as usize).min(STEPS);` — eliminates 100% of bounds checks with zero `unsafe`.
  3. Hoist `dither: [f32; 8]` per row in `tone_mapped_row`, and vectorize `tone_mapped_row` 4-wide (NEON `vsqrtq_f32`) / 8-wide (AVX2 `_mm256_sqrt_ps`) preserving exact IEEE `f32` op order.
  4. Add `if a == 255 { return [r, g, b, 255]; }` + 256-entry reciprocal LUT in `planes::straight`.
- **Affected Workloads**: All HDR (PQ/HLG/BT.2020) video clips and alpha-channel clips (`yuva420p`, HEVC alpha, ProRes 4444).
- **Determinism & Safety**: Lazy LUT creation, fixed-size array bounds elimination, and `alpha == 255` short-circuit are 100% bit-identical. For SIMD `f32` tone mapping, disable FMA contraction or match scalar rounding to preserve exact bit-identity across targets.

### M-18 [B] `ffmpeg.rs` & `still.rs`: `encode_webp` spawns a full `ffmpeg` process per still image (+ pipe deadlock risk)
- **Files & Lines**: `ffmpeg.rs:2253-2289` (`encode_webp`); `still.rs:219-222` (`ImageSequence::write` WebP)
- **Exact Mechanism**: Every single WebP still spawns a new `ffmpeg` subprocess, pipes 8–33 MB of raw RGBA, waits for exit, and collects stdout (~25–50ms startup overhead per image = 7.5–15s pure process spawn overhead on a 300-frame WebP sequence). Additionally, `stdin.write_all(frame.data())` (`ffmpeg.rs:2278`) runs *before* draining `stdout`/`stderr` (`wait_with_output()` at `2280`), creating a pipe deadlock risk if stderr/stdout fills before stdin finishes.
- **Concrete Fix**: Encode WebP in-process (note workspace `nsh-skia-safe` already enables the `webp` feature, or add a thin `libwebp` binding), OR for `ImageSequence::webp` stream all frames into a single persistent `ffmpeg -f rawvideo ... -c:v libwebp -f image2 frame-%05d.webp` process (and drain stdout/stderr concurrently in `encode_webp`).
- **Affected Workloads**: WebP still exports and `ImageSequence::webp`.
- **Determinism & Safety**: In-process `libwebp` / streaming `image2` is deterministic for fixed quality and input RGBA.

### M-19 [B] `apple.rs`: Respect `config.faststart` & `config.draft`, cache `CVPixelBufferPool`, batch `CVBufferSetAttachments`
- **Files & Lines**: `apple.rs:162` (`setShouldOptimizeForNetworkUse`), `apple.rs:433-457` (`append`), `apple.rs:598` (`AVVideoAllowFrameReorderingKey`), `apple.rs:614-640` (`pixel_attributes`), `apple.rs:984-1004` (`attach_tags`)
- **Exact Mechanism**:
  1. Line 162 hardcodes `writer.setShouldOptimizeForNetworkUse(true)`, ignoring `config.faststart` (`false` forces a full-file rewrite at `finishWritingWithCompletionHandler` anyway!).
  2. Line 598 hardcodes `AVVideoAllowFrameReorderingKey = true`, ignoring `config.draft` (forces B-frame reordering + deeper in-flight `CVPixelBuffer` queue in draft mode).
  3. Line 439 calls `self.adaptor.pixelBufferPool()` via ObjC msgSend on every CPU frame instead of caching `Retained<CVPixelBufferPool>` once after `startSessionAtSourceTime`.
  4. `attach_tags` (`apple.rs:984-1004`) makes 3–4 separate `CVBufferSetAttachment` calls per frame (even on recycled/duplicate buffers) instead of one `CVBufferSetAttachments` call with a prebuilt `CFDictionary`.
  5. `pixel_attributes` omits `kCVPixelBufferPoolMinimumBufferCountKey` (e.g., 6–8), causing initial dynamic IOSurface allocation churn as VideoToolbox fills its reorder buffer.
- **Concrete Fix**: Pass `config.faststart` to `setShouldOptimizeForNetworkUse`, pass `!config.draft` to `AVVideoAllowFrameReorderingKey`, cache the pool + prebuilt `CFDictionary` of color/alpha attachments on `AppleEncoder`, and set `kCVPixelBufferPoolMinimumBufferCountKey` (in pool attributes if creating pool, or keep default if adaptor ignores it—verify `AVAssetWriterInputPixelBufferAdaptor` honors it).
- **Affected Workloads**: macOS `--encoder native` (especially `--draft`, large 4K encodes with `faststart=false`, and CPU-path native encodes).
- **Determinism & Safety**: Disabling `faststart` only changes `moov` atom placement; disabling B-frames in `--draft` matches ffmpeg's `--draft` speed-over-size semantics.

### M-20 [B] `gstreamer.rs` & `windows.rs`: Startup probe churn & 50ms end-of-encode polling sleeps
- **Files & Lines**: `gstreamer.rs:48`, `gstreamer.rs:351-365`, `gstreamer.rs:460-485`, `gstreamer.rs:551-570`, `gstreamer.rs:247-266`; `windows.rs:65-67`, `windows.rs:324-351`, `windows.rs:405-445`, `windows.rs:556-599`
- **Exact Mechanism**:
  1. `GStreamerEncoder::new` runs `gst-inspect-1.0 --version` + up to 9 separate `gst-inspect-1.0 --exists <elem>` subprocesses on *every* encode (200–800ms uncached!).
  2. `GStreamerEncoder::wait_for_pipeline` sleeps `FINISH_POLL = 50ms` (`gstreamer.rs:482`), wasting ~25–50ms after exit.
  3. `WindowsEncoder`'s `audio_session` sleeps `IDLE_POLL = 50ms` (`windows.rs:415`) waiting for `release`, and `wait_audio` sleeps `POLL = 10ms` (`windows.rs:349`), wasting up to 60ms at the end of every Windows encode with audio.
  4. `WindowsEncoder::encoder_installed` (`windows.rs:556-599`) spawns a thread + initializes/tears down COM & Media Foundation (`MFTEnumEx`) on every `WindowsEncoder::new`.
  5. Both `gstreamer.rs:261` (`write_mix_wav`, also unbuffered `File`) and `windows.rs:433` (`write_audio`) allocate a fresh `Vec<u8>` per audio block via `.flat_map().collect()`.
- **Concrete Fix**: Cache GStreamer element availability (`OnceLock<HashSet<String>>` from one `gst-inspect-1.0` run) and Windows `MFTEnumEx` probe results per `(Codec, Hardware)`; replace `windows.rs` `IDLE_POLL`/`POLL` with a `Condvar` + `wait_timeout`; shorten/event-wait `gstreamer.rs` exit; reuse a scratch `Vec<u8>` (+ `BufWriter` in `write_mix_wav`, or write directly into locked `IMFMediaBuffer` in `windows.rs`).
- **Affected Workloads**: Linux GStreamer and Windows Media Foundation native encodes.
- **Determinism & Safety**: Zero effect on output bytes.

### M-21 [B] `still.rs`: PNG filter tuning, `Vec::with_capacity`, `create_dir_all` hoist, and gating AVIF `ffprobe`
- **Files & Lines**: `still.rs:11-36` (`write_png`, `encode_png`, `png_into`), `still.rs:47-51` (`encode_jpeg`), `still.rs:211-225` (`ImageSequence::write`), `still.rs:258-272` (`has_alpha_picture`)
- **Exact Mechanism**:
  1. `png_into` leaves `png::Encoder` at default `Filter::Adaptive` (trials all 5 PNG filters per scanline), even for `ImageSequence::png` which explicitly requested `png::Compression::Fast` (`still.rs:216`)! Setting `encoder.set_filter(png::Filter::Sub)` for `Compression::Fast` (and optionally exposing fast PNG for live preview `stage.rs` / `studio_host`) cuts PNG encode time ~2–3× with minimal file size increase.
  2. `encode_png` (`still.rs:17`) and `encode_jpeg` (`still.rs:48`) allocate `Vec::new()` (capacity 0), triggering ~10–15 realloc+memcpy cycles per 4K image.
  3. `ImageSequence::write` (`still.rs:212`) calls `std::fs::create_dir_all(&self.dir)` on *every single frame* (1,000+ redundant `stat` syscalls per sequence).
  4. `convert_still` (`still.rs:241, 258-272`) unconditionally spawns `ffprobe` (`has_alpha_picture`) on every non-macOS still image even when it is not AVIF/HEIF!
- **Concrete Fix**: Set `encoder.set_filter(png::Filter::Sub)` when `compression == png::Compression::Fast`; pre-size `Vec::with_capacity` in `encode_png`/`encode_jpeg`; guard `create_dir_all` with a `OnceLock<()>` or `AtomicBool` on `ImageSequence`; only invoke `has_alpha_picture` when extension is `.avif`/`.heif`/`.heic` or magic bytes contain `ftyp`.
- **Affected Workloads**: PNG/JPEG still exports, image sequences, live studio preview, non-macOS `convert_still`.
- **Determinism & Safety**: PNG is lossless (decoded RGBA is 100% bit-identical); `Filter::Sub` is deterministic.

### M-22 [B] `decode.rs` & `probe.rs`: Decoder thread oversubscription, `Decoded::raw` retention, and `probe()` `-count_frames`
- **Files & Lines**: `decode.rs:920-942` (`decode_arguments`), `decode.rs:953-975` (`Decoded`), `probe.rs:30-49` (`probe`)
- **Exact Mechanism**:
  1. `decode_arguments` leaves ffmpeg `-threads` unset (auto = all cores). With 4–6 concurrent video clips + painter threads + `Converter` workers, CPU threads severely oversubscribe.
  2. `Decoded` retains both `raw: Option<Raw>` (12.4 MB at 4K) AND `made: Vec<(View, Picture)>` (33.2 MB) in `Reader::window`, inflating memory footprint +37% and shrinking `window_len` even when only a single `View` is ever queried (normal offline render).
  3. `probe()` (`probe.rs:33`) unconditionally passes `-count_frames`, forcing `ffprobe` to **fully decode every video frame** just to count frames!
- **Concrete Fix**:
  1. Pass `-threads` scaled to concurrency (e.g., `2..=4` when multiple readers are live) in `decode_arguments`.
  2. Allow an offline/single-view mode (or evict `raw` when `window_len` pressure is high and only 1 view is active) to reclaim 12.4 MB/frame at 4K.
  3. In `probe()`, first query metadata without `-count_frames` (reading `nb_frames` or using `-count_packets`, which doesn't decode!) and only fall back to `-count_frames` when `nb_frames` is absent.
- **Affected Workloads**: Multi-clip compositions, 4K decoding memory/cache pressure, any caller of `nsh_media::probe()`.
- **Determinism & Safety**: Thread count does not affect deterministic software decoding; verify `nb_frames` matches `nb_read_frames` (only skip `-count_frames` when container provides exact `nb_frames` or `-count_packets` for CFR non-edit-list streams).

---

## Tier C — Minor / Edge-Case Optimizations

### M-23 [C] `planes.rs` & `picture.rs`: Precompute `stretch_rows` Catmull-Rom taps & SIMD-vectorize
- **Files & Lines**: `planes.rs:456-483` (`stretch_rows`), `picture.rs:92-95`
- **Exact Mechanism**: For non-square-SAR (anamorphic) videos, `stretch_rows` allocates and recomputes the `taps: Vec<([usize; 4], [f32; 4])>` table on *every single frame*, and filters scalar channel-by-channel single-threaded.
- **Concrete Fix**: Precompute `taps` once in `Developer::new` and process all 4 RGBA channels simultaneously in NEON/AVX2 `f32x4` (or fixed-point `i16`).
- **Affected Workloads**: Anamorphic (non-1:1 SAR) video clips.
- **Determinism & Safety**: Exact same tap weights and rounding.

### M-24 [C] `ffmpeg.rs`: Deduplicate `stream_shapes` (`ffprobe`) on loudness encodes, avoid double `validate()`, draft APNG/WebP flags
- **Files & Lines**: `ffmpeg.rs:911`, `ffmpeg.rs:1259-1269`, `ffmpeg.rs:1912-1925`, `ffmpeg.rs:2088-2094`, `ffmpeg.rs:970-980`
- **Exact Mechanism**:
  1. With `loudness` + `pan`/`voice`, `stream_shapes()` spawns `ffprobe` (`audio_stream`) 2–3 times for the same files (`run_loudness_measure` + `filtergraph`).
  2. `FfmpegEncoder::spawn` calls `config.validate()?` (`ffmpeg.rs:1260`) and then `config.arguments_with` calls `self.validate()?` again (`ffmpeg.rs:755`).
  3. `WebpAnim` uses default `-compression_level 4` and `Apng` hardcodes `-pred mixed` (5-filter trial per row) even in `--draft` mode.
- **Concrete Fix**: Compute `stream_shapes` once per `spawn`/`encode_audio`/`encode_segment_audio` and pass it into both measurement and final graph; add an internal `arguments_validated`; use `-compression_level 2` (WebP) / `-pred sub` (APNG) when `self.draft` is true.
- **Affected Workloads**: Loudness-normalized multi-clip audio renders, animated WebP / APNG `--draft` renders.
- **Determinism & Safety**: 100% deterministic.

### M-25 [C] Micro-allocations & scalar fallbacks (`yuv.rs`, `apple/video.rs`, `mp4.rs`, `still.rs`, `apple.rs`)
- **Files & Lines**: `yuv.rs:148-165` (`convert_pair_scalar`), `yuv.rs:432-439` (`rgb_of`); `apple/video.rs:245` (`sides_of`); `mp4.rs:47-50` (`Starts::read`); `still.rs:97` (`crop`); `apple.rs:833-857`
- **Exact Mechanism**:
  1. `yuv::convert_pair_scalar` computes `rgb_of` **twice per pixel** (once in luma loop, again in chroma loop) and uses `/ 255` division instead of shift-add; impacts non-AVX2 x86_64 and non-multiple-of-16 widths.
  2. `apple/video.rs::sides_of` allocates a `Vec<Side>` per decoded frame (max 4 elements -> stack `[Option<Side>; 4]`).
  3. `mp4::Starts::read` opens the MP4 file twice (`is_mp4` + `File::open`); combine into one open.
  4. `still::crop` calls `frame.data()` inside the per-row loop instead of hoisting `let data = frame.data();`.
  5. `apple.rs` has no x86_64 AVX2/SSSE3 swizzle path (legacy Intel Macs hit scalar `/ 255`).
- **Concrete Fix**: Fuse luma+chroma in `convert_pair_scalar` with shift-add premul; return `[Option<Side>; 4]` in `sides_of`; single `File::open` in `Starts::read`; hoist `frame.data()` in `crop`.
- **Determinism & Safety**: All 100% bit-identical.

---

## Verified Non-Issues (Already Optimal — Do Not Chase)
- **`writer.rs` (`OrderedWriter`)**: Already transports `Frame` (`Arc<FrameBacking>`) with zero buffer copies for held/duplicate frames, and fast-paths in-order frames without touching `BTreeMap` (`writer.rs:85-89`).
- **`apple.rs:383-425` (`finish_writing`)**: Already uses a `(Mutex<bool>, Condvar)` with `notify_all()` from the completion block; `FINISH_POLL` (10ms) only gates cancel-flag checks, not normal completion latency.
- **`tone.rs:30-43, 96-118`**: Already uses 4096-entry precomputed LUTs (`Table`), NOT per-pixel `powf` (the real wins in `tone.rs` are M-17: lazy `Developer::others`, fixed-array bounds elimination, and SIMD `sqrt`!).
- **`ffmpeg.rs:1181-1237` (encoder stdin IPC)**: Already uses 1 MiB `UnixStream::pair` on macOS and 1 MiB `F_SETPIPE_SZ` on Linux (the remaining wins are bumping to 4 MiB, adding Windows `CreatePipe`, and applying the same helper to `decode.rs` stdout & `gstreamer.rs` stdin per M-06 / M-14).
- **`ffmpeg.rs:47-60` (`ffmpeg_encoders`)**: Already cached globally in a `OnceLock`.