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
`width height scaleX scaleY blur radius strokeWidth fontSize letterSpacing volume brightness contrast saturate hue`.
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
| `text.stroke`, `text.strokeWidth` | text, badge, caption | outline drawn under the fill; width 0..100. |
| `text.verticalAlign` | text, caption | `top` (default), `middle`, `bottom` in the box. |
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
`loop` (default false), `volume` (0..4, default 1), `muted`, `fadeIn`, `fadeOut` (frames, default 0), `pan` (-1..1).
Source paths follow the rules of image layers: project-relative, no `..`, no links out of the project.
Video: `mp4 mov m4v webm mkv`. Audio: `wav mp3 m4a aac flac ogg opus`. Images gain nothing.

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
