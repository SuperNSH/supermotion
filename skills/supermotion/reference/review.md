# Review, Output Codecs, Fonts, Studio & Templates

Headless verification (`check`, `still`, `strip`, `timeline`, `inspect`, `diff`, `bench`), the 7-question director audit, GPU rendering & output codecs, bundled OFL fonts & remote media cache, the native studio, and the 23 starter templates.

## 1. Review Commands & Unified Time Grammar

| Command | Output / Purpose | Exit |
|---|---|---|
| `supermotion check ENTRY [--json] [--scale 0.25] [--frames RANGE] [--every DUR\|N] [--fail-on error\|warning] [--safe-area] [--caption-zone [PCT]] [--snapshots DIR]` | Layout, contrast, pop/glitch, clipping, font, and audio audit. `--snapshots DIR` writes full-res `finding-NN-CODE.png` crops. `--json` lists `bakes: [{name, kind, frames, tracks, events, cached, ms}]`, with `tracks` and `events` as counts, and `watched: [{name, node, frames: [{frame, center, box, visible, inside, size, light}]}]` for 3D objects with a `watch` name. | 1 on error (or any warning with `--fail-on warning`) |
| `supermotion frame ENTRY --at TIME --subjects hero:1,mayor:0.8 [--until TIME] [--try 200] [--top 6] [-o cameras.png] [--json]` | Searches for cameras that show the named 3D subjects and prints the best as `camera={{ ... }}` props (see `reference/three.md`, "Watch a subject"). | 0 / 1 |
| `supermotion still ENTRY -o out.png --frame TIMES [--crop x,y,w,h] [--ids] [--renderer gpu]` | Single PNG/JPEG/WebP still(s). `--ids` overlays numbered bounding boxes on every visible text/image and prints the list. `--scope waveform\|parade\|vectorscope\|histogram` writes a graph of the frame's brightness or colour instead (not with `--ids`); faint lines mark levels 64, 128, 192 or the vectorscope centre. | 0 / 1 |
| `supermotion strip ENTRY -o sheet.png [--every 1s \| --count 12 \| --at TIMES] [--frames RANGE] [--crop x,y,w,h] [--cols 4] [--scale 0.25] [--onion]` | Contact sheet (`<= 50 MP`). `--onion` composites up to 3 prior sampled frames at decaying alpha to reveal motion paths. | 0 / 1 |
| `supermotion lights ENTRY --at TIME --target NAME:LEVEL[,...] [--region NAME=x,y,w,h] [-o moods.png] [--json]` | Prints the `intensity` for each `<Light>` that gives each named part the brightness asked for (see "Light strengths"). | 0 / 1 |
| `supermotion handout ENTRY --at TIMES -o deck.pdf [--quality 90] [--scale F]` | PDF handout: one page per time, each the still at that time as JPEG. Same input, same bytes. | 0 / 1 |
| `supermotion timeline ENTRY [--json]` | Prints size, fps, duration, every `<Sequence name>`, and every `<Audio>`/`<Video>` track. | 0 / 1 |
| `supermotion inspect ENTRY_OR_VIDEO [--frame TIME] [--elements] [--json]` | For TSX: frame tracks, texts, display-list tree, and `--elements` bounds. For rendered media: streams, duration, fps, size, audio. | 0 / 1 |
| `supermotion diff A B [--threshold 0.98] [-o diff.png]` | Per-frame similarity across two videos, PNG dirs (matched by trailing frame index), or PNGs; writes worst `A \| B \| diff` sheet on mismatch. | 1 below threshold |
| `supermotion bench ENTRY [--concurrency 1,2,4,8] [--scale 1] [--renderer gpu]` | Throughput table (fps, elapsed, painted/held frames) after one warm-up run. | 0 / 1 |
| `supermotion audio analyze\|at\|beats ...` | ITU-R BS.1770 loudness, `--waveform out.png`, clip states at times, and BPM/beats/onsets (see `reference/audio-captions.md`). | 0 / 1 |

**Unified time grammar** (`still --frame`, `strip --at`, `lights --at`, `handout --at`, `inspect --frame`, `audio at`, `--frames` ranges):
- Single points: `120`, `3.2s`, `500ms`, `1:05.5`, `50%`, `start`, `end`, `Intro`, `#2`, `Intro[1]`, `Intro@1.2s`, `Intro@50%`, `Intro@end`.
- Lists: `0s,Intro@50%,end`.
- Inclusive ranges: `30-59`, `1s..2s`, `90..`, `..end`, `Intro`, `Intro..Outro`.

### Light strengths: `lights`

`supermotion lights scene.tsx --at 96 --target face:0.42,place:0.2 -o moods.png` draws every `<Light>` of the frame's largest `<Scene3D>` on its own, solves for the strengths, draws the scene once more with them and prints one `intensity={...}` per light to paste.

- **Names:** a `--region face=860,240,180,220` (composition pixels), an object's `lightGroup`, `watch` name or `objectId`, or `all` for the whole 3D picture. An unknown name fails with the names the scene has.
- **Levels:** the average brightness of that part in the drawn picture, above 0 and below 1 (sRGB, Rec.709 weights). 2D layers over the scene are not counted.
- **Result:** `drawn` is measured on the final picture. A target more than 3% off is marked `not reached`: these lights cannot do it together. The exit code stays 0; `--json` has `reached`.
- **Not mixed:** the environment, emissive materials, `Volume3D` fire and lights inside a model stay as they are, and so does a light with `intensity={0}`. Glass, god rays, bloom and `post` do not add up light by light, so they only enter through the final picture.
- **Sheet:** `-o` writes tile 1 as it was, tile 2 with the new strengths, then one tile per light. `--scale` defaults to 0.5.

### `check` Finding Codes

| Code | Sev | Meaning |
|---|---|---|
| `MOTION_E001` | error | Text still clipped by a frame edge on the last frame. |
| `MOTION_E002` | error | Audio with explicit end (`trimEnd` or `<Sequence>`) runs past video end. |
| `MOTION_E003` | error | Two texts (`>= 50%` opacity) overlap by `>= 20%` of smaller box for `>= 0.25 s`. The parts of one animated text or listing do not count, nor do the two scenes of a `transitionSeries` cut, nor a text that an opaque box covers where they meet. |
| `MOTION_E004` | error | Non-finite (`NaN`/`Infinity`) transform, clip, box, shadow, image, or opacity. |
| `MOTION_E005` | error | Missing/unreadable audio file or no audio stream. |
| `MOTION_E006` | error | Unpaintable view (`<WebView>`, `nsh` `Video`, unregistered native view, GPU view without renderer). |
| `MOTION_E007` | error | Image not drawn, such as `<Img src="./photo.png" />`. The fix names the `import` to write. |
| `MOTION_E008` | error | Prop a supermotion component does not have (`<LowerThird titel="..">`). Also a key of an object written directly in a typed prop (`material={{ roughnes: 0.2 }}`). Names the file, line, the nearest name and the names it takes. Spread contents, variables and your own components are not checked; `render` ignores the prop as before. When the component throws (a misspelled required prop), there is no report and these lines follow the error. |
| `MOTION_W001` | warn | Blank/background-only frame stretch `>= 1 s`. |
| `MOTION_W002` | warn | Frozen identical frames `>= 2 s`. |
| `MOTION_W003` | warn | Visual pop or single-frame glitch (`8x8` grid heuristic; includes `--crop`). |
| `MOTION_W004` | warn | Black first frame (`< 1%` lit pixels). |
| `MOTION_W005` | warn | Text under `2%` of frame height (`< 22 pt` at 1080p, `< 38 pt` at 1920h). |
| `MOTION_W006` | warn | Opaque text under `3:1` contrast (prints `suggestedColor`). Skipped while an opaque box in front covers most of the text. |
| `MOTION_W007` | warn | Missing glyph in bundled/registered fonts (lists code points; for an emoji the fix is the command that adds an emoji font). |
| `MOTION_W008` | warn | Audio ends before video end. |
| `MOTION_W009` | warn | Text clipped mid-composition (entrance/slide, not last frame). |
| `MOTION_W010` | warn | Unbounded audio extends past video end (truncated on render). |
| `MOTION_W011` | warn | Brief text overlap `< 0.25 s`. |
| `MOTION_W012` | warn | Text on screen too briefly to read (skips typing/counters). |
| `MOTION_W013` | warn | `--safe-area`: text inside outer `5%` margin. |
| `MOTION_W014` | warn | `--caption-zone`: text inside bottom `20%` (or custom percent). |
| `MOTION_W015` | warn | Silent audio clip (peaks `< -80 dBFS` or `volume={0}`). |
| `MOTION_W016` | warn | Style key NSH does not have, or a value it does not take (`colr`, `width: "40px"`). Names the file, line, value and nearest key. |
| `MOTION_W017` | warn | Part of an SVG's animation is drawn still, such as an animation that begins on a click, or an animated SVG given to `<Svg draw>`, a `<Canvas>`, a 3D texture or a `<RuntimeShader>`. The message names the part. |
| `MOTION_W018` | warn | More than 3 flashes in any second (brightness, or saturated red) over more than a quarter of a window one third of the frame wide and high, after WCAG 2.3.1. A red too dim to show ((R-G-B)x320 of 20 or less in linear light) is not counted. A screening aid, not a certification. Skipped, with a note, under `--every` above 1. `--renderer cpu` is the reference. |
| `MOTION_W019` | warn | A `<Captions>` page needs more than 20 characters a second (`--max-cps N` changes it). |
| `MOTION_W020` | warn | Less of a `watch` subject shows than its `visible` (`0.5`). Names what hides it. |
| `MOTION_W021` | warn | Less of a `watch` subject is inside the picture than its `inside` (`0.9`). Names the edge. |
| `MOTION_W022` | warn | A `watch` subject fills less of the picture than its `size`. |
| `MOTION_W023` | warn | A `watch` subject is darker than its `light`; the message gives its surroundings too. |
| `MOTION_W024` | warn | Nothing in a scene with a `watch` subject is brighter than 12% for 30 frames or more. |
| `MOTION_W025` | warn | Across a camera cut the largest `watch` subject moves more than half the picture's width. |

## 2. Seven-Question Director Audit

After `check` passes, inspect `strip --every 1s` + full-res key stills and score P0 -> P1 -> P2:

1. **Hook:** Does frame 0 (or first 1.5 s) state in words why to keep watching?
2. **One idea:** Does every beat serve one clear sentence?
3. **Focus:** Does every tile have one obvious focal point?
4. **Readability:** Does every line read cleanly at phone size (`360 pt` wide) and hold long enough to read twice?
5. **Motion:** Does each move direct the eye, settle cleanly before reading, stay gently alive during holds, and exit faster than it entered?
6. **Consistency:** Do ground, ink, accent, typography, chrome, and radii belong to ONE `<ThemeProvider>` style across every act?
7. **Ending:** Does the last frame hold one clear action still for at least 2 s?

Triage levels: **P0** (fails its job: clipped/unreadable text, blank opening, missing ask, `check` errors, 3D floor clipping, `<BrowserFrame>` blown out by outer `<Effects>`) -> **P1** (hurts trust: mixed styles, loud yellow captions on parchment, two focal points, visual pops) -> **P2** (polish: timing tweak, label sizing).

## 3. GPU Rendering, Output Formats & Codecs

Always pass **`--renderer gpu`** when a GPU is available (Skia Ganesh Metal/Vulkan + zero-copy `wgpu` 3D & `nsh-webgpu` canvases; `--renderer cpu` forces software Skia).

| Flag | Commands | Values & Notes |
|---|---|---|
| `--renderer` | render, still, frames, strip, check, bench | `auto`, `gpu` (recommended on GPU machines), `cpu` |
| `--encoder` | render | `auto`, `ffmpeg`, `native` (AVFoundation on macOS, Media Foundation on Windows, GStreamer on Linux) |
| `--hardware` | render | `auto`, `software`, `videotoolbox` (macOS), `nvenc` (Linux: H.264, HEVC, AV1) (needs ffmpeg; VideoToolbox ignores `--crf`) |
| `--codec` | render | `h264`, `hevc`, `hevc-alpha`, `prores-proxy`, `prores-lt`, `prores-422`, `prores-hq` (`prores`), `prores4444`, `vp9`, `av1`, `webp`, `apng`, `gif` |
| `--crf` / `--preset` / `--tune` | render | Quality (`18` default), software speed (`ultrafast..veryslow`), tune (`film`, `animation`, `grain`, `stillimage`, `fastdecode`, `zerolatency`) |
| `--gop` / `--max-rate` | render | Keyframe interval; VBV max bitrate (`12M`, `8000k`) |
| `--pixel-format` | render | `yuv420p`, `yuv420p10`, `yuv422p10`, `yuv444p`. `yuv420p10` works with `h264`, `hevc`, `vp9` and `av1` and needs ffmpeg. Frames are painted in 8 bits, so a 10-bit file holds 8-bit pictures with less encoder banding; it is tagged BT.709, and there is no HDR output. A transparent VP9 render picks `yuva420p` by itself; the flag does not take it |
| `--audio-bitrate` / `--muted` | render | Audio bitrate (`192k` for AAC/Opus/MP3); `--muted` drops audio |
| `--subtitles LANG=FILE` | render | A switchable subtitle track from an SRT or VTT file, repeatable; see `reference/audio-captions.md` |
| `--loop-count` | render | `0..65535` plays for GIF/WebP/APNG (`0` = infinite loop) |
| `--segments` | render | `N` (`2..128`) or `auto` for parallel ffmpeg segment encoding (software, VideoToolbox, or NVENC); add `--cache [DIR]` to reuse segments whose inputs have not changed |
| `--draft` / `--size` / `--scale` | render, still, frames | `--draft` = half-size + fastest preset; `--size 720p\|1080p\|4k\|WxH` (conflicts with `--scale`) |
| `--every` / `--image-format` / `--frame-pattern` | frames | Every Nth frame; `png\|jpeg\|webp`; e.g. `shot-%04d.png` |
| `--crop` | still, strip | `x,y,w,h` in composition pixels |

- **Alpha video:** Set `background="transparent"` on `<Composition>` and render with `--codec prores4444 -o out.mov`, `--codec hevc-alpha -o out.mov`, or `-o out.webm` (VP9 is the `.webm` default).
- **Audio-only output:** Passing `-o mix.wav`, `.mp3`, or `.m4a` mixes audio only without painting frames (refuses video flags and `--muted`).
- **NV12 fast path:** Opaque 8-bit 4:2:0 renders stream BT.709 NV12 directly from painters to ffmpeg (`--frame-hashes` stays RGBA).

## 4. Bundled OFL Fonts & Remote Media

Five OFL families ship inside `nsh-render` and render identically offline on every machine (no `fonts/` setup required):

| Family | Bundled Weights | Primary Role |
|---|---|---|
| `Inter` | 400, 600, 700 | Default sans-serif / UI body |
| `JetBrains Mono` | 400, 700 | `fontFamily: "monospace"`, `<Code>`, telemetry HUD |
| `Newsreader` | 400, 400 italic, 600 | `fontFamily: "serif"`, editorial display (`editorial-folio`, `signal-magazine`, `atelier-bloom`) |
| `Oswald` | 700 | Condensed display (`broadside-poster`, `kinetic-broadcast`) |
| `Space Grotesk` | 500, 700 | Geometric display/body (`risograph-cobalt`, `neobrutal-zine`, `drafting-vellum`, `tactile-candy`) |

| Export (`tsx/fonts.ts`) | Signature | Notes |
|---|---|---|
| `loadFont` | `(family: string, options?: FontOptions) => string` | Registers family (`fonts/` -> system fonts -> Google Fonts with `--allow-network`) and returns its name. |
| `useFont` | `(family: string, options?: FontOptions) => () => string` | Reactive accessor form of `loadFont`. |
| `loadFontFile` | `(src: string) => () => string` | Registers a local, `asset:/`, or remote `.ttf`/`.otf` file and returns family name accessor. |
| `FontOptions` | `{ weights?: number[], italic?: boolean }` | Defaults: `weights: [400]`, `italic: false`. |

- **Emoji:** without a font of your own, emoji are the machine's and differ between computers. Run `supermotion fonts add "Noto Color Emoji"` once (about 25 MB, one weight, SIL OFL) and add `import "./fonts/NotoColorEmoji-400.ttf";`. Do not name it in `fontFamily`: it is used for every emoji, flag, skin tone and joined emoji in `<Text>`, animated text, captions and canvas text. `❤` and `☀` alone stay plain text; write `❤️` (with U+FE0F) for the emoji. SVG text and `svgTexture` draw single emoji only. `Text3D` and `useTextOutline` refuse it. On a system that cannot draw the font, macOS 26 among them, the machine's emoji are drawn instead and a warning says so.
- **CLI font & cache helpers:** `supermotion fonts list [dir]`, `supermotion fonts add <family> [--weights 400,700] [--italic] [--dir fonts]`, `supermotion cache info`, `supermotion cache clear` (downloaded media, the segments of `render --cache` and saved bakes).
- **`--allow-network`:** Required for `http(s)` `<Img>`, `<Video>`, `<Audio>`, `<AnimatedImage>`, `useAudioData`, and Google Fonts. Downloads once into `.supermotion/cache/media` (`SUPERMOTION_CACHE` overrides; 512 MB cap; blocks private IPs unless `--allow-private-network`).

## 5. Native Studio & Embedded Player

`supermotion preview ENTRY` opens the native studio: the composition plays live, and overlay layers are edited on top of it. It needs the `nsh` command. Saving a source file rebuilds the composition; on macOS the window then offers **Reload** (`Cmd+R`), which keeps the playhead.

- **Stage, selecting:** click selects a layer, `Shift` adds, a second click on the same spot takes the layer below, `Cmd/Ctrl`-click takes a layer inside a group, and a drag on the empty stage selects what it touches. Double click enters a group or edits a text, badge or caption cue in place; `Esc` steps back out.
- **Stage, transforming:** drag to move, eight handles resize (`Alt` from the centre, `Shift` keeps the ratio of shapes and frees that of images and video), the round handle rotates (`Shift` in steps), corner dots round a rectangle (`Alt`: only that corner), and the diamonds of an animated layer's path move its keyframes. Dragging snaps to the frame, thirds, guides, the grid, and the edges, gaps and sizes of other layers; hold `Cmd/Ctrl` or `Alt` to bypass, `Shift` to stay on one axis, `Esc` to cancel. The layer menu (right click) has crop, mask, flip, align and order.
- **Stage, view:** 5% to 1600% zoom by pinch, `Cmd/Ctrl`-wheel or keys; `Space`-drag or the middle button pans. Rulers with guides, grid, checkerboard, and safe areas for TV, TikTok, Reels and Shorts. Drop a media file to add it where it lands, or on the Replace mark of a picture to swap its file.
- **Live and exact:** the stage plays layers live, sound included, except pan, volume above 1, low-pass and high-pass, and audio speeds outside 0.5 to 2. The system's player decides how HDR video looks there. When it rests, the picture comes from the renderer (`Exact` in the corner), so judge colours, blending and masks on that. *Compare live and exact* splits the stage. A source error shows there with its file and line. While a file in the frame cannot be read the stage stays live and shows a placeholder in its place; an export stops and names the file.
- **Top bar:** the menu (`Cmd/Ctrl+K` searches every command), composition, Save and undo, tools (Slip drags the source under a clip), grid and safe areas, workspace (Edit, Animate, Captions, Colour), panels, Export. Panels resize, close and keep their sizes.
- **Media:** the project's files with thumbnails, length and use count; search, filter, sort, grid or list. Import with the button or drop files from the Finder; they are copied to `assets/`. Double-click adds at the playhead; a drag, or a file dropped on the stage or the timeline, lands where it is let go. Footage fills the frame, a picture keeps its own size unless it is larger than the frame. Right-click to replace, reveal or see where a file is used. A missing file is listed with **Relink**.
- **Text, Shapes, Elements, Effects, Captions, Layers:** click a tile to add it at the playhead or apply it to the selection; drag it to place it. A new layer is selected and shows at once: titles and badges carry no transition, and after a tile that animates in the playhead moves to where the layer has arrived. **Layers** lists every layer to pick, hide, lock or search.
- **History, Markers, Problems:** jump to any earlier state, write notes on markers, and list what `supermotion check` finds with the overlay included. A problem selects its layer or opens its source line.
- **Timeline tracks:** a row per overlay layer, then one per `<Sequence name>` and one for the composition. Groups fold. A row's header has its name (double-click renames), eye and lock, and mute and solo where there is sound; drag a header to reorder it or to move it into or out of a group. Solo is kept for the session: playback follows it, a render does not. The gear sets the row height, the time format and how the view follows the playhead.
- **Timeline clips:** drag to move, across rows too, and drag an edge to trim. `Shift`-click selects a range, `Cmd/Ctrl`-click adds one, and a drag from empty space selects what it touches. `Alt`-drag copies a clip; `Alt` on an edge rolls the cut to its neighbour, `Cmd/Ctrl` on an edge ripples what follows, and `Cmd/Ctrl+Alt`-drag slips the source under the clip. Holding `Shift` in a drag turns snapping off, and `Esc` takes the drag back. A selected clip shows handles for fades, volume and transitions. Right-click a clip, a keyframe, the ruler, a marker or empty space for its menu.
- **Keyframes and curves:** the arrow beside a layer opens a lane per animated property. Keyframes select, drag, copy with `Alt` and stretch by the ends of the bar above a selection. The graph button shows the curves of the selection: drag a handle to write a `cubic-bezier` easing, or switch to Speed.
- **Ruler:** drag to scrub, drag the in and out brackets or the range between them, and drag markers. `Cmd/Ctrl`-wheel zooms around the pointer, `Shift`-wheel scrolls sideways, and the ends of the bar under the tracks zoom.
- **Style tab:** with nothing selected it shows the composition, and a control for each of its props. Size, frame rate, duration and background are set in the `<Composition>` tag; "Copy a size" copies the attributes to paste there. With layers selected it shows their properties; several layers show "Mixed" or a dash where they differ, and one entry changes them all (`+=10` adds to each). The search field filters properties, the dot beside a row resets it, and the diamond adds a keyframe. Numbers take arithmetic, times take frames, `1.5s` or `00:01.15`.
- **Media and captions:** replace a file, trim, change speed, play a video in reverse (it is then silent), choose how HDR is shown, set volume in dB, fades, a low-pass and a high-pass, or normalize the peak to -1 dB. "Picture" and "Picture zoom" place the picture in its box; put keyframes on them for a pan and zoom across a still. The stage's crop mode writes those and the box; for a stretched, masked or moving picture it writes a mask. The caption editor adds, splits, merges, deletes and times cues, and imports the project's SRT and VTT files.
- **Look of a layer:** "Each corner" gives a rectangle, badge, image or video four radii. A layer takes up to 8 shadows, the first on top; those of the same four kinds can fall inside. The arrow beside a filter applies it before the one above. "Anchor" is the point the layer turns and scales about and is saved with it; "Measure from" only sets which point X and Y name.
- **Motion tab:** in and out transitions with a delay, text presets with a preview button and a curve editor, loops written as keyframes, stagger over several layers, and the exact time and value of each keyframe. Copy and paste a whole animation or selected keyframes.
- **Style presets:** save the look of a layer under a name and apply it to others. They are kept in `supermotion.styles.json` beside the entry, which a render never reads.
- **Files:** Save writes `<entry>.studio.json`. `supermotion render|still|frames ENTRY --studio <entry>.studio.json` paints those layers. Copy TSX puts them on the clipboard as a TSX module. The file is `"format": 1` until a layer needs format 2: groups (`parent`), video, audio and caption layers, `filters`, `filterOrder`, `mask`, `scaleX`/`scaleY`, `anchor`, `corners`, `shadows`, `framing`, a transition `delay`, `lowpass`/`highpass`, `reverse`, `toneMapping`, outlined or animated text, keyframes on size, style, colour and framing, `cubic-bezier(...)`, `hold`, `bounceOut` and `elasticOut` easings, guides, marker colours and composition `props`. A format 1 file that holds one of those is refused with its path.
- **Export** (`Cmd/Ctrl+E`): H.264, HEVC, ProRes, WebM, GIF, PNG frames, one picture or sound only, with size, frame rate, range (all, in to out, this frame), quality, encoder and sound. It runs `supermotion render` on a copy of the document, unsaved edits included, so editing goes on. Exports queue, and a failed one shows its log.
- **Safety:** unsaved edits are copied to `.supermotion/recovery/` and offered after a crash. Every save is kept in `.supermotion/versions/` (File > Versions and copies). A sidecar changed by another program asks: keep, reload or compare. Closing with unsaved edits or a running export asks first.
- **Without ffmpeg** the window says what still works and how to install it. Help > Check this computer shows what `supermotion doctor` finds.
- **Capabilities:** `preview` adds what the window needs to the app's `nsh.json`: files in the project, running `supermotion`, clipboard, sound, the application menu, the file picker, notifications, and links to VS Code, Cursor and Zed.

- **`--studio FILE`** also works on `strip`, `check`, `inspect`, `timeline`, `bench`, `batch`, `audio analyze` and `audio at`, and the MCP tools `still`, `render`, `strip`, `check`, `timeline`, `inspect`, `audio_analyze` and `audio_at` take a `studio` path inside the working folder. The layers' pictures, videos and sound are then part of what is painted, checked and measured. The document's `props` go over `defaultProps`, and `--props` over both. The file is not read unless you pass it.

| Keys | Action |
|---|---|
| `V` `T` `R` `B` `H` `C` `Y` | Select, Text, Shape, Badge, Hand, Razor, Slip tool |
| `Space` | Play or pause |
| `←` `→` | Step 1 frame (`Shift`: 10); with a selection, after a click on the stage, nudge it 1 px (`Shift`: 10) |
| `↑` `↓` | Previous and next edit; with a selection, after a click on the stage, nudge it 1 px (`Shift`: 10) |
| `Home` `End` | First and last frame |
| `I` `O` `L` | In point, out point, loop |
| `M` | Add or remove a marker at the playhead (`Alt`-click a marker deletes it) |
| `Cmd/Ctrl+Z`, `Cmd/Ctrl+Shift+Z` or `Cmd/Ctrl+Y` | Undo, redo |
| `Cmd/Ctrl+C` `X` `V` `D` `A` | Copy, cut, paste, duplicate, select every layer |
| `Cmd/Ctrl+B`, `Cmd/Ctrl+Shift+B` | Split the selection, or every clip, at the playhead |
| `Q` `W` | Trim the start or the end to the playhead |
| `,` `.` | Move clips a frame earlier or later |
| `Cmd/Ctrl+G`, `Cmd/Ctrl+Shift+G` | Group, ungroup |
| `U` `J` `K` `Shift+G` | Keyframe lanes, previous and next keyframe, graph editor |
| `Backspace` or `Delete` | Delete the selection (`Shift`: and close the gap) |
| `[` `]` | Send backward, bring forward |
| `Cmd/Ctrl+S`, `Cmd/Ctrl+Shift+S` | Save the sidecar, versions and copies |
| `Cmd/Ctrl+E`, `Cmd/Ctrl+Shift+E`, `Cmd/Ctrl+I` | Export, export this frame, import media |
| `Cmd/Ctrl+K`, `Cmd/Ctrl+,`, `F1` | Search commands, preferences, help |
| `Cmd/Ctrl+Alt+[` `]` | Left panel, right panel |
| `Esc` | Deselect and pick the Select tool |
| `F`, `Cmd/Ctrl+0`, `Cmd/Ctrl+1` | Fit, 100%, 50% zoom |
| `1` `2` `3` `4` `5` | Style, Motion, Markers, History, Problems |
| `G` `S` `?` | Grid, safe areas, shortcut list |
| `Shift+C` `Shift+R` `Shift+H` `Shift+V` | Crop, rulers, flip across, flip upside down |

While a text field has the focus, `Cmd/Ctrl+A`, `C`, `X` and `V` edit its text; `Esc` leaves it.

The shortcut list is searchable and rebinds keys; a key that is taken says by what.

- **`supermotion preview --exact ENTRY`** is the old web studio. It is legacy, deprecated and no longer maintained. It still serves exact renderer frames in a browser; `?` there lists its keys. With `--host 0.0.0.0`, anyone on the LAN can trigger renders and save props.
- **Embedded player (`supermotion/player`):** `<Player component width height fps durationInFrames controller? inputProps? inFrame? outFrame? loop? clickToPlay? spaceKey? onFrame? onEnded? />`, `<Thumbnail frame ... />`, and `createPlayerController()`.

## 6. Templates (`supermotion init`)

`supermotion init [dir] --template NAME --format 16:9|9:16|1:1 --style STYLE` scaffolds one of 23 responsive compositions wrapped in `<ThemeProvider theme={STYLE}>` (`supermotion init --list` prints lengths and descriptions). It also writes `tsconfig.json` and `.supermotion/types/`, so `tsc -p .` or an editor flags wrong props; `supermotion init [dir] --types` rewrites only those types, and keeps a `tsconfig.json` you already have, telling you if it does not extend `./.supermotion/tsconfig.json`:

| Template | Default Style | Schema Props |
|---|---|---|
| `bar-race` | `risograph-cobalt` | `top` (`2..5`) |
| `blank` | `swiss-precision` | — |
| `captions` | `signal-magazine` | — |
| `changelog` | `drafting-vellum` | `version`, `date`, `changes` (`<= 5`) |
| `chart` | `swiss-precision` | — |
| `code` | `drafting-vellum` | `title` |
| `countdown` | `kinetic-broadcast` | `event`, `when`, `seconds` (`1..5`) |
| `event` | `broadside-poster` | `name`, `date`, `place`, `link` |
| `explainer` | `atelier-bloom` | — |
| `listicle` | `risograph-cobalt` | `title`, `items` (`1..5`) |
| `listing` | `editorial-folio` | `status`, `title`, `address`, `price`, `beds`, `baths`, `area`, `photos` (`<= 4`), `agent`, `contact` |
| `lyrics` | `neobrutal-zine` | `credit` |
| `news` | `kinetic-broadcast` | `channel`, `clock` |
| `pitch` | `swiss-precision` | `company`, `tagline`, `raise` |
| `podcast` | `atelier-bloom` | `show`, `episode`, `host`, `src` |
| `product` | `signal-magazine` | — |
| `promo` | `neobrutal-zine` | `store`, `headline`, `discount`, `product`, `was`, `price`, `photo`, `until`, `link` |
| `quiz` | `tactile-candy` | `question`, `options` (`2..4`), `answer`, `explanation` |
| `quote` | `editorial-folio` | `quote`, `author`, `role` |
| `showreel` | `neobrutal-zine` | `signature` |
| `slideshow` | `atelier-bloom` | `title`, `subtitle`, `photos` (`<= 6`), `captions` (`<= 6`), `ending` |
| `social` | `tactile-candy` | — |
| `stats` | `signal-magazine` | `year`, `frames`, `videos`, `templates` |

### Ads and photos, one video per row

`promo`, `listing` and `slideshow` draw sample pictures until a row names its own photos. `slideshow` writes its sample captions only over its sample pictures.

```sh
supermotion init ads --template promo
printf '%s\n' '{"id":"bag","headline":"Bag week","price":"$40"}' '{"id":"lamp","headline":"Lamp week","price":"$25"}' > ads/rows.jsonl
supermotion batch ads/video.tsx --data ads/rows.jsonl --out 'out/{id}.mp4'
```

### Changelog from git tags

Run in the repository whose tags are the releases. The last five tags become the five rows, newest first; the newest one gives the version and date. It needs `git` and `jq`, and at least one tag.

```sh
git for-each-ref refs/tags --sort=-creatordate --count=5 \
  --format='%(refname:short)%09%(creatordate:short)%09%(subject)' |
  jq -Rn '[inputs | split("\t")]
    | {version: (.[0][0] | ltrimstr("v")), date: .[0][1], changes: map("\(.[0]): \(.[2])"[0:60])}' > props.json
supermotion render video/video.tsx --props @props.json -o changelog.mp4
```

`video` is a project from `supermotion init video --template changelog`. A change is cut to 60 characters and a version may have at most 16. Each row is badged with its tag.
