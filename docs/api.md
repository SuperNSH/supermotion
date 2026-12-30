# TSX API

A composition is a normal NSH TSX module: import `mount` from `nsh`, mount one `<Composition>`, and
render it with `supermotion render video.tsx -o out.mp4`.

```tsx
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, interpolate, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#05070d" }}>
      <Text style={{ color: "#f8fafc", fontSize: 96 }}>{`frame ${frame()}`}</Text>
      <View
        style={{
          position: "absolute",
          left: 0,
          top: interpolate(frame(), [0, 149], [0, 900], { extrapolateRight: "clamp" }),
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

## Components

| export | props | behaviour |
|---|---|---|
| `<Composition>` | `id: string`, `width: number`, `height: number`, `fps: number`, `durationInFrames: number`, `component: (props) => JSX`, `defaultProps?: object`, `seed?: number`, `background?: string`, `motionBlur?: { samples: number; shutterAngle?: number }`, `audio?: { loudness?: number }`, `schema?: SchemaType`, `calculateMetadata?: ({ props, media }) => …` | Registers the composition when it mounts and renders `component` only while the driver has selected this `id`. `defaultProps` are merged under the renderer's props (`supermotion render --props`, `Driver::set_props`), which win. `seed` reseeds `Math.random`; the last composition with a seed wins. `background` is what the scene is cleared to (default `"#000000"`; see [backgrounds and alpha](#backgrounds-and-alpha)). `motionBlur` averages sub-frames across the shutter (see [motion blur](#motion-blur)). `calculateMetadata` returns `durationInFrames`, `fps`, `width`, `height` and `props` before the first frame; `media(src)` probes a file. Its `props` are the merged props with the defaults of `schema` filled in; the rest of the schema is checked after it, so it may return a required prop. `audio.loudness` sets the gain of the whole mix so that it has that integrated loudness in LUFS, from -70 to -5 (see the audio reference). The gain stops where the true peak reaches -1.5 dBTP, and the render then warns with the loudness it got. `schema` checks the merged props and fills their defaults (see [data](../skills/supermotion/reference/api.md)). See [timing](../skills/supermotion/reference/api.md). |
| `<Sequence>` | `from?: number` (default 0), `durationInFrames?: number`, `trimBefore?: number`, `playbackRate?: number`, `premountFor?: number`, `postmountFor?: number`, `layout?: "absolute-fill" \| "none"`, `name?: string`, `children: JSX \| (frame: () => number) => JSX` | Mounts its children only while the composition's frame is in `from..from + durationInFrames`. Components inside it see the rebased frame when they call `useCurrentFrame()`; JSX children are evaluated in the parent's scope, so an inline expression still reads the parent frame (same as Remotion). A function child with a parameter is called inside the sequence, untracked, with its frame accessor (read `frame()` inside JSX), so `{(frame) => <Text>{`${frame()}`}</Text>}` reads the local frame; one without parameters runs again when a value it reads changes. `trimBefore` skips that many frames of the sequence's own timeline before its first frame, and `playbackRate` plays it that many times faster (2) or slower (0.5); nested rates multiply. `premountFor` mounts the children that many frames early and `postmountFor` keeps them that many frames late, transparent and on the sequence's first or last frame. `layout="none"` drops the full-size wrapper so the children take part in the parent's layout. See [timing](../skills/supermotion/reference/api.md#timing--calculatemetadata). |
| `<AbsoluteFill>` | `style?: ViewStyle` | A view covering the whole composition, for stacking layers. |
| `<Still>` | `id`, `width`, `height`, `component`, `defaultProps?`, `seed?`, `background?`, `motionBlur?` | A `<Composition>` of one frame at 30 fps (`durationInFrames={1}`), for a poster or a thumbnail. `supermotion still` renders it and `compositions` lists it. |
| `<Loop>` | `durationInFrames: number`, `times?: number`, `children` | Plays its children `times` passes (unset: for the whole enclosing range). Each pass has a local frame from 0 that wraps at `durationInFrames`; `useCurrentFrame()` and `useAnimatedFrame()` wrap with it. `durationInFrames` and `times` (when set) are positive integers. `<Audio>` and `<Video>` sound inside a loop posts one clip per pass, at most 1000 passes. In a sequence with `trimBefore` the first pass is the one the trim cuts, and its sound starts as far in as its picture. |
| `<SeamlessLoop>` | `durationInFrames: number`, `blendFrames: number`, `children` | Repeats its children every `durationInFrames` frames with no jump: over the last `blendFrames` of a pass a second copy of the children, at frames `-blendFrames` to -1, fades in on top, so frame `durationInFrames` is frame 0. `blendFrames` is an integer from 1 to `durationInFrames - 1`. Use it for opaque fills such as the backgrounds: a child that is partly transparent shows both copies during the blend and pops at the join, and a `<Sequence>` inside draws nothing in the second copy. A sound inside is posted once per pass. |
| `<Freeze>` | `frame: number`, `children` | Its children see `frame` (in the enclosing frame's terms) at every frame; `frame` is read from the prop on each use, so `frame={Math.min(frame(), 3)}` follows the frame. It does not change when they mount: wrap it in a `<Sequence>` to limit the range. A `frame` below 0 or not finite throws. |
| `<Audio>` | `src: string`, `from?: number`, `trimStart?: number`, `trimEnd?: number`, `volume?: number \| (frame: number) => number`, `fadeIn?: number`, `fadeOut?: number`, `pan?: number`, `playbackRate?: number`, `pitch?: number`, `lowpass?: number`, `highpass?: number`, `eq?: EqBand[]`, `compress?: boolean \| CompressOptions`, `reverb?: boolean \| ReverbOptions`, `loop?: boolean` | Registers one clip for the encoder and renders nothing. `from` is a composition frame shifted by enclosing sequences, and inside a `trimBefore` sequence the clip starts `trimBefore` frames into its source (a sequence `playbackRate` retimes the clip: its sound plays at `playbackRate` times the sequence rate, which must be 0.01 to 100); `trimStart`/`trimEnd` are seconds in the source; `volume` is `0..4`, or a function of the clip's own frame (0 where it starts) for a fade, such as `volume={(frame) => interpolate(frame, [0, 30], [0, 1])}`; it is read once, kept as at most 64 points and joined by straight lines. `loop` repeats the clip, or its trim, until its sequence or the composition ends. `src` is a path relative to the app directory (the entry's nearest `nsh.json` directory), an `asset:/…` URI, or an imported asset. `trimStart`/`trimEnd` must be finite and not negative, `trimEnd` after `trimStart`, and `volume` finite in `0..4`; a clip that fails is an `ERR_MOTION_COMPOSITION` error at registration. The sound options (`fadeIn`/`fadeOut` in frames, `pan` in -1 to 1, `playbackRate` in 0.01 to 100, `preservePitch`, `pitch` in semitones, `lowpass`/`highpass` in Hz, `eq`, `compress`, `reverb`, `loopVolumeCurveBehavior`, `audioStreamIndex`, `voice` and `duckUnderVoice`) are described in the audio reference. |
| `<Video>` | `src: VideoSource`, `style?: ImageStyle`, `trimStart?`, `trimEnd?`, `playbackRate?: number \| (frame: number) => number`, `volume?: number \| (frame: number) => number`, `fadeIn?`, `fadeOut?`, `pan?`, `pitch?`, `lowpass?`, `highpass?`, `eq?`, `compress?`, `reverb?`, `muted?`, `loop?`, `reverse?`, `freezeAt?: number`, `resizeMode?`, `toneMapping?: "auto" \| "none" \| "aces" \| "neutral"` | Shows the clip's frame at the composition's time: `trimStart` plus the clip's elapsed time, which `playbackRate` (a number or a function of the frame, integrated in whole frames) sets. `loop` repeats the span, `reverse` plays it backwards, `freezeAt` holds the picture from a frame on. With `reverse` and no `loop`, a `trimEnd` past the file holds the last picture until the clip reaches it. A `style` with `objectPosition` places the picture in its box. The picture is the last frame of the clip that has started by that time, on the file's own timeline. Sound is posted as `<Audio>`'s is (with its sound options) unless `muted`, `reverse` or `freezeAt` is set; without `loop` it plays once, with `loop` once per pass, and inside a `<Loop>` once per loop pass. A constant `playbackRate` times the rate of the enclosing `<Sequence>`s retimes the sound (the product 0.01 to 100, pitch kept unless `preservePitch` is false; another product throws unless `muted`); a `playbackRate` function needs `muted`. Inside a `trimBefore` sequence the sound starts `trimBefore / fps × playbackRate` seconds further into the clip, and a sound that starts before the composition's first frame throws. `src` is an imported video (`import clip from "./clip.mp4"`, which takes `.mp4`, `.mov`, `.m4v` or `.webm`; other types with `?url`, as in `import clip from "./clip.mkv?url"`), a path string, or an `asset:/…` URI. `toneMapping` is `"auto"`: PQ, HLG and BT.2020 clips are tone mapped to SDR; `"none"` shows their stored numbers. `<Freeze>` holds the picture only; the sound keeps the clip's timing. Without a `style` size the picture fills its parent's box. In the preview window the video frame is NSH's `Video`, paused and seeked to that time, while audible audio tracks are mixed per composition into the preview track. Rules and limits: `skills/supermotion/reference/media-fx.md`. |
| `<AnimatedImage>` | `src: VideoSource`, `style?: ViewStyle`, `trimStart?`, `trimEnd?`, `playbackRate?`, `loop?` (default `true`), `reverse?`, `freezeAt?`, `resizeMode?` | Plays an animated `.gif`, `.webp` or `.apng` file with each frame shown for its own delay. Muted. `src` is an imported `.gif` or `.webp`, an `.apng` imported as `"./anim.apng?url"`, or a path string. Limits and the `useMediaInfo` accessor: `skills/supermotion/reference/media-fx.md`. |
| `useMediaInfo` | `(src: string) => () => MediaInfo \| null` | The file's length and streams (`duration`, `hasAudio`, `hasVideo`, `width`, `height`, `fps`), read once per file. Throws when the file cannot be read; `null` in the live preview. |
| `useTrackedPoint` | `(track: TrackFile, options: TrackedPointOptions) => () => TrackedPoint`; options `width`, `height`, `point?`, `trimStart?`, `trimEnd?`, `playbackRate?`, `loop?`, `reverse?`, `freezeAt?`, `resizeMode?`, `smooth?` | `{ x, y, lost }` of a point in a `supermotion prep track` file at the current frame, in pixels of the video box. Give it the same timing values as the `<Video>`. Throws on another kind of file, an unknown version or a `point` out of range. |
| `<Img>` | `src: string \| ImageAsset`, `style?: ImageStyle` | NSH's `Image` with the same props; `src` may be an imported image asset or a `data:` URI. An embedded ICC profile is converted to sRGB. AVIF and HEIC files (`import photo from "./photo.avif?url"`) are converted once with ffmpeg, or with `sips` on a Mac without ffmpeg. |

`<Composition>` must be mounted: `mount(() => <Composition … />)`. A JSX value that is never mounted
registers nothing.

## Player

`import { Player } from "supermotion/player"` plays a composition inside an NSH app: the stage scales the frame to fit
with its aspect ratio kept, with a scrub bar and transport controls below it. Each `<Player>` has its own state.

| prop | type | behaviour |
|---|---|---|
| `component` | `(props: P) => JSX` | The component to play. `useCurrentFrame()`, `useAnimatedFrame()`, `<Sequence>`, `<Loop>` and `<Freeze>` work as in a render. |
| `width`, `height` | `number` | The frame size in points. |
| `fps`, `durationInFrames` | `number` | Frame rate and length; `durationInFrames` is at least 1. |
| `inputProps?` | `P` | The component's props. |
| `autoPlay?` | `boolean` | Starts playing when shown. Default `false`. |
| `loop?` | `boolean` | Wraps at the end instead of stopping. Read when the player is made. |
| `muted?` | `boolean` | Mutes audio playback (defaults to `globalThis.__superMotionPreviewMuted ?? false`). Updates reactively when changed. |
| `volume?` | `number` | Output volume in `0..1` (default `1`). Throws if non-finite or outside `0..1`. Updates reactively when changed. |
| `audioSrc?` | `string` | Audio file or URI to play in sync; when unset, `<Player>` falls back to `globalThis.__superMotionPreviewAudio[id]` prepared by `supermotion preview`. |
| `controls?` | `boolean` | Shows the scrub bar and the transport. Default `true`. |
| `initialFrame?` | `number` | The frame it starts at. |
| `style?` | `ViewStyle` | The outer view. |
| `onFrame?` | `(frame: number) => void` | Called with the frame as it changes, and with the starting frame. |
| `inFrame?`, `outFrame?` | `number` | The range played: from `inFrame` to `outFrame`, both included. Read when the player is made. Each is a finite frame from 0, and `inFrame` must not be after `outFrame`; otherwise the player throws. |
| `controller?` | `PlayerController` | A handle from `createPlayerController()`: `play()`, `pause()`, `toggle()`, `seekTo(frame)` (a finite frame), `currentFrame()`, `isPlaying()`, `setPlaybackRate(rate)` (a positive finite number), `setMuted(muted)`, `toggleMute()`, `isMuted()`, `setVolume(volume)`, `getVolume()`, `audioState()` (`AudioStatus`: `"none" \| "ready" \| "playing" \| "paused" \| "muted" \| "unavailable" \| "error"`). Reads are safe before attach; mutating commands throw until then. |
| `clickToPlay?` | `boolean` | A click on the picture plays or pauses it. Default `false`. |
| `spaceKey?` | `boolean` | Space plays or pauses this player. The last player that sets it owns the key. Default `false`. |
| `onPlay?`, `onPause?`, `onEnded?` | `() => void` | Called when playback starts, pauses, or reaches the end without `loop`. |
| `onMuteChange?` | `(muted: boolean) => void` | Called when mute state changes via the transport button or controller. |
| `onVolumeChange?` | `(volume: number) => void` | Called when volume changes via the slider or controller. |

`<Thumbnail component width height fps durationInFrames frame inputProps? style?>` shows one frame of a composition as a still, with no controls.

Playback runs on `requestAnimationFrame` and computes the frame from the start time: the start frame plus the elapsed
time times the frame rate and the rate, so a slow frame skips frames and does not slow the clock. Nothing runs while it
is paused. Seeking backwards is exact only for code whose output is a function of the frame: a component's own timers and
signals keep their state when the playhead moves back. `<Audio>` itself renders no view, while `<Player>` plays `audioSrc`
or the composition's pre-mixed preview WAV through NSH's `AudioPlayer` — syncing seeks within 0.18 s drift, supporting
`0.5x..2x` playback rates (pausing audio outside that range), and exposing Sound/Muted and volume controls in the transport.

In a preview (the window, or `--target web`) a composition's `Date` reads the playhead's frame time, as it does in a
render; `performance.now()` and timers keep the wall clock, which the player plays on. `Math.random` is not the render's
sequence: the preview does not seed it the way a render does, and its values follow the order the frames are shown in, so
the same frame can differ from a render, and from one preview to the next. A composition that needs the same numbers in
both computes them from the frame.

`supermotion/player` resolves through the package's `exports`, or, in a project that ran `supermotion preview`, through the
`nsh.json` aliases that preview adds. `supermotion preview` shows the entry's compositions in the native studio window
(`tsx/native-studio.tsx`), whose stage renders through this module's `CompositionStage`; `<Player>` is unchanged.

## Hooks

**Read the frame only inside JSX expressions.** NSH calls components untracked: a value read once at
the top of a component never re-renders. `useCurrentFrame()` therefore returns an accessor, not a
number; call it where the value is used.

```tsx
function Card() {
  const frame = useCurrentFrame();          // stable accessor
  return <Text>{`frame ${frame()}`}</Text>; // called in an expression, so it tracks
}
```

| hook | returns |
|---|---|
| `useCurrentFrame()` | `() => number`: the frame relative to the nearest `<Sequence>`, else the composition frame. Fractional under motion blur (see [motion blur](#motion-blur)). A component inside a sequence gets the rebased frame by calling the hook in its own body; an inline expression in a parent's JSX is the parent's frame. |
| `useAnimatedFrame()` | `AnimatedNode`: the same frame as an animated value, local to the nearest `<Sequence>` or `<Loop>`. See [Animated frames](#animated-frames). |
| `useVideoConfig()` | `{ width, height, fps, durationInFrames }` of the selected composition. |
| `useUnit()` | `(points: number) => number`: points on a frame whose short side is 1080, scaled with `min(width, height) / 1080` and rounded. The blocks size themselves this way. |

`<Sequence>` mounts its subtree only inside its range and changes the frame context for
components, but not for expressions the parent already evaluated. The two forms differ:

```tsx
function Caption() {
  const frame = useCurrentFrame();
  return <Text>{`local ${frame()}`}</Text>; // rebased: 0 at sequence frame 0
}

function Scene() {
  const frame = useCurrentFrame();
  return (
    <Sequence from={30} durationInFrames={10}>
      <Caption />
      <Text>{`composition ${frame()}`}</Text> {/* parent scope: 30, not 0 */}
    </Sequence>
  );
}
```

That is the same rule as Remotion: children are values built by the parent before `<Sequence>`
renders, so only a component that reads the hook itself sees the local frame. A function child is the
other way to read it, without a component:

```tsx
<Sequence from={30} durationInFrames={10}>
  {(frame) => <Text>{`local ${frame()}`}</Text>}
</Sequence>
```

## Animated frames

`useAnimatedFrame()` is for continuous styles: opacity, `translate`, `rotate`, `scale`, colors. The value is
an NSH animated node, so the style reads it on the native side and a frame costs no JS: after the mount,
frames set no styles.

```tsx
function Fade() {
  const frame = useAnimatedFrame();
  return (
    <View
      style={{
        width: 200,
        height: 200,
        opacity: frame.interpolate({ inputRange: [0, 30], outputRange: [0, 1], extrapolate: "clamp" }),
        translate: [frame.mul(4), 0],
      }}
    />
  );
}
```

Each composition has one clock, animated linearly from 0 to `durationInFrames` over `durationInFrames / fps`
seconds and started at mount. At frame `k` its value is `k` up to a tiny error that grows with `k`: a few thousandths after 20 minutes
at 30 fps. Never compare it for equality. A `<Sequence>` derives its own value (the clock minus the sequence's `from`) and a `<Loop>`
wraps it; neither starts a new animation. The value holds after the last frame. Text is set from JS, so a
counter that shows the number reads `useCurrentFrame()` instead.

`interpolate` and the arithmetic are NSH's node methods, not `supermotion`'s. `add`, `sub`, `mul`, `div` and `mod`
take a number or a node. `interpolate({ inputRange, outputRange, extrapolate?, extrapolateLeft?, extrapolateRight?,
easing? })` takes numbers or colors as `outputRange`, and clamps by default.

## Timing helpers

All are pure functions of their arguments: no clock, no global state.

| export | signature | notes |
|---|---|---|
| `interpolate` | `(input, inputRange, outputRange, options?) => number` | Remotion-compatible segments. Defaults `extrapolateLeft`/`extrapolateRight` to `"extend"`; `"clamp"`, `"identity"` and `"wrap"` (repeats the input range) are supported. `easing` is one function or one per segment. `posterize: n` holds each segment's eased progress on `n` equal steps, so `[0, 1, 0]` steps up and back down. Input and range values must be finite, ranges the same length and strictly increasing. |
| `interpolateColors` | `(input, inputRange, colors: string[], options?) => string` | Interpolates CSS colors (names such as `tomato`, hex, `rgb()`, `hsl()`, `oklab()`, `oklch()`, `color-mix()`, `transparent`) and returns `rgba(r, g, b, a)`: channels rounded to integers, alpha to four decimals. `options.space` picks the blend: `rgb` (default, channels premultiplied by alpha, so a fade from `transparent` keeps the hue), `oklab`, `oklch` or `hsl`; a colour with no chroma or saturation takes its neighbour's hue. Takes the options of `interpolate`. `extrapolateLeft`/`extrapolateRight` `"identity"` throw; an unknown color's error lists the supported syntax. |
| `measureSpring` | `({ fps, config?, threshold?, velocity? }) => number` | The frame from which `spring()` with the same config and `velocity` stays within `threshold` (default 0.001) of its target, rounded up to a whole frame. A spring that does not settle within 60 s (no damping, say) throws. It uses the settle time `spring({ durationInFrames })` stretches to. |
| `series` | `(items: SeriesItem[]) => JSX.Element[]` | Lays `{ durationInFrames, offset?, component }` items end to end: each starts at the previous end plus its `offset` (negative overlaps). Returns one `<Sequence>` per item, to render where the series goes. A function rather than a `<Series>` tag, because a tag cannot read the props of its children. |
| `Easing` | `linear`, `quad`, `cubic`, `sin`, `exp`, `circle`, `bezier(x1,y1,x2,y2)`, `in(e)`, `out(e)`, `inOut(e)`, and the `Ease` curves `quart`, `quint`, `expo`, `bounce`, `back(s?)`, `elastic(bounciness?)`, `steps(n)` | Each takes a progress in `0..1`. `bezier` solves with fixed iteration counts; `x1` and `x2` must be in `0..1` (the solver inverts a monotone x) and the `y`s finite. |
| `spring` | `({ frame, fps, config?, from?, to?, durationInFrames?, delay?, velocity?, reverse?, durationRestThreshold? }) => number` | Closed-form damped spring. `reverse` plays it from `to` back to `from` over `durationInFrames`, or over its measured settle time. `durationRestThreshold` (default 0.001) is how close to `to` counts as settled when `durationInFrames` stretches it. Defaults: mass 1, stiffness 100, damping 10. `delay` frames wait at `from`; `velocity` is the starting speed in `to - from` per second. `durationInFrames` scales time to the spring's settle time and reaches `to` exactly from that frame on; `config.overshootClamping` holds the peak at `to`. Non-finite frame/fps/from/to/duration/delay/velocity/configuration values throw. |
| `stagger` | `(index, step = 1) => number` | `index * step`, for delayed entrances. |
| `seconds` | `(value: number, fps?: number) => number` | Frames in `value` seconds, rounded. Without `fps`, the frame rate of the composition whose body calls it; outside a body pass `fps`. Throws on a negative or non-finite value, and when no composition is rendering and `fps` is missing. |
| `ms` | `(value: number, fps?: number) => number` | Frames in `value` milliseconds, rounded. Same rules as `seconds`. |
| `random` | `(seed: string \| number) => number` | FNV-1a/mulberry32 draw in `0..1`; independent of `Math.random`. |
| `noise` | `(x, seed = 0) => number` | Smooth 1-D value noise in `-1..1`. |
| `delayRender` | `(label?: string) => number` | Holds the driver's ready gate until `continueRender(handle)`. The default timeout is 30 s (`--timeout SECONDS` on `render`, `still` and `frames` sets it) and fails the render with the open labels. A wait that only a timer can release advances the video clock to that timer; `continueRender` from a `requestAnimationFrame` callback also works. |
| `continueRender` | `(handle: number) => void` | Releases one handle. |
| `cancelRender` | `(message: string) => void` | Ends the render with `message` as its error. |

### Placing `series()`

Call `series()` where its result renders. Each item's `<Sequence>` reads the frame of the place it is made:

```tsx
// Right: called inline, inside the JSX where the series renders.
<Sequence from={30}>{series(items)}</Sequence>

// Wrong: called at the top of the component, then placed in a <Sequence>.
// The items' offsets count from this component's frame, not from the <Sequence>'s.
const parts = series(items);
<Sequence from={30}>{parts}</Sequence>
```

Types are exported for every prop and option: `CompositionProps`, `StillProps`, `SequenceProps`, `LoopProps`,
`SeamlessLoopProps`, `FreezeProps`, `AudioProps`, `VideoProps`, `ImgProps`, `AbsoluteFillProps`, `SeriesItem`, `VideoConfig`, `FrameInfo`,
`InterpolateOptions`, `Extrapolate`, `SpringConfig`, `SpringOptions`, `MeasureSpringOptions`, and
`AnimatedNode` (the type of `useAnimatedFrame()`), `Transition`, `TransitionItem`, `TransitionDirection`,
`TransitionShader`, `TransitionStyle`, `GlTransitionName` and `GlTransitionParams` (the transition types). `PlayerProps`, `PlayerController` and `AudioStatus` are exported from `supermotion/player`.

## Backgrounds and alpha

`background` is the color the scene is cleared to before anything draws. It takes any CSS color, `"transparent"`
included. Alpha is kept where the output format can hold it:

| output | alpha |
|---|---|
| PNG stills, PNG sequences | kept |
| `.mov` with `prores4444` | kept (`yuva444p10le`) |
| `.mov` with `hevc-alpha` (macOS, either encoder); `.mp4` with `hevc-alpha` (macOS, `--encoder ffmpeg` only) | kept, colour premultiplied |
| `.webm` with `vp9`, transparent or translucent background | kept (`yuva420p`) |
| JPEG, H.264, plain HEVC (`hevc`), ProRes 422 | dropped: the frame is composited over opaque black |

The painter clears to the background, so it is already in the frame: a translucent background shows over black at its alpha, once. A bad color fails the composition
with `ERR_MOTION_COMPOSITION`.

## Motion blur

```tsx
<Composition motionBlur={{ samples: 8, shutterAngle: 180 }} ... />
```

Frame `k` is the average of `samples` sub-frames at the times `(k + i / samples * shutterAngle / 360) / fps`, for
`i` from 0 to `samples - 1`: the shutter opens at the frame. `samples` is an integer from 1 to 64 and
`shutterAngle` is above 0 and at most 360 (default 180). It is off unless set. `supermotion render --motion-blur N
[--shutter DEG]` overrides the composition's setting, and `still` and `frames` take the same flags.

The last frame of the clip has no blur, because its shutter would show times after the clip's end. So a value that runs over
the whole clip, such as `interpolate(frame(), [0, 59], [0, 1])` in 60 frames, stays in its range. A composition of one
frame, such as a `<Still>`, keeps its blur.

The average is taken in linear light with premultiplied alpha, using fixed integer tables, so the frames do not
depend on the painter count.

The app sees the fractional frame. `useCurrentFrame()` returns `k + fraction`, `useAnimatedFrame()` follows it,
and native animations are evaluated at each sub-frame time. A counter shown as text needs `Math.floor(frame())`,
or it shows values such as `12.333`. `<Sequence>` ranges apply to the sub-frame times: a sub-frame is inside a
sequence when its time is inside the sequence's range. The last frame of a sequence is blurred, so a value that runs
over its frames goes a little past the end there.

A sub-frame that cannot be drawn, because a value leaves the range its prop takes or a list has no entry for `frame()`,
shows frame `k` itself. So a composition that renders without motion blur also renders with it, and an error in frame
`k` still fails the render.

Whole-number props of the 3D components are rounded in a sub-frame, so `grainSeed: frame()` has the whole frame's
number in every sub-frame.

`requestAnimationFrame` callbacks run once per sub-frame, so an animation driven by them advances at the sub-frame
rate. A render that starts late (`--frames 100..`) still steps frames 0 to 99 with every sub-frame before it paints,
so its frames equal those of a full render.

## Transitions

`transitionSeries(items)` lays items out as `series()` does, except that an item may enter over the one before it.
Its `transition` overlaps the two items by the transition's length: `durationInFrames`, or a `timing` of `linearTiming(...)` or
`springTiming(...)`. `transitionSeriesDuration(items, fps?)` returns the total length: the item durations less each overlap.
`fps` is needed for a spring timing. `useTransitionProgress()` gives an item its transition's progress, and an item's
`transition.overlay` is drawn over the cut while it runs. The types, timing, directions and the camera (`Camera`,
`CameraLayer`, `cameraPath`, `shake`, `KenBurns`, `Trail`, `EchoTunnel`, `MotionBlurTrail`) are described in
[the transitions reference](../skills/supermotion/reference/api.md).

| `transition.type` | entering item | leaving item |
|---|---|---|
| `"fade"` | opacity rises | opacity falls |
| `"slide"` | moves in from `direction` | moves out the other way |
| `"whip"` | moves in from `direction`, smeared along it | moves out the other way, smeared |
| `"light-leak"` | cross-fades in under a warm flare (`color`) that peaks half way; no `direction` | stays beneath |
| `"matte"` | revealed where the `matte` picture is dark first and light last (`softness` `0..1`, default `0.1`); no `direction` | stays beneath |
| `"wipe"` | revealed from `direction` by a clip box that grows, or a soft edge with `feather` | stays in place |
| `"zoom"` | scales from 0.5 up to 1 while fading in | scales from 1 up to 1.5 while fading out |
| `"push"`, `"slide-fade"`, `"blur"`, `"blur-slide"`, `"iris"`, `"circle-reveal"`, `"clock-wipe"`, `"blinds"`, `"barn-door"`, `"diagonal-wipe"`, `"flip"`, `"cube"`, `"none"`, `"dip-to-color"`, `"glitch"`, `"dissolve"`, `"ripple"`, `"swirl"`, `"burn"`, `"pixelate"` | see the reference | see the reference |
| a function `(progress, entering) => ViewStyle` | its style | its style |
| a `TransitionShader`, yours or from `glTransition(name, params?)` | drawn by its WGSL, over both scenes | drawn plain beneath it |

`direction` is `"left"` (the default), `"right"`, `"top"`, `"bottom"` or a corner such as `"top-right"`. `easing` maps progress from 0 to 1. A
transition may not be longer than either neighbour, and the two transitions on one item may not overlap. The first
item has no transition. Progress depends only on the frame, so a sub-frame of motion blur gives its own position.

`{ type: "matte", matte }` takes an image path or asset, a CSS gradient string, or a component such as
`() => <Logo />`. Its brightness orders the reveal, and its transparent parts count as black. The pass is twice the frame's
height, so a frame taller than 2048 pixels is rendered at a lower scale while it runs.

```tsx
const items = [
  { durationInFrames: 40, component: () => <Intro /> },
  { durationInFrames: 40, transition: { type: "slide", durationInFrames: 12, direction: "top" }, component: () => <Body /> },
];
<Sequence>{transitionSeries(items)}</Sequence>; // the composition's durationInFrames is transitionSeriesDuration(items)
```

### Your own shader transition

`type` also takes a `TransitionShader`: `{ name, source, params?, author?, licence? }`. The source is a
`fn shade(uv)` program where `sample_from(uv)` is the outgoing scene, `sample_to(uv)` the incoming one and `nsh.progress`
runs 0 to 1. `params` fills the `struct Uniforms` the source declares: every member needs a value of its type, and a
missing, misspelled or wrongly typed one fails the render.

```tsx
const wipe: TransitionShader = {
  name: "step-wipe",
  source: `fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), step(uv.x, nsh.progress)); }`,
};

{ durationInFrames: 40, transition: { type: wipe, timing: linearTiming({ durationInFrames: 20 }) }, component: () => <Body /> }
```

The program runs on the incoming scene, so the outgoing one is read from what is behind it, and the background behind
the series is part of it. Inside a parent with opacity, a filter, a blend mode or a mask, only what that parent draws is
part of it. Where the program returns transparent pixels, the outgoing scene shows through. The render fails when the
source does not compile or reads `nsh.time`; a shader transition takes no `direction`.

### Ready-made shader transitions

`glTransition(name, params?)` returns one of 41 shaders from the
[gl-transitions](https://github.com/gl-transitions/gl-transitions) collection as a `TransitionShader`:

```tsx
{ durationInFrames: 60, transition: { type: glTransition("Shatter", { shards: 5 }), durationInFrames: 30 }, component: () => <Body /> }
```

The first frame of a transition is the outgoing scene and progress 1 is the incoming one. Parts that a shader leaves empty,
such as the space behind `Doorway`, are black. An unknown name or param fails the render and
names the nearest one; so does a value out of range, with the range. The names and their params are in
[the effects reference](../skills/supermotion/reference/media-fx.md); the authors and licences are in `NOTICE.md` and in
`supermotion show gl:Shatter`. The shaders are bundled only into a video that imports `glTransition`.
`scripts/gl_transitions.py <crate folder>` writes them from the crate's sources and
lists the ones that were tried and left out, with the reason.

## Captions

```tsx
import { Captions, parseSrt } from "supermotion";

const words = parseSrt(`1
00:00:00,500 --> 00:00:02,000
Every word lights up`);

<Captions words={words} maxWords={4} activeStyle={{ color: "#f472b6" }} />;
```

- `parseSrt(text)` and `parseVtt(text)` read subtitles into words, `{ text, startMs, endMs }`. A cue's time is shared out
  by the length of its words; inline WebVTT times (`<00:00:01.500>`) are exact. A subtitle file cannot be imported, so
  paste its text, or pass the words in a `--props @data.json` object.
- `captionPages(words, { maxWords, maxGapMs, maxEm })` groups words into pages (4 words and 600 ms unless given; `maxEm` caps a page's width in em).
- `<Captions>` takes `words`, `mode` (`page`, `word`, `highlight`, `karaoke`, `reveal`, `pop`, `pill`), `preset` (`bold`,
  `clean`, `news`, `neon`, `tiktok`, `glass`), `placement`, `safeArea`, `maxLines`, `maxWords`, `maxGapMs`, `offsetMs` (positive shows the
  captions later), `style`, `wordStyle`, `activeStyle`, `spokenStyle`, `upcomingStyle` and `renderWord`. The default is the
  page mode with the bold preset: white with the spoken word in yellow, 64 points tall when the shorter side is 1080, at
  the bottom, counting time from its `<Sequence>`. Arabic and Hebrew pages run right to left. Han and Kana characters are
  one word each, with closing punctuation kept on the character before it; a run of them counts as one word for
  `maxWords`. Word mode shows one word at a time, and no mode reflows a line as its active word moves.
- `<CueText>` shows cues timed in frames, `{ from, to, text, words? }`, one at a time: `mode` is `plain`, `karaoke` (words
  stay lit in `activeColor` once spoken), `word` or `pop` (the spoken word is lit, and `pop` also scales it). Without
  `words` a cue's time is shared out by word length. It takes `style` and `outline`, and is what the studio's Copy TSX
  writes for a caption layer.
- `chunkCaptions(words, { maxChars, maxMs, gapMs })` groups words into cues, `serializeSrt(cues)` and `serializeVtt(cues)`
  write them, and `captionsFromWhisper`, `captionsFromOpenAi` and `captionsFromElevenLabs` read speech-to-text JSON. See
  `skills/supermotion/reference/audio-captions.md`.

## Subtitle tracks

`supermotion render main.tsx -o out.mp4 --subtitles eng=en.srt --subtitles fra=fr.vtt` adds subtitle tracks a viewer
can switch on. Codes are three letters and files are SRT or VTT. `.mp4`/`.mov` hold `mov_text`, `.webm` `webvtt`,
`.mkv` `srt`. ffmpeg copies picture and sound into the finished file, so it is needed with `--encoder native` too.
`--frames` and `hevc-alpha` are refused. In Rust, set `RenderJob::subtitles` to `nsh_media::SubtitleTrack` values.

## Voice

Narration reads the WAV and timings that `supermotion voice` writes (see [voice](../skills/supermotion/reference/audio-captions.md)).

| export | signature | behaviour |
|---|---|---|
| `<Narration>` | `timings: VoiceTimings`, `src: string`, `volume?`, `fadeIn?`, `fadeOut?`, `pan?`, `pitch?`, `lowpass?`, `highpass?`, `eq?`, `compress?`, `reverb?`, `children` | Plays the WAV once from the frame it is placed at and gives `children` the scenes. `playbackRate` throws: the scene windows are timed at 1x. |
| `<NarrationScene>` | `id: string`, `children` | Mounts its children only in the window of scene `id`, as a `<Sequence>`. Needs a `<Narration>` above it. |
| `useScene` | `(id: string) => { from: number; durationInFrames: number }` | The scene's window in frames, inside a `<Narration>`. |
| `sceneSequence` | `(timings, fps, { pad? }) => { id, durationInFrames, offset }[]` | One series item per scene; `pad` adds frames to each. Pass the items to `series()`. |
| `narrationDuration` | `(timings, fps) => number` | Whole frames, rounded up; returned from `calculateMetadata`. |
| `narrationWords` | `(timings) => CaptionWord[]` | The words for `<Captions words={...}>` in the same composition. |

Types: `VoiceTimings`, `VoiceSceneTiming`, `SceneWindow`, `SceneSlot`, `NarrationProps` and `NarrationSceneProps`.

`visemes(words)` turns caption words into mouth cues, `{ fromMs, toMs, shape }`, from their spelling (English rules;
other languages are rough). `mouthWeights(cues, frame, { fps, blend? })` gives the frame's weight of each shape:
`rest`, `open`, `wide`, `round`, `closed` and `teeth`. `blend` is in frames (default 2). Types: `MouthShape`,
`VisemeCue`, `MouthWeights` and `MouthWeightsOptions`. `supermotion lipsync vo.wav -o cues.json` writes the cues a
Rhubarb Lip Sync you installed hears in a recording; import its `cues` instead. `--language de` uses Rhubarb's
`-r phonetic`, which any language but English needs, and `--script words.txt` tells it the words spoken. See `skills/supermotion/reference/audio-captions.md`.

## Audio analysis

```tsx
import { BeatPulse } from "supermotion";

<BeatPulse src="assets/groove.m4a" size={160} style={{ position: "absolute", left: 96, top: 80 }} />;
```

- `useAudioData(src, { bands? })` returns an accessor of `AudioData`; `at(frame)` gives the `volume` (RMS),
  `peak` and `bands` of any frame of the file, each 0 to 1. `bands` is 1 to 64 (default 32).
- `useBeats(src)` gives `bpm`, `beats` (seconds), `beatAt(frame)` and `pulse(frame, decay?)` for the steady beat, and
  `onsets` (seconds), `onsetAt(frame)` and `onsetPulse(frame, decay?)` for every hit in the file. `beatAt` and
  `onsetAt` give the index of the last one at or before the frame, -1 before the first. The pulses are 1 on a hit and
  fall by `exp(-decay * seconds)`.
- `useSilences(src, { threshold?, minSeconds? })` returns the quiet spans as an accessor.
- `<Spectrum>` (`kind`: `bars`, `line`, `circle` or `mirror`), `<Waveform>`, `<VolumeMeter>` and `<BeatPulse>`
  draw them; `style` sets the canvas size and, on `<BeatPulse>`, its position.
- Decoding needs `ffmpeg`. Sounds longer than 20 minutes fail the render. The limits and the beat tracking are in
  `skills/supermotion/reference/audio-captions.md`.

## Sound effects

```tsx
import { Audio, Sequence, sfx } from "supermotion";

<Sequence from={30}>
  <Audio src={sfx("impact", { seed: 2, seconds: 0.8 })} />
</Sequence>;
```

`sfx(name, { seed?, seconds? })` returns a source string such as `sfx:impact?seed=2&seconds=0.8`. The sound is
generated as a mono 48 kHz WAV; no file is needed. Names: `whoosh`, `impact`, `tick`, `click`, `pop`, `ding`,
`riser`, `braam`. A wrong name, seed or length fails the render. Where each one is loudest, and the
`supermotion audio sfx` command, are in `skills/supermotion/reference/audio-captions.md`.

## Blocks

```tsx
import { Badge, LowerThird, StatCard, TitleCard } from "supermotion";

<TitleCard title="Launch day" subtitle="Ready in one file" eyebrow="NEW" durationInFrames={90} />;
<LowerThird name="Ada Lovelace" title="Analytical engine, 1843" durationInFrames={90} />;
<StatCard value={12840} suffix="+" label="Frames per minute" />;
```

Ready-made pieces with one theme object (`accent`, `foreground`, `background`, `fontFamily`): titles, lower thirds, cards,
stats, lists, a countdown, a progress bar, device frames, a cursor and connector, chat, notifications, a QR code and more.
Each takes `durationInFrames` and fades out over its last 12 frames. `skills/supermotion/reference/blocks.md` lists every
export, its props and its limits.

## Shaders

A WGSL program draws a view's box, filters its children, or changes between two pictures. The components come from
`nsh`, and the program is the NSH shader language (`fn shade(uv: vec2f) -> vec4f`; `nsh.size`, `nsh.time`,
`nsh.scale`, `nsh.progress`, `nsh.overflow`; `struct Uniforms` set by name through `uniforms`).

| Component | Draws | Reads |
|---|---|---|
| `Shader` | the box, under its children | the built-ins and uniforms |
| `ShaderEffect` | its children, through the program | `sample_content(uv)`, `sample_backdrop(uv)` |
| `ShaderTransition` | its children change when `value` changes, for `duration` ms (300) | `sample_from(uv)`, `sample_to(uv)`, `nsh.progress` |
| `ScreenEffect` | the whole frame, over everything | `sample_content(uv)` |
| `ScreenTransition` | the whole frame changes when `value` changes | `sample_from(uv)`, `sample_to(uv)` |

`nsh.time` is seconds since the program mounted (stopped while `paused`); a program that does not read it is still and
its frames are not drawn again. `nsh.progress` is `progress` (a number, or an animated value) for an effect. An effect
draws `maxSampleOffset` points beyond its box, and so does its picture. A fill is clipped to its box.

```tsx
import { mount, Shader, ShaderEffect, View } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

const WAVE = `
struct Uniforms { color: vec4f }
fn shade(uv: vec2f) -> vec4f {
  let wave = 0.5 + 0.5 * sin(uv.x * 12.0 + nsh.time * 4.0);
  return uniforms.color * wave;
}`;

const INVERT = `fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(1.0 - c.rgb, c.a); }`;

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Shader source={WAVE} uniforms={{ color: "#3366ff" }} style={{ position: "absolute", left: 0, top: 0, width: 640, height: 120 }} />
      <ShaderEffect source={INVERT} style={{ position: "absolute", left: 0, top: 160, width: 640, height: 120 }}>
        <View style={{ width: 640, height: 120, backgroundColor: "#ff8800" }} />
      </ShaderEffect>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="shaders" width={640} height={320} fps={30} durationInFrames={60} component={Scene} />);
```

Behaviour:

- Each frame is rendered at the composition's pixel scale (`--scale` multiplies it). A frame larger than 4096 pixels a side
  is rendered at a lower scale and stretched over the box.
- `ShaderEffect` and `ScreenEffect` read their children (or the whole frame) as premultiplied pixels. Their output replaces
  the children; the box's own background stays underneath.
- `sample_backdrop` reads the pixels of the surface behind the box before the box draws, in their place when the box or a
  parent is scaled or rotated. It does not see content inside an enclosing opacity or filter layer.
- `onReady` fires once per source, before the next frame is built; a change it makes shows from that frame on. A program
  the GPU refuses fails the render.
- A program that does not compile is reported as a warning and its view shows its children; a program the GPU refuses,
  or uniforms that do not fit the program, fail the render with `ERR_RENDER_SHADER`.

## Effects

`import { Effects, Layer, Fx, Glass, Reveal, ClipTo, Plasma, Confetti } from "supermotion"`: compositing layers, effects and generative layers, all a
pure function of the composition frame (`useCurrentFrame()`, read inside JSX).

- `<Layer clip? matte? filters? outline? blend? opacity? style?>children</Layer>` unifies clipping, masking, filtering, compositing and outer outlines (`inner -> clip -> matte -> filters -> outer`):
  - `clip`: `{ kind: "inset", top?, right?, bottom?, left?, radius? }`, CSS `"inset(...)"` / `"none"`, `{ kind: "rect", ... }`, crisp `{ kind: "circle" | "ellipse", ... }` (CPU Skia), or feathered circle/ellipse, `PathData`, or SVG path (`{ kind: "path", d, fillRule?, feather?, box? }`, WGSL `ShaderEffect` up to 240 flattened segments).
  - `matte`: CSS gradient string (CPU `maskImage`), or JSX element, image asset/path, `{ element | src | gradient, mode?, invert?, fit? }` (`mode`: `"alpha" | "luminance" | "luma"` via stacked WGSL `ShaderEffect`); another key throws.
  - `filters`: CSS filter string, filter object (`blur`, `brightness`, `contrast`, `saturate`, `grayscale`, `sepia`, `invert`, `opacity`, `hueRotate`, `dropShadow`), `Fx` builder `Effect`, or an array; pure CSS steps stay on CPU and WGSL steps delegate to `<Effects>`.
  - `outline`: `{ color?, width?, offset?, style? }` drawn on the outer `<View>` outside `clip`, `matte` and `filters`.
  - `blend`: CSS `mixBlendMode`; `opacity`: finite `number | AnimatedNode`.
  - Keep structural modes (`clip` family, `matte` branch, CPU vs WGSL `filters`) fixed at mount while animating parameters. Types exported: `LayerProps`, `LayerClip`, `LayerClipLength`, `LayerMatte`, `LayerMatteMode`, `LayerMatteObject`, `LayerImageFit`, `LayerFilters`, `LayerFilter`, `LayerFilterObject`, `LayerDropShadow`, `LayerOutline`, `LayerOutlineStyle`, `LayerBlendMode`, `LayerPoint`.
- `<Effects chain={[Fx.blur(4), Fx.tint({ color, amount })]} style?>` runs its children through the chain in order; `[]`
  draws them unchanged. `Fx.custom({ source, uniforms? })` runs your own WGSL program as one pass: `fn shade(uv)` reads the
  layer with `sample_content(uv)`, and `uniforms` (numbers, colors or lists, read from the frame to animate) fill the
  `struct Uniforms` it declares, one value of the right type for each member. A source that does not compile or reads
  `nsh.time`, and a missing, misspelled or wrongly typed uniform, fail the render. `map: () => <Img src={noise} />` draws
  a second picture in a box the size of the layer, read with `sample_map(uv)`. The pass is then twice the layer's
  height, so a layer taller than 2048 pixels passes the 4096 limit and is rendered at a lower scale.
  `Fx.displace({ map, x, y })` pushes pixels by the map's red (sideways) and green (up and down), by up to `x` and `y`
  pixels: full red or green pushes right or down, none pushes left or up, and 128 or a transparent map leaves them. `Fx.turbulentDisplace` bends a layer and `Fx.roughenEdges` breaks up its edges with seeded noise that changes
  with the frame. `Fx.grow`, `Fx.shrink`, `Fx.outline` and `Fx.edgeGlow` follow the layer's transparency. `Fx.lens`, `Fx.pinch` and `Fx.shockwave` warp it. `Fx.gradientMap` recolours by brightness `Fx.colorReplace` swaps one colour `Fx.crosshatch` draws the layer in pencil strokes and `Fx.kuwahara` paints it in flat patches. `Fx.ascii` redraws it as characters. `Fx` has 66 builders: CSS filters where one exists, WGSL passes otherwise, neighbouring colour
  steps fused into one pass. Option values read from the frame animate; the chain's shape is fixed at mount. `<Effects linear>`
  makes `Fx.blur`, `Fx.bloom`, `Fx.directionalBlur` and `Fx.zoomBlur` average real light; it is off by default and needs a GPU adapter.
- `<Glass blur? saturate? radius? tint? edge?>`, `<Reveal kind start? durationInFrames? softness? easing?>` (12 kinds,
  `RevealKind`), `<ClipTo circle | rounded | path box? feather?>` (`path` takes the whole SVG path grammar and several outlines).
- Fills: `Plasma`, `Starfield`, `Aurora`, `Voronoi`, `LightRays`, `DotGrid`, `MeshGradient`, `AnimatedGradient`,
  `Waves`, `NoiseFill` (`colors` of one to four, `speed`).
- `Fire`, `Smoke`, `Clouds` (`colors`, `speed`, `scale`, `density` `0..1`, `seed`): transparent where empty, so they layer
  over content; they need a GPU adapter.
- Particles on `Canvas`: `Confetti`, `Snow`, `Rain`, `Sparks`, `Bubbles`, `Fireworks`, `Embers` (`count`, `seed`, `speed`).

The builders, their options and the WGSL details are in [media-fx.md](../skills/supermotion/reference/media-fx.md).

## Morph

`import { MagicMove, TextMorph, CrossMorph, Flip, CountFlip, Ticker, Marker, ZoomTo, FocusBox, Scrolly, Parallax, LogoGrid, DeviceShowcase } from "supermotion"`: motion between the states you give. Boxes, glyphs and cards move between explicit states, and every export is a pure function of the frame. Props, defaults and limits are in [api.md](../skills/supermotion/reference/api.md#morph--state-transitions).

## Fonts

Text is drawn with the bundled faces and with the fonts the composition registers. The bundled
families are Inter (400, 600, 700), JetBrains Mono (400, 700), Newsreader (400, 400 italic, 600), Oswald (700) and Space Grotesk (500, 700). System fonts are not used unless the render asks for them.

- `import Brand from "./fonts/Brand.ttf"` evaluates to the family name in the file. The font is
  registered before the first frame. `.ttf`, `.otf`, `.woff` and `.woff2` files are accepted.
- `registerFont(url)`, from `nsh`, registers a font while the composition runs (`url` is an `asset:/` file of the
  app). Frames from the frame that mounts the call use the font.
- `loadFont(family, { weights?, italic? })`, `useFont` and `loadFontFile(src)`, from `supermotion`, register a font by name: the app's `fonts/` folder, then the installed fonts, then Google Fonts with `--allow-network`. The render stops with the family and the places it looked when none has it. See [review.md](../skills/supermotion/reference/review.md#4-bundled-ofl-fonts--remote-media).
- A family usually ships as several files. Files registered under one family name are its faces: the
  weight and the style pick one, and a weight with no face takes the nearest one. Bundled Inter has
  400, 600 and 700, so 500 takes 400 or 600, 800 takes 700, and `italic` slants the upright face.
- Family names match case-insensitively. `monospace` and `ui-monospace` draw JetBrains Mono. `serif` and `ui-serif` draw Newsreader. `sans-serif`, `system-ui`, and an unset family draw Inter. An unknown family draws Inter and
  prints one warning per family on stderr.
- `fontFamily` takes a CSS list, such as `"Brand, 'Noto Sans SC', sans-serif"`. The names that resolve
  are used in list order (`monospace` stands for JetBrains Mono, `serif` for Newsreader, and the other generics for Inter), then the registered families,
  then Inter, then the other bundled families; a character none of them has is drawn with the machine's fonts, and one warning names the first. A name that resolves to nothing is
  warned about only when no other name in the list resolves.
- A registered font with colour glyphs, such as Noto Color Emoji, draws every emoji whatever `fontFamily` says, and other
  characters only after all other registered and bundled families. An emoji is a character that Unicode shows in colour by
  default, or one followed by U+FE0F; U+FE0E keeps it plain.
- A variable font takes the requested weight as its `wght` axis, so 500 and 700 draw different outlines. Its
  `opsz` and `slnt` axes keep their defaults.
- A TrueType collection registers its first font only.
- A registered face of a bundled family, such as Inter, comes before the bundled faces: at the same weight
  and slant it replaces the bundled face. Two registered faces with the same family, weight and slant:
  the first registered one wins.
- Engine and painters follow one rule: a frame draws with exactly the fonts registered before it, so a
  frame before a registration keeps the fallback it had.
- `--system-fonts` on `render`, `still` and `frames` adds the installed system fonts after the
  registered and bundled ones, for unknown families and for characters none of them has. Renders then
  depend on the machine they run on, so the CLI prints a note when it is on.

```tsx
import Brand from "./fonts/Brand.ttf";
import "./fonts/Brand-Bold.ttf";

<Text style={{ fontFamily: Brand, fontWeight: "700", fontSize: 48 }}>Brand</Text>;
```

## 3D scenes

`Scene3D` takes `godRays` (beams from the backdrop around a light; `GodRays3D`) and `dof.blades`, `dof.bladeRotation` and `dof.squeeze` shape the out-of-focus blur (`Dof3D`); see `skills/supermotion/reference/three.md`.

`Scene3D`, `Mesh`, `Group3D`, `Light`, `Surface3D`, `Water3D`, `Line3D`, `LineSegments3D`, `ContactShadows3D`, `Text3D`, `projectToScreen`, `orbit`, `turntable` and `materials` draw a 3D scene per frame with `supermotion-3d`: on the GPU when the GPU painter paints the frame (`--renderer gpu`, or `auto` on a frame that shows a scene), otherwise with its CPU rasterizer. Either way a frame is the same bytes at any painter count on one machine; GPU and CPU frames are close, not byte-identical (see the reference page for what differs across machines). Every prop takes a value or a function, and `rotation={[0, frame(), 0]}` animates the same as `rotation={() => [0, frame(), 0]}`; props that do not change are built once.

Textures take `wrap` (`repeat`, `clamp`, `mirror`) and `filter` (`linear`, `nearest`), materials `alphaMode` (`auto`, `opaque`, `mask` with `alphaCutoff`, `blend`), lights `penumbra`, `distance` and `shadowBias`, `post` takes `halation` and `halationThreshold`, and `shaderMaterial` takes `vertexWgsl` (GPU only). `surfaceMaterial` changes the surface of a lit material with WGSL (GPU only). `material={{ matcap }}` paints a mesh from a picture of a lit ball. `projection: "triplanar"` with `projectionScale` maps a mesh that has no UVs. A spot `Light map` throws an image or, with `map="caustics"` and `mapTime`, a moving water-light pattern. `material={{ bumpMap, bumpScale }}` fakes relief from a grey height image, and `<Mesh decals>` lays up to 16 pictures on a surface. `cut` slices a mesh with convex tools and fills the cut faces, and `deform` bends a mesh or a whole `Group3D`, by formulas or by a baked jelly. `<Mesh src>` reads glTF/GLB, OBJ, STL and PLY and takes `materialOverrides` and `nodeOverrides`, keyed by part, material or node name or by part index, `variant` for `KHR_materials_variants`, `lights` for the lights in the file, and `animations` to crossfade and layer clips. `camera={{ src, camera }}` uses a camera of the file, and `useModelInfo(src)` returns a getter of its clips, variants, cameras, sizes and bounds. Children of a `<Mesh src>` follow the model, `<Group3D node>` puts them on one of its nodes, `hide` and `only` pick the nodes that are drawn, and `useModelPose(src, posing)` returns a getter of the node matrices. `materials.glass` refracts on both renderers. `Scene3D output` draws depth, normals, object ids or a matte in place of the picture, picked by `objectId`. `Scene3D outputs` names several of these for one draw, and `<SceneOutput of="name" />` inside the scene shows one. `lightGroup` on an object with `only` or `except` on a `Light` says which objects a light reaches. `watch` on a `Mesh` or `Group3D` names a subject that `check` measures and `supermotion frame` finds cameras for. `quality={{ mode: "path" }}` path traces the scene, on the graphics card where it can and on the CPU otherwise, with `denoise` to smooth the grain and `caustics` for light focused by solid glass. The exports, their props and the geometry arguments are in [three.md](../skills/supermotion/reference/three.md).

`GroupLook3D` and `RegionLook3D` put one effect look on some objects, or inside a disc or ball in the world, and another on the rest. `Ink3D` draws lines over a scene, `Portal3D` pairs of doors (with `carry` for what walks through), and `faceRig` a talking, blinking face as a texture for one part of a model. `shake3`, `Shake3D` and `cameraPath3D` move the camera, `Trail3D` leaves a ribbon behind a moving edge and `hitStop` holds time at a hit. Each scene helper takes the `Scene3D` settings as `scene` and the objects as children, and draws the scene several times. See Section 9 of [three.md](../skills/supermotion/reference/three.md).

`supermotion-3d` decodes glTF textures from PNG, JPEG, WebP and KTX2 (embedded GLB `bufferView` images, `data:` URIs and files beside the model via `load_gltf_from_path`, or via `load_gltf_asset_with`, which takes the function that reads them; `gltf_external_files` lists them and `resolve_gltf_file` refuses a path outside the model's folder and the app) as well as PNG, JPEG and WebP textures on `material.map` (both `data:` URIs in `supermotion-3d` and resolved asset/file paths in `ThreeScenes`' `Loader::texture` via `Texture::from_encoded`), applying glTF sampler wrap modes (`Repeat`, `ClampToEdge`, `MirroredRepeat`), filters (`Linear`, `Nearest`) and `alphaMode` (`Auto`, `Opaque`, `Mask { cutoff }`, `Blend`). `load_gltf_asset` parses a model into a `ModelAsset` whose `evaluate(clip, time, looping)` poses its node TRS clips (`LINEAR` with slerp, `STEP`, `CUBICSPLINE`) and skins (linear-blend skinning) at any time, looping into `[0, duration)` or clamping. `load_model_asset_with` does the same for OBJ, STL and PLY too. `pose(&Posing)` blends weighted and additive `ClipLayer`s, applies node overrides and picks a variant; `posed_lights` and `posed_camera` return the lights and a camera in that pose, `info()` the names and sizes, and `warnings()` the fields that are not drawn. `Assets::model_asset` hands the scene JSON a model, and `supermotion` caches one `Arc<ModelAsset>` per `src`. Its `FontBook` (`register_bytes`, `register_named`, `load_file` backed by `skrifa`) and `text_contours` / `text_mesh` support multiline text (`\n`, `line_height`, `align`) and custom TTF/OTF fonts in `supermotion-3d`; TSX `<Text3D>` and `three-text` support multiline strings (`lineHeight` default `1.25`, `align`: `"left" | "center" | "right"`), registered families via `font` / `fontFamily`, local/asset font files via `fontPath` / `fontSrc`, and inline base64 / `data:` URIs via `fontData`.

## WebGPU canvases

`import { Canvas, useCanvasRef } from "nsh-webgpu"` works in a composition without installing anything: the build bundles
[nsh-webgpu](https://github.com/SuperNSH/webgpu) (`=0.4.0` from crates.io) and puts `navigator.gpu` and the `GPU*` globals in
place. In a render, `Canvas` is headless. `ref.getContext("webgpu")` returns a context sized to the canvas box times
`--scale`, `configure`, `getCurrentTexture` and `present` work as in a browser, and the frame a render shows is the last
one presented when the composition's frame settles. Draw in an `effect` that reads `useCurrentFrame()`, and hold the first
frame with `delayRender` until `requestDevice` resolves. `drawFrame` stands for your own encode-and-submit code:

```tsx
const canvas = useCanvasRef();
const frame = useCurrentFrame();
const device = signal<GPUDevice | null>(null);
const handle = delayRender("webgpu device");
void navigator.gpu.requestAdapter().then((adapter) => adapter!.requestDevice()).then((ready) => {
  device.set(ready);
  continueRender(handle);
});
let context: GPUCanvasContext | null = null;
effect(() => {
  const gpu = device(), target = canvas.current, now = frame();
  if (!gpu || !target) return;
  if (!context) {
    context = target.getContext("webgpu")!;
    context.configure({ device: gpu, format: navigator.gpu.getPreferredCanvasFormat(), alphaMode: "premultiplied" });
  }
  drawFrame(gpu, context.getCurrentTexture(), now);
  context.present();
});
return <Canvas ref={canvas} style={{ width: 1920, height: 1080 }} />;
```

- `getPreferredCanvasFormat()` is `rgba8unorm` in a render. `bgra8unorm` and the `-srgb` variants also draw; other
  formats fail the frame.
- On macOS (Metal) `requestDevice` returns the device Skia Ganesh paints with. With `--renderer gpu`, or `auto` on a
  frame that shows a canvas, the painter draws an `rgba8unorm` canvas from its texture with no readback. The CPU painter, and
  every other format, read the frame back once. On Vulkan the canvas gets its own device and is always read back.
- Canvas frames count as premultiplied: an `opaque` canvas should write alpha 1.
- A frame is a function of the frame index only if the drawing is. GPU output can differ between GPUs by a rounding step; it
  does not differ between runs or `--concurrency` values.

## Determinism

- `Math.random` is replaced by a seeded xorshift32 before the bundle runs; `<Composition seed>`
  reseeds it. `Date.now()` starts at `2023-11-14T22:13:20Z` (`1700000000000`) and follows the manual
  video clock, and locale/time zone are pinned to `en-US`/`UTC`.
- `crypto.getRandomValues` and `crypto.randomUUID` are not deterministic: the render does not seed them, so a frame that
  uses them differs from run to run. Use `random(seed)` for repeatable values.
- A frame must be a function of the frame index. Imperative JS state that advances per rAF (`n += 1`)
  is not frame-pure and will differ from a re-render at a different frame.
- Reading `useCurrentFrame()` outside a JSX expression silently freezes at frame 0.
- Text depends only on the bundled faces and the fonts the composition has registered by that
  frame. Characters none of those have are drawn with the machine's fonts, after a warning.
- The painter count never changes pixels. The same input produces byte-identical frames at any
  `--concurrency`.
- `performance.now()` and `Date.now()` follow the video clock. A `delayRender` released by a timer
  advances that clock to the timer (the gate is app time; later frames stay exactly one frame apart); a
  release that waits on real work shifts it by the real wait; the renderer's preload hook never moves it.
  Avoid timers whose firing frame matters when a gate may hold the frame.

## Rust API

The binary is a thin layer over the library:

```rust
use supermotion::{RenderJob, render};

let mut job = RenderJob::new("video.tsx", "out.mp4");
job.frames = Some(supermotion::FrameRange::new(0, 59)?.into());
let summary = render(&job, |progress| eprintln!("{}/{}", progress.done(), progress.total))?;
```

- `RenderJob`: `entry`, `composition`, `output`, `codec`, `crf`, `bitrate`, `hardware`, `backend`, `frames`,
  `concurrency`, `scale`, `props`, `frame_hashes`, `motion_blur` (`None` uses the composition's setting),
  `system_fonts`, `fps` (overrides the composition's), `delay_timeout`, `cancel` (a `Cancel` handle), `encoding`
  (`Encoding`), `extensions`, `segments` (`Segments::Off` by default, `Segments::Count(n)` or `Segments::Auto`; the flag is described in the output reference), `timings` (optional JSON stage report path), `cache` (optional segment cache directory; see [the segment cache](architecture.md#the-segment-cache)) and `null_encoder` (`bool`, drains frames without invoking an encoder).
- `Extensions` (`Extensions::default()` is nsh/base; `with_ui_set` adds an app crate's `__nsh_native_module()`) on
  `RenderJob::extensions`, `StillJob::extensions`, `FramesJob::extensions` and `CompileOptions::extensions`: the UI sets an
  entry may import beyond nsh/base's.
- `ImageFormat` (`Png`, `Jpeg { quality }`, `WebP { quality }`) on `StillJob::format` and `FramesJob::format`; `Crop` on `StillJob::crop`;
  `every` and `frame_pattern` on `FramesJob`; `MotionBlur` (`samples`, `shutter_angle`) with `MotionBlur::new` for the bounds; `render_audio` for audio-only `.wav`/`.mp3`/`.m4a` output (`AudioSummary`).
- `RenderSummary`: `frames`, `painted`, `deduped`, `elapsed`, `fps`, `output`, `left_out` (native content and
  style effects the video does not draw, with how often).
- `StillJob` / `render_still`, `FramesJob` / `render_frames`, `compositions`; `CompositionMeta` (with `schema`, the
  props schema's JSON description, or `None`) is what `compositions` returns.
- `Driver` and `compile` are the lower-level pieces: one `LocalEngine` on a manual clock, stepped
  in order, returning the mount batches each frame. `Driver::set_props` overrides the composition's
  defaults, `Driver::set_ready_hook` holds frames while real work loads (it never moves the clock), and
  `DriverOptions { track_animations: false }` leaves the animation graph to the caller, which then calls
  `report_finished` with its own `Animator`'s finished list.

`render` returns `supermotion::Error`, whose `code()` is a stable `ERR_MOTION_*` (or the inner
`ERR_MEDIA_*` / `ERR_RENDER_*`); the codes are listed in [Errors](../README.md#errors).