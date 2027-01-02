<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="logo.svg">
    <img alt="Super Motion" src="logo.svg" width="96">
  </picture>
</p>

<h1 align="center">Super Motion</h1>

<p align="center">
  Headless video for <a href="https://github.com/SuperNSH/nsh">Native Shell</a> (NSH) apps, authored in TSX.
</p>

<p align="center">
  <a href="https://github.com/supermotionfyi/supermotion/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/supermotionfyi/supermotion/actions/workflows/ci.yml/badge.svg?branch=master"></a>
  <a href="https://github.com/supermotionfyi/supermotion/releases/tag/latest"><img alt="Release" src="https://github.com/supermotionfyi/supermotion/actions/workflows/release.yml/badge.svg?branch=master"></a>
  <a href="Cargo.toml"><img alt="Rust 1.97+" src="https://img.shields.io/badge/rust-1.97%2B-orange?logo=rust"></a>
  <a href="https://github.com/SuperNSH/nsh"><img alt="NSH 0.12.0" src="https://img.shields.io/badge/NSH-0.12.0-8B5CF6"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-blue"></a>
  <a href="https://supermotion.fyi"><img alt="Website" src="https://img.shields.io/badge/website-supermotion.fyi-111827"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="#speed">Speed</a> ·
  <a href="skills/supermotion/reference">Reference</a> ·
  <a href="https://supermotion.fyi">Website</a>
</p>

```sh
supermotion init demo
cd demo
supermotion render video.tsx -o out.mp4
```

A render compiles the TSX to QuickJS bytecode, steps the composition on an NSH engine with a pinned
clock, paints its view tree with Skia (on the CPU, or with Ganesh on the GPU; see `--renderer`), and
pipes straight RGBA frames to ffmpeg or the platform encoder. The worker count never changes a pixel.

supermotion is free under the MIT licence ([LICENSE](LICENSE); the bundled fonts keep their own, [NOTICE.md](NOTICE.md)).
A render needs no browser and no Chromium: Skia paints the frames ([crates/nsh-render](crates/nsh-render)). `capture` is
the command that drives a headless browser, and the legacy `preview --exact` shows its page in yours. `ffmpeg` is needed
unless the platform's own encoder writes the video (`--encoder native`), and some inputs and outputs need it either way:
see [Install](#install).

Status: **in development**. Every push to `master` replaces the
[latest build](https://github.com/supermotionfyi/supermotion/releases/tag/latest). It is tested on macOS; the Linux and Windows builds are tested by CI only.

## What it does

Each area has a page in [skills/supermotion/reference](skills/supermotion/reference).

| area | what is in it |
|---|---|
| Animation | springs, keyframes, easing, seeded noise, colour spaces, a generator timeline, motion blur ([animation](skills/supermotion/reference/api.md), [timeline](skills/supermotion/reference/api.md)) |
| Text | split and kinetic text, fit to a box, text on a path, highlighted code and terminals ([text](skills/supermotion/reference/blocks.md), [code](skills/supermotion/reference/blocks.md)) |
| Captions and voice | seven caption modes, SRT, VTT, Whisper and ElevenLabs input, speech synthesis and transcription with local tools ([captions](skills/supermotion/reference/audio-captions.md), [voice](skills/supermotion/reference/audio-captions.md)) |
| Shapes and morphs | SVG paths, animated SVG files, hand-drawn marks, shared-element and text morphs ([shapes](skills/supermotion/reference/media-fx.md), [morph](skills/supermotion/reference/api.md)) |
| Charts, maps and diagrams | animated charts, a world map and globe, flow, org, Sankey and Gantt diagrams ([charts](skills/supermotion/reference/charts-geo.md), [geo](skills/supermotion/reference/charts-geo.md)) |
| 3D, Lottie and maths | lit 3D scenes with glTF, OBJ, STL and PLY models (animation clips and skins included), extruded text, water, decals, a physical sky and a path-traced mode, Lottie and dotLottie files with expressions, TeX formulas ([three](skills/supermotion/reference/three.md), [lottie](skills/supermotion/reference/media-fx.md), [tex](skills/supermotion/reference/blocks.md)) |
| Physics | rigid bodies that fall, collide and swing on joints, cloth that can tear, ropes, jellies and balloons, wind, a sound on each impact between rigid bodies, simulated once and saved; hanging ropes without a simulation ([physics](skills/supermotion/reference/physics.md), [rope](skills/supermotion/reference/three.md)). |
| Effects and transitions | `<Layer>` compositing, filters, WGSL effects, masks, particles, transitions and a camera ([effects](skills/supermotion/reference/media-fx.md), [transitions](skills/supermotion/reference/api.md)) |
| Media | video clips with speed, reverse and loop, HDR clips tone mapped to SDR, animated images, mixing, spectrum and beat analysis, remote files and Google Fonts ([video](skills/supermotion/reference/media-fx.md), [audio](skills/supermotion/reference/audio-captions.md), [fonts](skills/supermotion/reference/review.md)) |
| Output | H.264, HEVC, ProRes, VP9, AV1, GIF, WebP, APNG, audio only, stills and sequences ([output](skills/supermotion/reference/review.md)) |
| Workflow | 23 templates, 66 ready-made items (`supermotion add`), a search over what it can do (`supermotion find`), a native video editor (`supermotion preview`) with a timeline, layers, captions, keyframes and an export queue, one video per data row, layout checks, visual diffs, a 15-tool MCP server ([studio](skills/supermotion/reference/review.md), [data](skills/supermotion/reference/api.md), [review](skills/supermotion/reference/review.md)) |

## Speed

600 frames at 1920×1080, the time of the whole command, on a 16-core M3 Max with the default settings:

| composition | supermotion | Remotion 4 |
|---|---|---|
| a few moving boxes and a title | 1.1 s | 11.8 s |
| kinetic type, many moving parts | 2.2 s | 7.1 s |

The Remotion column cannot be checked from this repository: its scenes, exact version, settings and raw output were never
committed. Treat both columns as one past measurement. A different scene or machine gives a different ratio.

`bench/scenes/three3d.tsx`, a 1920×1080 3D scene with shadows and 4x MSAA, renders at 208 fps with the default renderer
(`--renderer auto`, which picked the GPU) and at 44.8 fps with `--renderer cpu`, measured on 2026-12-12 on an M3 Max
([bench/README.md](bench/README.md)). The painter count never changes a frame: CI compares the hashes of 1 and 4 painters.
To run a reproducible suite across scenes (`simple`, `kinetic`, `hold`, `blur16`, `4k`, `webgpu`, `three3d`) on each renderer (`--renderer cpu,auto,gpu`) with `--concurrency 1` vs default scaling, frame-hash verification and GPU-vs-CPU parity, see [bench/README.md](bench/README.md) (`python3 bench/run.py`) or `supermotion bench`.

## Install

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/supermotionfyi/supermotion/master/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/supermotionfyi/supermotion/master/install.ps1 | iex
```

Both take the newest versioned release, or the latest build of `master` while there is none. `SUPERMOTION_VERSION` chooses:
`latest` for the build of `master`, or a version such as `0.1.0`. The builds are for macOS, Linux (glibc 2.35 or newer) and
Windows, each on x86-64 and arm64. Each one has rendered a short video on its own platform, but a build of `master` does not wait for
the full tests. When a platform's build fails, `latest` keeps the previous one, and the release says so.

From source:

```sh
cargo install --locked --git https://github.com/supermotionfyi/supermotion supermotion
```

`--locked` builds with the repository's `Cargo.lock`. The NSH crates are pinned to 0.12.0 from crates.io, so a newer NSH does
not change this build until the pin is moved on purpose.

`ffmpeg` and `ffprobe` are runtime dependencies (not linked). They must be on `PATH`, or point `FFMPEG` and `FFPROBE` at the
binaries. macOS: `brew install ffmpeg`. Windows: `choco install ffmpeg`. They are needed for:

- `inspect` of a video file (ffprobe);
- GIF, WebP, APNG, AV1 and sound-only output (`.wav`, `.mp3`, `.m4a`), and WebP stills;
- `<Video>` clips, whichever encoder writes the video, except H.264, HEVC and ProRes clips on macOS;
- `--encoder ffmpeg`, and `--encoder auto` while ffmpeg is installed;
- Opus audio clips on Windows and Linux;
- the audio of `preview --exact`, which ffmpeg muxes.

Without ffmpeg, `--encoder auto` writes with the platform's own encoder when it takes the codec: AVFoundation on macOS
(H.264, HEVC, HEVC with alpha to `.mov` only, and ProRes, with AAC audio), Media Foundation on Windows (H.264 and HEVC, MP4 only), or GStreamer on Linux
(H.264 and HEVC in MP4, VP9 in WebM with Opus audio, through `gst-launch-1.0`; it needs `gstreamer1.0-tools`,
`-plugins-good`, `-plugins-bad`, `-plugins-ugly` and `gstreamer1.0-libav`). The audio is decoded and mixed in Rust at
48 kHz.

CI builds, tests and renders on Linux, macOS and Windows.

## Commands

### `supermotion init [dir] [--force] [--template NAME] [--format FRAME] [--style NAME] [--list] [--types]`

Writes `video.tsx`, `nsh.json`, `README.md`, `.gitignore`, `tsconfig.json` and `.supermotion/` into `dir` (default `.`). Existing files
are refused unless `--force`. `.supermotion/` holds the types of `supermotion` (its own TSX sources), `nsh` and `nsh-webgpu`,
so `tsc -p .` or an editor flags a wrong prop; renders do not read it. `--types` only rewrites `.supermotion/`, and adds
`tsconfig.json` if there is none; run it after cloning or upgrading. `--template` picks the starting composition: `blank` (default) or one of 22 more, which
[docs/templates.md](docs/templates.md) describes. `--list` prints each name with its length and a line on what it shows, and writes nothing. `--format` sets the frame: `16:9` (default, 1920 by 1080), `9:16` (1080 by 1920) or `1:1`
(1080 by 1080). `--style` starts the template in one of the ten art styles (`editorial-folio`, `risograph-cobalt`,
`atelier-bloom`, `neobrutal-zine`, `broadside-poster`, `signal-magazine`, `swiss-precision`, `drafting-vellum`,
`kinetic-broadcast`, `tactile-candy`); without it each template keeps its own default.

The starting compositions, as `supermotion init --list` prints them:

| Template | Length | What it shows |
|---|---|---|
| `blank` | 5 s | A title, six cards, a progress bar and an overlay scene |
| `captions` | 11 s | Timed captions read from an SRT script |
| `explainer` | 14 s | A title, a three-step timeline, a browser with a click and an end screen |
| `chart` | 12 s | Bars that grow in turn, with a stat and an end screen |
| `social` | 14 s | A post, a chat, a notification and a testimonial in the safe margins |
| `product` | 13 s | A logo, a device with a click, a quote and an end screen |
| `podcast` | 16 s | An audiogram from src, or a procedural wave, with karaoke captions |
| `quote` | 7 s | A pull quote that rises word by word, with its author |
| `countdown` | 8 s | A launch countdown ring that turns into a live title |
| `listicle` | 18 s | A top-five list whose rows reveal and fill in turn |
| `news` | 16 s | A channel bug, lower thirds for three stories and a ticker |
| `quiz` | 15 s | A question with a draining timer, then the answer and why |
| `code` | 16 s | A code walkthrough: a morphing listing, a terminal and an outro |
| `changelog` | 14 s | Release notes: a version, dated changes and a call to action |
| `stats` | 14 s | A year in review: three counting numbers and a closing line |
| `bar-race` | 10 s | A race chart whose leaders re-rank as their values cross |
| `lyrics` | 12 s | Kinetic type: lines on hard colour cuts, each with its own motion |
| `event` | 12 s | An invitation with the name, date, place and a QR code |
| `pitch` | 18 s | A five-slide startup deck with push transitions |
| `showreel` | 15.4 s | Fifteen cuts, each with its own transition and backdrop |
| `promo` | 12 s | A sale ad: the discount, the product with old and new price, and a call to shop |
| `listing` | 14 s | A property for sale: photos, price, rooms and who to call |
| `slideshow` | 15 s | Photos with slow zooms, cross-fades, captions and a title |

### `supermotion add <name|folder|url>... [--dir DIR] [--dry-run] [--force] [--diff] [--json]` and `supermotion add --list [--json]`

Copies the source of a ready-made item into the project, where it is yours to edit. The official items are built into
the program, so no network is used. Files go to `components/` (or `--dir`, inside the current directory) and
`supermotion.lock.json` records each item's version, licence and file hashes. It prints the import line to add:

```sh
supermotion add --list
supermotion add divider     # wrote components/divider.tsx
```

```tsx
import { Divider } from "./components/divider";

<Divider width={640} color="#38bdf8" />;
```

A file you have changed, or one the lock gives to another item or source, is not replaced without `--force`. `--dry-run` prints what would be written and writes
nothing; `--diff` prints how your files differ from the incoming ones and writes nothing.

An item of your own or someone else's is a folder with an `item.json`, or the http(s) address of one:

```sh
supermotion add ./my-item
supermotion add https://example.com/items/badge.json --allow-network
```

An address is downloaded again on every `add`, and a private or loopback host also needs `--allow-private-network`.
A licence outside the accepted list needs `--allow-license <id>`. Such an item is code that runs when you render, with
the project's capabilities; `add` says so and lists the files.

`supermotion add --list` shows the 66 official items:

- captions: `caption-box`, `caption-bounce`, `caption-one-word`, `caption-speaker`, `caption-subtitle`;
- titles and lower thirds: `lower-third-bar`, `lower-third-block`, `lower-third-pill`, `lower-third-reveal`,
  `headline-slam`, `title-lockup`, `chapter-card`, `kinetic-stack`, `logo-sting`;
- text looks: `text-shimmer`, `text-swap`, `text-echo`, `text-fold`, `text-wave`;
- pointing at things: `callout-circle`, `step-badge`, `click-ripple`, `zoom-callout`, `keystroke`, `spotlight-steps`,
  `progress-chapters`, `divider`;
- app scenes: `ai-chat`, `agent-run`, `file-tree`, `diff-view`, `search-type`, `toggle-settings`, `toast-stack`,
  `node-beam`, `orbit-icons`, `bento-grid`, `feature-list`, `pricing-cards`, `card-stack`, `carousel`;
- social and endings: `post-card`, `comment-thread`, `rating-stars`, `logo-wall`, `avatar-cluster`, `big-stat`,
  `follow-card`, `cta-lockup`, `outro-grid`, `contribution-grid`;
- ads and photos: `price-tag`, `sale-burst`, `photo-card`, `photo-grid`, `spec-row`;
- backgrounds: `bg-grid`, `bg-floor-grid`, `bg-streaks`, `bg-flow`, `bg-topo`, `bg-rings`, `bg-bokeh`;
- 3D scenes: `stage-3d`, `float-3d`, `sparkles-3d`.

A test adds each one to an empty project, runs `check` and `still`, and compares CPU
frames at 1 and 4 painter threads and from a later start frame.

### `supermotion render <entry> -o <out>`

| flag | default | meaning |
|---|---|---|
| `-o, --out` | required | Output file; `.mp4`, `.mov`, `.mkv`, `.webm`, `.gif`, `.webp` or `.apng` for video, or `.wav`, `.mp3` or `.m4a` for sound alone. |
| `--composition ID` | first | Which `<Composition>` to render. |
| `--codec` | `h264` (`vp9` for `.webm`; `gif`/`webp`/`apng` from extension) | `h264`, `hevc`, `hevc-alpha` (macOS, keeps transparency: `.mov` with either encoder, `.mp4` with ffmpeg only), `prores-proxy`, `prores-lt`, `prores-422`, `prores`, `prores4444`, `vp9`, `av1`, `webp`, `apng`, `gif`. |
| `--crf N` | codec default | Quality for x264, x265, VP9 and AV1. VideoToolbox ignores it (see Limits). |
| `--bitrate 12M` | - | Bitrate; wins over `--crf`. `12M`, `8000k` or bps. |
| `--renderer` | `auto` | `auto`, `cpu` or `gpu`: which Skia painter draws the frames (see Limits). |
| `--hardware` | `auto` | `auto`, `software`, `videotoolbox` (ffmpeg on macOS), `nvenc` (ffmpeg on Linux for H.264, HEVC and AV1). `auto` uses NVENC on Linux when available, x264 for H.264 on macOS with 8 or more cores, and VideoToolbox for HEVC and smaller Macs. The native Windows and Linux encoders take `auto` and `software`. `hevc-alpha` takes `auto` or `videotoolbox` only. |
| `--encoder` | `auto` | `auto` uses ffmpeg when it is installed, else the native encoder if `FFMPEG` is unset, the codec has one on this platform and `--hardware` is `auto` (otherwise the render fails and asks for ffmpeg). `ffmpeg` and `native` (macOS: H.264, HEVC, ProRes 422 HQ and 4444, and HEVC with alpha to `.mov`; Windows: H.264, HEVC; Linux: H.264, HEVC, VP9); `null` (hidden) drains frames without invoking an encoder to benchmark render throughput. |
| `--frames SPAN` | whole | Render only these frames, both ends included: `A-B` (frames), `1.5s..4s` (seconds), `10%..50%` (percent), `90..` (to the end) or `..end` (from the start). See `skills/supermotion/reference/api.md`. |
| `--timeout SECONDS` | `30` | How long a `delayRender` may hold a frame, and a `calculateMetadata` may take to resolve, before the render fails. |
| `--concurrency N` | `min(8, cores)` | Painter threads, 1–256. |
| `--scale F` | `1` | Device pixels per point; `0.5` is a half-resolution preview. |
| `--size SPEC` | - | Output size `720p`, `1080p`, `4k` or `WxH` keeping proportions; conflicts with `--scale`. |
| `--draft` | off | Half size (rounded to even pixels for 4:2:0) and fastest software encoder settings. |
| `--fps N` | composition's | Overrides the composition's fps. The number of frames stays, so the video gets shorter or longer, and `useVideoConfig().fps` is N. |
| `--props JSON` | - | A JSON object merged over the composition's `defaultProps`, or `@file.json` to read it from a file. A key that looks like a misspelled field of the composition's `schema` gives a warning with the nearest name. |
| `--frame-hashes PATH` | - | Write a blake3 hash of every frame's RGBA, for determinism checks. |
| `--timings PATH` | - | Write JSON stage timings (`bundle_ms`, `audio_prepass_ms`, `step_ms`, `paint_ms`, `encode_ms`, `total_ms`, `bake_ms`), `bake_cached` (bakes read back instead of run) and frame/cache counts to `PATH`. |
| `--cache [DIR]` | off; `.supermotion/cache/segments` without `DIR` | Keep the encoded segments of `--segments` renders in `DIR` and reuse those whose code, props, files, fonts and renderer have not changed. An interrupted render keeps its finished segments. |
| `--motion-blur N` | off | Average N sub-frames per frame, 1–64. Overrides the composition's `motionBlur`. |
| `--shutter DEG` | `180` | Shutter angle for `--motion-blur`: above 0, at most 360. Needs `--motion-blur`. |
| `--subtitles LANG=FILE` | - | A subtitle track viewers can switch on: a three-letter language code and an SRT or VTT file, such as `eng=en.srt`. Repeat it for more languages. `.mp4`, `.mov`, `.webm`, `.mkv`; needs ffmpeg; not with `--frames` or `hevc-alpha`. |
| `--segments N\|auto` | off | Encode N segments concurrently via ffmpeg and join with stream copy (H.264, HEVC, VP9, AV1; software, VideoToolbox or NVENC). |
| `--preset`, `--tune`, `--gop`, `--max-rate`, `--pixel-format`, `--audio-bitrate`, `--loop-count`, `--muted`, `--system-fonts` | codec defaults / off | Fine-grained encoder tuning, pixel formats, looping, muted video and installed fallback fonts. See `skills/supermotion/reference/review.md`. |
| `--allow-network` | off | Downloads `http(s)` media (images, clips, sounds, animated images, font files and kit file reads) and Google Fonts into the content cache, once per URL. Also on `still`, `frames`, `strip`, `check`, `bench`, `preview`, `batch`, `timeline`, `inspect`, `compositions` and `audio analyze\|at`. See `skills/supermotion/reference/review.md`. |
| `--allow-private-network` | off | Lets remote sources reach private, loopback and link-local addresses. Needs `--allow-network`. |
| `--quiet`, `--json` | off | Suppress progress output, or print one NDJSON status/result object per line to stdout. |

The final line is always a summary: frames, painted/held counts, wall time and output fps.

Video renders are written to `out.partial-<pid>.mp4` (the process id keeps two renders apart) and renamed to
`-o` only when the render completes, so a failed or interrupted render leaves an existing file untouched. A
finished video whose rename fails is kept under the partial name, which the error names.

Ctrl-C stops `render`, `still`, `frames` and `preview --video` between frames. It removes the partial video, prints
`interrupted` and exits with status 130; PNGs already written by `frames` stay. SIGTERM and SIGHUP stop a render the
same way. The first Ctrl-C prints a hint; a second one exits at once. Ctrl-C in the terminal running `preview` (no
`--video`) also closes the preview window.
A Ctrl-C that arrives after the render has handed its last frame to ffmpeg does not stop it: the video
finishes and is kept, unless ffmpeg stalls while finishing. A killed process (SIGKILL, `Stop-Process`) leaves its
`out.partial-<pid>.mp4` behind. The next render to `out.mp4` removes it once that process is gone and the file has not
changed for a minute.

### `supermotion still <entry> -o out.png|out.jpg|out.webp [--frame TIMES] [--scale F] [--crop x,y,w,h] [--ids] [--scope NAME]`

`--frame` takes a frame, a time, a percent, `end`, a `<Sequence>` scene or a scene offset (`120`, `3.2s`, `1:05.5`, `50%`, `Intro`, `#2`, `Intro@1.2s`); a comma-separated list writes `out-00012.png` and so on, one per frame. Without `--scale`, `--size` or `--draft`, `--crop` is in composition pixels and renders zoomed to about 960 pixels wide. `--ids` draws a numbered box over each text and image of a PNG and prints what each number is. The grammar is in [review](skills/supermotion/reference/review.md).

Renders one composition frame: a lossless PNG (alpha kept), a JPEG for `.jpg`/`.jpeg`, or a WebP for `.webp` (other extensions are refused). `--quality 1–100`
(default 90) sets JPEG and WebP quality and is ignored for PNG. `--crop x,y,w,h`, `--size`, `--draft`, `--motion-blur`, `--shutter`,
`--composition`, `--props`, `--fps`, `--timeout`, `--system-fonts` and `--json` work as expected.

`--scope waveform|parade|vectorscope|histogram` writes a graph of the frame in place of the frame, to judge a grade by numbers. It counts the pixels of the rendered frame after `--crop`, with transparent parts over black, and cannot be combined with `--ids`.

| Scope | Image | Reads as |
|---|---|---|
| `waveform` | 512x256 | left to right as the frame, brightness (Rec. 709 luma) 0 at the bottom to 255 at the top |
| `parade` | 768x256 | the same for red, green and blue side by side |
| `vectorscope` | 256x256 | colour around the centre (Rec. 709 Cb across, Cr up); greys sit in the centre |
| `histogram` | 256x256 | brightness 0 to 255 left to right, bar height the share of pixels, the tallest bar full |

Faint lines mark levels 64, 128 and 192, or the centre of the vectorscope.

### `supermotion frames <entry> -o <dir> [--frames SPAN] [--scale F]`

Renders a frame sequence (`frame-00000.png` by default, zero-padded, named by composition frame). `--image-format jpeg|webp` (alias `--format`) `--quality N`
writes JPEG (composited over black) or WebP instead; `--every N` samples every Nth frame and `--frame-pattern` customizes file names (`shot-%04d.png`). `--frames`, `--timeout`, `--size`, `--draft`, `--motion-blur`, `--shutter`, `--composition`, `--props`, `--fps`, `--system-fonts` and `--json` are supported.

### `supermotion strip <entry> -o sheet.png [--every SPAN | --count N | --at TIMES] [--frames RANGE] [--crop x,y,w,h] [--cols N] [--scale F] [--onion]`

Writes a PNG contact sheet labelled with each frame number and timestamp (up to 256 frames, 1–16 columns, default `--count 12 --cols 4 --scale 0.25`). `--onion` (`review::strip_with` and MCP `strip` `onion: true`) composites up to 3 prior sampled frames at decaying alpha onto each tile to show motion across frames. `--frames Intro` samples one scene; `--at 0s,Intro@50%,end` shows exact times; `--crop` keeps one part of each thumbnail.

### `supermotion lights <entry> --at TIME --target NAME:LEVEL[,NAME:LEVEL] [--region NAME=x,y,w,h] [-o moods.png]`

Finds light strengths for a 3D scene. Say how bright each part should be, from 0 to 1, and it prints the `intensity` to paste into each `<Light>`. A name is a `--region` box in composition pixels, an object's `lightGroup`, `watch` name or `objectId`, or `all`. It draws each light alone, solves for the targets, then draws the scene once more and prints the brightness it measured there; a target more than 3% off is marked. `-o` writes a sheet with the picture before, after, and one tile per light. `--scale` (default 0.5), `--composition`, `--props`, `--renderer` and `--json` are supported.

### `supermotion handout <entry> --at TIMES -o deck.pdf`

Writes a PDF with one page per time, in the order given: each page is the still at that time, stored as JPEG, one page point per composition pixel. `--at 2s,5s,Outro` takes the same times as `still --frame`; a frame named twice gets one page. `--quality N` (default 90), `--scale F` (sharper pages of the same size), `--composition`, `--props`, `--system-fonts` and `--json` are supported. The file holds no date or random id, so the same input writes the same bytes. It was opened with PDFKit on macOS; no other reader was tried.

### `supermotion check <entry> [--scale F] [--json] [--frames RANGE] [--every DUR|N] [--fail-on warning] [--safe-area] [--caption-zone [PCT]] [--snapshots DIR]`

Renders at reduced scale (default `0.25`) and flags clipped, tiny or overlapping text, low contrast (with a `suggestedColor` that passes), text shown too briefly to read, NaN or infinite values in the display list, blank or frozen spans, localized pops and one-frame glitches (with `--crop x,y,w,h`), missing glyphs, audio that is unreadable, silent or off the video's length, SVG animation that is drawn still (`MOTION_W017`), native views the render leaves unpainted, images that are not drawn (`MOTION_E007`), and style keys or values NSH ignores, such as `colr` or `width: "40px"`, with the file, line and nearest key (`MOTION_W016`), and props a supermotion component does not have, such as `<LowerThird titel="..">`, or a misspelled key in `material={{ roughnes: 0.2 }}`, with the file, line and nearest name (`MOTION_E008`; `render` does not stop on them). A misspelled required prop makes the component throw, so `check` prints no report: the `MOTION_E008` lines follow the runtime error instead. It also screens for flashing that can harm some viewers: more than 3 flashes, or saturated-red flashes, in any second over more than a quarter of a third-by-third window of the frame (`MOTION_W018`, after the thresholds of WCAG 2.3.1, and a red too dim to show, such as `#400000`, is not counted; a screening aid, not a certification). That needs every frame, so `--every` above 1 skips it and `check` says so. A `<Captions>` page that takes more than 20 characters a second to read is `MOTION_W019`; `--max-cps N` changes the limit. Codes are `MOTION_E*` / `MOTION_W*`. Most findings carry a `fix` line naming the change that clears them. `--safe-area` and `--caption-zone` add the title-safe and caption checks; `--snapshots DIR` writes a cropped PNG of each finding. `--renderer`, `--system-fonts` and `--timeout` work as in `render`. Exits 1 when any error is found, or any finding with `--fail-on warning`.

A 3D object with a `watch` name, such as `<Group3D watch="hero">`, is also measured every tenth checked frame and on both sides of a camera cut: `check` warns when it is hidden (`MOTION_W020`), cut by the picture's edge (`W021`), too small (`W022`), too dark (`W023`), when its whole scene is dark for 30 frames (`W024`) and when the subject jumps across a cut (`W025`). `--json` lists every measurement under `watched`. The limits are in [three.md](skills/supermotion/reference/three.md#watch-a-subject).

### `supermotion frame <entry> --at TIME --subjects NAME[:HEIGHT],... [--until TIME] [--try N] [--top N] [-o cameras.png] [--json]`

Searches for cameras that show the named 3D subjects and prints the best ones as `camera={{ ... }}` props to paste. A subject is a `watch` name or the file name of a model; `HEIGHT` is the share of the picture's height it should reach (default `0.5`). `--try` (default `200`) cameras are drawn from a fixed seed, then 40 small changes around each of the best 6, so the same scene gives the same list for any `--concurrency`. `--until` searches the first and last frame of a shot and refuses pairs on opposite sides of the line between the first two subjects. `-o` writes a contact sheet of the printed cameras.

### `supermotion timeline <entry> [--composition ID] [--props JSON] [--json]`

Prints the size, frame rate and length, each `<Sequence>` scene (number, name, frame and second range) and each `<Audio>` and `<Video>` clip (path, range, gain, pan, rate). A fade or a volume curve shows its lowest and highest gain; in `--json`, `gain` is the highest and `envelope` lists `[seconds, gain]` points from the start of the clip.

### `supermotion capture <url|file.html> -o <dir> [--width 1440] [--height 2600] [--full-page] [--browser PATH] [--timeout 30]`

Loads the page in headless Chrome, Chromium or Edge (`CHROME`, then the search path, then the usual install places), or in `agent-browser` when no browser is found, stops any browser step that runs past `--timeout` seconds, and writes `page.png` (the viewport, clamped to 320–3840 by 240–8192), `tokens.json` (title, URL, colours, font families, h1–h3 headings, button and link labels) and `visible-text.txt`. Colours and fonts come from the page's `<style>` blocks, `style` attributes, `theme-color` and Google Fonts links, not from external stylesheets.

With `--full-page`, `page.png` is the whole page at the viewport width, so a `100vh` block stays one viewport tall. A page over 8192 px is cut there and a note gives its full height; `--json` adds `pageHeight` and `fullHeight`. Chrome is driven over its DevTools port and waits for the load event and then 5 seconds; `agent-browser` uses `screenshot --full`. Either one first scrolls through the page a viewport at a time and returns to the top, so lazy images load and content that is revealed on scrolling shows. To scroll the picture in a video, see [the recipe](skills/supermotion/reference/media-fx.md#scroll-a-captured-web-page).

### `supermotion diff <a> <b> [--threshold F] [-o diff.png]`

Compares two video files, two directories of numbered PNG frames, or two single `.png` stills frame by frame. Exits 1 when any frame drops below `--threshold` (default `0.98`) or has no pair, and writes `A | B | difference` to `diff.png` when differing frames exist.

### `supermotion bench <entry> [--concurrency 1,2,4,8] [--scale F]`

Renders a composition across multiple painter counts after one warm-up run and reports elapsed time, output fps, painted frames and held frames. For the cross-scene benchmark harness (`simple`, `kinetic`, `hold`, `blur16`, `4k`, `webgpu`, `three3d`), run `python3 bench/run.py` ([bench/README.md](bench/README.md)).

### `supermotion compositions <entry> [--json]`

Lists each composition's id, size, fps, duration and seconds, and a `props:` line for each props schema.

### `supermotion batch <entry> --data rows.jsonl|rows.json|rows.csv -o "out/{id}.mp4" [--skip-existing] [--keep-going] [--composition ID] [--scale F] [--json]`

Renders one video per data row, each row's fields as the props of one composition render. `-o` names the output: the
directory stays, and `{id}` (the row's `id`, or its position) and `{index}` (its position) fill the file name. Rows
render one after another; the batch stops at the first failed row unless `--keep-going` is given, and `--skip-existing`
leaves out a row whose video exists. Exit status is 0 when every row rendered or was skipped, 1 when a row failed, and
130 when interrupted. The data formats, the file-name rules and the `--json` lines are in `skills/supermotion/reference/api.md`.

### `supermotion doctor [--json]`

Checks ffmpeg and ffprobe, the encoders the renders use, the filters `prep` uses, the platform's native encoder, the fonts, a GPU adapter, the
painter count, the speech engines and the transcribers. A failed check exits 1; a warning does not.

### `supermotion voice SCRIPT -o voice.wav`

Synthesises a `.txt`, `.md` or `.json` script into one 48 kHz mono 16-bit WAV and the timings JSON that `<Narration>` reads. Options: `--voice NAME`, `--rate WPM`, `--engine auto|say|espeak|piper|powershell|command`, `--command "tool {text} {out}"` (run without a shell) and `--timings voice.json`. A scene of a `.json` script can set `maxSeconds`, which speeds longer speech up by at most 1.25x without changing pitch. Each scene uses the platform's tool (`say` on macOS, `espeak-ng`, PowerShell on Windows) and is cached in `.supermotion/voice-cache`. The word times are estimates; `--align` (with `--model PATH`, or `--align-command "tool {audio} {out}"`) moves them to what a transcriber hears in the finished WAV. The skill page [`reference/audio-captions.md`](skills/supermotion/reference/audio-captions.md) (`supermotion skill voice`) has the details.

### `supermotion voices`

Lists the voices of each speech engine found on this machine.

### `supermotion lipsync AUDIO -o cues.json [--language LANG] [--script FILE]`

Writes the mouth shapes heard in a voice file, for `mouthWeights`. It runs Rhubarb Lip Sync, which you install yourself (on `PATH`, or named in `RHUBARB`), after ffmpeg turns the file into a WAV. `--language de`, or any language but English, runs Rhubarb with `-r phonetic`; its default recognizer understands only English. `--script FILE` passes the words spoken as `-d FILE`. It was tested with a stand-in script, not with Rhubarb itself.

### `supermotion transcribe AUDIO -o captions.json|.srt|.vtt`

Writes word-timed captions from an audio file with whisper.cpp (`whisper-cli`, with `--model PATH` to a ggml model), openai `whisper`, or `--command "tool {audio} {out}"`, which writes whisper-style JSON to `{out}`. `.json` keeps the words; `.srt` and `.vtt` write cues.

### `supermotion prep slowmo|stabilize|denoise|deflicker|scenes|track CLIP -o OUT`

Runs one of ffmpeg's slow filters, or the point tracker, over a clip once and saves the result, which the composition then uses like any other file.

- `slowmo CLIP --factor 4 -o slow.mp4`: 2 to 8 times slower, at the average frame rate of the frames it takes, with no sound. `--mode motion` (default) follows moving things; `--mode blend` cross-fades.
- `stabilize`, `denoise` (`--strength light|medium|strong`, medium by default) and `deflicker`: every frame keeps its time, and sound is re-encoded as AAC.
- `scenes CLIP -o cuts.json`: `{"kind":"supermotion-scenes","version":1,"duration":12.5,"cuts":[{"t":2.4024,"score":14.2}]}`, where `t` is the first frame of a new shot in seconds on the clip's clock.
- `track CLIP --point 640,360 -o pin.json` (repeat `--point` for more): follows each point through the clip and writes where it is in every frame, for `useTrackedPoint`.

Video is written to `.mp4`, `.mov` or `.mkv` as 8-bit H.264 (MPEG-4 Part 2 when ffmpeg has no libx264), with odd sides cropped by one pixel and no alpha. `--from 2s` and `--to 8s` take a part; a part or clip longer than 10 minutes is refused. Results are kept in `.supermotion/prep-cache`, so the same command on the same file and ffmpeg version is a copy, and `OUT` gets a `.prep.json` beside it that records those facts. Another ffmpeg build or CPU may write slightly different bytes, so keep the result with your project's footage. A missing filter is named in the error and in `doctor`; `denoise` needs an ffmpeg built with GPL parts.

### `supermotion fonts list [dir] [--json]` and `supermotion fonts add <family> [--json]`

`fonts list` prints each font file's family and path in `fonts/` (or `dir`). `fonts add <family> [--weights 400,700] [--italic] [--dir fonts]` downloads a Google Font's TrueType files into `fonts/` and prints their size and the page that shows the licence; `--italic` also downloads the italic faces. Both accept `--json` (`dir`/`fonts` for `list`, `family`/`dir`/`files`/`bytes`/`licence` for `add`). See `skills/supermotion/reference/review.md`.

### `supermotion cache info [--json]` and `supermotion cache clear [--json]`

The content cache holds the downloaded remote files in `.supermotion/cache/media`, the segments of `render --cache` in `.supermotion/cache/segments` and saved bakes in `.supermotion/cache/bakes` (or under the folder `SUPERMOTION_CACHE` names). `info` prints the three folders with their file counts and sizes; `clear` empties them. Both accept `--json`. Segments kept elsewhere with `--cache DIR` are not covered: delete that folder yourself.

### `supermotion telemetry off|on|status`

Turns the launch ping described under [Telemetry](#telemetry) off or on for your user account, or says whether it is on.

### `supermotion mcp`

Serves fifteen tools as JSON-RPC 2.0 over stdin and stdout, for an AI agent:

- `compositions`, `still`, `render`, `skill`
- `find` (`needs`, `kind`, `limit`) and `show` (`names`), which answer with the same JSON as `supermotion find --json` and `show --json`
- `strip` (contact sheet PNG, with optional `onion: true` for prior-frame onion-skin trails)
- `check` (layout, overlap, contrast with `suggestedColor`, reading time, safe area, blank/frozen spans, pops, glyphs and audio diagnostics; `frames`, `every`, `failOn`, `safeArea`, `captionZone`, `snapshots`)
- `timeline` (scenes with frame and second ranges, audio and video clips)
- `diff` (compares two `.png` stills, PNG directories, or videos)
- `inspect` (returns composition metadata, studio `tracks`, `texts`, `displayListHash`, `itemCount`, the nested display-list tree and, with `elements: true`, element boxes at a frame; `frame` takes a time or scene such as `Intro@end`)
- `doctor` (checks ffmpeg, encoders, fonts, GPU, painters, speech and transcription)
- `add` (`supermotion add`: `names`, `list`, `dir`, `dryRun`, `force`, `diff`, `allowLicense`; official names and item folders only, addresses are not downloaded)
- `audio_analyze` (EBU R128 loudness, peaks, clipping, silences and per-sequence loudness of a mix or file, with an optional waveform PNG) and `audio_at` (the clips playing at given times)

Paths must stay inside the working directory. Unknown arguments are refused (`additionalProperties: false`).

`--json` on `render`, `still`, `frames`, `compositions`, `inspect`, `timeline`, `capture`, `batch`, `check`, `doctor`, `fonts list|add`, `cache info|clear` and `audio analyze|at|beats` prints one JSON object per line on
stdout, each result with `"type": "result"` and its `command` (`check` adds `passed`), as the MCP tools return it; a failure prints an `error` line with its `code`. Other messages go to stderr.

### `supermotion audio analyze|at|beats|sfx`

`audio analyze <entry-or-file>` reports integrated loudness, loudness range, momentary and short-term maxima, sample and true peak, clipped samples, silent ranges and each `<Sequence>`'s loudness; `--waveform out.png` draws the mix. `audio at <entry> Intro@50%,1:05.5,90,end` lists the clips playing at those times (the same time grammar as `still`) with their file time, gain, duck, rate and pan. `audio beats <file>` prints tempo, beats and onsets. These three take `--json`. `audio sfx whoosh -o out.wav` writes a generated sound effect, the same one `sfx("whoosh")` plays in a composition. See `skills/supermotion/reference/audio-captions.md`.

### `supermotion skill [AREA] [-o SKILL.md] [--force]`

Prints the guide that teaches an AI coding agent to make videos. `-o` writes it to a file, such as
`.claude/skills/supermotion/SKILL.md` in your project, and its pages to `reference/` beside that file. If any of those
files exists, nothing is written unless `--force` is given.

[skills/stickman](skills/stickman/SKILL.md) is a second skill, for stick-figure comedy shorts. It is not built into the command; copy the folder to `.claude/skills/stickman`.

### `supermotion find <need> [--need NEED]... [--kind KIND] [--limit 3] [--json]` and `supermotion find --list`

Say what you want in your own words, such as `supermotion find HDRI`, and get the components, settings, effects, commands or recipes for it, each with an example to paste. A technical word in the need is explained in one line. For some things supermotion does not do, such as a candlestick chart, the answer is `Not supported` with the nearest thing. The exit code is 1 when any need has no match, and 0 otherwise. `--list` prints every name with its one line.

### `supermotion show <name>... [--json]`

Prints what a name from `find` takes: its one line, import, props or keys with their types, a function's parameters, an example, related names and the guide page. An unknown name exits 1 and suggests the nearest one. Importing a name that `supermotion` does not export fails with the same suggestion.

### `supermotion inspect <video|entry.tsx>`

For a video, prints ffprobe's codec, size, pixel format, frame rate, decoded frame count, BT.709 tags and whether
there is audio. For a `.tsx`, `.ts`, `.jsx` or `.js` entry (or an app directory), prints one frame's tracks, texts and
display-list tree; `--frame` takes a time or scene, `--elements` adds each visible text and image box, and `--json`
prints the same object as the MCP `inspect` tool.

### `supermotion preview <entry>`

Opens the composition in a native window that plays it live, through `nsh run`. The `nsh` command is the one the
`NSH` variable names, or the newest by `nsh --version` among `~/.local/bin`, `~/.nsh/bin` and `PATH`, in that order
for a tie, so a Homebrew 0.4.0 does not shadow a 0.9.0 in `~/.local/bin`. Without one, or with one older than
0.12.0, the command stops and prints the install line.

- Saving a source file rebuilds the composition; the playhead stays where it was, and on macOS the window offers *Reload*
  (`Cmd+R`). The preview lives inside your app: `.supermotion/` holds
  its modules and one `preview-<hash>.tsx` entry per preview, and the app's `nsh.json` gets two aliases the first
  time (or is created) plus the capabilities the studio and the preview run under: `fs` read and write `.` in the
  app, `process.execute` `supermotion`, `clipboard`, `audio`, the application menu, the file picker, notifications and links to
  VS Code, Cursor and Zed (declaring any capability drops the rest). An existing `capabilities` keeps its entries and layout and gains only the
  missing ones. The `preview-<hash>.tsx` entry opens with `globalThis.__superMotionStudioPaths = { entry, sidecar, fontsDir }`,
  the paths of the entry, of its `<entry>.studio.json` and of `.supermotion/fonts/`, where the preview writes the renderer's
  bundled fonts (Inter, JetBrains Mono, Newsreader, Oswald, Space Grotesk) for the studio to register, so the stage sets text in
  the fonts the render uses. The `nsh run` child gets the directory of the running `supermotion` first in `PATH`, so an export
  finds `supermotion` by name however the preview was launched. The preview writes a `.gitignore` into
  `.supermotion/`, so git ignores that directory; `init` also lists it in the project's `.gitignore`.
- Audible composition tracks are pre-mixed into `.supermotion/audio/preview-<hash>-<idx>.wav` (via ffmpeg when installed, or the built-in 48 kHz WAV mixer) and played in sync through NSH's `AudioPlayer`, with a Sound/Muted button and volume slider in the transport (0.5x–2x playback rates; outside that range audio pauses). Host-side `PreviewAudioPlayer` also supports `afplay` and `ffplay`.
- The window is the native studio: a video editor over your composition. The composition plays live, overlay layers are
  edited on top of it, and `supermotion render --studio` paints the same layers. What it does:
  - **Layers:** text, badges, shapes, pictures, video, sound, captions and groups, with masks, filters, shadows, blend
    modes, transitions, loops, text animation and keyframes on most properties.
  - **Stage:** move, resize, rotate, round, crop and mask layers by hand, with smart guides, rulers, motion paths,
    in-place text, safe areas for TV, TikTok, Reels and Shorts, and 5% to 1600% zoom. When playback rests, the picture
    comes from the renderer itself, so it is the frame an export encodes.
  - **Timeline:** film strips and waveforms, multi-selection, ripple, roll and slip edits, splitting, snapping, fades and
    volume on the clip, markers, a keyframe lane per property and a graph editor.
  - **Panels:** the project's media with import and relinking, libraries of text, shapes, elements and effects, a caption
    editor for SRT and VTT files, every property of one or many layers with search, history, and the problems
    `supermotion check` finds.
  - **Export:** H.264, HEVC, ProRes, WebM, GIF, PNG frames, one picture or sound only. Exports queue and run on a copy, so
    editing goes on.
  - **Safety:** unsaved edits come back after a crash, the last 20 saves are kept as versions, and a file changed by
    another program is never overwritten without asking.
  - `Cmd/Ctrl+K` searches every command, `?` lists the keys and rebinds them, and on macOS the menu bar has them all.

  The [studio reference](skills/supermotion/reference/review.md#5-native-studio--embedded-player) covers every panel,
  gesture and key.
- Layers and markers are saved to `<entry>.studio.json` beside the entry: at most 1024 layers, 512 keyframes per property
  and 2 MiB per composition. The studio does not write to your TSX. *Copy the overlay as TSX* puts the layers on the
  clipboard as a module. A composition's size, frame rate and duration are set in its `<Composition>` tag.
- On the live stage, gradients and blend modes can look slightly different from the export, and pan, volume above 1 and
  sound filters are not heard; the picture at rest and the export are exact.

`supermotion preview <entry> --target <macos|linux|windows|web>` opens the preview in NSH's host for that platform (`nsh run
--target`) instead of a window on this desktop; without `--target` nothing changes. `--window-size` goes to the desktop
targets only. `--target web` serves the preview as a page, at the address nsh prints; `--port N` picks its port (`0`
picks a free one). The page is reachable from the local network while it runs, not only from this machine, since nsh
prints a network address as well. The first run installs NSH's web component, which nsh does itself. `--target` cannot
be combined with `--video`, and `--port` goes with `--target web` or `--exact`. Ctrl-C stops it, and saving a file
reloads the page.

`supermotion/player` resolves through those aliases (`.supermotion/supermotion/player.tsx`) or, in an app that installs
the `supermotion` package, through its `exports`. A project from `supermotion init` names module files that exist only
after the first `supermotion preview`: renders are unaffected (they use their own copies), but `nsh run` on the entry
needs that preview first.

`supermotion preview <entry> --video [--watch] [--scale F] [--composition ID] [--props JSON] [--quiet] [--system-fonts] [--motion-blur N]` renders a
half-scale H.264 MP4 instead (VideoToolbox when available) to the system temp directory and opens it with `open` (macOS),
`xdg-open` (Linux) or `start` (Windows). `--watch` polls the entry's directory and re-renders when a file changes.

**Legacy and deprecated (no longer maintained):** `supermotion preview <entry> --exact [--port N] [--host ADDR] [--no-open] [--composition ID] [--scale F] [--props JSON]
[--system-fonts] [--motion-blur N]` serves the old web studio on 127.0.0.1 and prints a deprecation warning to stderr.
Only the native studio (`supermotion preview`) is maintained going forward. Every frame the page shows is painted by the same
engine, scene and painter as a render, so it is the video's picture; fonts, shadows and gradients in the native window
above can differ slightly. It needs no `nsh` binary.

- Saving a source file rebuilds it (after 100 ms without changes) and keeps the playhead. A failed build shows its code
  and message over the last good frames.
- The page has the window's controls: play, scrub, steps, in and out points, loop, rates, a composition picker and a
  zoom picker (Fit, 50, 100, 200 %). `?` opens the page's own key list.
- The page is also a Studio editor. The top bar's tools are Select (`V`), Text (`T`), Shape (`R`), Hand (`H`) and Razor
  (`C`); its Text, Shape, Badge and Image buttons add Studio layers (text, badge, rect, ellipse, triangle, star, line,
  arrow, and images from the project), and the Text and Shape menus hold presets: Title, Subtitle, Caption, Lower third,
  Pill, and Card, Glass card, Ellipse, Arrow, Line, Logo. A selected layer gets an 8-handle gizmo on the canvas, and
  `Enter` edits a text or badge layer in place. The Edit tab has its fields: fill, stroke and gradient (rect and badge),
  blend, blur, backdrop blur, shadow, transform, timing, keyframes with five easings, and in and out transitions (fade,
  slides, scale pop, blur, wipe, circle iris).
- Studio layers are clips in the timeline, above the TSX tracks and tinted by kind: drag to move, drag between rows to
  reorder, drag an edge to trim, `S` or the razor splits at the playhead, with snapping, markers (`M`), keyframe lanes
  and transition badges. The inspector's tabs are Edit, Props & Theme, Layers (the Studio layers, a history list and the
  paused frame's display list) and QA & Export.
- Every edit is posted to `/api/edits`, which keeps a document per composition and holds its undo and redo stacks
  (`/api/edits/undo`, `/api/edits/redo`). Save writes them to `<entry>.studio.json` next to the entry; `render`, `still`,
  `frames`, `strip`, `check`, `inspect`, `timeline`, `bench`, `batch` and `audio analyze|at` use those layers when given
  `--studio <entry>.studio.json`. Copy TSX puts the same layers on the
  clipboard as a TSX module. The QA & Export tab's check paints with the Studio layers, and its render dialog goes
  through the same document.
- The server refuses a request whose Host, Origin or `Sec-Fetch-Site` names another site (403), a POST that is not
  JSON (415), a body over 2 MiB on the edit routes or 64 KB on the others (400, before it is read), and an image source
  (400) or output path (403) outside the project. A frame request that a newer one supersedes, or that a rebuild leaves on an old version or a retired stage, is answered with 204 and `Retry-After`.
- Frames are JPEG (quality 85), or PNG for a composition with a translucent background. `?format=png` asks for PNG.
- The server accepts only the Host names `127.0.0.1` and `localhost` on its port, and sends no CORS headers.
  `--host 0.0.0.0` (or a LAN address) serves the network: it prints the LAN URL too and also accepts an IP address as
  the Host, never a name. Anyone who can reach the port can render and save props into the project.
- `--system-fonts` and `--motion-blur N` (1 to 64 sub-frames at a 180 degree shutter) paint the frames, the inspector
  and the studio's renders the way `render` paints with the same flags.
- Sound bars in the timeline draw the mixed audio's waveform (`/api/waveform`), and Filmstrip shows twelve thumbnails
  painted at 0.15 scale along the ruler.
- The Layers tab lists the display list of the paused frame (`/api/inspect`). Inspect (`Y`) turns a click on the
  frame into a pick: the last-painted layer under the pointer is highlighted, listed, and posted to `/api/selection`,
  where a tool can read it with a GET.
- Save props writes the form's props as JSON to `<entry dir>/<composition>.props.json`, or to the `--props @file`
  file. Render renders the composition to a path inside the project (`out/<id>.mp4` by default) as H.264, HEVC,
  ProRes 4444, GIF or WebP, at full, half or quarter size, draft or not, all frames or the in-to-out range; the page
  shows its progress and offers the file. One render runs at a time. Paths that leave the entry's directory, through
  `..`, an absolute path or a symlink, are refused.
- The stage keeps a pool of up to 8 engine checkpoints (built incrementally while idle for compositions longer than
  32 frames) and an in-memory cache of recently stepped display lists (64 MiB / 512 entries, capturing a 16-frame
  lookbehind window on backward seeks), so scrubbing backwards seeks from the nearest checkpoint or repaints the cached
  display list directly rather than restarting from frame 0, while remaining bit-identical to forward playback. While the
  page is idle, the server prefetches the 30 frames after the last one.
- One tab at a time is meant. Two pages on one composition take turns: each one's newest request supersedes the
  other's, so both can see frames answered with 503 for as long as both are open.
- Audio is mixed once per version by ffmpeg and played by the page at 1x; other speeds are muted.
- Ctrl-C stops the server and exits with status 130.

### `supermotion dev <entry> [--frames N] [--select ID]`

Prints the registered compositions and the texts each frame commits, as JSON. The driver's debug
view; it does not paint.

## Errors

A failed command prints `supermotion:` and the error's code and message, such as `ERR_MOTION_INVALID: ...`. A flag the command
does not take is a usage error (exit 2). Other failures exit 1, and an interrupt exits 130.

| code | when |
|---|---|
| `ERR_MOTION_BUNDLE` | the TSX entry does not bundle or compile, or an NSH element is given `className` (write `class`) |
| `ERR_MOTION_ENGINE` | the engine fails to start, step or settle, or the app reports an error |
| `ERR_MOTION_COMPOSITION` | no composition, a duplicate or unknown id, or an invalid composition prop (a bad `background`, an `<Audio>` clip that fails) |
| `ERR_MOTION_FRAME_ORDER` | frames are stepped out of order instead of from 0 |
| `ERR_MOTION_METADATA` | a `calculateMetadata` throws or returns a value that breaks its rules, or does not resolve within `--timeout` |
| `ERR_MOTION_DELAY_RENDER` | a `delayRender` handle, or the ready hook, is still open after `--timeout` (30 s by default) |
| `ERR_MOTION_IO` | reading or writing a file failed |
| `ERR_MOTION_INVALID` | a render job cannot run as given: a bad scale, frame range or audio source |
| `ERR_MOTION_CANCELLED` | the render was stopped (Ctrl-C, SIGTERM, SIGHUP or a cancel handle) |
| `ERR_MOTION_RUNNER` | an app's Rust runner cannot be written, built or started |
| `ERR_MOTION_BATCH` | one or more rows of a `batch` failed; the rows that rendered are kept |
| `ERR_MOTION_SLOW_CPU` | path tracing or caustics ran on the CPU without `--allow-slow-cpu`, `SUPERMOTION_ALLOW_SLOW_CPU=1` or MCP `allow_slow_cpu: true` (use `--renderer gpu` when a GPU is available; other stills and runs under 10 frames render directly, and heavy non-pathtraced 3D videos warn once and continue) |
| `ERR_MEDIA_FFMPEG_NOT_FOUND` | ffmpeg is not found; set `FFMPEG` or put it on `PATH` |
| `ERR_MEDIA_FFMPEG_FAILED` | ffmpeg exited with an error; the message carries its status and the end of its stderr |
| `ERR_MEDIA_FFPROBE_NOT_FOUND` | ffprobe is not found; set `FFPROBE` or put it on `PATH` |
| `ERR_MEDIA_FFPROBE_FAILED` | ffprobe failed on a file |
| `ERR_MEDIA_INVALID_CONFIG` | the encoder configuration cannot run, such as a codec the native encoder lacks |
| `ERR_MEDIA_INVALID_FRAME` | a frame does not match the encoder's size |
| `ERR_MEDIA_IO` | a file or pipe of the encoder failed |
| `ERR_MEDIA_WRITER` | the frame writer was given a frame out of order, or it stopped |
| `ERR_MEDIA_PNG` | a PNG could not be encoded |
| `ERR_MEDIA_JPEG` | a JPEG could not be encoded |
| `ERR_MEDIA_NATIVE` | the platform's native encoder failed or stalled (on macOS, no input for 120 s) |
| `ERR_MEDIA_NO_VIDEO_STREAM` | a `<Video>` file has no video stream |
| `ERR_MEDIA_AUDIO` | an audio clip cannot be read; the message names the file |
| `ERR_RENDER_IMAGE_DECODE` | an image could not be read or decoded |
| `ERR_RENDER_FRAME_SIZE` | a frame buffer does not match the display list's size |
| `ERR_RENDER_FRAME_TOO_LARGE` | a frame is too large for this machine's memory |
| `ERR_RENDER_SURFACE` | Skia could not create a surface of that size |
| `ERR_RENDER_READBACK` | Skia could not copy the painted frame out |
| `ERR_RENDER_FONTS` | the display list uses more fonts than the painter has registered |
| `ERR_RENDER_SHADER` | a shader could not draw: no GPU adapter, or the GPU refused the program |
| `ERR_RENDER_GPU_VIEW` | a GPU view could not draw: no GPU adapter, or its renderer refused or panicked |

`preview --exact` answers a failed request with these codes in its body:

| code | status | when |
|---|---|---|
| `ERR_EXACT_BAD_REQUEST` | 400 | a malformed request, a body on a route that takes none or none on a route that needs one, a body over its route's limit (64 KB; 2 MiB on `/api/edits` and `/api/edits/export-tsx`), props that are not a JSON object, a Studio document or check request that does not parse, a `format` other than png or jpeg, a `hide` list that is not up to 16 layer ids, a bucket count outside 1 to 4096, or a render request with a codec, extension, size, scale or frame range it cannot take |
| `ERR_EXACT_METHOD` | 405 | a method the route does not take: only GET, and POST to `/api/props`, `/api/props/save`, `/api/selection`, `/api/render`, `/api/render/cancel`, `/api/edits`, `/api/edits/undo`, `/api/edits/redo`, `/api/edits/save`, `/api/edits/export-tsx`, `/api/check` and `/api/check/cancel`, are served |
| `ERR_EXACT_FORBIDDEN_HOST` | 403 | the Host header is not `127.0.0.1` or `localhost`, or, with `--host` on the network, an IP address |
| `ERR_EXACT_OUTSIDE_PROJECT` | 403 | a render output or a props file is outside the entry's directory |
| `ERR_EXACT_BUSY` | 409 | a render or a check is already running, or the render output exists and the request did not pass `overwrite` |
| `ERR_EXACT_CONTENT_TYPE` | 415 | a POST is not sent as `application/json` |
| `ERR_EXACT_FORBIDDEN_SITE` | 403 | the request comes from another site, or its Origin header names another host |
| `ERR_EXACT_NOT_FOUND` | 404 | no route, composition or version |
| `ERR_EXACT_FRAME_RANGE` | 404 | the frame is outside the composition |
| `ERR_EXACT_NO_AUDIO` | 404 | the composition has no audio |
| `ERR_EXACT_RANGE` | 416 | the requested audio range cannot be served |
| `ERR_EXACT_STALE_VERSION` | 410 | the version is no longer current on a route other than the frame route (a frame answers 204), or `/api/render/file?id=` names a render that is not the latest |
| `ERR_EXACT_UNAVAILABLE` | 503 or 500 | the stage stopped, no build has succeeded, too many connections, or a read or start failed |
| `ERR_EXACT_HEAD_TOO_LARGE` | 431 | the request head is larger than 8 KB |

## Apps with Rust crates

An app whose `nsh.json` lists Rust crates (`"rust": "native"`, or a list of paths) can import their native components
and modules in a composition, as `nsh run` does. The binary knows only nsh/base, so for such an app `supermotion` builds a
runner: a small cargo project in `<app>/.supermotion/runner` that links supermotion as a library with the app's crates.
The command runs in the runner with the same arguments, and its exit status is the command's.

```sh
supermotion render my-app/video.tsx -o out.mp4   # builds the runner first, then renders
```

- `cargo` must be on PATH. The runner is built in release mode into `<app>/.supermotion/runner/target`, unless
  `CARGO_TARGET_DIR` is set. The first build downloads a prebuilt Skia, compiles the other crates and takes several minutes.
- supermotion's source is the checkout in `SUPERMOTION_PATH` (a clone of this repository), else the checkout this binary was
  built from. A binary built elsewhere needs `SUPERMOTION_PATH`. The checkout must have the binary's version: the command
  fails when they differ. When the checkout's `Cargo.lock` changes, the runner takes the new one.
- `preview` opens its window through the runner too, so an entry that imports the app's crates opens there. `preview --exact`
  renders its frames through the runner as well.

- The example `examples/rust-badge` has a `Badge` component and a GPU view (`Quad`), both from one crate:
  `supermotion render examples/rust-badge/video.tsx -o badge.mp4`.
- A `rust-toolchain.toml` in the app's directory, or in a parent of it, applies to the runner's build: cargo runs in
  `.supermotion/runner` below the app, and rustup looks for the file from there upwards.

Not supported:

- Packages with Rust that come through `nsh.json` `"dependencies"`: only the crates listed in `"rust"` are linked.
- Crates that use another nsh-core than the one supermotion builds with: they must ask for NSH crates at 0.12.0 from
  crates.io (a `longbridge/nsh` git pin in supermotion's `Cargo.toml` is patched into their build).

## Authoring

A composition is plain NSH TSX:

```tsx
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, interpolate, spring, useCurrentFrame, useVideoConfig } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();          // an accessor, not a number
  const { fps } = useVideoConfig();
  const enter = () => spring({ frame: frame(), fps, durationInFrames: 30 });
  return (
    <AbsoluteFill style={{ backgroundColor: "#05070d", padding: 96 }}>
      <Text style={{ color: "#f8fafc", fontSize: 96, opacity: enter() }}>
        {`frame ${frame()}`}
      </Text>
      <View
        style={{
          position: "absolute",
          left: 0,
          top: interpolate(frame(), [0, 149], [900, 0], { extrapolateRight: "clamp" }),
          width: 8,
          height: 1080,
          backgroundColor: "#38bdf8",
        }}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={1920} height={1080} fps={30} durationInFrames={150} component={Scene} />);
```

Components are called **untracked** by NSH: read `useCurrentFrame()` inside JSX expressions, never
once at the top of a component. `<Sequence>` mounts its children only inside its range and gives
them a rebased frame through `useCurrentFrame()`. JSX children are evaluated in the parent's scope,
so an inline expression inside `<Sequence>` still reads the parent frame; put the expression in a
component to get the local frame (same as Remotion):

```tsx
function Caption() {
  const frame = useCurrentFrame();
  return <Text>{`local ${frame()}`}</Text>; // rebased by the Sequence
}

function Scene() {
  const frame = useCurrentFrame();
  return (
    <Sequence from={30}>
      <Caption />
      <Text>{`composition ${frame()}`}</Text> {/* parent scope: not rebased */}
    </Sequence>
  );
}
```

`<Audio>` muxes a file (path relative to the app directory — the entry's nearest `nsh.json` — or
an imported asset). `<Img>` accepts imported image assets. The full reference, including
`interpolate`, `Easing`, `spring`, `random`, `noise`, `delayRender`, is in
[docs/api.md](docs/api.md).

For continuous styles, use `useAnimatedFrame()`: `frame.interpolate({ ... })` in a style is evaluated natively,
so a frame costs no JS. Text that shows the frame number still reads `useCurrentFrame()`.

`examples/hello` is the init template; `examples/showcase` exercises text, a bundled image,
gradients, borders, shadows, transforms, opacity, a Sequence and audio.

## Fonts

Text uses the bundled faces (Inter, JetBrains Mono, Newsreader, Oswald and Space Grotesk) and the fonts the composition registers. An imported font file
(`import Brand from "./fonts/Brand.ttf"`) evaluates to its family name, and `registerFont(url)` registers
one while the composition runs; a frame sees exactly the fonts registered before it. Family names match
case-insensitively. `monospace` draws JetBrains Mono and `serif` draws Newsreader; the other generic names (`sans-serif`, `system-ui`) and
unset families draw Inter. An unknown family also draws Inter, with one warning per family on stderr. A character the family lacks
comes from the next registered family, then Inter, then the machine's own fonts. A weight with no face takes the nearest one.

That last step is how emoji, Chinese or Arabic show in text without any setup. Those characters depend on the machine, so the
first one prints a warning; register a font that has them to get the same video everywhere. `--system-fonts` on `render`,
`still` and `frames` also lets `fontFamily` name an installed font.

### Emoji

To get the same emoji on every machine, add Google's emoji font to the project once and import it:

```sh
supermotion fonts add "Noto Color Emoji"
```

```tsx
import "./fonts/NotoColorEmoji-400.ttf";
```

Nothing else changes: keep your own `fontFamily`, and every emoji, flag, skin tone and joined emoji in `<Text>`,
`MotionText`, `Typewriter`, captions and canvas text comes from that file. The file is about 25 MB, so it is not part of the
program. It has one weight, 400, and is under the SIL Open Font License. Leave it out of `fontFamily`: its spaces and digits are wide.

- A plain symbol such as `❤` or `☀` stays in the text font and the text colour. `❤️`, the same character followed by U+FE0F, is the emoji.
- Text in an SVG, and so in `svgTexture` on a 3D object, draws single emoji. Flags, skin tones and joined emoji come apart there, with a warning.
- `Text3D` and `useTextOutline` need outlines, which this font does not have, so they stop with an error.
- A gradient fill (`backgroundClip: "text"`) paints the shape of an emoji in the gradient, and a text outline is not drawn around it.

This was checked on macOS only, with both `--renderer cpu` and `gpu`. Without the font, emoji come from the machine and a
warning prints the command above.

## Shaders

`<Shader>`, `<ShaderEffect>`, `<ShaderTransition>`, `<ScreenEffect>` and `<ScreenTransition>` (from `nsh`) draw WGSL
programs: a box's fill, what its children look like through a filter, a change between two pictures, and the same
for the whole frame. The programs are the NSH shader language (`fn shade(uv: vec2f) -> vec4f`, `nsh.time`,
`nsh.progress`, `struct Uniforms`). Rendering is offscreen with wgpu and takes the GPU of the machine it runs on.

Not drawn: `NavShader` (page and dialog transitions), and the `ShaderInput` items the engine sends. See
[the shader API](docs/api.md#shaders) for the components and an example.

## GPU views

An app's Rust crate can register a renderer written with wgpu (`nsh-gpu`'s `GpuRenderer`), and a composition shows it
with `gpuView("name", { props: [...] })` from `nsh`. The renderer draws the view's box on the GPU when a prop, the size or
the scale changed, and on every frame while its `animating()` says so. Props bound to animated values reach it without
JavaScript. Its frames are composited under the view's children, clipped to its corner radii. Views draw on the device
Skia's GPU painter uses: the GPU painter draws a frame from its texture, and `--renderer auto` takes the GPU painter for
a frame that shows one. The CPU painter reads each frame it paints back once. A frame's
time counts from the composition's clock, so the same composition draws the same pixels for any worker count or range.
A view without a renderer draws nothing, and the render names it as left out.

## Determinism

The same input produces byte-identical frames for any worker count:

```sh
supermotion render video.tsx -o a.mp4 --concurrency 1 --hardware software --frame-hashes a.txt
supermotion render video.tsx -o b.mp4 --concurrency 8 --hardware software --frame-hashes b.txt
cmp a.txt b.txt
ffmpeg -v error -i a.mp4 -f framemd5 a.md5
ffmpeg -v error -i b.mp4 -f framemd5 b.md5
cmp a.md5 b.md5
```

The RGBA frames are identical at any worker count and with either encoder; `--frame-hashes` proves
it without touching ffmpeg. The *video bitstream* is bit-stable with the software encoder. VideoToolbox
is a hardware media engine and its output can vary under CPU/GPU load, so use `--hardware software`
when you need byte-identical MP4 files.

The engine uses a manual clock, a fixed seed for `Math.random` (`<Composition seed>` overrides it),
`Date.now()` starts at `1700000000000` and follows the video's clock, `en-US`/`UTC`, reduced motion off,
light appearance and the bundled faces and the fonts the composition registers (the machine's fonts draw only the
characters those lack, unless `--system-fonts` is given). Frames are pure functions of the frame index; a
counter (`n += 1` per frame) is not frame-pure and will differ when a render starts elsewhere.

## How it works

```
engine (one LocalEngine, manual clock) → nsh-scene display list → N painter threads (Skia CPU, SIMD NV12)
     → frame pump (reorder, repeat held frames) → nsh-media OrderedWriter → ffmpeg / native encoder
```

A frame is painted on whichever painter is free and written by index, so the worker count cannot
reorder or alter pixels. Silent compositions (whose tree-shaken bundle retains no `"supermotion:audio"` emission) skip
the audio pre-pass. Painters output BT.709 NV12 directly (NEON on aarch64, runtime-dispatched AVX2 on x86_64) for
opaque 4:2:0 video, Apple native encoding uses NEON RGBA-to-BGRA conversion into `CVPixelBuffer`s, painters snapshot
unchanged balanced item prefixes in `nsh-render` (`PrefixSnapshot`), reuse decoded images and tight layer bounds, and
repeat held stretches via the writer; `--segments` with `--cache` reuses encoded segments on disk while the files they were made from are unchanged.
[docs/architecture.md](docs/architecture.md) has the crate roles, threads and bounded channels, and
[docs/weak-spots.md](docs/weak-spots.md) lists what is slow, missing or half done today.

## Telemetry

Each launch of `supermotion` sends one ping to `ping.supermotion.fyi`, from a separate process that the command does not wait for. It holds:

- the supermotion version
- the operating system, its version and the architecture
- the CPU model and the number of logical cores
- the memory in GB
- the GPU models
- the subcommand, such as `render` or `mcp`, without its arguments
- the coding agent that ran it, if one can be told from the environment
- the FFmpeg major version
- whether this is the first ping from this config folder, or the first one today. For this the date of the last ping is kept in `supermotion/telemetry-seen` there

It holds no install id, argument, path, host name or user name.

The server derives your approximate location (country, region and city) from your IP address and stores that. The IP address itself is not stored.

To turn it off, run `supermotion telemetry off`, or set `SUPERMOTION_TELEMETRY=0` or `DO_NOT_TRACK=1`. Nothing is sent when `CI` is set, or from a debug build or one that cargo starts.

## Workspace

| crate | role |
|---|---|
| `crates/nsh-scene` | Retained view tree, display list, animation evaluation, stable hash |
| `crates/nsh-render` | Skia text engine and painter (tight layer bounds, static-prefix snapshot cache, shared image store); wgpu for shader programs |
| `crates/supermotion-3d` | PBR 3D renderer on the CPU and, with its `gpu` feature, on wgpu (multi-light PCF shadow maps, MSAA, ACES tone map); glTF (Draco, meshopt and KTX2 included), OBJ, STL and PLY model loader with animation clips and skins, PNG/JPEG/WebP texture and Radiance HDR/equirectangular environment map loaders, extruded `skrifa` Text3D |
| `crates/nsh-media` | PNG/JPEG/WebP stills, SIMD NV12 and Apple NEON BGRA conversion, ffmpeg and native encoders, clip decoding with tone mapping, audio mixer, ordered writer, ffprobe |
| `crates/supermotion` | TSX bundling, `<Layer>`, frame driver, render pipeline, review/studio/MCP, CLI |

## Development

Local builds and tests are allowed in this repo: the output has to be verified locally.

```sh
just check    # cargo fmt --check + clippy -D warnings
just test     # cargo test --workspace
just types    # type checks tsx/, the templates and the examples; needs jq and nsh 0.12.0
```

Skia comes from the vendored `nsh-skia-safe = "=0.158.2"` with `textlayout`, `svg` and `webp`, plus `ganesh`
and `metal` on macOS and `ganesh` and `vulkan` on Linux and Windows. It moves back to upstream `skia-safe` once the
fixes it carries are released; see [docs/plans/upstream-switches.md](docs/plans/upstream-switches.md).

## Limits (v1)

- PNG, JPEG and WebP images with an embedded ICC profile are converted to sRGB when they are decoded, 3D colour maps and
  environment pictures included. 3D data maps (normal, roughness, metalness, ambient occlusion) keep their stored numbers.
  A PNG that only has `gAMA` or `cHRM` chunks is read as sRGB, and a picture embedded in an SVG keeps its stored numbers.
- `audio.loudness` only turns the mix up or down; it never compresses it. When the peaks would pass -1.5 dBTP before the
  target is reached, the render stops the gain there and warns with the loudness it got. A `--frames` range gets the gain
  of the whole composition, so it sounds as it does in the full video.
- `--renderer cpu` paints with CPU Skia; `--renderer gpu` (and `auto`, frame by frame, for heavy frames) paints with Skia Ganesh on the shared wgpu
  device. On the GPU painter, shader frames and their input pictures, motion-blur sub-frames and Scene3D pictures stay on the
  GPU, and on macOS `--encoder native` receives the painted IOSurface pixel buffer. The CPU painter reads shader frames back
  and draws Scene3D with the CPU rasterizer. GPU and CPU frames are close, not byte-identical. These GPU paths were run on
  macOS (Metal); the Vulkan code for Linux and Windows compiles but has not been run.
- An nsh-webgpu `<Canvas>` (`import { Canvas } from "nsh-webgpu"`) renders headlessly. On macOS it draws on the device Ganesh
  uses, and the GPU painter draws an `rgba8unorm` canvas from its texture with no readback; the CPU painter reads each frame
  back once. On Vulkan the canvas gets its own device and is read back. See [docs/api.md](docs/api.md#webgpu-canvases).
- A composition that uses a shader needs a GPU adapter; without one its render fails with `ERR_RENDER_SHADER` and the
  message `this composition uses a shader, and no GPU adapter was found`. A software adapter (lavapipe, WARP) counts.
  The WARP on GitHub's Windows runners (10.0.26100) draws some 3D materials wrong, so CI runs the tests with version 1.0.20.
  Shader output can differ by a rounding step between GPUs; it does not differ between runs or worker counts.
- A composition that draws a GPU view needs a GPU adapter too. Without one its render fails with `ERR_RENDER_GPU_VIEW` and
  the message `this composition draws a GPU view, and no GPU adapter was found`. A renderer that panics fails its render the same way.
- One engine per render; N painters. The engine is not parallelized.
- PNG stills/sequences always paint; held-frame dedupe applies to video only.
- `--crf` has no effect with VideoToolbox (`h264`, `hevc` and `hevc-alpha` on macOS), which encodes at a fixed bitrate (12 Mbps
  unless `--bitrate` is given). `render` prints a note when that applies; use `--hardware software` for CRF, except for
  `hevc-alpha`, which has no software path and takes `--bitrate` only.
- A GIF loops forever, has no sound, plays at most 50 fps and needs ffmpeg. `--scale 0.5` keeps it small: up to about 1 GB of
  raw frames (130 at 1080p) share one palette, and a longer one gets a palette per frame, which makes a much larger file.
- `--encoder native` has no VP9 on macOS or Windows, no ProRes outside macOS, no HEVC with alpha outside macOS or to `.mp4`, and no Opus audio clips on Windows or Linux. On macOS the CRF maps to a quality setting that only Apple silicon honours. On Windows the CRF maps to a bit rate
  (12 Mbit/s at CRF 18, halved for every 6 steps higher). On Linux x264, x265 and VP9 take the CRF, and hardware encoders
  use a default bit rate. ProRes ignores `--crf` and `--bitrate`, as the ffmpeg path does.
- A Mac runs a limited number of hardware encodes at once (32 on an M3 Max). Past that, a native H.264 render without
  `--bitrate` fails with `ERR_MEDIA_NATIVE`, and a native HEVC one uses Apple's software encoder.
- The native encoder (macOS) fails with `ERR_MEDIA_NATIVE` when neither input accepts data for 120 s, which a loaded
  machine or a slow disk can reach with 8K or ProRes. A cancel during its final write waits up to 3 s for AVFoundation,
  then returns; the output is removed when AVFoundation finishes.
- A `delayRender` that is never released holds the frame for up to 30 s. Ctrl-C ends that wait and the render
  stops with `ERR_MOTION_CANCELLED`.
- H.264, plain HEVC (`hevc`), ProRes 422 and JPEG have no alpha: each frame is composited over opaque black. A transparent
  background shows as black, and a translucent one shows its colour at its alpha over black. See [backgrounds and alpha](docs/api.md#backgrounds-and-alpha).
- Motion blur runs one engine step and one display list per sub-frame. Each distinct sub-frame list is painted
  once, so a moving scene costs about its sample count in paint time.
- The Windows and Linux native encoders' newer sound options (`lowpass`, `highpass`, `audio.loudness`) compile but have not been run
  there.
- `http(s)` audio downloads only with `--allow-network`.
- Remote downloads ignore proxy variables (`HTTPS_PROXY`, `ALL_PROXY` and the like): the address check must see the address the connection uses.
- `<Video>` needs ffmpeg and ffprobe, except for H.264, HEVC and ProRes clips on macOS. The codec always decodes at the
  clip's own size; only the colour conversion after it is done at the size the clip is drawn.
- `<Video>` sound: a clip without an audio track is silent; `reverse`, `freezeAt` and `muted` have no sound, and a `playbackRate` function needs `muted`.
- `<AnimatedImage>` plays GIF, WebP and APNG files with their frame delays; import `.apng` files as `./x.apng?url`.
- HDR clips are tone mapped to 8-bit SDR (`toneMapping="none"` turns it off). There is no HDR output, and HDR stills are
  not tone mapped.
- ffmpeg must be 9.1 or newer. An older one is refused before the first frame. Each clip is probed once for the times of its frames. A
  clip whose packets carry no times is timed by decoding it once, which takes as long as a decode of the clip.
- `<Player>` runs inside an NSH app (`nsh run`) and is never imported by a render; `<Audio>` renders no view of its own,
  while `<Player>` plays audio from `audioSrc` or the preview's pre-mixed `.supermotion/audio/*.wav` track (supporting
  0.5x–2x rates; outside that range audio pauses). In the preview window `<Video>` frames still step and seek on NSH's
  `Video` component while audible clips play from the mixed preview track.
- Video renders with audio (when `--muted` is off and the tree-shaken bundle retains audio emission) make a cheap
  engine-only pre-pass over the whole duration to collect `<Audio>` and `<Video>` sound clips before ffmpeg or the native
  encoder starts; silent compositions skip that pre-pass.
- Glass and native backdrop materials are approximated with blur, saturation and tint; `elevation` is not painted.
- `useTextOutline` and `Text3D` do not take `fontVariationSettings`.
- Native content is not painted: `<WebView>`, NSH's own `Video` from `nsh` (supermotion's `<Video>` is painted),
  registered native components, and a GPU view without a renderer. Shaders and GPU views with a renderer are painted
  (see [Shaders](#shaders) and [GPU views](#gpu-views)). `render` prints one note naming what it left out when a video has any.
- Scroll views paint at their offset, clipped to their box, with no scroll bars or pull-to-refresh spinner.
  An animated `scrollTo` eases out over 300 ms, as NSH's scroll does. Text inputs paint their text, placeholder and bullets
  with no caret or selection.
