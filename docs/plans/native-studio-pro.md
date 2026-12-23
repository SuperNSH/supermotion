# Native studio: document format 2 and work split

The native studio edits `<entry>.studio.json`. Two programs read that file: the window (`tsx/native-studio-*`) and the
renderer (`crates/supermotion/src/studio_edits*`). This page is the contract between them. A field that is not here is
refused by both.

## Rules

- A file with only format 1 fields is written as format 1, byte for byte as before. Any field or value below makes it
  `"format": 2`. Both readers take 1 and 2, and refuse format 2 fields in a format 1 file.
- Defaults are not written. Unknown keys are refused with the path of the key.
- Both sides use the same limits, the same defaults and the same arithmetic. A fixture under
  `crates/supermotion/tests/fixtures/studio/` proves each feature: the window's evaluation, the renderer's and the copied
  TSX agree.
- Frames in a layer are local to the layer. Media times are seconds in the source file.

## Easing

A string, everywhere an easing is taken: `linear`, `easeIn`, `easeOut`, `easeInOut`, `spring` (format 1), and
`hold` (keeps the first value until the next keyframe), `bounceOut`, `elasticOut`, or `cubic-bezier(x1, y1, x2, y2)`
with x in 0..1 and y in -5..5, written with at most 4 decimals and one space after each comma. The curve is solved in f64
with 8 Newton steps, then 32 bisection steps if the error is above 1e-7.

## Keyframes

`keyframes` takes these number properties beside `x y scale rotation opacity`:
`width height scaleX scaleY blur radius strokeWidth fontSize letterSpacing volume brightness contrast saturate hue`, and
`radiusTopLeft radiusTopRight radiusBottomRight radiusBottomLeft framingX framingY framingZoom`.
`colorKeyframes` takes `fill`, `stroke` and `color`: `[{ frame, value: "#rrggbb[aa]", easing }]`, mixed in premultiplied
sRGB. A property's range is the range of its field. At most 512 keyframes per property.

## Layer fields

| field | on | value |
|---|---|---|
| `parent` | all | id of a `group` layer. A group's descendants come directly before it in `layers`; nesting is at most 8 deep. |
| `label` | all | timeline colour: `red orange yellow green teal blue violet pink`. |
| `scaleX`, `scaleY` | visual | multiply `scale`; -100..100, not 0. Negative flips. Default 1. |
| `filters` | visual | `{ brightness, contrast, saturate: 0..4 (1), hue: -360..360 (0), grayscale, sepia, invert: 0..1 (0) }`, applied in that order. |
| `mask` | visual | `{ shape: "rect" \| "ellipse", x, y, width, height: fractions of the box (-4..4, size above 0), radius: px, feather: 0..400 px, invert }`. |
| `anchor` | visual | `{ x, y }`: the point of the box that rotation and scale turn about, as fractions of the box; -10..10, default 0.5. |
| `corners` | rect, badge, image, video | `{ topLeft?, topRight?, bottomRight?, bottomLeft? }`: 0..400 px. A corner that is not named has `radius`. |
| `shadows` | visual | 1 to 8 of `{ color, x, y, blur, inset? }`, the first on top. `inset` (default false) only on rect, badge, image and video. |
| `filterOrder` | visual | the names of `filters` in the order they are applied. Names left out follow in the order above. |
| `framing` | image, video | `{ x, y: 0..1 (0.5), zoom: 0.1..20 (1) }`: where the picture lies in its box and how much larger than `fit` makes it. |
| `textStroke`, `textStrokeWidth` | text, badge, caption | outline drawn under the fill; width 0..100. |
| `verticalAlign` | text, caption | `top`, `middle` or `bottom` in the box. |
| `textAnimation` | text | `{ in?: A, out?: A }`, A = `{ kind: "typewriter" \| "fade" \| "rise" \| "drop" \| "pop" \| "blur", unit: "character" \| "word" \| "line", duration: 1..240, stagger: 0..60, easing }`. |

New kinds:

- `video`: `src`, `fit`, `box.radius`, `box.stroke`, plus the media fields.
- `audio`: no box, only `src` and the media fields. It paints nothing.
- `group`: `x y width height` is the box; children are placed relative to its top left corner. Transform, opacity,
  blend, blur, filters, mask, shadow and transitions apply to the children as one picture. A child is shown only while its
  group is; a child's `from` is local to the group.
- `caption`: `cues: [{ from, to, text, words?: [{ from, to, text }] }]` (local frames, sorted, not overlapping, at most
  4096), `captionStyle: "plain" | "karaoke" | "word" | "pop"`, `activeColor`. Text style as a text layer.

Media fields on `video` and `audio`: `trim` (seconds into the source, default 0), `rate` (0.0625..16, default 1),
`loop` (default false), `volume` (0..4, default 1), `muted`, `fadeIn`, `fadeOut` (frames, default 0), `pan` (-1..1),
`lowpass` and `highpass` (cutoffs in Hz, 20..20000, absent for none). On `video` only: `reverse` (default false) and
`toneMapping` (`auto` or `none`, default `auto`: whether an HDR file is mapped to SDR).
Source paths follow the rules of image layers: project-relative, no `..`, no links out of the project.
Video: `mp4 mov m4v webm mkv`. Audio: `wav mp3 m4a aac flac ogg opus`. Images gain nothing.

## Details both sides follow

Shape: the fields are flat keys of the layer, as in format 1. The text outline is `textStroke` and `textStrokeWidth` on
text, badge and caption layers (a badge's `stroke` stays its box). Keyframes on `strokeWidth` and `stroke` move the box
border where there is a box, else the outline. `colorKeyframes.fill` replaces a gradient with the solid colour. A format 2
field on a kind that does not take it is refused; format 1 fields stay ignored on the wrong kind.

Vertical align: format 1 centres a text in its box, so an absent `verticalAlign` is `middle` on a text layer and `top` on a
caption. The default of the kind is not written.

Defaults of the new kinds: video 640x360, fit `fill`, radius 0; group 320x240; caption 960x160, 48 px, weight 700, centred,
`#ffffff`, `activeColor` `#ffd54a`, `captionStyle` `plain`. Names: Video, Audio, Group, Caption.

Easing at p: `hold` is 0 below 1 and 1 at 1. `bounceOut` is the usual 7.5625 / 2.75 curve. `elasticOut` is 0 at 0, 1 at 1,
else `2^(-10p) * sin((10p - 0.75) * 2pi/3) + 1`. Colours: channels times alpha, mixed and divided in f64, rounded half up to
8 bits; the eased p is not clamped, the channels are.

A transition (`{ kind, duration, easing }`) also takes `delay`, 0..240 frames, default 0, which makes the file format 2. With
D the layer's duration, `d = min(delay, D - 1)` and `w = min(duration, D - d)`: the way in runs from frame d to d + w, the way
out from D - d - w to D - d. Before the way in and after the way out p is exactly 0, so the layer is not drawn. The sound of
a layer does not follow its transitions.

Corners: with no `corners` and no corner keyframes the radius is min(radius, width/2, height/2). Otherwise all four corners
are multiplied by the largest factor up to 1 that lets each side hold its two corners, as CSS does. A picture inside a border
has each corner less the border's width, fitted to its own box in the same way. A keyframed corner has its own value whether
or not `corners` names it.

Shadows: a layer has `shadow` or `shadows`, not both. A list of one shadow that is not inset is written as `shadow`. A box
casts each shadow itself. On text, captions, groups and shapes other than a rect, two or more shadows are a chain of
drop-shadow filters in list order, before the layer's own filters, so a later shadow is also cast by the ones before it. An
inset shadow lies over the fill, under the border, from the edge of the box; on an image or video it lies over the picture,
from the inner edge of the border. A shape that stops being a rect loses its inset shadows and its corners.

Framing: `fit` gives the picture a size; its free space, box less picture, is split `x` to the left and `y` above. The result
is scaled by `zoom` about the point (x, y) of the box and cut to the box. A zoom of 1 at the centre is the plain case. For
`fit: "none"` one source pixel is one composition pixel before the zoom.

Reverse: the layer plays the same part of the file backwards and is silent, as the kit's `<Video reverse>` is. With
E = trim + D*rate/fps, or the end of the file with `loop`, the time is max(trim, E - offset - 0.0005), where offset is
local*rate/fps, wrapped over trim..end with `loop`. Sound does not play backwards: the mixer reads a file forwards as it
goes, and a reversed passage would have to be held whole in memory, 23 MB for each minute of 48 kHz stereo.

Transform: rotate(rotation) then scale(scale*scaleX, scale*scaleY) about the `anchor`, by default the box centre. Slides use the composition's size,
inside a group too. Inside a layer the order is filters, blur, mask, transition clip, opacity and blend. Mask blur sigma is
feather / 2. `textStrokeWidth` is what shows outside the letters (the line is twice as wide), with round joins.

Text animation: characters are graphemes without white space (Arabic and Indic text goes by word), words are runs without
white space, lines are the laid out lines; n units, unit i. In: `q = clamp((local - i*stagger) / duration)`. Out:
`q = clamp((local - (layerDuration - duration - (n-1-i)*stagger)) / duration)` and `p = 1 - ease(q)`. typewriter: shown from
local >= i*stagger, on the way out hidden from its start. fade: opacity p. rise and drop: opacity p, offset
+/-(1-p)*0.5*fontSize. pop: the scalePop curve about the unit's centre, opacity 2.5p. blur: sigma (1-p)*fontSize/4, opacity
1.5p. Opacity is clamped; in and out multiply. The easing defaults to `easeOut`.

Captions: a cue shows for from <= local < to. `words` must be found in `text` in order, sorted and inside the cue. Without
`words` the cue is split at white space and its time shared by each word's character count. karaoke: a word is `activeColor`
from its start on. word: only while spoken. pop: as word, and scaled by 1 + 0.15*sin(pi*q) about its centre.

Sound: gain = volume(local) * fadeIn (0.5-0.5cos(pi*local/fadeIn) while local < fadeIn) * fadeOut (the same with
r = duration-1-local while r < fadeOut), cut to every parent group's window. A hidden layer or group is silent. Video time is
trim + local*rate/fps; with `loop` it wraps over trim..end; past the end the last frame holds.

A keyframed value that an easing carries outside its field's range is held to the range. Word times shared out without `words`
are fractional frames, not rounded.

`tests/fixtures/studio/eval-format2.json` holds layers, frames and the numbers both sides must give.

## Composition fields

Beside `layers` and `markers`: `guides: { x: number[], y: number[] }` (composition px, at most 64 each), a marker's
`color` (a label colour), and `props`, a JSON object merged over the composition's `defaultProps` by the window and by
`render --studio`; `--props` wins over it.

## Host process

`supermotion studio-host` (hidden) is one long-lived child per window that speaks JSON lines on stdin and stdout, as
`preview-3d` does: `{ id, method, params }` in, `{ id, result }`, `{ id, error: { code, message } }` or
`{ id, progress }` out. `{ method: "cancel", params: { id } }` stops a request. Files it makes go to
`.supermotion/studio/` under a size limit. Paths are confined to the project.

| method | params | result |
|---|---|---|
| `hello` | | `{ version, ffmpeg: boolean, root }` (`root` is the project's absolute path) |
| `listMedia` | | `{ files: [{ path, kind: "image" \| "video" \| "audio" \| "captions" \| "font", bytes, modified }] }` |
| `probe` | `{ path }` | `{ kind, width?, height?, seconds?, fps?, hasAudio?, hasAlpha? }` |
| `thumbnail` | `{ path, size }` | `{ image }` |
| `filmstrip` | `{ path, from, to, count, height }` | `{ image, columns, width, height }` |
| `waveform` | `{ path, from, to, buckets }` | `{ peaks: number[] }` (0..1) |
| `importFile` | `{ name, source }` (an absolute path the user picked) | `{ path }` in `assets/`, a free name |
| `importParts` | `{ name, parts }`, files the window wrote to `.supermotion/studio/requests/` in order | `{ path }`, as `importFile` |
| `frame` | `{ composition, frame, scale, document, props }` | `{ image, width, height }`: the renderer's own pixels, the unsaved document included |
| `check` | `{ composition, document, props, every? }` | `{ findings: [{ code, severity, message, frame, end?, node?, box?, fix? }] }` |
| `captions` | `{ path, fps }` | `{ cues }` from SRT, VTT, Whisper or ElevenLabs JSON |

`image` is a project-relative file path. Export runs `supermotion render --json --stop-with-stdin` itself with a stdin pipe,
whose progress lines drive the bar; closing the pipe or `kill()` cancels it.

- **Large params.** `{ id, method, paramsFile }` names a JSON file directly in `.supermotion/studio/requests/`, up to
  16 MiB, which the host deletes after reading. A line on stdin holds up to 4 MiB, and NSH queues at most 1 MiB for it.
- **Progress** is `{ id, progress: { done, total } }`.
- **Events** have no id: `{ event: "sources", version, error?, restart? }` after a source change, `{ event: "media" }` when
  project files changed, and `{ event: "evicted", files }` when cached images were removed.
- **Errors** in the project's source also carry `file`, `line` and `column`. The codes are `ERR_HOST_` and one of
  `BAD_REQUEST`, `UNKNOWN_METHOD`, `CANCELLED`, `SUPERSEDED`, `BUSY`, `OUTSIDE_PROJECT`, `NOT_FOUND`, `NO_FFMPEG`,
  `UNSUPPORTED`, `NO_SOUND`, `FRAME_RANGE`, `BAD_DOCUMENT`, `BAD_CAPTIONS`, `IO` or `FAILED`. The client adds
  `UNAVAILABLE` and `CRASHED`.
- **Filmstrips.** `width` and `height` are one tile's, and tiles wrap after `columns`. Tile `i` shows the time
  `from + (i + 0.5) * (to - from) / count`.
- **No document** (`null` or absent) means no overlay, not the saved sidecar.
- **`importFile`** returns the path of a file that is already in the project and copies nothing.

## Modules

`native-studio-state.ts` is split by job. Everything it exports today stays importable from it.

| module | job |
|---|---|
| `native-studio-model.ts` | types, limits, defaults, colour and easing parsing |
| `native-studio-eval.ts` | a layer at a frame: keyframes, transitions, groups, captions, text animation |
| `native-studio-reducer.ts` | actions and undo |
| `native-studio-sidecar.ts` | read, check and write the file |
| `native-studio-export.ts` | Copy TSX |
| `native-studio-host.ts` | client of `studio-host` |
| `native-studio-timeline*.ts(x)` | the dock: tracks, clips, ruler, drags, menus and commands |
| `native-studio-graph*.ts(x)` | the dock's curve view |
| `native-studio.tsx`, `-top-bar.tsx` | the window: bars, panels, dialogs and what each is given |
| `native-studio-app.ts` | one window's state: media, exports, safety, dialogs |
| `native-studio-app-commands.ts`, `-bindings.ts`, `-shortcuts.tsx` | the command list, the commands of the stage and the dock in it, menus, keys and rebinding |
| `native-studio-media.ts`, `-media-add.ts`, `-media-bin.tsx` | project files, import, adding a file as a layer, use counts, missing files |
| `native-studio-library.ts`, `-library-panels.tsx`, `-drop.tsx` | text, shapes, elements, effects, transitions; what a drop does |
| `native-studio-render-queue.ts`, `-export-dialog.tsx` | export settings, `render` arguments, the queue |
| `native-studio-safety.ts`, `-files.ts` | recovery, versions, changes on disk, atomic writes |
| `native-studio-prefs.ts`, `-stage-prefs.ts`, `-timeline-prefs.ts` | stored preferences, layout, stage and dock settings |
| `native-studio-side-panels.tsx`, `-dialogs.tsx`, `-notices.tsx` | history, markers, problems; preferences, help, versions; error notices |
| `native-studio-inspector*.ts(x)` | the sidebar: properties, motion, captions, style presets and commands |
