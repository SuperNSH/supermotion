# Core API, Animation, Transitions, Morph & Data

Core composition primitives, timing, pure-frame animation, generator timelines, transitions, camera rigs, state morphs, schema validation, batch rendering, MCP server, and Remotion migration. Every helper is a pure function of the frame number.

## API

Direct exports of `tsx/index.tsx` (re-exported from `supermotion`):

| Export | Signature | Notes |
|---|---|---|
| `Composition` | `<Composition id width height fps durationInFrames component defaultProps? seed? background? motionBlur? audio? schema? calculateMetadata? />` | Registers a composition. `background` default `"#000000"`, `"transparent"` for alpha. `motionBlur`: `{ samples, shutterAngle? }`. `audio`: `{ loudness? }` (-70..-5 LUFS). |
| `Still` | `<Still id width height component defaultProps? seed? background? schema? />` | Single-frame composition (`fps={30} durationInFrames={1}`). |
| `Sequence` | `<Sequence from? durationInFrames? trimBefore? playbackRate? premountFor? postmountFor? layout? name? />` | Rebases `useCurrentFrame()` to `trimBefore + (parent - from) * playbackRate`. Function child `(frame) => JSX` reads local frame. `layout="none"` drops the full-size wrapper. |
| `Loop` | `<Loop durationInFrames times? layout? />` | Wraps local frame modulo `durationInFrames`, `times` passes (default `Infinity`). |
| `SeamlessLoop` | `<SeamlessLoop durationInFrames blendFrames />` | Loops a background with no jump: over the last `blendFrames` of each pass a second copy, running the frames before 0, fades in on top. |
| `Freeze` | `<Freeze frame />` | Holds local frame at `frame` for its subtree (video sound keeps clip timing). |
| `series` | `(items: SeriesItem[]) => JSX.Element[]` | Inline sequential `<Sequence>` helper (`{ durationInFrames, offset?, layout?, component }`). |
| `AbsoluteFill` | `<AbsoluteFill style? />` | Full-bleed `position: "absolute"` container (`left: 0, top: 0, right: 0, bottom: 0`). |
| `useCurrentFrame` | `() => () => number` | Returns a frame accessor. Read `frame()` inside JSX or inside functions JSX reads. |
| `useBake` | `(name) => BakeHandle` | Reads a bake the composition declares (see "Bakes"). |
| `useAnimatedFrame` | `() => AnimatedNode` | Native animated frame node inside `<Composition>`. |
| `useVideoConfig` | `() => VideoConfig` | `{ width, height, fps, durationInFrames }`. |
| `delayRender` | `(label?: string) => number` | Holds the current frame until `continueRender(handle)` (default `--timeout 30` s). |
| `continueRender` | `(handle: number) => void` | Releases a `delayRender` handle. |
| `cancelRender` | `(message: string) => void` | Aborts the render with an error message. |
| `kitCall` | `<T>(name: string, payload?: object) => Promise<T>` | Low-level host kit RPC call. |
| `useKit` | `<T>(name: string, payload?: object) => () => T \| null` | Reactive host kit query; resolves before the frame paints. |
| `readGzipText` | `(assetPath: string) => Promise<string>` | Decompresses a gzipped UTF-8 asset (e.g. `.paths.gz`, confined to asset root, capped at 32 MB inflated, cached in `KitAnswers`). |
| `useKitLive` | `<T>(name: string, args: () => object, fallback: T) => () => T` | Like `useKit`, but asks again when `args()` changes; the answer is there before that frame paints. |
| `useTextOutline` | `({ text, fontFamily?, fontWeight?, fontSize }) => () => { d, advance, glyphs }` | Glyph outlines of one line as `PathData` (y down, baseline at 0); draw `d` with `Path`. Kerned and shaped like `Text`; `glyphs` holds the shaped glyphs from left to right, so a ligature is one. Bundled or registered fonts only, up to 2,000 characters. |
| `usePathOffset` | `(d, amount, { join? }) => () => PathData` | Grows a closed shape by `amount` px (negative shrinks); holes move the other way, open lines become outlines. `d` and `amount` may be functions. `join` is `miter` (default), `round` or `bevel`. |
| `useRoundedPath` | `(d, radius) => () => PathData` | Rounds the corners between straight segments. |
| `usePathBoolean` | `(a, b, "union" \| "difference" \| "intersect" \| "exclude") => () => PathData` | Combines two shapes; draw the result with `Path`. Path tools take at most 20,000 curves a call. |
| `useGzipText` | `(assetPath: string) => () => string \| null` | Reactive accessor wrapper around `readGzipText`; settles before frame 0. |
| `useTextFile` | `(src: string) => () => string \| null` | Reads a UTF-8 text file, plain or gzipped, before frame 0. Same folder confinement as `readGzipText`, capped at 32 MB. |
| `useCsv` | `(src: string) => () => Record<string, string \| number \| boolean>[] \| null` | Reads a CSV file with the same rules as `batch`; see `reference/charts-geo.md`. |
| `Audio` | `<Audio src from? trimStart? trimEnd? loop? ...SoundProps />` | Places an audio clip; see `reference/audio-captions.md`. |
| `Img` | `<Img src style? />` | Renders an imported image (PNG, JPEG, WebP, SVG, `.svgz`) or `--allow-network` URL; see `reference/media-fx.md`. |
| `Video` | `<Video src trimStart? trimEnd? playbackRate? muted? loop? reverse? freezeAt? toneMapping? ...SoundProps />` | Decodes a video clip frame by frame; see `reference/media-fx.md`. |
| `AnimatedImage` | `<AnimatedImage src trimStart? trimEnd? playbackRate? loop? reverse? freezeAt? />` | Plays animated `.gif`, `.webp`, or `.apng`; see `reference/media-fx.md`. |
| `useMediaInfo` | `(src: string) => () => MediaInfo \| null` | Probes duration, dimensions, fps, and stream flags; see `reference/media-fx.md`. |
| `useTrackedPoint` | `(track: TrackFile, options: TrackedPointOptions) => () => TrackedPoint` | Where a point followed by `prep track` is at this frame, inside the video box; see `reference/media-fx.md`. |
| `interpolate` | `(input, inputRange, outputRange, options?) => number` | Maps `input` across ranges (`easing`, `extrapolateLeft`/`Right`: `"extend" \| "clamp" \| "identity" \| "wrap"`). |
| `interpolateColors` | `(input, inputRange, colors, options?) => string` | Color interpolation; `options.space`: `"rgb"` (default), `"oklab"`, `"oklch"`, `"hsl"`. |
| `spring` | `({ frame, fps, config?, from?, to?, durationInFrames?, delay?, velocity? }) => number` | Damped spring (`config`: `{ damping?, stiffness?, mass?, overshootClamping? }`). |
| `springPresets` | `{ gentle, snappy, bouncy, stiff, wobbly }` | Standard spring configs (120/20, 300/30, 200/10, 400/36, 180/12). |
| `measureSpring` | `({ fps, config?, threshold?, velocity? }) => number` | Frames until spring stays within `threshold` (excludes `delay`). |
| `Easing` | `{ linear, ease, quad, cubic, poly, sin, circle, exp, elastic, back, bounce, bezier, in, out, inOut, ... }` | Easing curves and combinators (includes `Ease` curves). |
| `stagger` | `(index: number, each: number) => number` | Returns `index * each` frame offset. |
| `random` | `(seed: string \| number) => number` | Deterministic number in `[0, 1)` from `seed`. |
| `noise` | `(x: number, seed: number = 0) => number` | Smooth 1-D value noise in `-1..1`; different seeds are different curves. |
| `transitionSeries` | `(items: TransitionItem[]) => JSX.Element[]` | Lays out scenes joined by overlapping transitions; call inline in JSX. |
| `glTransition` | `(name, params?) => TransitionShader` | A ready-made shader transition for `transition.type`; names below, params in `reference/media-fx.md`. |
| `transitionSeriesDuration` | `(items: TransitionItem[], fps?: number) => number` | Total frame count of a `transitionSeries` (pass `fps` when using `springTiming`). |
| `linearTiming` | `({ durationInFrames, easing? }) => LinearTiming` | Fixed-length transition timing. |
| `springTiming` | `({ config? }) => SpringTiming` | Spring-settled transition timing (threshold 0.001 at composition `fps`). |
| `useTransitionProgress` | `() => () => number` | Eased transition progress of the enclosing series item (`1` between transitions). |
| `Captions` | `<Captions words mode? preset? stylePreset? placement? safeArea? maxLines? ... />` | Word-timed captions; see `reference/audio-captions.md`. |
| `captionPages` | `(words, options?) => CaptionPage[]` | Groups words into pages; see `reference/audio-captions.md`. |
| `parseSrt` | `(text: string) => CaptionWord[]` | Parses SRT subtitles; see `reference/audio-captions.md`. |
| `parseVtt` | `(text: string) => CaptionWord[]` | Parses WebVTT subtitles; see `reference/audio-captions.md`. |
| `chunkCaptions` | `(words, options?) => CaptionCue[]` | Groups words into cues; see `reference/audio-captions.md`. |
| `serializeSrt` | `(cues: CaptionCue[]) => string` | Serializes cues to SRT; see `reference/audio-captions.md`. |
| `serializeVtt` | `(cues: CaptionCue[]) => string` | Serializes cues to WebVTT; see `reference/audio-captions.md`. |
| `captionsFromWhisper` | `(json: unknown) => CaptionWord[]` | Converts Whisper JSON; see `reference/audio-captions.md`. |
| `captionsFromOpenAi` | `(json: unknown) => CaptionWord[]` | Converts OpenAI `verbose_json`; see `reference/audio-captions.md`. |
| `captionsFromElevenLabs` | `(json: unknown) => CaptionWord[]` | Converts ElevenLabs STT JSON; see `reference/audio-captions.md`. |
| `ThemeProvider` | `<ThemeProvider theme={id \| preset} />` | Applies a `StylePreset` to its subtree; see `reference/design.md`. |
| `useTheme` | `() => StylePreset` | Reads nearest `<ThemeProvider>` style; see `reference/design.md`. |
| `stylePresets` | `Record<StyleId, StylePreset>` | Ten bundled art styles; see `reference/design.md`. |
| `STYLE_IDS` | `readonly StyleId[]` | Canonical style ids; see `reference/design.md`. |
| `DEFAULT_STYLE_ID` | `"editorial-folio"` | Fallback style id; see `reference/design.md`. |
| `resolveStyle` | `(idOrPreset) => StylePreset` | Looks up or validates a style preset; see `reference/design.md`. |
| `styleSchema` | `(options?) => SchemaType<StyleId>` | Schema enum picker for art styles; see `reference/design.md`. |
| `toBlockTheme` | `(style) => BlockTheme` | Converts style to block theme; see `reference/design.md`. |
| `toChartTheme` | `(style) => CustomChartPalette` | Converts style to chart palette; see `reference/design.md`. |
| `toGeoTheme` | `(style) => GeoTheme` | Converts style to geo/diagram theme; see `reference/design.md`. |
| `toCaptionTheme` | `(style) => CaptionTheme` | Converts style to caption theme; see `reference/design.md`. |
| `contrastRatio` | `(a: string, b: string) => number` | WCAG 2 contrast ratio (`1..21`); see `reference/design.md`. |
| `readableInk` | `(background: string, style) => string` | Picks highest-contrast ink (`>= 4.5:1`); see `reference/design.md`. |
| `usePixelImage` | `(src: string, options?: PixelImageOptions) => () => PixelBuffer \| null` | Decodes an image into CPU RGBA pixels for custom per-pixel ports; see `reference/porting.md`. |
| `usePixels` | `(width: number, height: number, draw: (ctx: CanvasRenderingContext2D, frame: number) => void, options?: UsePixelsOptions) => () => string` | Draws procedural Canvas/pixel output into a reactive image source; see `reference/porting.md`. |
| `canvasCompat` | `(ctx: CanvasRenderingContext2D) => CanvasRenderingContext2D` | Adds Canvas 2D compatibility helpers (e.g. `roundRect`) around a rendering context; see `reference/porting.md`. |
| `DOMMatrix2D` | `new DOMMatrix2D(init?)` | Pure-JS 2D affine matrix (`translate`, `scale`, `rotate`, `multiply`, `invert`); see `reference/porting.md`. |
| `measureTextBounds` | `(text: string, font: string, opts?) => TextBounds` | Measures ink/font bounds for deterministic Canvas 2D text layout; see `reference/porting.md`. |

Types: `AbsoluteFillProps`, `AnimatedImageProps`, `AnimatedNode`, `AudioProps`, `BakeEvent`, `BakeHandle`, `BakeRows`, `BakeSpec`, `BakeSpecs`, `CaptionCue`, `CaptionMetadata`, `CaptionMode`, `CaptionPage`, `CaptionPlacement`, `CaptionPreset`, `CaptionTheme`, `CaptionWordState`, `CaptionWord`, `CaptionsProps`, `ChunkCaptionsOptions`, `CompositionProps`, `CompressOptions`, `CubicBezier`, `CustomChartPalette`, `DOMMatrixLike`, `EasingFn`, `EqBand`, `Extrapolate`, `FrameInfo`, `FreezeProps`, `GlTransitionName`, `GlTransitionParams`, `ImgProps`, `InterpolateOptions`, `LinearTiming`, `LoopProps`, `LoopVolumeCurveBehavior`, `MeasureSpringOptions`, `MediaInfo`, `MetadataInput`, `MetadataResult`, `MotionTheme`, `OffscreenCanvasLike`, `PathBooleanOperation`, `PathOffsetOptions`, `PixelBuffer`, `PixelImageOptions`, `ReverbOptions`, `SeamlessLoopProps`, `SequenceProps`, `SeriesItem`, `SoundProps`, `SpringConfig`, `SpringOptions`, `SpringTiming`, `StillProps`, `StyleBackgroundKind`, `StyleBackground`, `StyleCaption`, `StyleCut`, `StyleId`, `StyleMotion`, `StylePalette`, `StylePreset`, `StyleProp`, `StyleRegister`, `StyleScale`, `StyleStatus`, `StyleSurface`, `StyleTypography`, `TextBounds`, `TextOutlineData`, `TextOutlineOptions`, `ThemeProviderProps`, `TrackFile`, `TrackedPointOptions`, `TrackedPoint`, `TransitionDirection`, `TransitionItem`, `TransitionShader`, `TransitionStyle`, `TransitionTiming`, `TransitionType`, `Transition`, `UsePixelsOptions`, `VideoConfig`, `VideoProps`, `VideoSource`, `VoiceDuck`.

## Timing & `calculateMetadata`

| Export | Signature | Notes |
|---|---|---|
| `seconds` | `(value: number, fps?: number) => number` | Whole frames in `value` seconds (reads composition `fps` when omitted; pass explicit `fps` outside a component body). |
| `ms` | `(value: number, fps?: number) => number` | Whole frames in `value` milliseconds. |

- **`calculateMetadata`:** `async ({ props, media }) => ({ durationInFrames?, fps?, width?, height?, props? })`. `media(src)` probes a local or `asset:/` file returning `MediaInfo`. Merge order: `defaultProps` -> `--props` -> returned `props`. `props` has the `Schema` defaults filled in; required props and wrong values are checked after the merge, so the function may return them. CLI `--fps` overrides returned `fps`. Must settle without timers within `--timeout` (30 s default), else `ERR_MOTION_METADATA`.
- **`<Sequence>` trim/speed:** `from` and `durationInFrames` are in parent frames; nested `playbackRate` values multiply. Audio/unmuted `<Video>` retimes at the product of clip and sequence rates (`0.01..100`, pitch kept unless `preservePitch={false}`). `premountFor` / `postmountFor` mount children early/late at `opacity: 0` holding their first/last frame. A child `<Sequence>` still playing when its parent shows, whose `from` is below an enclosing `trimBefore` or below 0, throws `ERR_MOTION_ENGINE` if it contains sound.
- **`--frames` spans:** Inclusive on both ends: `30-59`, `1.5s..4s`, `10%..50%`, `90..`, `..end`, `Intro`, `Intro..Outro`.

## Bakes

A bake runs a motion once, from frame 0 over the whole composition (or over its own `frames`), saves every frame of it, and frames then only read it. Four kinds ship: `physics` ([physics.md](physics.md)), `springs` (hair and tails on a model, also in physics.md), `gridSim` (grid simulations, below) and `crowd` (people who walk around each other, Section 8 of [three.md](three.md)).

`<Composition bakes>` is an object of specs, or a function of `(props, { width, height, fps, durationInFrames })` that returns one. A spec is plain data with a `kind`: functions and non-finite numbers are errors. A composition takes 16 bakes, and a spec up to 16 MiB of JSON.

| `useBake(name)` field | Notes |
|---|---|
| `ready`, `frames` | Always ready in a render. In `supermotion preview`, `ready` is false and nothing baked is drawn until the `preview-3d` helper has baked or read the file; the composition is then mounted again. An embedded `<Player>` has no helper and stays not ready. |
| `count(track)`, `names(track)` | Items in a track. |
| `events({ kind }?)` | `{ frame, sub, kind, a, b, strength, position }` in (frame, kind, a, b) order, known from frame 0; at most 20,000. |
| `instances(track, at, { colors }?)` | For the `instances` prop of a 3D solid: one copy per item of a pose track. |
| `transform(track, item, at)` | For the `baked` prop of `Mesh`. |
| `image(track, at)` | A picture of a grid track, as a string for `<Img src>` or a 3D `map`. `<Img>` needs a width and height in its style. |
| `points(track, at)` | For the `positions` prop of `Points3D` and `CustomMesh3D`, from a points track. `null`, as in the live preview until the bake is ready, draws nothing. |
| `indices(track)` | For the `indices` prop of `CustomMesh3D`, from an indices track. A track that changes per frame is read at the frame of the baked `positions`, or at frame 0 with hand-written ones. |
| `useTrack(track)` | `(at) => rows`, one row of numbers per item, for 2D views. A row is `[x, y, angle]` in a flat `physics` scene, `[x, y, z]` for a points track and `[x, y, z, qx, qy, qz, qw]` for a pose track, and `null` for an item that has not started. Empty in the live preview. At most 1,000,000 numbers (items x frames x numbers per item). |

`at` is a frame on the clock you pass, so inside a `<Sequence>` the motion starts with the sequence. It may be fractional, and it holds the first and last frame outside the range. To play a sound on an event, put `<Audio>` in a `<Sequence from={event.frame}>`.

`frames` in a spec (`physics({ frames: 240, ... })`, `gridSim({ frames: 240, ... })`, `crowd({ frames: 240, ... })`) is how many frames to simulate, a whole number from 1 to 36000; without it the bake is as long as the composition. After its last frame a bake holds that state, and it has no events past it. Set it when a short scene sits in a long video: a bake is declared on the composition and cannot tell which `<Sequence>` reads it. A bake that takes over 2 seconds prints `baking <name>: frame N of M` on stderr, unless `--quiet` is given.

Bakes are saved in `.supermotion/cache/bakes` under a hash of the spec, fps, length, input files and the supermotion program, so changing colours or text reads the saved bake. `check --json` lists them, `render --timings` reports `bake_ms` and `bake_cached`, and `cache clear` removes them.

### Grid simulations (`gridSim`)

`gridSim({ rule, width, height, ... })` (`GridSimOptions`; an obstacle key is a `GridPathKey`) runs a rule on a grid of cells and writes one grid track, `grid`. `rule` is `"ripple"` (water), `"life"`, `"reaction-diffusion"` or `"smoke"`. Positions and radii are in cells, and `[0, 0]` is the top left.

```tsx
<Composition bakes={{ pool: gridSim({ rule: "ripple", width: 320, height: 180, colors: ["#0b2a4a", "#9bd8ff"],
  drops: { rate: 4, strength: 1.5 }, obstacles: [{ radius: 6, path: [{ frame: 0, position: [40, 90] }, { frame: 89, position: [280, 90] }] }] }) }} ... />

const pool = useBake("pool");
<Img src={pool.image("grid", frame())} style={{ width: 640, height: 360 }} />
```

| Option | Default | Notes |
|---|---|---|
| `width`, `height` | required | Cells, 16 to 1024 each, at most 262,144 in all. |
| `stepsPerFrame` | ripple 2, life 1, reaction-diffusion 16, smoke 1 | 1 to 64. |
| `start` | empty | `{ circles: [[x, y, radius]] }` and `{ image }`, a picture stretched to the grid and read by brightness. The other rules also take `{ density }`, the chance from 0 to 1 that a cell starts filled. |
| `obstacles` | none | Up to 64 moving discs `{ radius, path: [{ frame, position }] }`, straight between keys. |
| `colors` | grey | `[low, high]`. |
| `seed` | 0 | Places the drops and the `density` cells. |

An option of another rule is an error.

`ripple`: circles raise humps and the image sets the height. A moving disc leaves a wake; a still one does nothing. The waves bounce off the edges, and still water is half way between the colours.

| Option | Default | Notes |
|---|---|---|
| `speed` | 0.5 | Cells per step, 0 to 0.7. |
| `damping` | 0.01 | Part of the height lost each step, 0 to 1. |
| `drops` | none | `{ rate, strength }`: `rate` drops a second at seeded places; `strength` from -10 to 10. |

`life`: the game of life. A circle fills the cells whose centre is inside it, a picture fills the cells brighter than half, and a disc fills the cells under it after every step. Live cells take the second colour.

| Option | Default | Notes |
|---|---|---|
| `birth` | `[3]` | Neighbour counts that make a dead cell live. |
| `survive` | `[2, 3]` | Neighbour counts that keep a live cell. |
| `wrap` | `true` | Join opposite edges. |

`reaction-diffusion`: two chemicals that feed on each other (Gray-Scott), for coral and spot patterns. Circles, pictures, `density` cells and discs add the second chemical; with none of them nothing happens. The second colour marks where there is much of it. The edges are closed.

| Option | Default | Notes |
|---|---|---|
| `feed` | 0.0545 | 0 to 0.1. |
| `kill` | 0.062 | 0 to 0.1. |

`smoke`: smoke in a closed box. Circles, pictures and `density` cells place it at the start. A disc with `emit` (0 to 1, above 0) gives off smoke of that thickness; a disc without it is solid, clears the smoke under it and pushes the rest. The second colour is thick smoke.

| Option | Default | Notes |
|---|---|---|
| `buoyancy` | 1 | How fast smoke rises, -10 to 10; below 0 it sinks. |
| `dissipation` | 0.99 | Part of the smoke kept each step, 0 to 1. |
| `iterations` | 20 | 1 to 80. More keeps the flow from squashing together, and bakes slower. |

A grid takes one byte per cell per frame, or four with `colors`, up to 512 MiB.

## Animation Helpers, Noise & Motion Components

| Export | Signature | Notes |
|---|---|---|
| `Ease` | `{ quart, quint, expo, bounce, back(s?), elastic(bounciness?), steps(n) }` | Extra easings (`quart`/`quint`/`expo`/`back` ease in; `elastic`/`bounce` ease out). |
| `keyframes` | `({ at, value, easing? }[]) => (frame) => value` | Interpolates numbers, number arrays, colors, or same-unit strings (`"10px"`). Holds outside bounds. |
| `interpolateStyle` | `(input, inputRange, outputRange: string[], options?) => string` | Interpolates strings sharing one unit (for `transform` / `translate`, not numeric layout lengths). |
| `blendColors` | `(from, to, t, space?) => string` | Blends two colors at `t` (`0..1`) in `rgb`, `oklab`, `oklch`, or `hsl`. |
| `oklabStops` | `(colors: string[]) => string[]` | The colours with OKLab mixes between them (8 steps a pair), for `GradientText colors`, a `Path` stroke gradient or a CSS gradient, so the middle does not turn grey. |
| `noise2D` / `noise3D` | `(x, y, seed?)` / `(x, y, z, seed?)` | Seeded gradient noise (~`-1..1`, integer seed `0..4294967295`). |
| `noise4D` | `(seed, x, y, z, w) => number` | 4D noise (integer or string seed); move `w` on a circle for seamless 3D loops. |
| `fbm` | `(x, y, { octaves?, lacunarity?, gain?, seed? }?) => number` | Fractional Brownian motion over `noise2D` (defaults: 4, 2, 0.5). |
| `curlNoise2D` | `(x, y, { z?, seed? }?) => { x, y }` | Swirls with no sources or sinks, from the slope of `noise3D` (string or integer seed). |
| `curlNoise3D` | `(x, y, z, seed?) => { x, y, z }` | The same in 3D. |
| `worley2D` | `(x, y, seed?) => { f1, f2, id }` | Cell noise: distance to the nearest and second nearest point, one point per unit cell; `id` names the nearest cell. |
| `fieldOf` | `(specs: FieldSpec[]) => (x, y, z, time) => { x, y, z }` | Sum of `wind` (`x, y, z?`), `noise` (`scale, strength, speed?, seed?`: flat curl noise at `position * scale`, `z = time * speed`), `vortex` (`x, y, strength, radius`; positive turns clockwise on screen) and `point` (`x, y, z?, strength, radius`; positive pulls). `vortex` and `point` fade as `1 - d / radius`. |
| `gridPlaces` | `(columns, rows, { width, height, x?, y? }) => Place[]` | Cell centres, row by row. A `Place` is `{ x, y, angle, index, t }` (degrees clockwise, `t` 0..1 in order). At most 5000 places. |
| `circlePlaces` | `(count, { radius, x?, y?, start? = 0, sweep? = 360 }) => Place[]` | A ring from 3 o'clock, clockwise; an arc under 360 holds both ends. `angle` follows the circle. |
| `pathPlaces` | `(path, count, { from? = 0, to? = 1, offset? = 0 }?) => Place[]` | Even steps along a path, `angle` = tangent. `from`, `to` and `offset` are fractions of the length; `offset` wraps round. |
| `phyllotaxisPlaces` | `(count, { spacing, x?, y? }) => Place[]` | Sunflower spiral, golden angle. `angle` points outward. |
| `scatterPlaces` | `(box, { distance, seed?, count? }) => Place[]` | Even random scatter, no two closer than `distance`. `count` keeps at most that many of them. |
| `nearPairs` | `(points, maxDistance) => { a, b, distance }[]` | Index pairs no further apart than `maxDistance`, for connecting lines. |
| `staggerDelays` | `(countOrPoints, { each \| total, from? = "first", axis?, ease?, jitter?, seed? }) => number[]` | A delay in frames per item. `from`: `"first"`, `"last"`, `"center"`, `"edges"`, `"random"`, an index or a point. Delay is `ease(u) * total`, `u` the distance from there scaled to 0..1; `total` defaults to `each * (n - 1)`. `jitter` adds up to that many frames. |
| `falloff` | `(point, { x, y, radius, inner? = 0, ease? }) => number` | 1 within `inner` of the centre, 0 from `radius` outward. |
| `streamline` | `(field, start, { steps, step, time? = 0 }) => PathData` | The line that follows a field's direction in x and y, `step` pixels at a time; stops where the field is still. At most 5000 steps. |
| `ballistic` | `(age, { velocity, from?, gravity? = 0, drag? = 0 }) => Vec3` | Where a thrown point is after `age` seconds, for `Points3D`: `gravity` pulls toward -y, `drag` slows it. |
| `drift` | `(velocity, acceleration, damping, age) => number` | The same motion along one axis. |
| `contourLines` | `(value: (x, y) => number, box, { levels, cell? = 8 }) => PathData[]` | One path per level: where `value` crosses it, sampled every `cell` pixels. A line that leaves the box stays open; holes wind against outlines. At most 250000 cells, and 5000000 cells x levels. |
| `blobPaths` | `(balls: { x, y, radius }[], box, { cell? = 8 }?) => PathData` | Merged liquid drops: close balls share one outline. A lone ball is a circle of its radius; an outline is closed at the box edge. |
| `voronoiCells` | `(points, box) => PathData[]` | For each point the part of the box nearer to it than to any other, empty if none. Points must differ; at most 2000. |
| `delaunayEdges` | `(points, box) => { a, b, distance }[]` | Index pairs whose cells share a side inside the box, so a pair that only meets outside the box is left out. |
| `lSystem` | `({ axiom, rules, iterations, angle, step, seed? }) => PathData` | Rewrites `axiom` `iterations` times, then draws it from `(0, 0)` heading right: `F` and `G` draw `step` pixels, `f` moves, `+` and `-` turn `angle` degrees clockwise and back, `\|` turns around, `[` and `]` save and return. A rule may be a list, picked by `seed`. At most 100000 segments, 500000 symbols, 100 iterations. |
| `lightning` | `(from, to, { seed?, detail? = 6, branches? = 3 }?) => PathData` | A jagged bolt of `2 ** detail` segments as the first subpath, then its branches. `detail` 1..10, `branches` 0..64. |
| `spaceColonization` | `({ box, attractors, roots, seed? }) => PathData` | Veins or a tree that grows from `roots` toward `attractors`: points, or a count scattered in `box` by `seed`. Subpaths are branches in the order they started. At most 2000 attractors and 100 roots. |
| `differentialGrowth` | `({ start, iterations, snapshots, seed? }) => PathData[]` | A line that crumples like coral as it grows: `snapshots` paths spread evenly from `start` to the last iteration (one snapshot is the last). At most 600 iterations, 100 snapshots and 1000 points. |
| `formation` | `(from, to) => number[]` | Who flies where when dots change shape: `from[i]` goes to `to[result[i]]`. Both sets are ordered along a Hilbert curve over their own bounds and paired in that order. Lengths must match; at most 5000. |
| `easeFromPath` | `(d) => EasingFn` | An easing drawn as an SVG path: its start is `(0, 0)` and its end `(1, 1)`, so screen or maths coordinates both work. One unbroken line that never goes back in x; input is held to 0..1. |
| `bounceEase` | `({ bounces? = 3, decay? = 0.25 }?) => EasingFn` | Falls to 1 and bounces; each hop rises `decay` times as high as the one before. |
| `inertia` | `({ frame, fps, from? = 0, velocity, friction? = 4 }) => number` | A flick that slows down: `velocity` per second, stops `velocity / friction` past `from`; `friction` 0 never slows. |
| `lissajous` | `({ a, b, phase? = 90, width? = 1, height? = 1 }) => (t) => [x, y]` | Curve for `ParametricPlot`; `phase` in degrees, `t` in radians. |
| `rose` | `({ k, radius? = 1 }) => (t) => [x, y]` | Petal curve `radius * cos(k t)`. |
| `hypotrochoid` | `({ fixed, rolling, pen }) => (t) => [x, y]` | Spirograph: a wheel of radius `rolling` inside a ring of radius `fixed`, the pen `pen` from the wheel's centre. |
| `superformula` | `({ m, n1? = 1, n2? = 1, n3? = 1, a? = 1, b? = 1, radius? = 1 }) => (t) => [x, y]` | Stars, flowers and rounded shapes from one formula. |
| `attractorPoints` | `({ kind: "clifford" \| "dejong" \| "lorenz", count, params? }) => { x, y, z }[]` | Successive points of a chaotic system from `(0.1, 0.1, 0)`. `params`: `a, b, c, d`, or for lorenz `sigma, rho, beta, dt`. At most 200000. |
| `wiggle` | `(frame, { freq?, amp?, seed? }?) => number` | Smooth 1D seeded noise in `[-amp, amp]` (defaults: `freq 0.05`, `amp 1`). |
| `createRandom` | `(seed: string \| number) => Random` | `{ next(), int(min, max), pick(items), shuffle(items), gaussian(mean?, sd?) }`. |
| `animatePresets` | `readonly AnimatePreset[]` | 21 names: `fade`, `fade-up/down/left/right`, `slide-up/down/left/right`, `zoom`, `zoom-out`, `pop`, `blur`, `flip-x/y`, `rotate`, `swing`, `drop`, `expand`, `skew`, `roll`. |
| `<Animate>` | `{ in?, out?, inFrames? = 15, outFrames? = 15, delay? = 0, distance? = 40, stagger? = 0, easing?, style?, children }` | Enters with `in` and exits `outFrames` before the enclosing `<Sequence>` ends (`out` throws inside `<Loop>`). |
| `<Stagger>` | `{ each?: number, delays?: number[], children }` | Delays each `<Animate>` child in mount order: by `each` frames more than the one before, or by `delays[k]` for the k-th. Give one of the two. Keep children mounted from frame 0. |
| `<Idle>` | `{ kind: "pulse" \| "float" \| "spin" \| "shake", period?, amount?, style?, children }` | Continuous ambient loop; give `style` width/height so `spin` pivots cleanly. |
| `useBaked` | `(fn: (frame) => number, { from, to }) => AnimatedNode` | Samples `fn` over whole frames (max 20,000 frames, up to 512 kept stops) into a native `AnimatedNode`. |

### Reactive styles

- supermotion components take `style={() => ({ ... })}` (`StyleProp`). Raw `nsh` `View` ignores both a function style and accessor values inside a style object (`left: () => n` renders at `0`), so fade, move or grow a plain `View` by wrapping it in an `AbsoluteFill` with a function style. `<Text>` accepts a function child (`{() => String(frame())}`) even though its type says `string`.
- `backgroundImage` parses `linear-gradient(...)` and `radial-gradient(...)` without an explicit size (`ellipse at 50% 50%`, `circle at 20% 80%`, `farthest-corner at ...`). `ellipse 1200px 700px at ...` and `circle 300px at ...` silently draw nothing; size the box and use a plain `circle` gradient.
- `backgroundClip: "text"` on a `<Text>` paints its `backgroundColor` and `backgroundImage` only inside its letters; add `color: "transparent"` to see them. The gradient spans the `<Text>` box, so `alignSelf: "flex-start"` fits it to the words. A `textShadow` paints over the fill. On a `<View>` it has no effect.

## Generator Timeline (`makeTimeline`, `useTimeline`, `Tl`)

Describe complex overlapping or racing tween choreography once in a generator; reads at any frame binary-search the precomputed track so forward/reverse seeks are identical.

| Export | Signature | Notes |
|---|---|---|
| `makeTimeline` | `<S>(fn: (t) => TimelineStep, options?: { markers? }) => Timeline<S>` | Runs `fn` once at module level; read `.duration` for `<Composition durationInFrames>` and `.at(track, prop, frame)`. |
| `useTimeline` | `<S>(fn, options?) => TimelineView<S>` | Accessor view inside a component: `tl.box.x()` reads local frame; `tl.box.animated("x")` returns an `AnimatedNode`. |
| `Tl` | `{ wait, waitUntil, delay, chain, sequence, stagger, all, any, loop, loopFor, every, spawn, join, cancel }` | Verbs to `yield*` inside `fn` (bare `yield` throws). |

- `t.track(name, initial)` creates a track; `track.to(values, frames, easing?)` tweens numbers or CSS colors (default `Easing.out(Easing.cubic)`).
- A later tween on the same property truncates the earlier one; `Tl.any` and `Tl.cancel` cut only their own task's tweens. `loop`, `loopFor`, and `every` take a factory `() => step`. Cap: 1,000,000 frames, 100,000 zero-time steps per frame.

## Transitions & 2D Camera

- **Transition types (`transition: { type, durationInFrames | timing, direction?, color?, seed?, feather?, overlay? }`):**
  `fade`, `zoom`, `slide`, `wipe`, `push`, `slide-fade`, `blur`, `blur-slide`, `iris`, `circle-reveal`, `clock-wipe`, `blinds`, `barn-door`, `diagonal-wipe`, `flip`, `cube`, `none`, `dip-to-color` (`color`), `glitch` (`seed`), `dissolve`, `ripple`, `swirl`, `burn`, `pixelate`, `whip` (slide plus a smear along `direction`), `light-leak` (cross-fade under a flare, `color`), `matte` (dark parts of `matte` reveal first; image, CSS gradient or `() => JSX`; `softness` `0..1`, default `0.1`; above 2048 px tall it renders at a lower scale), or a custom `(progress, entering) => ViewStyle`.
- **Own WGSL transition:** `type` also takes a `TransitionShader` `{ name, source, params?, author?, licence? }`; `source` is `fn shade(uv)` using `sample_from` (outgoing), `sample_to` (incoming), `nsh.progress`, and `uniforms` (declare `struct Uniforms`, fill every member with `params`). No `direction`, no `nsh.time`; a source that does not compile, or a missing, misspelled or wrongly typed param, fails the render. `sample_from` includes the background behind the series, and transparent output shows the outgoing scene. Write it like `{ type: { name: "wipe", source: "fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), step(uv.x, nsh.progress)); }" }, durationInFrames: 20 }`.
- **Ready-made shader transitions:** `glTransition(name, params?)` gives a `TransitionShader` for `type`, such as `{ type: glTransition("InvertedPageCurl"), durationInFrames: 30 }`: `Accordion`, `ApertureWipe`, `BokehDissolve`, `BookFlip`, `BrushWipe`, `CircleBurst`, `ColorPanelWipe`, `Crumple`, `CurtainRise`, `Curtains`, `CylinderRoll`, `DirectionalWarp`, `Disintegrate`, `Doorway`, `FlameWipe`, `FlowDissolve`, `Globe`, `GooeyWipe`, `HeartWipe`, `Honeycomb`, `InkBleed`, `InsideCube`, `InvertedPageCurl`, `LightWipe`, `LiquidFill`, `PaintDissolve`, `PaperFold`, `PaperPlane`, `PaperTear`, `PetalGust`, `Puzzle`, `Shatter`, `SketchDissolve`, `SplitFlap`, `StarWipe`, `TvTurnOff`, `Umbrella`, `WarpSpeed`, `WaterDrop`, `WaveWipe`, `WhipSpin`. What each does and its params are in `reference/media-fx.md`.
- `direction`: 8 directions (default `"left"`; `flip`/`cube`/`blinds`/`barn-door` accept only cardinal edges; `iris`/`blur`/`none`/`dip-to-color`/`light-leak`/`matte`/shader types reject `direction`). `feather` (`0..1`) softens `wipe`, `clock-wipe`, `blinds`, and `barn-door`. Shader transitions run a 2-pass `ShaderEffect` only while active.

| Export | Signature | Notes |
|---|---|---|
| `<Camera>` | `{ x?, y?, zoom?, rotation?, children }` | Numbers or accessors; `zoom > 0`. |
| `<CameraLayer>` | `{ depth? = 1, children }` | Parallax depth (`depth={2}` moves half as far). |
| `cameraPath` | `(keys: CameraKey[]) => (frame) => CameraState` | Keyframed camera interpolation with per-segment `easing`. |
| `shake` | `({ seed, amp, freq }) => (frame) => { x, y }` | Seeded camera shake in points. |
| `<KenBurns>` | `{ from?, to?, durationInFrames?, easing?, children }` | Eased pan/zoom (default `to.zoom = 1.12`; pass `durationInFrames` inside `<Loop>`). |
| `<Trail>` | `{ layers?, lag?, children: JSX \| () => JSX }` | Draws `layers` lagging faded copies; children must read `useCurrentFrame()` inside their own component. Write the content between the tags: an element kept in a variable is one element, and fails. |
| `<EchoTunnel>` | `{ copies? = 8, lag? = 2, scale? = 0.92, rotate? = 0, children: JSX \| () => JSX }` | An endless-tunnel echo: up to `copies` (1 to 32, the current frame included) drawn `lag` frames apart, each `scale` times the size of the one before and turned `rotate` more degrees about the centre. The smaller copies are on top; with `scale` 1 or more the current frame is. `scale` and `rotate` can change per frame. Children read `useCurrentFrame()` as in `<Trail>`. |
| `<MotionBlurTrail>` | `{ samples?, shutterAngle?, children: JSX \| () => JSX }` | Draws `samples` shutter-spread copies centered on the frame. |

## Morph & State Transitions

Pure-frame motion between explicit states (`easing` defaults to `"spring"`, stiffness 170 / damping 26):

| Export | Props | Purpose |
|---|---|---|
| `<MagicMove>` | `steps: MagicStep[], render: (id) => JSX, durationInFrames? = 30, stagger? = 0, easing?` | Interpolates box geometry, radius, rotation, opacity, and hex/`rgb()`/`rgba()` color between `steps` (`steps[0].at` must be `0`). |
| `<TextMorph>` | `texts, at, durationInFrames? = 36, match? = "char" \| "word", stagger?, fadeBlur? = 12, ...font` | Glides shared glyphs/words between single-line strings; non-shared parts blur/fade. |
| `<CrossMorph>` | `from, to, at, durationInFrames? = 30, scale? = 1.12, blur? = 24, easing?, style?` | Blurred scale cross-dissolve inside box. |
| `<Flip>` | `front, back, at: number[], durationInFrames? = 30, axis? = "y", perspective? = 1200, radius? = 0` | Perspective 180° card flip per frame in `at`. |
| `<CountFlip>` | `to, from? = 0, at? = 0, durationInFrames? = 60, decimals? = 0, cardColor?` | Split-flap airport clock tiles (max `1e15`). **Avoid in editorial KPI grids** — use hairline `<StatCard>` / `<Counter>` instead. |
| `<Ticker>` | `words, start? = 0, hold? = 40, slide? = 14, ...font` | Looping vertical word slot. |
| `<Marker>` | `kind: "circle" \| "arrow" \| "box" \| "strike" \| "highlight", box, at?, durationInFrames? = 24, color?, strokeWidth?, padding?, seed?` | Hand-drawn annotation around explicit `box: { x, y, width, height }`. |
| `<ZoomTo>` | `rect, children, at? = 0, durationInFrames? = 120` | Full-frame zoom into `rect` (35% in, 30% hold, 35% out). |
| `<FocusBox>` | `steps: FocusStep[], dim? = 0.72, ring?, durationInFrames? = 24` | Spotlight dim overlay gliding between `steps` (`steps[0]` shown from f0). |
| `<Scrolly>` | `anchors: ScrollAnchor[], height, children` | Viewport scrolling vertically to each anchor's `y` at its `at`. |
| `<Parallax>` | `layers: ParallaxLayer[], pan: { x, y }, at?, durationInFrames? = 120` | Moves each layer by `-pan * depth`. |
| `<LogoGrid>` | `items, cellWidth, cellHeight, columns?, gap? = 24, radius? = 24, cardColor?, at?, stagger? = 4` | Staggered grid of cards. |
| `<DeviceShowcase>` | `width, height, children, tilt? = { x: 12, y: -20 }, at?, durationInFrames? = 48, perspective? = 1600, radius?, color?` | Perspective tilted screen with animated glint. |

## Schema, Batch, JSON, Doctor & MCP

- **`Schema` (`Schema.object`, `string`, `textarea`, `number`, `boolean`, `enum`, `color`, `array`, `optional`):** Validates merged props before frame 0 (`null` triggers default or optional). Supports hex, CSS named colors, `rgb()`, `hsl()`, `oklab()`, `oklch()`, and `color-mix()`; 3D materials and lights and `interpolateColors` take the same colors. Fails with field path (`props.hue must be between 0 and 360`). A `--props` key or batch column that looks like a misspelled field gives a warning with the nearest name; other extra keys, such as a batch `id`, are allowed.
- **Batch rendering:** `supermotion batch ENTRY --data rows.jsonl|.json|.csv -o "out/{id}.mp4" [--skip-existing] [--keep-going] [--composition ID] [--scale N] [--json]`. Each row runs in its own engine; `{index}` is 1-based; duplicate output paths fail up front.
- **`--json`:** Prints NDJSON progress lines + final `{"type":"result",...}` (or `{"type":"error","code":...}`) to stdout.
- **Progress lines (`render`, `frames`, `preview --video`):** `{"type":"progress","stage","frame","done","total","painted","held","fps","eta"}`. `stage` is `prepare` (only `done: 0` with it), `render`, then `finish` once every frame is written. `frame` is the 0-based index of the last written frame, `eta` is in seconds, and `fps` and `eta` are `null` until there is a speed to measure. A line comes at least every 0.5 s, also while no frame is written.
- **Stopping a render:** SIGINT or SIGTERM ends it, removes the unfinished file and leaves an earlier output as it was. `render --stop-with-stdin` does the same when stdin closes: start it with a stdin pipe and keep the pipe open, and the render also ends if your program dies.
- **`supermotion doctor [--json]`:** Checks `ffmpeg`, `ffprobe`, encoders, native encoder, fonts, GPU adapter, painter count, speech, and transcription tools.
- **`supermotion mcp`:** JSON-RPC 2.0 stdio server exposing 15 tools: `compositions`, `still`, `render`, `strip`, `check`, `timeline`, `diff`, `inspect`, `audio_analyze`, `audio_at`, `doctor`, `skill`, `find`, `show` and `add` (paths constrained to cwd; `add` does not download).

## Glossy, Glass & Reveal Primitives

Star-exported from `tsx/glossy.tsx`; full props in `reference/media-fx.md` Section 7.

| Export | Signature | Notes |
|---|---|---|
| `<GlossyJelly>` | `kind? shapes? colors? colorMode? colorAngle? finish? squash? rotation? spinY? scale? bevel? gloss? rim? glow? smoothness? opacity? width? height? style?` | Analytic SkSL 3D jelly or luminous glass icon (`finish="jelly" \| "luminous"`): SDF silhouette and gradient or multi-zone `colorMode="brand"` shading, crisp bevel specular streaks, 3D Y-axis `spinY`, Fresnel rim and ambient halo. 18 built-in kinds plus up to 4 primitives blended by a smooth minimum. |
| `<GooeyMorph>` | `from to progress gooiness? morphStyle? finish? fromColors? toColors? fromColorMode? toColorMode? spinY? ...` | Liquid-glass morph between two `JellyShape` values (`from`/`to` accept reactive accessors). `morphStyle="gooey"` bridges shapes with a smooth minimum; `morphStyle="marble"` contracts into a glossy 3D orb mid-transition before blooming into the target shape. |
| `<GlassPill>` | `theme? tint? edge? blur? radius? width? height? paddingX? gap? rimColor? rimColors? rimIntensity? shadow? style?` | Frosted capsule HUD with a hairline border, centered top sheen, optional 3-stop chromatic `rimColors` hairline and a centered coloured top-rim bleed cast by the glossy icon hovering above it. |
| `<BlurRevealText>` | `text progress mode? maxBlur? driftX? driftY? spread? style?` | Left-to-right staggered de-blur, fade and drift (`"word"` or `"char"`), preserving word spacing across async glyph measurement. |
| `jellyShapeKinds` | `readonly JellyShapeKind[]` | `circle`, `roundedBox`, `squircle`, `ring`, `pin`, `sparkle`, `capsule`, `heart`, `bag`, `doc`, `envelope`, `letterG`, `plane`, `sheets`, `drive`, `calendar`, `bananas`, `gmail`. |
| `<Sdf3D>` / `sdf` | `<Sdf3D node resolution? bounds? material? ... />`, `sdf.{sphere,box,capsule,torus,cylinder,ellipsoid,extrudeSvg,extrudePolygon,transform,twist,round,union,subtract,intersect,morph,linear,radial,polar,zones}` | Real 3D signed-distance-field geometry inside `<Scene3D>` with per-vertex color fields, immiscible smooth unions (`smooth` vs `colorBlend`), topology-changing morphs, and `material.emissiveFromColor`; see `reference/three.md`. |

Types: `GlossyJellyProps`, `GooeyMorphProps`, `GlassPillProps`, `BlurRevealTextProps`, `JellyShape`, `JellyShapeKind`, `JellyPrimitive`, `JellyColorMode`, `JellyFinish`, `GooeyMorphStyle`.

- **Reactivity:** every animated prop is `T | (() => T)`. Read it inside the accessor (`progress={() => frame() / 30}`); a hoisted `const p = frame() / 30` freezes at frame 0, because components execute once at mount.
- **Audio pass:** the three shader and reveal primitives skip their visual work there, and `<GlassPill>` still mounts its children, so audio inside a pill is preserved.
- **Placement:** each jelly canvas defaults to the composition size. Wrap it in a positioned `<View>` with an explicit `width`/`height` box; the shape is normalised to that box's short side.

## Remotion Migration Notes

| Remotion | supermotion |
|---|---|
| `useCurrentFrame()` returns number | Returns accessor `frame()` — call inside JSX |
| `<Series>` / `<TransitionSeries>` | Inline `series([...])` / `transitionSeries([...])` |
| `div`, `span`, `className`, CSS files | `View`, `Text` from `"nsh"`, `Img` from `"supermotion"`, `style` object / Tailwind `class`, numbers in points |
| `staticFile()` / `getInputProps()` | `import asset from "./file"` / `defaultProps` + `--props` + `Schema` |
| `<OffthreadVideo>` / `<Gif>` | `<Video>` / `<AnimatedImage>` (`trimStart`/`trimEnd` in seconds) |
| `@remotion/player` | `supermotion/player` (`<Player>`, `<Thumbnail>`, `createPlayerController`) |
