# Architecture

```
 video.tsx
    │  compile_tsx: rolldown bundle + QuickJS bytecode (seeded Math.random)
    ▼
 nsh-engine LocalEngine ── manual clock, pinned environment ──┐
    │  one MountBatch per commit, per frame                   │  supermotion::Driver
    ▼                                                         │
 nsh-scene Scene ── retained tree + nsh_core Animator ────────┘
    │  Scene::apply(batch) → Scene::tick(t) → Scene::display_list()
    ▼
 DisplayList (Send, painter-agnostic, stable blake3 hash)
    │  bounded channel, one list per frame
    ├──────────────┬──────────────┬──────────────┐
    ▼              ▼              ▼              ▼
 painter 0      painter 1      painter 2      painter 3      nsh-render::Painter
 (Skia CPU)     (Skia CPU)     (Skia CPU)     (Skia CPU)     one per thread, not Send
    └──────────────┴──────┬───────┴──────────────┘
                          ▼
                    frame pump ── reorders, repeats held frames
                          ▼
                 nsh_media::OrderedWriter
                          ▼
                        ffmpeg ── rawvideo RGBA or NV12 → H.264/HEVC/HEVC with alpha/ProRes/VP9 + AAC/Opus (NEON/AVX2 SIMD NV12)
                        AVFoundation (macOS) ── BGRA CVPixelBuffers (aarch64 NEON swizzle/premul) → H.264/HEVC/HEVC with alpha (.mov)/ProRes + AAC
                        Media Foundation (Windows) ── NV12 buffers → H.264/HEVC + AAC, MP4
                        GStreamer (Linux) ── NV12 on stdin → gst-launch-1.0 → H.264/HEVC/VP9 + AAC/Opus
```

## Threads

| thread | owns | notes |
|---|---|---|
| engine (`supermotion-engine`) | `LocalEngine`, `nsh_scene::Scene`, `SkiaTextEngine`, a preload-only `Painter` | Steps frames **in order from 0**, applies batches, ticks the scene at `k / fps`, builds the display list and sends it to the paint queue. Image decodes are checked here before painting. |
| painters (`supermotion-paint-N`) | one `nsh_render::Painter` each, and one blend accumulator | Dequeue lists from the queue every segment shares, compute tight `SaveLayer*` device bounds (`bounds.rs`), draw filtered layers through a per-painter cache keyed by their content and scale (`layer_cache.rs`, 32 entries, 64 MB; a miss and a hit draw the same cached image, so output does not depend on hits), cache unchanged balanced display-item prefixes as `surface.image_snapshot()` (`PrefixSnapshot`, restoring via `BlendMode::Src` before painting trailing items), share decoded images (`ImageStore`, 512 MB) and fonts (64 MB cache), paint into a pooled buffer (straight RGBA, or BT.709 NV12 via NEON/AVX2 SIMD for opaque 4:2:0 video), or average a frame's sub-frame lists (on the GPU, a wgpu compute pass sums eight sub-frame textures at a time with the CPU blend's integer linear-light math from `nsh_render::blend`, and 4:2:0 output is converted on the GPU), and hand it to the sink. A repeated display list reuses the last 64 painted frames (up to 512 MB). A `Painter` owns Skia objects and is created inside the thread. |
| pump (`supermotion-pump`) | `OrderedWriter` | Writes frames to the encoder (ffmpeg, or the platform's native encoder) strictly by output index. A frame whose display-list hash equals the previous painted frame's is not repainted: the pump repeats the previous pixels. |
| writer (`nsh-media-writer`) | ffmpeg's stdin, or the native encoder | Owned by `OrderedWriter`; drains ffmpeg's stderr on its own thread. The native encoder runs on this thread too and interleaves audio with video. Media Foundation starts COM and Media Foundation on this thread, with the first frame. |
| caller | the progress callback | Receives an event per stepped frame and per written frame. |

All handoffs are bounded channels, so a slow encoder back-pressures the painters and the engine
instead of buffering a whole video in memory. With `--segments` the segments share the painter queue,
the engine routes each frame to the encoder that owns it, and at most N encoders run at once. `--timings <PATH>`
(`Profiler`) writes JSON stage durations (`bundle_ms`, `audio_prepass_ms`, `step_ms`, `paint_ms`, `encode_ms`,
`total_ms`, `bake_ms`) plus frame, held-frame, `cache_hits` and `bake_cached` counts, and hidden `--encoder null` (`LaneTarget::Null` /
`pump_null`) drains ordered frames without an encoder to benchmark pipeline throughput.
`--concurrency` only changes how many painters exist; it never changes the frame content.

### The segment cache

`--segments` with `--cache [DIR]` (default `segments` in the cache folder, `.supermotion/cache/segments`) keeps finished
segments and reuses them. A segment is found in two steps, because the files a composition reads are only known once
it has run:

1. A `blake3` key covers what is known up front: the normalized bundle, canonical `props` JSON, the studio document,
   composition id, frame range, size, scale, fps, codec and encoding flags, background alpha, motion blur, container
   extension and the font files of the app (`segment_cache_key`). To it `SegmentStore` adds the renderer, the frame
   layout, the supermotion version and executable, `ffmpeg -version`, the macOS version, and the path, size and time of
   every installed font.
2. A `.json` file named by that key lists the files the frames read. The segment itself is named by the key and the
   content of those files, plus the GPU adapter and driver when a frame used the GPU. A replaced file gives another
   name, so the segment is rendered again; putting the old file back finds the old segment.

`AssetResolver` records each file when it is first asked for: images, clips, Lottie and 3D files with what they refer
to, LUTs, fonts, downloaded media, and the `src` of kit calls such as `useAudioData`. A new code path that reads a file
must call `AssetResolver::note`, or its changes go unseen. Sound that is only mixed is not recorded, since it is mixed
again on every render. When a recorded file changes during the render, its segments are used for that video but not
kept. An app with its own native modules renders without the cache, with a warning.

The pump moves a segment into the cache with one rename as soon as its encoder has finished, so an interrupted render
keeps the segments it completed. `--frame-hashes` renders every segment.

### The bake cache

A composition's `bakes` are asked for inside `Driver::select`, so the render, the audio pass, `check` and `inspect`
all have them before frame 0 (`crates/supermotion/src/bake/mod.rs`). The key is a `blake3` hash of the supermotion
version and executable, the kind and its version, the canonical spec, the frame count, fps and the files the kind reads.
OS, fonts, renderer, scale, codec and the composition's code are left out. The result is
`bakes/<key>.smbake` in the cache folder, written to a temporary name and renamed; a file that fails its hash is baked
again. The engines of one process share a slot per key, so one bakes and the others wait. Loaded bakes stay in memory,
least recently used out above 1 GiB. A 3D scene carries the key, track and frame instead of the matrices, and
`supermotion-3d` reads the poses while it parses the scene. A grid
track is read as a source string (`asset:/.supermotion-bake/<key>/<frame>/<track>`): `bake/picture.rs` fills the pixels of
an image in the display list, and the 3D texture loader reads the same string. In `--timings`, `bake_ms` sums, per bake, the longest time
any engine spent getting it, and `bake_cached` counts the bakes no engine had to run.

The preview window runs no driver. `CompositionStage` evaluates the specs and sends them to `preview-3d` as
`{"op":"bake","fps","frames","specs"}` (`specsFile` over 512 KiB). The reply holds what `supermotion:bakes` sends, under
the same key as a render, and the stage then mounts the composition again with it. The helper runs in the app's directory,
so the file is in that directory's `.supermotion/cache`.

`fracture()` is a kit call in a render and `{"op":"fracture","options"}` to the same helper in the preview. Specs that read
its pieces before the answer throw `BakePending`, and `declareBakes` and the stage evaluate them again when it arrives.

## Why one engine and N painters

The engine's work is a small part of a frame: G1 measured 0.008 ms/frame for native animation and
0.2 ms/frame for a 20-card JS-driven scene, while G2 measured ~11 ms/frame for CPU Skia at 1080p.
Splitting the engine across workers would require replaying frames from 0 (the only byte-identical
plan for NSH), which does not improve the critical path. One engine produces display lists;
painting, readback and encoding scale with threads.

## Determinism

- The scene owns the `nsh_core::Animator` and ticks it at exactly `k / fps`; the driver runs with
  `track_animations: false` and receives the scene's finished animations, so promise-chained
  animations resolve in the same frame.
- Painter threads receive complete display lists. They never see engine state, node ids or clock
  time, and each has its own Skia surface. The display-list hash ignores `NodeId`s.
- The pump assigns output indices in composition order regardless of which painter finished first.
- nsh-core keeps the lines of a text while its box rounds to the same device pixels, although it breaks and aligns them
  at the width before rounding. What it kept would depend on the frames before, so after a step that laid anything out
  (`EngineControl::work_counts`) the driver has every text typeset again (`Driver::typeset_afresh`). `onTextLayout`
  handlers are called again for it. `SkiaTextEngine` keeps the last 1,024 shaped paragraphs by what they say and how they
  look, and lays one out again only when its width changes, so a step with a layout costs about 2 µs more for each text.
- `--frame-hashes` writes a blake3 digest of every frame's straight RGBA. `--concurrency 1` and
  `--concurrency 4` produce identical files, and their decoded ffmpeg `framemd5` streams match.

## Held frames

A static composition would repaint identical pixels for every frame. The engine compares each
display list's stable hash with the previous **painted** frame's; when they match it dispatches a
held frame instead of a paint task. The pump writes the previous frame's pixels again at the new
index. A 20-frame static clip paints once and writes 20 frames. A text whose width is not a whole number of pixels
puts that width in the hash, since its lines can move while its box stays.

Dedupe only applies to video. PNG stills and sequences always paint, because each file must exist.

## Layout animation, scrolling and inputs

The scene applies the batch's `LayoutAnimation` to the frames, insertions and removals after it, within the
batch only. A removed view stays in the tree and fades out (a `Live`); when it finishes, `Scene::tick`
deletes it with its subtree. An id the core deletes is re-keyed, so the core may reuse it at once.

A scroll view clips and offsets its children, and keeps the core's raw offset, which includes its content
inset; the engine is told the offset without it (UIKit's `contentOffset`). An animated `ScrollTo` eases out
over 300 ms of the scene's clock, as the core's `ease_out` does, stepped in `Scene::tick`.

The engine hears of a scroll at once. In each sub-frame, after `Scene::tick`, the driver reports the changed
offsets (`Scene::take_scroll_events`, `Driver::report_scroll`) and settles the engine at the same time
(`Driver::settle_batches`), so the cells the new offset shows are applied and the sub-frame paints them. This
repeats while a settle reports new offsets, at most 4 rounds; a sub-frame without a scroll change does nothing extra.

## Shaders

A shader view is a display item, not a platform view. `ShaderFill` draws the program over the box, under the children,
clipped to the rounded box. A `SaveLayerShader` … `RestoreLayer` pair holds the children of an effect or a transition:
the painter paints them into a transparent offscreen picture of the box and its overflow, and the program's frame
replaces them. A screen layer wraps the whole frame. A transition's list keeps the picture of its children from the
moment it starts (the whole screen, for a screen transition), so painters need no state between frames.

The program runs on the process's shared wgpu device (`SharedGpuContext`), the one Skia Ganesh and Scene3D use too.
`nsh_render::Gpu` opens it at the first shader a job needs, so a composition without shaders opens no device for them.
Painters share it: each one builds its own pictures, submits work, and polls on its own `submission_index`
(`PollType::Wait`). On Vulkan the queue lock covers only the submit, never the wait. `Scene3D` takes it through the
submit guard of its renderer, inside the renderer's own locks, so a thread that holds the queue lock must not draw a scene.
On Vulkan a painter leaves its last 4:2:0 frame unread (`Frame::unread`) and draws the next one; the pump, or the painter
one frame later, waits for it, and the pump still writes the frames in order. Each frame runs inside a validation
error scope, which wgpu keeps per thread, so one painter's GPU error never fails another painter's frame. A program's pipeline is compiled once per program and kept. On the CPU painter
frames are premultiplied RGBA8, read back as the painter's input. On the GPU painter a frame stays a wgpu texture that Ganesh
borrows (`RenderedFrame::GpuTexture`), and the pictures a program reads are painted by Ganesh into wgpu textures, so nothing is
read back.

The hash covers each program's hash, its uniform words, its box, scale, progress, overflow and render scale, its
transition's picture, and `nsh.time` only for a program that reads it. A still shader's held frames repeat.
Determinism holds on one machine for any worker count. Two GPUs may round the same program differently (the output is
8 bits per channel), so the frames of a render differ between them, not between runs.

Readiness is decided on the engine thread, before the frame is built. When a fill or an effect is mounted with a new
source revision, the render compiles its pipeline (`Gpu::prepare`) and reports the first frame to the engine right after
that batch's tick, so `onReady` runs before the next frame. It does not wait for a paint. A program the device refuses
fails the render with `ERR_RENDER_SHADER`. A machine without a GPU adapter fails the first render
that holds a shader, checked once per job on the engine thread, with the same code. `Environment::shaders` stays `true`
on every machine, so `shadersAvailable()` says `true` there too; the render fails instead.

## GPU views

A GPU view is an app's `GpuRenderer` (`nsh-gpu`). `nsh-scene` keeps the source of each view's renderer and queues the
changes in mount order (`Scene::take_gpu_changes`: `Set`, `Props`, `Number`, `Color`, `Remove`); an animated prop is queued
when its value changes at a tick. The scene paints a `DisplayItem::Image` keyed `asset:/.supermotion-gpu/<id>` under the view's
children. `crates/supermotion/src/gpu_views.rs` runs on the engine thread for every sub-frame, painted or not: it applies the
changes, draws the due views with `nsh_render::GpuViews` (the frame time is the composition time since the renderer was set),
reports their events to the engine, and replaces each picture with the view's last frame. Views draw on
`SharedGpuContext`, holding its queue lock while their renderers run, into premultiplied RGBA8 textures. A frame's pixels
are a lazy `PixelBytes`: the GPU painter borrows the texture through `GpuViewTextures` and never reads it back, while a CPU
painter's first load copies it out once. Each draw takes a key `gpu-view:<n>` from a counter shared by the process, so a
held frame keeps its key and pixels and the frame cache still hits, and two frames never share a key. The key does not
reach the pixels, so frames stay byte-identical for any worker count. `--renderer auto` paints a frame that shows a view
on the GPU.

## Audio

ffmpeg's inputs are fixed when it starts, so clips must be known before the first frame is encoded. The native
encoders open their mixer at the same point.
`<Audio>` registers a clip when the component mounts, which can be inside a `<Sequence>` that shows
much later. Video renders first check `bundle_may_emit_audio(&bundle)` (whether Rolldown retained the
`"supermotion:audio"` clip poster); only unmuted video renders whose bundle can emit audio run the cheap
engine-only `collect_audio` pre-pass over 0..duration-1 before painting starts from frame 0, while silent
compositions skip the pre-pass completely.

The native encoders of all three platforms mix the clips in Rust (`crates/nsh-media/src/mix.rs`). Each clip is decoded with symphonia
(the MP3 and Vorbis decoders trim their own encoder delay; MP4 edit lists are read by `mp4.rs`), resampled to 48 kHz with a Kaiser-windowed sinc kernel, downmixed to stereo and summed at its
volume, as ffmpeg's `amix` with `normalize=0` sums them, then run through a lookahead limiter with a -1 dBFS ceiling that matches the `alimiter` at the end of the ffmpeg graph. A changed speed goes through a cubic varispeed and a WSOLA time stretch (`stretch.rs`); voice ducking is a raised-cosine envelope over the merged voice spans (`duck.rs`). Only the clips that are playing are open. Media Foundation's audio runs on its own thread, which writes the mix as fast as the writer accepts it; GStreamer reads a WAV file that holds
the whole mix, written before the pipeline starts. On macOS `apple/audio.rs` appends the mix to AVAssetWriter's AAC input
between video frames; a clip symphonia cannot decode there (Opus, HE-AAC) is read by an `AVAssetReader` (`apple/pcm.rs`).
`highpass` and `lowpass` are the second-order filters of ffmpeg's `highpass` and `lowpass` (`biquad.rs`); a test holds the
difference from ffmpeg under -60 dB.
`eq`, `compress` and `reverb` are not part of either mix: `effects.rs` writes the processed source as a 48 kHz float WAV,
named by a hash of the file, the settings and the code version, and both mixers read that file. For `audio.loudness` the mixer first runs the whole mix through an EBU R128 meter with
4x oversampled true peak (`loudness.rs`), then applies one gain; it measures within 0.2 dB of ffmpeg's `loudnorm`. File paths
resolve against the entry's app directory. A `data:` source is written once to the media cache (`materialized.rs`), and `http(s)` sources download into the content cache only with `--allow-network`.

## Animated SVG

`crates/supermotion/src/svg_motion.rs` runs after `Scene::display_list()`, before the images are preloaded and the list
is hashed. It reads each SVG image once into an `nsh_render::MovingSvg`, asks it for the SVG at the frame's time, puts
that text in `ImageItem::data` and renames the key to a hash of the source key and the text. An SVG without animation
keeps its key and its hash; a frame where nothing moved hashes like the one before it.

Skia draws an SVG by recursion and follows every `<use>`, mask, pattern and filter link, so a small file can ask for
endless work. `crates/nsh-render/src/svg_cost.rs` counts what each SVG would draw before Skia reads it, and refuses one
that nests deeper than 512 elements, draws more than 1,000,000, or has a pattern tile a million times as long as wide.

`crates/nsh-render/src/svg_motion` does the evaluation. `clock.rs` works out from time zero when each SMIL animation
begins and ends, so `id.end` chains need no state between frames. `css.rs` and `keyframes.rs` cascade the `animation`
properties and mix the keyframes. The result is written back into the source text: attributes, inline style and
transform matrices. The painter then draws a still SVG and has no notion of time.

## Video clips

`<Video>` renders an `<Image>` from an `asset:/` URL that the access check accepts: `asset:/.supermotion-video/<t>/<src>`,
`t` in whole microseconds (with `.plain` after it under `toneMapping="none"`) and `src` the clip's source escaped into one path segment. On the engine thread,
`crates/supermotion/src/video.rs` resolves each such item after `Scene::display_list()`: it finds the frame of the file
at that time, sets `ImageItem::pixels` and `natural_size`, and renames the key to the file and frame
(`supermotion-video:<path>#<frame>/<level>@<len>-<mtime>`). Equal keys are equal pictures, so a composition frame that shows the same
source frame hashes alike and repeats as a held frame.

The decoder hands over the clip's own YUV planes and `planes.rs` turns them into sRGB: integer arithmetic, the matrix, range and
chroma position the file states, an ordered dither by pixel position for sources above 8 bits, and rows split over at most
six threads, so the bytes do not depend on the thread count. PQ, HLG and BT.2020 sources go through `tone.rs`: decoded to light,
converted to BT.709 primaries (colours outside are pulled towards their grey), rolled off with the BT.2390 curve from the
source's stated peak (MaxCLL or the mastering peak, 1000 nits when it states none) to 203 nits, and encoded as sRGB. HDR
reference white (203 nits) lands a little below 255 so that highlights keep some room. Pixel formats outside planar YUV 4:2:0,
4:2:2 and 4:4:4 of 8, 10 and 12 bits are converted by ffmpeg as before.

A clip drawn small is developed small. `video.rs` follows the transforms of the display list to find each picture's scale and
asks for the largest halving (1/2, 1/4, 1/8 or 1/16 a side) that is still at least as large as it is drawn. The level depends only on
the frame's own display list, so an animated size gives the same pixels from any start frame. The reduced picture is the box
average of the full one before rounding: a test on ffmpeg's `testsrc2` pattern, SDR and PQ, holds it above 38 dB PSNR against
the average of the full-size pixels (hard colour edges are the worst case; a smooth gradient stays within 1 of 255). Under a perspective transform or inside a shader
layer, and for clips with alpha, a sample aspect ratio, or sides that do not divide, the picture stays at full size.

On macOS without ffmpeg (neither `FFMPEG` nor `FFPROBE` set, and one of the two not on `PATH`), `apple/video.rs` probes and
decodes H.264, HEVC and ProRes through AVFoundation. It gives the same planes to the same conversion: the H.264 and HEVC test
clips are byte-identical to ffmpeg's, ProRes is above 50 dB PSNR. Windows and Linux have no such decoder.

`nsh_media::Decoders` reads the frames. Each file is probed once: ffprobe lists the presentation time of every frame,
and frame `k` is the `k`-th of them, so the file's own timeline is kept, counted from the file's start time as ffmpeg
counts the sound (an MPEG-TS file starts at 1.4 s). A sound that starts after its picture in the file keeps that delay in
both mixers, and Matroska and WebM times, which are rounded to a millisecond, get half a millisecond of slack. A frame is read forward from the last one
decoded when it is near. Otherwise the decoder starts at the keyframe before the last keyframe at or before the frame
(seeking to the midpoint before that keyframe, minus the file's start time) and reads on; that keyframe order is what
open GOPs need. Both give the same bytes. The pool runs six ffmpeg processes over all clips; a frame that needs more
may open up to 24, and a decoder no pass has used for 30 passes ends. Each decoder reads on its own thread, up to six
frames ahead of the frame the engine took last, through a bounded channel. The frames queued across the running decoders
take about 32 MB (fewer frames for larger pictures and when more decoders run), so the engine waits only for a frame
that is not read yet. A decoder also keeps the frames it has passed, up to 32 MB (at least the last frame), so a short step back costs no decode.
A read whose ffmpeg is killed by a cancel fails with an error. A panicked read-ahead thread is an error, not the end of
the clip. Cover art (`attached_pic`) is not a video stream.
A file whose packets carry no times is timed by the decoder at probe time, which decodes the file once. A file with no
container duration (animated WebP and APNG) has its length from its last frame time plus that frame's own delay (the
last packet's duration), as `media_info` reads it.
Only the paint pass decodes frames: the audio pre-pass starts no ffmpeg for pictures. `DisplayList::hash` covers an
image's pixels by presence and size only, which is why the key names them. The painter shares the pixel bytes with
Skia and draws a pixel image smaller than it is with mipmaps.

## Preview window

`supermotion preview <entry>` puts its files inside the entry's app: `.supermotion/supermotion/` holds the authoring
modules, the player and `preview.ts`, and `.supermotion/preview-<hash>.tsx` imports the preview module and then the
entry. The app's `nsh.json` gets two aliases, `supermotion` and `supermotion/player`, which point at those modules; nsh
takes the user's directory as the app, so assets, theme, locales, packages and hot reload work as they do for it. The
window's `<Composition>`s register instead of mounting: the first one registered shows the window (`previewOwner` in
`tsx/host.ts`), and a composition that unmounts removes itself. The playhead is a top-level signal in `tsx/preview.ts`,
so a reload of the composition keeps it. The stage renders the selected composition with its clock set from the
playhead, so `<Sequence>`, `<Loop>` and `<Freeze>` run unchanged. The preview posts nothing to a host. The playhead
arithmetic is pure (`tsx/playback.ts`).

`tsx/native-studio.tsx` is the window's view: a top bar, a left panel, the stage, a right panel and the dock. The stage draws the
composition through `CompositionStage`, then the overlay layers and the guides in a sibling view over it, all inside
one scaled, clipped frame. A group's children are nested in the group's view. The [stage section](#studio-stage) describes it. Overlay layers live in the studio store in
composition pixels and frames, save to `<entry>.studio.json` and are not written back to the entry.

The studio document is split into modules, all re-exported by `native-studio-state.ts`: `-model.ts` (types, limits,
defaults, easing), `-eval.ts` (what a layer shows at a frame, group matrices, text units, cues, media time and gain),
`-edits.ts` (split, trim, bake and patch), `-sidecar.ts` (parse and serialize, formats 1 and 2), `-reducer.ts` (the
actions, undo and history) and `-export.ts` (Copy TSX). They have no UI and run headless in `nsh test`. A file is
written as format 2 only when it holds a format 2 value; otherwise its bytes are those of format 1.

`native-studio-store.ts` wraps the reducer. `ui()`, `layers()`, `selected()`, `history()` and the other accessors keep
their identity while only the frame or the playing flag changes, so a playing frame wakes the readers of `frame()` and
nothing that reads the document. Read `state()` only in code that needs both. A dispatch replaces the layers it changes
and shares the rest, which lets the dirty flag compare layers by identity. `<Sequence>` adds its span to `previewSequences` (`tsx/host.ts`) while
the app is the preview, which the dock shows as a row per sequence; a render never registers one.

The window's tokens, icons and controls are in `tsx/native-studio-kit.tsx`, which exports one file per job
(`native-studio-theme.ts`, `-icons`, `-number`, `-keys`, `-buttons`, `-fields`, `-color`, `-curve`, `-panels`,
`-commands`). They style `nsh/base` and take values or accessors, so a change redraws only what reads it.
[docs/plans/native-studio-ui.md](plans/native-studio-ui.md) is the reference. A file that preview needs is listed in `PREVIEW_FILES`
(`crates/supermotion/src/preview.rs`).

Every command is in one list, `studioCommandList` (`native-studio-app-commands.ts`), which drives the macOS menu bar, the
context menus, the palette and the keys. `native-studio-bindings.ts` joins the lists of the stage, the dock and the inspector; each command is defined in one of them.
Rebound keys, preferences, panel sizes and the settings of the dock and the stage are stored per user with NSH's `Storage`,
never in the project. What a file becomes when it is added, from the media panel or by a drop, is in
`native-studio-media-add.ts`.

`native-studio-safety.ts` guards the document. A save writes a temporary file and renames it. Unsaved edits are written to
`.supermotion/recovery/` and offered again when the window opens after a crash; each save is also kept in
`.supermotion/versions/`. Before a save the sidecar is compared with what was last read, so a change made by another program
asks instead of being overwritten.

An export (`native-studio-render-queue.ts`) copies the document to `.supermotion/exports/` and runs `supermotion render
--json --stop-with-stdin` on the copy, so editing goes on while it runs. Exports run one at a time, and closing the pipe
cancels one.

The dock is `native-studio-timeline.tsx`. `-timeline-model.ts` holds its state for one store (view, rows, folds, drag
feedback), and `-rows`, `-math`, `-hit` and `-edits` are pure. `-headers`, `-clips`, `-ruler` and `-bar` draw it, and
`-commands.ts` lists what a menu, a palette or a shortcut can run. Only the rows in view are mounted, and a row keeps its
identity until its layer changes. A drag replays its actions over the document as it was at the press
(`REPLAY_GESTURE`), so its result depends only on where the pointer is, it is one undo step, and Escape replays nothing.
`-media.ts` asks the studio host for film strips and waveforms in fixed chunks of the visible range, four at a time.
`native-studio-graph.tsx` is the curve view of the same dock.

The right panel is `RightPanel` in `native-studio-side-panels.tsx`: one row of tabs, driven by the store's `activeTab`, for
Style, Motion, Markers, History and Problems. Layers are listed in the left panel only. Style and Motion are the inspector,
`native-studio-inspector.tsx`. `-inspector-fields.ts` lists every property once: its label, section, search
words, which layers take it, how to read and write it, its default and its keyframe track. `-inspector-rows.tsx` draws a
row from that entry, and the other files (`-transform`, `-appearance`, `-text`, `-media`, `-captions`, `-motion`,
`-presets`, `-composition`) add what a plain row cannot do. `-inspector-session.ts` holds the state of one
store's inspector and turns each control's begin, change and end into one undo step; Escape sends `CANCEL_GESTURE`.
`-inspector-commands.ts` lists what a menu, a palette or a shortcut can run. A control reads the playhead only when its
property is animated. In a component, make a `computed` in a `const` and pass it: a call written inside a JSX attribute
runs again on every read of the prop. NSH frees a `computed` with the component that made it, so state the window shares
(`inspectorSession`, `timelineOf`) is made in the window's root.

Style presets are in `supermotion.styles.json` beside the entry, one file for the entries of a folder. Only the window
reads it, so it cannot change a render. A file the window cannot read is named and left as it is.

A render still builds its own scratch app. Its bundle carries no player code and no `nsh/base`: the player is reached
only through the `supermotion/player` alias, which a render points at a copy it writes and imports only on use. `host.ts`
and `index.tsx` gained the registry and the preview branch, which a render never runs.

For audio playback, `preview::prepare` (`prepare_entry_audio`) scans the entry's compositions (`detect_all_audio`) and
pre-mixes audible tracks into `.supermotion/audio/preview-<stem>-<index>.wav` via `mix_preview_audio` (using ffmpeg when
installed, or `mix_wav_clips_to_file` at 48 kHz stereo PCM16 in Rust), writing `.supermotion/preview-audio-<stem>.ts` to
register `globalThis.__superMotionPreviewAudio` before the entry loads. Inside NSH, `tsx/player.tsx` plays that WAV (or
an explicit `audioSrc`) via NSH's `AudioPlayer`, syncing seeks within `0.18 s` drift, `0.5..=2.0` playback rates, volume
and mute controls; `preview.rs` also provides host-side `PreviewAudioPlayer` (`AudioBackend::{Afplay, Ffplay}`, slicing
WAV frames for `afplay` seeks or using `-ss`/`-volume`/`atempo` for `ffplay`).

## Studio stage

`tsx/native-studio-stage.tsx` puts the parts together; each part is a file named after its job.

| module | job |
|---|---|
| `-stage-layers`, `-style`, `-mask`, `-look` | draw a layer as the renderer does |
| `-stage-media`, `-fonts` | image and video elements, sound of layers, the renderer's fonts |
| `-stage-exact` | the renderer's own picture over the paused stage |
| `-stage-view`, `-geometry` | settings, zoom, pan, matrices, hit tests |
| `-stage-picture` | where a picture lies in its box, and the framing that puts it there |
| `-stage-gestures`, `-transform`, `-snap` | pointer to document |
| `-stage-gizmo`, `-guides`, `-marks`, `-hud` | handles, rulers, motion paths, pills |
| `-stage-session`, `-text` | editing text in place |
| `-stage-drop`, `-commands` | media drops; the commands that menus, the palette and shortcuts run |

- **Live drawing.** Layers are NSH views. Colour filters, feathered or inverted masks, and the blur and shadow inside them go
  through WGSL in a `ShaderEffect`, because AppKit's `filter` takes only blur, brightness and one drop shadow. A layer with several drop shadows
  gets a view for each. A `ShaderEffect` cannot see a
  video, so a layer that holds one keeps to CSS masks and those two filters.
- **What a frame wakes.** Each layer compares its box, transform and opacity with those of the frame before and keeps the old
  value when they are equal. `momentOf` tells which layers can look different at a frame: one that is off the stage, or that has no
  keyframe, transition or footage running, is not woken. A playing frame redraws the layers that move in it, and a drag the layers it moves.
- **Exact picture.** After 150 ms without an edit, a scrub or playback, the stage asks the host for the frame at its own
  pixel size with the unsaved document, and shows it once it is decoded. A request belongs to one document, frame, size and
  source version; an answer for an older one is dropped, and any change shows the live stage again at once. The host
  leaves out a layer whose file is gone, so while one is in the frame the stage stays live, where its placeholder shows.
- **Gestures.** A drag works from the values at the press and writes absolute ones with `PLACE_LAYERS`. It is one undo step;
  Escape sends `CANCEL_GESTURE`, which restores the document, the selection and the redo list.
- **Media.** A paused video is sought to the layer's own time. While it plays, a video or a sound that is out of step with the
  playhead is sought again. Mute and the timeline's solo are followed. NSH's `AudioPlayer` has no pan, no gain above 1, and speeds from 0.5 to 2: a pan is not heard, a
  louder volume plays at 1, and an audio layer outside those speeds is silent. It has no filters either, so `lowpass`,
  `highpass`, `eq`, `compress` and `reverb` are not heard, and AVPlayer maps HDR its own way whatever `toneMapping` says. A reversed video stays paused and
  is sought at every frame. A render has none of these limits.

Known differences between the live stage and the renderer, all absent from the exact picture: gradients and blend modes mix in
the display's colour space; a blend mode or a backdrop blur inside a masked or filtered group is not blended with what is under
the group; video without colour tags below 720 lines is read as BT.709 by AVPlayer and as BT.601 by the renderer.

## Studio documents in a render

`--studio FILE` paints a studio document over the composition. `crates/supermotion/src/studio_edits/` reads it: `parse`,
`model` and `write` hold the format, `eval` and `easing` say what a layer shows at a frame, `tree` places groups, `paint`
and `text` turn that into display items, `media` and `stage` open the images and videos, `sound` lists the tracks, and
`export` writes the Copy TSX module. The field list and the readings both programs follow are in
[docs/plans/native-studio-pro.md](plans/native-studio-pro.md).

- **Pictures.** The engine thread appends the layers to the composition's display list, so painters, held frames, motion
  blur, `--segments` and `check` see one list. A layer that does not change keeps its display item from the frame before.
  A group, a mask, or text with an outline, an animation or a caption style is painted as one picture, then blended. In
  Copy TSX, a blended child inside a plain group (one with no opacity, blend, mask, filter, blur or shadow of its own)
  blends against the composition instead of the group alone, because NSH has no CSS `isolation`.
- **Videos** go through the same decoders as `<Video>`: the frame is chosen from the layer's trim, rate, loop and direction,
  never from the frame painted before it, so any worker or segment can start anywhere.
- **Sound.** Video and audio layers become tracks of the render's mix, with volume keyframes, fades, pan, rate, loop,
  low-pass, high-pass and the windows of their groups, through ffmpeg and the native encoders alike. A document with sound
  turns off the silent-composition shortcut.
- **Props** of the composition in the document are merged over `defaultProps`, and `--props` over those.
- **The cache.** The document is part of the segment key, and its images and videos are recorded as files the frames read.

## Exact preview

`supermotion preview <entry> --exact` runs the render's own pipeline behind a small HTTP server on 127.0.0.1
(`crates/supermotion/src/exact.rs`; the page is `exact.html`). Each composition has a stage thread (`stage.rs`, which the
studio host uses too) that manages a pool of up to 8 `Engine` checkpoints (`Stepper` + `FramePainter`), an in-memory display-list cache (`SteppedCache`: up to 64 MiB
/ 512 `CachedStep` entries repainted directly via `cached_painter` without re-stepping JS), and an encoded frame LRU
(`CACHE_BYTES`: 256 MB, keyed by version, composition, frame, scale and format). `Stepper::step` is the per-frame loop of
`render::run`, so a frame in the page is the exact frame a render writes.

To make backward scrubbing instantaneous without losing determinism, each stage selects the closest engine checkpoint at
or before the requested frame, captures a 16-frame lookbehind window of display lists when seeking backwards, and while
idle (for compositions longer than 32 frames) incrementally advances background checkpoints across gaps in 8-frame chunks.
Of requests queued behind a stage, the newest is answered and older superseded requests receive 204 so the page retries quietly;
while idle, the stage also prefetches up to 30 frames past the last answered frame. Backward seeks produce pixels
bit-identical to forward playback (including with motion blur).

A save rebuilds on a worker after a 100 ms debounce. A successful build starts a new version and retires the stages; a failed
one keeps the version and sets the error. Frame and audio URLs carry the version, so a stale page gets 410 from the audio, timeline, waveform and inspect routes; the frame route answers 204 with `Retry-After`, and the page refreshes its state. The audio is
one file per version and composition, `.m4a` or `.wav`, made by the render's audio pass. Props are posted to `POST /api/props`
and rebuild the composition; the console and timeline come from `/api/state` and `/api/timeline`, which only a studio build records.

`--host` binds another address; on a non-loopback address the Host check also takes IP literals. `/api/waveform` reads
the version's WAV into peak and RMS buckets (`waveform.rs`). `/api/inspect` steps the composition on its own
inspector thread at scale 1, keeps that stepper for the next frame forward, and turns the frame's `DisplayList` into a
pre-order node list with composition-space bounds (`inspect.rs`); a pick is the last-painted leaf under the point.
`POST /api/render` runs `render::render` on a thread with the server's renderer, fonts and motion blur, one at a time;
its output and props saves go through `project_path`, which refuses `..`, absolute paths and symlinks out of the
entry's directory. The watcher ignores the render's output and its partial file, so a render does not rebuild.

## Studio host process

The native studio window starts one `supermotion studio-host --entry <entry>` (hidden from `--help`) and asks it for what
a window cannot do itself: exact frames, thumbnails, filmstrips, waveforms, checks, caption files and imports. The two
speak JSON lines over stdin and stdout; the methods are listed in
[docs/plans/native-studio-pro.md](plans/native-studio-pro.md#host-process). The Rust side is
`crates/supermotion/src/studio_host/`, the window's client is `tsx/native-studio-host.ts`.

- **Requests** run on separate lanes for frames, media and checks, so a long check does not hold up a thumbnail. Each lane
  has a bounded queue and answers `ERR_HOST_BUSY` past it. A cancel answers at once and kills the ffmpeg it waited for.
- **Frames** come from the same stage thread as the exact preview, so they are the pixels a render writes. The unsaved
  document travels with the request and is painted over the composition. Per composition only the newest waiting frame is
  rendered; an older one gets `ERR_HOST_SUPERSEDED`. Two compositions stay warm. A saved source file rebuilds, sends a
  `sources` event, and a build error carries its file, line and column.
- **Media** is read by seeking. A thumbnail or a sparse filmstrip starts ffmpeg at each moment; a dense filmstrip decodes
  its range once. HDR clips are tone mapped as in a render. Clips that AVFoundation decodes (see
  [Video clips](#video-clips)) go through `Decoders` instead of ffmpeg; the first picture of such a clip also reads the
  time of every frame. Sound is decoded by symphonia (`sound.rs`, also the mixer's reader), or by AVFoundation or ffmpeg
  where symphonia cannot. A waveform decodes the sound once into peaks of 128 samples and coarser levels above them, so another
  zoom reads no sound.
- **Files** go to `.supermotion/studio/`, named by a hash of the source's path, size and modification time and of the
  request. Frames may take 192 MiB and media 320 MiB; the least recently used go first, and an `evicted` event names them.
- **Paths** are relative to the project; `..`, absolute paths and links that leave it are refused. Only `importFile` takes
  an absolute path, and it copies the file into `assets/` under a free name. NSH's file picker gives bytes and no path, so
  the window writes them to `.supermotion/studio/requests/` in parts and `importParts` joins them.
- **The end.** Closed stdin, a signal, or on macOS and Linux a parent that is gone ends the host and the ffmpeg processes
  it started.

Without ffmpeg, frames, checks, captions, imports, image thumbnails, and the length and waveform of WAV, MP3, M4A, FLAC and
Ogg Vorbis files still work, as do waveforms of MP4 and MOV clips with AAC sound. On macOS, H.264, HEVC and ProRes clips are
also probed and shown. The rest answers `ERR_HOST_NO_FFMPEG`. NSH passes a child only the variables the app's `nsh.json` names, so the preview grants
`FFMPEG` and `FFPROBE` in `capabilities.process.env`.

The client starts the host on the first request, shares one request between callers that ask for the same thing, and keeps
the last 600 answers until an event makes them stale. After a crash it starts the host again, waiting longer each time,
and gives up after five.

## Source errors and check warnings

`tsx_scan.rs` reads the project's own source files with oxc, the parser the bundler uses. It finds `className` on NSH
elements, places missing exports at the import in the source, places ignored styles and finds unknown
component props (`unknown_props.rs`, against the table `props.rs` reads from the embedded TSX types). Source-map names are written
relative to the project folder, so stacks read `lib/fade.ts:5:22`, and library frames read `supermotion/math.ts`.

NSH reports an ignored style or image only as a log line. `check` collects those lines on its own thread
(`app_log.rs`) and `ignored.rs` turns them into `MOTION_W016` and `MOTION_E007`. That needs the logger the CLI
installs, so a program that calls `check_with` as a library does not get these two codes.

`flash.rs` screens for `MOTION_W018` on the frames `check` already paints: each cell of a 32x18 grid holds its mean linear
light (integer sRGB table), a transition is a change of 0.1 relative luminance with the darker side under 0.8, or into or
out of saturated red with a u'v' distance over 0.2 (a red whose (R-G-B)x320 is 20 or less counts as black, the floor of
WCAG 2.0's working definition), and eight transitions inside one second in enough cells of an 11x6 window
warn. WCAG states its area for a 1024x768 screen, so the frame is taken to fill one. `<Captions>` posts its pages
(`supermotion:captions`), each with its shown time divided by the enclosing sequence rate, when it mounts and `reading_speed.rs` turns those over the limit into `MOTION_W019`. A page
carries no composition frame, so that finding has none, and one mounted outside `--frames` is still reported.

`watch3d.rs` measures the 3D objects that carry a `watch` name. `watch_scene.rs` rebuilds the scene's JSON without lights and
draws it as object ids at 180 px: once whole, and once per watched name alone, twice as wide, so the part outside the
picture counts too. Brightness comes from the frame `check` already painted, under the visible pixels. `frame_cam.rs` uses the
same pictures at 120 px to score cameras; the candidates are drawn before the threads start and sorted by index after, so the
list does not depend on the worker count.

## Apps with Rust crates

The binary links nsh/base only, so an entry that imports an app's own crate cannot bundle in it. For an app whose
`nsh.json` has `"rust"`, `runner.rs` writes `<app>/.supermotion/runner`: a package with its own `[workspace]`, the app's
crates as path dependencies named `app_<package>`, and supermotion by path. Its `main.rs` calls `supermotion::cli::run` with
`Extensions::default()` and each crate's `__nsh_native_module()`, the UI set `#[native_module]` makes at the crate root.
A command on such an entry builds that runner with `cargo build --release` (cargo's JSON messages name the binary), then
runs the binary with the same arguments and `SUPERMOTION_RUNNER=1`, which stops it from building again. The runner's files
are rewritten only when their text changes, so cargo's fingerprints hold. `Cargo.lock.seed` records the checkout's lock the
runner's `Cargo.lock` came from; when the checkout's differs, the runner takes it again. A checkout whose version is not the
binary's fails before cargo runs.

The UI sets reach the bundle (`CompileOptions::extensions`: the bytecode and the bundler's `ui_sets`) and the engine from
the same `Bundle`, so the engine serves the sets the entry was compiled against. Ctrl-C reaches the runner from the
terminal, and the parent waits for it and passes its status on. After an interrupt the child gets 5 s to end, then SIGINT,
then 5 s more before it is killed; cargo is handled the same way during the build. The parent always reaps the child. The command ends with the child's own status; a child that a signal ended gives 130
after an interrupt, and 1 otherwise.

`AssetResolver` (`assets.rs`) resolves `asset:/` paths for the engine, the painter and the audio mixer: a UI set's file
is read from its source path, and any other path from the app's directory. The runner links nsh-core with its
`declarations` feature, which keeps those source paths in a release build.

## Component registry

The official items live in `registry/<name>/`: an `item.json` and the source files it lists. `build.rs` embeds them in the
binary, and `crates/supermotion/src/registry.rs` validates them in `cargo test`. `supermotion add <name>` copies them into a project; `add --list` prints them.

- Required: `name`, `type` (`registry:component`, `block`, `hook` or `theme`), `description`, `files` and, under `meta`,
  `version`, `license`, `maintainer`, `released` (YYYY-MM-DD), `engine` (x.y.z), `plain` and `technical`. `title`,
  `registryDependencies` and `meta.example` are optional.
- Licences: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, 0BSD, CC0-1.0 and Unlicense. Another one has to be allowed by
  the caller; a missing one is always refused.
- Limits: 1 MiB for `item.json`, 32 files, 1 MiB each, only `.tsx`, `.ts`, `.json` and `.svg`, no npm dependencies, no path
  that leaves the item's folder.
- A file may import `"supermotion"`, the UI, reactivity and animation names of `"nsh"`, and the files of the item and its
  dependencies. The rest of `"nsh"` reaches storage, the clipboard, host calls and native modules. This check catches
  mistakes and is not a sandbox: an item runs with the project's capabilities.

`add` writes into `components/`, or the `--dir` folder inside the current directory, and records each file's blake3 hash in
`supermotion.lock.json`. A file that matches neither its recorded hash nor the incoming source is the user's, and only
`--force` replaces it. Nor does `add` replace, without `--force`, a file the lock gives to another item or to the same
name from another source; `--force` moves it to the new item in the lock. Every item is checked before the first write.

Control and text-direction characters in `--diff` output and refusal messages are printed as escapes.

An item can also come from a folder or an http(s) address. Its files are given inline as `content` or read by `path` next to
`item.json`; a folder's files may not link out of it. Downloads go through `remote.rs` (private-address, redirect and
1 MiB checks) and skip the content cache, so a second `add` sees a new version. Its `registryDependencies` are official
names or addresses, and the lock file records where each item came from.

`crates/supermotion/tests/registry.rs` adds each official item to an empty folder, renders `meta.example` with `check`,
`still` and `frames`, and compares all 60 frames at 1 and 4 painters and a render of frames 31 to 59. It also fails on an
export name that `"supermotion"` already has.

The format follows shadcn's [registry item schema](https://ui.shadcn.com/schema/registry-item.json). `registry/divider/item.json`
was checked against it by hand on 2026-12-24: the schema requires `name` and `type`, and `path` and `type` for each file
(`target` only for the page and file types, which are refused here), leaves `meta` open and does not forbid other keys.
The shadcn command line was not run on an item.

## Crates

| crate | role | depends on |
|---|---|---|
| `crates/nsh-scene` | Retained tree, display list, animation evaluation, stable frame hash | `nsh-core`, `blake3` |
| `crates/nsh-render` | `SkiaTextEngine` (measurement/layout), `Painter` (CPU raster, tight layer bounds, static-prefix pixel snapshot cache, `ImageStore`) and `Gpu` (shader programs, wgpu per-submission waits) | `nsh-core`, `nsh-scene`, `nsh-gpu`, `skia-safe`, `wgpu`, `pollster`, `blake3` |
| `crates/supermotion-3d` | CPU PBR rasterizer and, behind `gpu`, a wgpu renderer (MSAA, ACES), both with PCF shadow maps per light (2048² for a directional light, 1024² for a spot light and for each of a point light's six faces, or `shadowMapSize`) plus contact shadows and planar reflections, whose texture Ganesh draws directly; model loader (`load_model_asset_with`) for glTF/GLB with Draco, meshopt and KTX2 compression, OBJ with MTL, STL and PLY, whose `ModelAsset::pose` blends animation clips, skins and morph targets and picks a material variant, extruded `skrifa` multiline & custom-font `Text3D`. Path tracing runs on the CPU and in a compute shader, which leaves some scenes to the CPU ([which ones](plans/gpu-path-tracing.md)). | `glam`, `gltf`, `draco-core`, `meshopt-pure`, `basisu`, `image`, `image-webp`, `base64`, `blake3`, `rustc-hash`, `skrifa`, `serde_json`; `wgpu`, `pollster`, `bytemuck` (`gpu`) |
| `crates/nsh-media` | PNG/JPEG/WebP stills, ffmpeg encoder subprocess, native encoders (AVFoundation with `aarch64` NEON BGRA fill in `apple.rs`, Media Foundation on Windows, `gst-launch-1.0` on Linux), audio mixer (`mix.rs`), sound files (`sound.rs`), filters (`biquad.rs`), loudness meter (`loudness.rs`) and master limiter (`master.rs`), clip decoding (`decode.rs`, `apple/video.rs`) with YUV conversion (`planes.rs`) and tone mapping (`tone.rs`), SIMD NEON/AVX2 NV12 conversion (`yuv.rs`), ordered writer, ffprobe | `supermotion-3d` (the ACES and Neutral curves), `png`, `jpeg-encoder`, `serde_json`, `symphonia`; on macOS the `objc2` family and `block2`; on Windows the `windows` crate |
| `crates/supermotion` | TSX bundling (`<Layer>` and authoring modules), frame driver, render pipeline (`--timings`, `--cache`, `--encoder null`), segmented encode, 3D scene/font loader & kit (`PNG`/`JPEG`/`WebP` `material.map`, multiline/custom-font `Text3D`), `review` (`check`, `strip --onion`, `diff`, `bench`), native preview audio (`AudioPlayer` & `PreviewAudioPlayer`), `fonts`/`cache` CLI (`--json`), 15-tool stdio `mcp`, checkpointed `exact` studio, CLI | all of the above, `nsh-engine`, `clap` |

Release binaries build with thin LTO (`lto = "thin"`, `codegen-units = 1`, `strip = "symbols"` in `Cargo.toml`). The `latest`
prerelease, which every push to `master` replaces, builds with the `latest` profile: no LTO, and 16 codegen units for the
`supermotion` crate. After a code change that compiles in 251 s on GitHub's Intel Mac, against 1,070 s. On one Linux machine
both builds rendered within 4% of each other; on the Intel Mac the `latest` one was up to 11% slower in a 3D scene.
A `v*` tag publishes a versioned release once all six builds pass their smoke test. It does not wait for the full tests, which
run on `master` beside it. For `latest`, `release.yml` publishes the Linux and Windows archives first and adds the macOS ones when GitHub's Macs have built them. It
builds the Linux binary in an `ubuntu:22.04` container and fails if it needs a glibc newer than 2.35, so the
runner's own version does not decide which systems it runs on. Dev builds keep line tables for this workspace's crates and
no debug info for dependencies.

`just types` (`scripts/typecheck.sh`, and the `types` job in CI) runs `nsh check` over `tsx/`, the templates, the
examples and `registry/`. It needs the `nsh` version pinned in `Cargo.toml`. nsh-webgpu's native classes have no declarations there, so
calls into them are not checked. It also type checks a project from `supermotion init`, and fails unless a misspelled prop
in it is reported.

`supermotion init` writes that project's types from what the binary already holds, so they match what it renders and
nothing generated is committed. In an app with Rust
crates, `init --types` runs in the app's runner, so the crates' UI sets are declared too. NSH's declarations come from `nsh_js::type_definitions` and `nsh_bundler` (Apache-2.0),
which is why `declarations` is a default feature. For `supermotion` and `nsh-webgpu` the types are the embedded TSX
sources themselves: no `.d.ts` step, which would need `tsc` at build time.

The authoring module lives in `tsx/` and is embedded into the binary (`include_str!`) and extracted
into a scratch app for every build, so a bare `import … from "supermotion"` resolves without a
package install. `tsx/geo.tsx` bounds map/globe projections, country fills, graticule lines, `Path2D` country/globe
outlines, routes and diagram layouts in deterministic LRU caches (normalizing `-0` keys, plus per-mount layout caches
in `Gantt` and `CycleDiagram`) so repeated frames skip re-projection and path reconstruction. Fonts are bundled in
`crates/nsh-render/fonts` (Inter, JetBrains Mono, Newsreader, Oswald and Space Grotesk, each under the SIL OFL); system fonts are off unless `--system-fonts`.

## Threading and safety invariants

- `DisplayList` and every frame buffer cross threads; `Painter`, `SkiaTextEngine` and `Scene` do not.
- `Scene::display_list()` evaluates animation bindings before building the list, so the list matches
  the last `Scene::tick`.
- The engine is the only source of frame indices; painters and the pump never invent or reorder
  composition frames.