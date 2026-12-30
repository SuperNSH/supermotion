# Media, Effects, Vector Shapes, WebGPU & Lottie

Video clips, animated images, CSS/WGSL effect chains, frosted glass, circular zoom loupes, layer mattes, SVG/path geometry, headless `nsh-webgpu` `<Canvas>`, Lottie playback, and the analytic glossy 3D jelly, liquid morph, glass HUD pill and blur-reveal type primitives. Every output is deterministic and pure in the composition frame.

## 1. Video, Images & Animated Images

Import local files (`import clip from "./assets/clip.mp4"`; `import photo from "./assets/photo.png"`). Remote `http(s)` URLs require `--allow-network`. Plain relative path strings on `<Img>` draw nothing; a file type the bundler does not import (`.apng`, `.avif`, `.mkv`, `.flac`, `.ogg`, `.opus`) is imported as its URL: `import anim from "./anim.apng?url"`. `<Img>`, `<Audio>` and `<Video>` also take `data:` URIs.

| Export | Signature | Notes |
|---|---|---|
| `Video` | `<Video src trimStart? trimEnd? playbackRate? muted? loop? reverse? freezeAt? resizeMode? toneMapping? = "auto" ...SoundProps style? />` | Native frame-by-frame decode (6-frame lookahead). `trimStart`/`trimEnd` in clip seconds. `playbackRate` may be a number or `(localFrame) => number` (function requires `muted` and finite `<Sequence>`). Sound is mixed unless `muted`, `reverse`, or `freezeAt`. With `reverse` and no `loop`, `trimEnd` may lie past the file: the last picture holds until the clip reaches it. `style.objectPosition` places the picture in its box. |
| `Img` | `<Img src style? />` | Displays an imported image (PNG, JPEG, WebP, AVIF, HEIC, SVG, or gzip-compressed `.svgz` up to 32 MB inflated) or `--allow-network` URL. SVG animation plays at the composition's time (see [Animated SVG](#animated-svg)). |
| `AnimatedImage` | `<AnimatedImage src trimStart? trimEnd? playbackRate? loop? = true reverse? freezeAt? resizeMode? style? />` | Plays `.gif`, `.webp`, or `.apng` using per-frame delays (muted). |
| `useMediaInfo` | `(src: string) => () => MediaInfo \| null` | Reads `{ duration, width, height, fps, hasAudio, hasVideo }` (`null` in live preview). |

Limits: `loop`, `reverse`, and function `playbackRate` require a finite `<Sequence>`. Constant `playbackRate * sequenceRate` must stay in `0.01..100` for unmuted clips. Never mount the same `const el = <Video />` JSX node twice — wrap in a component function or use `<Effects split={...}>`.

- **HDR and 10-bit clips:** `toneMapping="auto"` maps PQ, HLG and BT.2020 clips to SDR BT.709 (BT.2390 roll-off to 203 nits, from the file's stated peak or 1000 nits). `"aces"` and `"neutral"` use the `Scene3D` curves of the same names in place of the BT.2390 roll-off, with 203 nits as 1.0, so reference white shows darker than with `"auto"`. They change only clips that `"auto"` would map. `"none"` shows the stored numbers, which look flat and grey. 10-bit and 12-bit clips are dithered to 8 bits by pixel position, so gradients do not band. The output is always 8-bit SDR.
- **Small boxes:** a clip drawn at half its size or less is converted at 1/2, 1/4, 1/8 or 1/16 a side, chosen from the size it is drawn at in that frame. The codec still decodes every pixel. Clips with alpha or non-square pixels, and clips under perspective or inside a shader layer, stay at full size.
- **Without ffmpeg:** on macOS, H.264, HEVC and ProRes clips in `.mp4`/`.mov` decode through AVFoundation when ffmpeg and ffprobe are not both installed. Everything else (VP9, AV1, GIF, WebP, APNG, `.webm`, `.mkv`) and other platforms need ffmpeg.
- **AVIF and HEIC:** converted once to PNG in the media cache, with ffmpeg, or with `sips` on a Mac without ffmpeg. HDR stills are not tone mapped.

### Scroll a captured web page

`supermotion capture https://example.com -o site --width 800 --height 600 --full-page` writes `site/page.png`, the whole page (cut at 8192 px). It scrolls through the page before the screenshot, so lazy images and reveal-on-scroll content are in it. Import it and move it up inside a box that hides the overflow. Set `PAGE_HEIGHT` to the height that `capture` printed.

```tsx
import { mount } from "nsh";
import { AbsoluteFill, Composition, Img, interpolate, useCurrentFrame } from "supermotion";
import page from "./site/page.png";

const PAGE_HEIGHT = 2741;

function Scroll() {
  const frame = useCurrentFrame();
  const top = () => interpolate(frame(), [15, 105], [0, 600 - PAGE_HEIGHT], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <AbsoluteFill style={{ overflow: "hidden" }}>
      <Img src={page} style={{ position: "absolute", left: 0, top: top(), width: 800, height: PAGE_HEIGHT }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="scroll" component={Scroll} width={800} height={600} fps={30} durationInFrames={120} />);
```

### Preparing footage: `supermotion prep`

Run once, then import the result. Renders never run these filters.

- `prep slowmo clip.mp4 --factor 4 [--mode motion|blend] -o slow.mp4`: smooth slow motion, 2 to 8 times; no sound.
- `prep stabilize|denoise|deflicker clip.mp4 -o out.mp4`: steady a shaky clip, remove grain (`--strength light|medium|strong`), stop flicker.
- `prep scenes clip.mp4 -o cuts.json`: `cuts[].t` is each new shot's first frame in clip seconds. Start a sequence there with `from={Math.round((cut.t - trimStart) * fps / playbackRate)}`.
- `prep track clip.mp4 --point 640,360 [--point x,y] -o pin.json`: follows the patch around each pixel of the first frame taken. A lost point holds its place and the command says when. It follows movement, not turning or growing, and needs detail under the point: flat colour or a straight edge is lost at once.
- All take `--from`/`--to`, and need one for more than 10 minutes. Outputs are 8-bit SDR files without alpha.

### Pinning a label or a blur to a clip: `useTrackedPoint`

```tsx
import pin from "./pin.json";
const timing = { trimStart: 2, playbackRate: 0.5 }; // give <Video> the same values
const at = useTrackedPoint(pin, { ...timing, point: 0, width: 1280, height: 720 });
<View style={{ position: "absolute", left: at().x, top: at().y }}><Label /></View>
```

`useTrackedPoint(track: TrackFile, options: TrackedPointOptions): () => TrackedPoint`. Options: `width`, `height` (the video box), `point` (0), `trimStart`, `trimEnd`, `playbackRate`, `loop`, `reverse`, `freezeAt`, `resizeMode` (`"contain"`), `smooth` (false: the point holds while the picture holds). `x`, `y` are pixels inside the video box; `lost` is true from the frame the tracker lost it. `objectPosition` is not handled.

To blur a face, put a round `overflow: "hidden"` `View` at the point, and inside it a blurred `Layer` holding the same `<Video muted>`, shifted back by the view's left and top. `examples/features/track.tsx` does this. Check the frames: a lost or drifting point uncovers the face.

## 2. Effects, Frosted Glass, Loupe & Layer Compositing

| Export | Signature | Notes |
|---|---|---|
| `Effects` | `<Effects chain={Effect[]} split? splitSide? = "right" linear? style?>children</Effects>` | Runs `chain` in order (fuses neighbouring CSS filters and neighbouring WGSL colour passes). `split` (`0..1` or `() => number`) applies effects to one side of a horizontal wipe in a single pass with zero duplicate child decode (`splitSide`: `"right"` applies on `x >= split`, `"left"` on `x < split`). Keep chain step count and builder kinds fixed across frames while animating parameters. **Put `<Effects>` inside `<BrowserFrame>` around media only — never wrap window chrome.** |
| `Glass` | `<Glass blur? saturate? radius? tint? edge? style?>children</Glass>` | Frosted panel blurring what sits behind it, with a crisp `1px` top specular rim (`rgba(255,255,255,0.18)` on dark, `rgba(15,23,42,0.12)` on light). **Always place a luminous gradient, aurora, WebGPU shader, or lit 3D scene behind `<Glass>`** — never a pitch-black void. |
| `Loupe` | `<Loupe focusX focusY contentWidth contentHeight size? = 220 zoom? = 2.2 borderColor? borderWidth? = 3 crosshair? = true label? style?>children</Loupe>` | Circular magnified detail lens for product video and post-FX inspection, centering `(focusX, focusY)` at `zoom` magnification with a luminous rim, optional 4-tick crosshair, and label pill. Skips audio pre-pass so child `<Video>` audio is never duplicated. |
| `Layer` | `<Layer clip? matte? filters? outline? blend? opacity? style?>children</Layer>` | Unified compositing stack (`inner -> clip -> matte -> filters -> outer`). `clip`: `inset`, `rect`, `circle`, `ellipse`, or SVG `path` (with optional `feather` via WGSL). `matte`: CSS gradient, JSX element, or image in `"alpha" \| "luminance" \| "luma"` mode (`invert?`). `filters`: CSS string/object or `Fx` steps. `outline`: outside clip/matte/filters. `blend`: CSS `mixBlendMode`. Keep structural modes fixed after mount. |
| `Reveal` | `<Reveal kind start? durationInFrames? softness? easing? style?>children</Reveal>` | Soft wipe over `durationInFrames`. 12 kinds: `left`, `right`, `top`, `bottom`, `top-left`, `top-right`, `bottom-left`, `bottom-right`, `circle`, `ellipse`, `clock`, `split`. |
| `ClipTo` | `<ClipTo circle \| rounded \| path box? feather? style?>children</ClipTo>` | Masks by normalized `circle` (`0..1`), `rounded` radius (pt), or an SVG `path`: every command (`M L H V C S Q T A Z`, relative forms, compact arc flags) and several outlines, where an inner one cuts a hole (even-odd). Curves are flattened; a path of more than 320 points fails the render. |

### `Fx` Builders
- **Real light:** `<Effects linear chain={[Fx.bloom()]}>` makes `Fx.blur`, `Fx.bloom`, `Fx.directionalBlur` and `Fx.zoomBlur` average real light: colours are decoded from sRGB, mixed and encoded again, so a blur between red and green passes through yellow instead of a dark olive. Other builders and CSS filters are unchanged. It is off by default and fixed at mount. With it, `Fx.blur` is a shader pass, so it needs a GPU adapter, and it repeats the layer's border where the CSS blur fades it out.
- **Own program:** `Fx.custom({ source, uniforms? })` is its own pass. `source` is `fn shade(uv: vec2f) -> vec4f` reading `sample_content(uv)`; `uniforms` fills the `struct Uniforms` it declares. No `nsh.time` (pass the frame as a uniform); every member needs a value of its type; a source that does not compile, or a missing, misspelled or wrongly typed uniform, fails the render. Example: `Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(1.0 - c.rgb, c.a); }" })`. `map: () => <Img src={noise} />` adds a second picture, drawn in a box the size of the layer and read with `sample_map(uv)`; the pass is twice the layer's height, so above 2048 pixels tall it is rendered at a lower scale.
- **Displacement:** `Fx.displace({ map: () => <Img src={noise} />, x = 20, y = 20 })` pushes pixels by the map: red sideways, green up and down, by up to `x` and `y` pixels. Full red or green pushes right or down, none pushes left or up; 128 and transparent parts push nothing.
- **Turbulence:** `Fx.turbulentDisplace({ amount = 20, size = 120, seed = 1, speed = 1 })` bends the layer with seeded noise, by up to `amount` pixels, with bumps about `size` pixels apart; the noise takes a new shape `speed` times a second and 0 holds it still. `Fx.roughenEdges({ amount = 8, seed = 1 })` breaks up the edges of what the layer draws by up to `amount` pixels and leaves the inside as it was; its shape changes once a second. `seed` is a whole number from 0 to 100000.
- **Edges by transparency:** `Fx.grow(px = 4)` and `Fx.shrink(px = 4)` thicken or thin what the layer draws, one direction after the other, so corners stay square; where the layer's own border cuts the content, `Fx.shrink` leaves that side. `Fx.outline({ width = 8, color = "#ffffff" })` draws a round border behind the content. `Fx.edgeGlow({ width = 24, color = "#ffffff" })` draws a soft glow behind it that fades to nothing at `width`. All four reach at most 64 pixels, and only inside the layer's box, so leave that much room around the content.
- **Lens and warps:** `Fx.lens({ distortion = -0.2 })`, from -1 to 1, bends the whole layer: below 0 is barrel, which pulls the corners in and leaves them transparent, above 0 is pincushion, which pushes them out. `Fx.pinch(strength = 0.4)`, from -1 to 1, draws the middle circle of the layer towards its centre, or swells it below 0. `Fx.shockwave({ at = [0.5, 0.5], progress })` sends one ripple ring out from `at` (parts of the layer's width and height) to the farthest corner as `progress` goes from 0 to 1; at both ends the layer is unchanged.
- **CSS filters:** `Fx.blur(px = 4)`, `Fx.brightness(factor = 1.2)`, `Fx.contrast(factor = 1.2)`, `Fx.saturate(factor = 1.4)`, `Fx.hue(degrees = 90)`, `Fx.grayscale(amount = 1)`, `Fx.sepia(amount = 1)`, `Fx.invert(amount = 1)`.
- **Fused WGSL colour passes:** `Fx.tint({ color, amount })`, `Fx.duotone({ dark, light, amount })`, `Fx.temperature(amount = 0.3)`, `Fx.vignette({ strength, radius, softness })`, `Fx.chromaKey({ color, tolerance, softness })`, `Fx.posterize(levels = 6)`, `Fx.dither({ levels })`, `Fx.grain({ amount, size })`, `Fx.filmGrain({ amount = 0.08, size = 1.5 })` (midtone-weighted), `Fx.levels({ black, white, gamma, outBlack, outWhite })`, `Fx.vibrance({ amount = 0.5 })`, `Fx.scanlines({ opacity, period })`, `Fx.lightLeak({ color, intensity, speed, x, y, spread })`.
- **Grading:** `Fx.cdl({ slope, offset, power, saturation })` takes `[r, g, b]` triples (the ASC CDL: `(colour × slope + offset) ^ power`, then saturation; defaults `[1,1,1]`, `[0,0,0]`, `[1,1,1]`, `1`). `Fx.hsl({ hue: [190, 250], soft = 20, saturation = 0, lightness = 0, hueShift = 0 })` changes only hues in the range (degrees, clockwise, may wrap as `[350, 10]`; `soft` fades out past its ends; greys are left alone unless the range is the whole circle); `saturation` and `lightness` run `-1..1`, `hueShift` `-180..180`. Both can animate with the frame.
- **Curves:** `Fx.curves({ master, red, green, blue })` takes 2 to 16 `[x, y]` points in `0..1` per curve, `x` rising. The curve passes through every point without overshooting and is flat past the ends; `master` runs first, then the channel's own. It is its own pass, and the points must stay the same on every frame.
- **Keying:** `Fx.key({ color = "#00ff00", tolerance = 0.15, softness = 0.1, despill = 1 })` removes a screen colour. Pass the screen's own `color`, read from a frame of the footage. It compares each pixel's shares of red, green and blue with the key's, so a darker copy of the colour goes too, but a paler or greyer one stays: with the default, `#00d000` is removed and `#00b140` and `#40c040` are not. `despill` takes that colour's glow off what stays (the key's strongest of red, green or blue is held down to the other two). It does the same to a screen that was not removed, so a screen that turns grey or dark teal means the wrong `color`. `Fx.lumaKey({ low = 0, high = 0.1, invert = false })` removes dark pixels: clear below `low`, solid above `high`. `Fx.matteChoke({ shrink = 0, feather = 0 })` moves the cut-out edge in by `shrink` pixels (negative grows it, painting the old edge and the new band with the solid colour just inside; to 32 either way) and softens it by `feather` pixels; put it after a key. All can animate with the frame.
- **Looks:** `Fx.gradientMap(["#000000", "#ff0066", "#ffffff"])` recolours by brightness: 2 to 8 colours spread evenly from black to white, alpha kept. `Fx.colorReplace({ from, to, tolerance = 0.15 })` moves pixels within `tolerance` of `from` (distance in red, green and blue, each `0..1`) towards `to`; a lighter or darker copy of the colour stays lighter or darker, and the change fades out over the next 0.05. `Fx.crosshatch(spacing = 8)` turns the layer into a pencil sketch: black diagonal strokes `spacing` pixels apart on white, with more directions of stroke the darker the pixel; alpha kept. `Fx.kuwahara(radius = 4)`, a whole number to 8, paints it in flat patches with hard edges, like oil paint. `Fx.ascii({ cell = 10 })`, `cell` from 6 to 200, redraws the layer as one built-in 5 by 5 character per `cell` pixels: brighter cells get denser characters, black gets a space, each is drawn in the cell's average colour and everything between the dots is transparent. No font is needed.
- **LUT pass:** `Fx.lut({ cube, intensity = 1 })` — standalone 1D (up to 1024) or 3D (trilinear) `.cube` table pass. A 3D cube keeps every point up to 65 a side; a larger one is resampled to 65. Above 15 a side the table rides in extra rows under the layer, and where they do not fit the cube is resampled to 15 a side, which changes sharp cubes. That happens when the layer is narrower than the table in output pixels (132 px for a 33 cube, 4 px per point up to 33; 520 px for a 65 cube, 8 px per point above 33), or when the composition's height in output pixels plus those rows (546 for a 33 cube, 1058 for a 65) is over 4096.
- **Resample passes:** `Fx.wave`, `Fx.ripple`, `Fx.swirl`, `Fx.fisheye(strength = 0.35)`, `Fx.pixelate(size = 16)`, `Fx.mirror(axis = "x"|"y"|"both")`, `Fx.kaleidoscope({ segments, rotation })`, `Fx.glitch({ amount, shift, split, bands })`, `Fx.chromaticAberration(amount = 4)`, `Fx.zoomBlur({ strength, x, y })`, `Fx.directionalBlur(px = 24, { angle = 0 })` (degrees, 0 is horizontal), `Fx.halftone({ size, paper, angle, shape, invert, colorMode, ink })`, `Fx.vhs({ burst, jitter, bleed })`, `Fx.crt({ curvature, scanlines, vignette })`.
- **Mesh warp:** `Fx.meshWarp({ columns, rows, offsets })` bends the content with a grid of 1 to 8 cells each way. `offsets` holds `(columns + 1) * (rows + 1)` `[dx, dy]` pixel moves, row by row from the top left; a moved point bends pixels up to two cells away. Zero offsets change nothing, pixels pulled from outside repeat the edge, and a move larger than a cell can tear or double the picture. Example: `Fx.meshWarp({ columns: 2, rows: 1, offsets: [[0, 0], [0, -20], [0, 0], [0, 0], [0, 20], [0, 0]] })`.
- **Kernel passes:** `Fx.edge({ amount })`, `Fx.emboss({ strength, angle })`, `Fx.bloom({ intensity, threshold, radius })` (spills into transparent pixels), `Fx.anamorphicFlare({ threshold, intensity, length, color })`, `Fx.tiltShift({ focus, range, blur, angle })`, `Fx.lensBlur({ radius, threshold })`, `Fx.sharpen(amount = 0.6)`.

### Raw WGSL: `ShaderEffect` and friends (from `"nsh"`)

A program is `fn shade(uv: vec2f) -> vec4f`, with `nsh.size`, `nsh.scale`, `nsh.progress` and an optional `struct Uniforms` set by name through the `uniforms` prop. It runs on the GPU under every renderer and needs an adapter. Do not read `nsh.time` in a video: pass the time as a uniform from `useCurrentFrame()`.

| Component | Draws | Reads |
|---|---|---|
| `<Shader source>` | its box, under its children | built-ins, uniforms |
| `<ShaderEffect source>` | its children, through the program | `sample_content(uv)`, `sample_backdrop(uv)` |
| `<ShaderTransition source value>` | children change when `value` changes, over `duration` ms | `sample_from`, `sample_to`, `nsh.progress` |
| `<ScreenEffect source>` | the whole frame | `sample_content(uv)` |
| `<ScreenTransition source value>` | the whole frame changes when `value` changes | `sample_from`, `sample_to` |

A program that does not compile only logs a warning and draws the children unchanged. Inside a video prefer `Effects` with `Fx`, or a `TransitionShader` (`reference/api.md`), which are driven by the frame.

### Ready-made shader transitions: `glTransition`

`glTransition(name, params?)` returns a `TransitionShader` for `transition.type` in `transitionSeries` (`reference/api.md`). The 41 shaders come from the gl-transitions collection; `supermotion show gl:Shatter` prints one's author, licence and params.

```tsx
import { glTransition, transitionSeries } from "supermotion";

transitionSeries([
  { durationInFrames: 60, component: Opening },
  { durationInFrames: 90, transition: { type: glTransition("BookFlip", { curl: 0.8 }), durationInFrames: 30 }, component: Story },
]);
```

- 30 frames suits most of them. `easing` works as for the other types, and there is no `direction` beside `type`: turn one with its own `direction` param where it has one.
- A param left out keeps the value in brackets. In `[x, y]` params y points up: `[0, 1]` is up, and `center: [0.5, 0.9]` is near the top. Colors are CSS strings or numbers from 0 to 1.
- An unknown name or param fails the render and names the nearest one. A value out of range fails it with the range.
- The outgoing scene shows through transparent parts of the incoming one until the last frame, so give full scenes an opaque background. Parts a shader leaves empty are black.
- `WhipSpin`, `InsideCube` and `Accordion` move high-contrast scenes fast enough to raise the flash warning (`MOTION_W018`), as `slide` and `cube` do. Run them longer.

| Name | What happens | Params |
|---|---|---|
| `Accordion` | both scenes fold and unfold like a pleated paper fan | `pleats` 1..12 (4), `direction` (`[-1, 0]`), `shading` 0..1 (0.7), `perspective` 0..3 (1.5), `backColor` color |
| `ApertureWipe` | camera shutter blades open on the next scene | `blades` 3..12 (6), `rotation` -180..180 (60), `shadow` 0..1 (0.5) |
| `BokehDissolve` | the scene goes out of focus into big soft lights | `radius` 0.01..0.15 (0.05), `blades` 0..9 (0), `threshold` 0..1 (0.7), `intensity` 0..3 (1) |
| `BookFlip` | the right half turns over like a page in an open book | `perspective` 0..1 (0.5), `shading` 0..1 (0.6), `curl` 0..1 (0.5) |
| `BrushWipe` | a few wide brush strokes paint the next scene over | `strokes` 1..8 (4), `angle` -45..45 (-7), `roughness` 0..1 (0.6), `waviness` 0..1 (0.5) |
| `CircleBurst` | flat coloured discs burst out before the next scene | `center` (`[0.5, 0.5]`), `color1` color, `color2` color, `color3` color, `stagger` 0..1 (0.3) |
| `ColorPanelWipe` | slanted panels in your colours sweep across | `direction` (`[1, 0]`), `panels` 1..3 (3), `color1` color, `color2` color, `color3` color, `stagger` 0..1 (0.35), `skew` -1..1 (0.25) |
| `Crumple` | the scene is crumpled into a paper ball and thrown away | `creases` 1..32 (16), `size` 0.05..0.4 (0.2), `direction` (`[1, 0.4]`), `paper` color, `shadow` color |
| `CurtainRise` | the scene is drawn up like a theatre curtain | `swags` 1..8 (3), `sag` 0..0.3 (0.14), `ruffles` 4..30 (14), `shading` 0..1 (0.7) |
| `Curtains` | the scene parts in the middle like stage curtains | `folds` 1..16 (7), `shading` 0..1 (0.7), `bunch` 0..0.4 (0.12), `sway` 0..1 (0.4) |
| `CylinderRoll` | the scene rolls away over a drum | `curvature` 0..1 (0.8), `blur` 0..1 (0.5), `shading` 0..1 (0.6), `chroma` 0..1 (0.5), `downward` (`false`) |
| `DirectionalWarp` | a diagonal wipe whose edge smears and bends | `smoothness` (0.1), `direction` (`[-1, 1]`) |
| `Disintegrate` | the scene crumbles to dust in the wind | `particleSize` 0.0075..0.03 (0.008), `direction` (`[1, -0.15]`), `spread` 0..1 (0.75) |
| `Doorway` | the scene opens like double doors onto the next one | `reflection` 0..1 (0.4), `perspective` 0..1 (0.4), `depth` 1..10 (3) |
| `FlameWipe` | a wall of flames sweeps up the frame | `direction` (`[0, 1]`), `height` 0..1 (0.4), `scorch` 0..1 (0.7), `glow` 0..1 (0.6), `color` color |
| `FlowDissolve` | both scenes flow and curl along one current | `direction` (`[1, 0]`), `travel` 0..1 (0.4), `swirl` 0..2 (1), `seed` (0) |
| `Globe` | the scene wraps onto a spinning globe that unrolls into the next | `size` 0.25..0.5 (0.42), `shading` 0..1 (0.7) |
| `GooeyWipe` | glossy blobs grow and melt together into the next scene | `blobs` 2..12 (5), `smoothness` 0..1 (0.5), `highlight` color, `shadow` color |
| `HeartWipe` | a heart grows until the next scene fills the frame | `center` (`[0.5, 0.5]`), `smoothness` 0..0.1 (0.006), `pulse` 0..1 (0.5), `glowColor` color, `glow` 0..1 (0.3) |
| `Honeycomb` | hexagons spin and shrink away from the centre | `size` 2..30 (6), `center` (`[0.5, 0.5]`) |
| `InkBleed` | the next scene spreads like ink in water | `drops` 1..8 (4), `tendrils` 0..1 (0.7), `rim` 0..1 (0.5), `seed` (3) |
| `InsideCube` | the camera turns inside a room from one wall to the next | `direction` (`[1, 0]`), `fov` 60..120 (90), `shading` 0..1 (0.6), `background` color |
| `InvertedPageCurl` | the scene curls away like a page and shows the next one | none |
| `LightWipe` | a bright glint sweeps across and leaves the next scene | `direction` (`[1, -0.35]`), `width` 0.005..0.2 (0.04), `intensity` 0..3 (1.2), `color` color |
| `LiquidFill` | the next scene rises like water filling a glass | `direction` (`[0, 1]`), `amplitude` 0..0.3 (0.06), `waves` 0.5..6 (1.5), `highlight` color, `refraction` 0..0.1 (0.03), `bubbles` 0..1 (0.5) |
| `PaintDissolve` | the next scene is painted in, broad strokes first | `brushSize` 0.12..0.5 (0.3), `angle` -90..90 (25), `crossing` 0..1 (0.5), `impasto` 0..1 (0.6) |
| `PaperFold` | the scene folds up into a small paper packet and flies off | `direction` (`[1, 0.5]`), `tilt` 0..1 (0.6), `shading` 0..1 (0.6), `paper` color |
| `PaperPlane` | the scene folds into a paper plane and glides away | `shading` 0..1 (0.5), `paper` color |
| `PaperTear` | the scene tears in two and the halves pull apart | `roughness` 0..0.3 (0.12), `tilt` 0..0.5 (0.1), `rim` 0..0.05 (0.012), `paper` color, `shadow` color |
| `PetalGust` | a gust of cherry blossom petals carries the change | `density` 0..1 (0.7), `flutter` 0..1 (0.6), `petalColor` color |
| `Puzzle` | jigsaw pieces drop away to show the next scene | `pieces` 2..12 (5), `shadow` 0..1 (0.6) |
| `Shatter` | the scene breaks like glass and the pieces fall | `center` (`[0.5, 0.5]`), `shards` 3..8 (6), `gravity` 0.5..3 (1), `seed` (0) |
| `SketchDissolve` | the next scene is drawn in pencil and then coloured | `lineWidth` 0.5..4 (1.5), `edges` 0..2 (1), `hatching` 0..1 (0.6), `paper` color, `ink` color |
| `SplitFlap` | cells flip over like an old departure board | `size` (`[8, 6]`), `stagger` 0..0.9 (0.6), `randomness` 0..1 (0.3), `flaps` 1..4 (1), `gap` 0..0.05 (0.004), `perspective` 0..1 (0.35), `shading` 0..1 (0.4), `background` color |
| `StarWipe` | a growing star shows the next scene | `border_thickness` (0.01), `star_rotation` (0.75), `border_color` color, `star_center` (`[0.5, 0.5]`) |
| `TvTurnOff` | the scene shuts to a glowing dot like a switched-off set and opens as the next | `color` color, `glow` 0..2 (1) |
| `Umbrella` | an umbrella made of the next scene pops open | `ribs` 5..12 (8), `shading` 0..1 (0.7), `spin` 0..3 (1.6), `metal` color |
| `WarpSpeed` | star streaks rush past like a jump to light speed | `center` (`[0.5, 0.5]`), `streaks` 20..400 (160), `streakColor` color, `strength` 0..1 (0.6), `flash` 0..1 (0.5) |
| `WaterDrop` | a drop falls in and its ripples bring the next scene | `amplitude` 10..80 (30), `speed` 0..80 (30), `center` (`[0.5, 0.5]`), `refraction` 0..0.08 (0.015), `highlight` 0..1 (0.5) |
| `WaveWipe` | a breaking sea wave crashes across the frame | `direction` (`[1, 0]`), `curl` 0.1..0.45 (0.3), `foam` 0..1 (0.6), `refraction` 0..0.1 (0.04), `water` color, `foamColor` color |
| `WhipSpin` | the camera spins fast and lands on the next scene | `turns` -3..3 (1), `blur` 0..1 (0.5), `chroma` 0..1 (0.6), `zoom` 0..1 (0.25), `center` (`[0.5, 0.5]`) |

### Procedural Fills & Particle Layers
- **Fills (up to 4 colors, full parent by default):** `Plasma`, `Starfield`, `Aurora`, `Voronoi`, `LightRays`, `DotGrid`, `MeshGradient`, `AnimatedGradient`, `Waves`, `NoiseFill`.
- **Fire, smoke, clouds:** `Fire`, `Smoke` and `Clouds`, written `<Fire>`, `<Smoke>`, `<Clouds>`, each with `colors? speed? = 1 scale? density? = 0.5 seed? = 1 style?`. They are transparent where there is no flame or puff, so they layer over what is behind them. `colors` runs from the thinnest or coolest part to the densest or hottest, `density` is `0..1`, and `scale` (default 3, 3, 2.5) is higher for smaller shapes. They need a GPU adapter, like the other fills.
- **Particles (`count` <= 5000, up to 16 colors, seeded):** `Confetti`, `Snow`, `Rain`, `Sparks`, `Bubbles`, `Fireworks`, `Embers`.
- **Your own particles:** `Emitter`, written `<Emitter rate? = 60 life? = 2 origin? speed? = [120, 320] angle? = -90 spread? = 40 gravity? = 0 drag? = 0 turbulence? toward? size? = [10, 0] colors? = ["#ffffff"] opacity? = [1, 0] shape? = "circle" image? seed? = 1 style? />`. Positions, sizes and speeds are canvas pixels and seconds; angles are degrees clockwise. `origin` is a point (default: the centre) or `(frame) => point`, called with each particle's birth frame, which may be a fraction, so a moving origin leaves a trail. `size` and `opacity` run from birth to death; each particle picks one of `colors`. `turbulence={{ scale, strength }}` pushes each particle off its path by a curl noise vector times `strength` pixels, growing with age; the vector is often about 1 long and can reach about 3, so a particle can end up about `3 * strength` pixels off, `toward={{ x, y, strength }}` (strength `0..1`) pulls them to a point by the end of their life. `shape` is `circle`, `square` or `streak`; `image` (an imported file or `asset:/` URL, drawn square) replaces the shape and colour. `rate x life` is at most 5000. For particles inside a `Scene3D`, with depth, gravity and a floor to bounce on, use `Emitter3D` (`reference/three.md`).

```tsx
<BrowserFrame theme="dark" url="app.example.com/grade" style={{ width: 1120, height: 680 }}>
  <Effects split={() => interpolate(frame(), [15, 95], [0.2, 0.8], { extrapolateLeft: "clamp", extrapolateRight: "clamp" })} chain={[Fx.bloom({ intensity: 0.4, threshold: 0.8 }), Fx.chromaticAberration(3), Fx.filmGrain({ amount: 0.05 })]}>
    <Video src={clip} muted style={{ width: "100%", height: "100%" }} />
  </Effects>
</BrowserFrame>
```

### NSH style fields that only approximate the platform

These are drawn by iOS, macOS or Windows itself in an app, so the video shows an approximation: a blur, a saturation and a tint of what the composition painted behind the view.

- `glassEffect` (`regular`, `clear`) with `glassTintColor`: blur, saturation, tint and a thin light rim. It does not bend what is behind it.
- The macOS and Windows window materials: a 20 pt blur, and on macOS the light tint of each material. They blur the composition and not a desktop.
- The iOS `backdropMaterial` tints a `backdropFilter`; without one it draws nothing.
- `borderCurve: "continuous"` shapes borders, backgrounds, shadows and clipped images; `verticalAlign` and a view's own text baseline place views inside `<Text>`.
- `elevation` is not painted: it is Android's shadow. Use `boxShadow`.

## 3. Vector Shapes, Paths & `<Svg>`

Path geometry (`tsx/path.ts`) represents SVG paths as `PathData` cubic contours (`PathInput`: SVG `d` string or `PathData`).

| Export | Purpose |
|---|---|
| `parsePath`, `pathLength`, `pointAtLength`, `tangentAtLength`, `pathBounds` | Parse `M L H V C S Q T A Z`, measure arc length (64 samples/curve), query points, tangents, and bounds. |
| `subpath`, `cutPath`, `evolvePath`, `getSubpaths`, `reversePath`, `transformPath`, `centerPath`, `warpPath` | Slice, draw-on (`evolvePath(progress, path)`), split contours, transform (`AffineMatrix`), center, and warp paths. |
| `catmullRom`, `morphPath`, `interpolatePaths` | Smooth spline (`tension` 0..1) and multi-contour shape morphing (`morphPath(from, to)(t)`). |
| `svgPaths`, `scanSvg` | Read an SVG into shapes with their path, paint, dash, opacity and clips. `scanSvg` returns the reason instead of throwing. See [What `svgPaths` reads](#what-svgpaths-reads). |
| `Path`, `MotionPath`, `Morph` | Draw stroke/fill with `draw` (`0..1`), move/orient children along `d` (`MotionPath`), or morph between two paths (`Morph`). |
| `Svg` | `<Svg src={string \| () => string} draw? width? height? style? />`. Reactive `src` accessor supported. `draw` draws every SVG `svgPaths` reads, shape by shape; one it cannot read fails the render and names the element. Without `draw`, an SVG with gradients, clips, dashes or anything `svgPaths` cannot read is painted as an image, as by `Img`. Animation plays without `draw`; with `draw` the SVG keeps its first state, with a warning. |
| Stroke options | On `Path`, `Morph` and the shape components. `taper={{ start, end }}` thins the line to nothing over that many px at each end; `widthProfile={(at) => factor}` scales `strokeWidth` along each contour (`at` 0..1). Either one draws the line as a filled shape with round joins; `dash` cannot be used with it. `stroke={{ gradient: [colour, colour, ...] }}` runs from the path's first point to its last, or left to right on a closed path. `arrowStart="triangle"` and `arrowEnd="triangle"` put a head, at least 12 px long, on the first and last point; with `draw` the end head follows the drawn tip. A translucent stroke is darker where a head overlaps the line. Types: `StrokeGradient`, `StrokeTaper`, `ArrowHead`. |
| Shape components & `make*` builders | `Rect`/`makeRect`, `Circle`/`makeCircle`, `Ellipse`/`makeEllipse`, `Triangle`/`makeTriangle`, `Polygon`/`makePolygon`, `Star`/`makeStar`, `Pie`/`makePie`, `Ring`/`makeRing`, `Arrow`/`makeArrow`, `Heart`/`makeHeart`, `Callout`/`makeCallout`, `Spline`/`makeSpline`, `Line`/`makeLine`, `Grid`/`makeGrid`, `Brace`/`makeBrace`, `Cross`/`makeCross`, `Checkmark`/`makeCheckmark`. |
| `twoBone` | `(root, target, upper, lower, bend?) => { joint, end, angles }`: a two-part limb in screen points. `bend` `1` (default) puts the joint clockwise from the line to the target, `-1` the other side. A target out of reach gives a straight limb, one too close a folded one. `angles` are the two bone directions in degrees, clockwise from `+x`. Type `TwoBone`; `bend` is a `LimbBend`. |
| `Limb` | `<Limb root target lengths={[a, b]} bend? width? taper? color? style? />`: one bendy hose from `root` through the `twoBone` joint. `root` and `target` are `[x, y]` or functions returning it. `width` default `24`, `color` default `"#ffffff"`, `taper` `0..1` narrows the far end (`1` to a point). Props type `LimbProps`. |
| `Beam` | `<Beam d color? = "#38bdf8" width? = 8 flicker? = 0.2 seed? = 0 bloom? = 0.8 draw? style? />`: a glowing line that fills its parent: a white core that thins to a point at each end, two soft coloured strokes and `Fx.bloom` with a radius of `width`, at most 8 px. `flicker` `0..1` dims the glow by a seeded amount each frame. `bloom={0}` leaves the shader out, so it needs no GPU adapter. Props type `BeamProps`. |
| Hand-drawn shapes | `RoughRect`, `RoughCircle`, `RoughEllipse`, `RoughUnderline` (`roughness`, `seed`). |
| Hatching | `hatchPath` `(shape, { angle? = 45, spacing? = 8, seed? })` returns parallel lines inside any path (nonzero fill, holes stay empty); `angle` turns clockwise from level, `seed` shifts each line a little. At most 5000 lines. `<HatchFill>` `d={shape}` draws them and takes the hatch options and the `Path` paint props except `fill` (`strokeWidth` 2, butt caps). Types: `HatchOptions`, `HatchFillProps`. |
| Stamps and wobble | `stampsAlong` `(d, { spacing? = 24 })` returns `{ x, y, angle }` every `spacing` px along each contour, for dots or brush marks. `roughenPath` `(d, { amount? = 3, seed? = 0 })` moves points up to `amount` px on each axis; change `seed` every few frames to make the line boil. Types: `StampOptions`, `PathStamp`, `RoughenOptions`. |

### What `svgPaths` reads

- **Shapes:** `path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, nested `g`, `svg` and `symbol`, and `use` with its position, size and inherited paint.
- **Transforms:** the `transform` attribute and the CSS property, with `transform-origin`, also on the root. A stroke under an uneven scale keeps one width, the square root of the scaled area.
- **Paint:** colours, `currentColor`, linear and radial gradients (both units, `gradientTransform`, `spreadMethod`, `href` to another gradient), dashes, caps, joins, miter limit and fill rule. A group's opacity multiplies into each of its shapes, so overlapping shapes show through each other.
- **Clips:** `clip-path` naming a `<clipPath>` in user space.
- **Markers:** `marker`, `marker-start`, `marker-mid` and `marker-end` on `path`, `line`, `polyline` and `polygon`, with `markerUnits`, `orient`, `viewBox` and `context-fill`/`context-stroke`. A shape lists them in `markers` (`SvgMarker`: `at`, the fraction of the path's length, and `shapes`); under `draw` each appears when the stroke reaches `at`.
- **CSS:** a `<style>` with tag, class, id, descendant and child selectors, `!important` and `var()`; `@media` blocks are skipped.
- **Not read, and named in the error:** `text`, `image`, `pattern`, `mask`, `filter`, blend modes, `vector-effect`, `paint-order`, a `clipPath` in bounding-box units or with its own clip, and a stretched radial gradient on a stroke.

### Animated SVG

`Img`, NSH's `Image` and `Svg` without `draw` evaluate the animation at the composition's time on every frame, so a render is the same for any worker count and start frame. The clock is the composition's, also inside a `<Sequence>`.

- **SMIL:** `<animate>`, `<animateTransform>`, `<animateMotion>` (`path`, `mpath`, `keyPoints`, `rotate`), `<set>` and `<discard>`, with `begin` and `end` lists including `id.end+1s`, `repeatCount`, `repeatDur`, `fill`, `restart`, `calcMode`, `keyTimes`, `keySplines`, `additive` and `accumulate`.
- **CSS:** `@keyframes` with every `animation-*` property but `animation-composition`, `cubic-bezier()`, `steps()`, `linear()`, `var()`, `transform-origin` and `transform-box`. SVG paint and geometry properties, `d`, `transform`, `translate`, `rotate` and `scale` animate.
- **Still:** an animation that begins on an event such as `click`, a CSS `filter: blur()` or `clip-path: inset()`, `offset-path`, `calc()`, `perspective()`, CSS transitions, and an animated SVG that a `<Canvas>`, a 3D texture or a `<RuntimeShader>` image draws. All but transitions print one warning naming the part, and `check` reports `MOTION_W017`.
- **Limits:** any SVG that nests deeper than 512 elements, draws more than 1,000,000 elements counting each `<use>`, mask and filter step, or has a pattern tile a million times as long as wide is an error.

Paint props: `stroke` (default `#f8fafc`, none if `fill` set), `fill`, `strokeWidth` (default `6`), `draw` (`0..1` or accessor), `dash`, `cap`, `join`, `style`.

## 4. Headless `nsh-webgpu` `<Canvas>`

`import { Canvas, useCanvasRef } from "nsh-webgpu"` works out of the box with no extra install; `navigator.gpu` and `GPU*` globals are bundled. Hold frame 0 with `delayRender` until `requestDevice` resolves, draw inside an `effect` reading `frame()`, and call `context.present()`:

```tsx
import { effect, signal } from "nsh";
import { continueRender, delayRender, useCurrentFrame } from "supermotion";
import { Canvas, useCanvasRef } from "nsh-webgpu";

function ShaderBackdrop() {
  const canvas = useCanvasRef();
  const frame = useCurrentFrame();
  const device = signal<GPUDevice | null>(null);
  const handle = delayRender("webgpu device");
  void navigator.gpu.requestAdapter().then((a) => a!.requestDevice()).then((gpu) => {
    device.set(gpu);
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
}
```

- Preferred format is `rgba8unorm` (`bgra8unorm` and `-srgb` also work). Under `--renderer gpu` on macOS Metal, `rgba8unorm` textures composite zero-copy into Skia Ganesh with zero CPU readback.
- Frames are premultiplied (write alpha `1.0` for opaque shaders). Keep all uniforms strictly functions of `frame()`.

## 5. SkSL `<RuntimeShader>`

Runs custom Skia SkSL (`vec4 main(vec2 fragCoord)`) with arbitrary named `uniform shader` image, SVG, and video frame inputs on both GPU (Metal/Vulkan Ganesh) and CPU software fallback.

| Prop | Type | Notes |
|---|---|---|
| `source` | `string \| (() => string)` | SkSL fragment shader source (`vec4 main(vec2 fragCoord)` returning premultiplied RGBA). |
| `width` / `height` | `number?` | Logical output size in points (defaults to composition `width` / `height`). Scaled by `--scale` with `fragCoord` staying in `0..width`, `0..height`. |
| `uniforms` | `Record<string, number \| string \| number[] \| (() => ...)>?` | Supports `float`, `vec2/3/4`, `mat2/3/4`, `int`, `ivec2/3/4`, arrays, and CSS color strings (converted to RGBA `0..1` for `vec3`/`vec4`). |
| `images` | `Record<string, ImageInput \| (() => ImageInput)>?` | Binds named `uniform shader` children from a path/URL/`data:` URI (`src`), inline SVG (`{ svg, width?, height? }` rasterized with bundled/loaded fonts), or exact video frame (`{ video, time }`). Options: `tile?: "clamp" \| "repeat" \| "mirror" \| "decal"`, `filter?: "linear" \| "nearest"`, `coords?: "output" \| "normalized" \| "pixels"` (default `"output"`). |
| `style` | `StyleProp?` | Optional layout/positioning overrides. |

```tsx
<RuntimeShader
  source={sksl}
  width={1920}
  height={1080}
  uniforms={{ uTime: frame() / 30, uResolution: [1920, 1080], uColor: "#ff4a00" }}
  images={{
    uSource: { src: photo, tile: "clamp", filter: "linear" },
    uMask: { svg: '<svg viewBox="0 0 512 512"><circle cx="256" cy="256" r="200" fill="#fff"/></svg>', width: 512, height: 512 },
    uVideo: { video: clip, time: frame() / 30 },
  }}
/>
```

## 6. Lottie (`Lottie`, `useLottieInfo`, `getLottieInfo`)

| Export | Signature | Notes |
|---|---|---|
| `Lottie` | `<Lottie src? \| data? animation? theme? slots? text? playbackRate? = 1 loop? = false direction?: "forward"\|"reverse"\|"alternate" marker? from? to? segment? resizeMode? = "contain" colors? style? />` | Plays Bodymovin JSON (`src` or `data`) or a `.lottie` archive (`src`) on the composition clock. Images and fonts the file names are read beside it or from the archive. |
| `useLottieInfo` | `(src: string, animation?: string) => () => LottieInfo \| null` | Returns `{ width, height, fps, frames, duration, markers, animations, themes }` from a file. `animations` and `themes` list the ids in a `.lottie` archive and are empty for JSON. |
| `getLottieInfo` | `(data: LottieData) => LottieInfo` | Reads header/markers synchronously from imported JSON. |

| Prop | Notes |
|---|---|
| `animation` | Id of an animation in a `.lottie` archive. Without it, the one the manifest names as initial plays, or the first. |
| `theme` | Id of a theme in the archive. Without it, the animation's initial theme applies; `null` turns themes off. |
| `slots` | Values for the slots of the file, by slot id: a number, `"#rrggbb"`, a vector, gradient stops `[{ offset, color }]`, a text string or `{ text, fontSize, fillColor, ... }`, an image path or `data:` URI, or a raw Lottie property `{ a, k }`. A slot prop wins over the theme. |
| `text` | New text by text layer name: `text={{ Title: "Hello" }}`. |
| `colors` | Maps `"#rrggbb"` fills and strokes to CSS colours. |
| `marker` | Plays the part a marker covers; one without a duration runs to the next marker. Give `marker`, `segment`, or `from`/`to`, only one of them. |
| `loop` | `true` loops for ever, a whole number plays that many times and holds the end. |

```tsx
<Lottie src="badge.lottie" animation="intro" theme="dark" slots={{ accent: "#ff4a00" }} text={{ Title: name }} marker="in" loop={2} />
```

An unknown animation, theme, slot, text layer or marker name fails the render and the error lists the names the file has.

**Drawn, on the CPU and the GPU painter:**

- Shapes: every shape, stroke and gradient kind with highlights and dashes, round stars, and trim, repeat, merge, offset, round corners, pucker/bloat and zig zag.
- Layers: shape, solid, image, precomposition, null, text and camera layers, 3D layers, time remapping, every blend mode, alpha and luma mattes with their inverted forms, and every mask mode with feather and expansion.
- Text: animators with range, wiggly and expression selectors, text on a path, strokes, boxes. A font comes from the file (`chars` or an embedded font), then from the fonts of the composition; a family that is missing prints a warning and the closest font is used.
- Effects: Tint, Fill, Stroke, Tritone, Levels, Drop Shadow, Gaussian Blur, Set Matte, Transform and expression controls.
- Layer styles: Stroke, Drop Shadow, Inner Shadow, Outer Glow, Inner Glow, Color Overlay, Gradient Overlay (linear and radial), Satin, and Bevel and Emboss (inner bevel, outer bevel and emboss, smooth technique). The last three are approximations that were not compared with After Effects. A bevel uses the style's own angle, not the composition's global light. A gradient overlay reads its stops from `gf` in the form a shape gradient uses; no file exported by After Effects was tried.
- Expressions: `time`, `value`, `thisComp`, `thisLayer`, `comp()`, layers, effects, shapes, masks and markers, `loopIn`/`loopOut`, `wiggle`, `linear`/`ease`, `random`, vector and colour helpers. The scripts cannot reach the clock, files or the network, and stop with an error past a step limit. A value a script changes or leaves in a global does not reach another frame or layer. `wiggle` and `random` give the same values in every render, but not the values After Effects gives.
- Limits: a frame that draws more than 20,000 layers (counting each use of a precomposition) or 2,000,000 path points, and a chain of more than 512 parents, are errors.

**Refused with an error that names the layer:** the Twist modifier, other effects (Mesh Warp, Turbulent Displace, ...), pillow and stroke emboss, chisel bevels, angle, reflected and diamond gradient overlays, a gradient overlay with Align with Layer off, glow noise, lights over 3D layers, adjustment and video layers, small capitals, scripts that need shaping such as Arabic, colour emoji, images over `http(s)`, LSS themes, encrypted archives, and a file over 32 MiB (64 MiB for one packed file, 256 MiB for an archive unpacked). State machines in an archive are ignored, and an audio layer is silent: play its sound with `<Audio>`. 3D layers that cross are drawn in order of depth and are not cut where they meet.

## 7. Glossy 3D Jelly, Liquid Morph, Glass HUD & Blur Reveal

Analytic, deterministic SkSL primitives that read as inflated glass instead of flat 2D blur: a true SDF heightfield with smooth normals, a studio key plus fill specular, Fresnel rim, inner translucency and an ambient halo. Every animated prop takes `T | (() => T)`, so read it inside the arrow — `progress={() => frame() / 30}` — never as a hoisted constant. All four skip their shader or text work during the audio pass; `<GlassPill>` still mounts its children there.

| Export | Signature | Notes |
|---|---|---|
| `GlossyJelly` | `<GlossyJelly kind? = "circle" shapes? colors? colorMode? = "gradient" colorAngle? finish? = "jelly" squash? rotation? spinY? scale? bevel? gloss? = 1 rim? = 1 glow? = 0.45 smoothness? = 0.18 opacity? width? height? style? />` | Inflated 3D jelly or luminous glass icon. `kind` is one of `jellyShapeKinds` (**`"circle"`, `"roundedBox"`, `"squircle"`, `"ring"`, `"pin"`, `"sparkle"`, `"capsule"`, `"heart"`, `"bag"`, `"doc"`, `"envelope"`, `"letterG"`, `"plane"`, `"sheets"`, `"drive"`, `"calendar"`, `"bananas"`, `"gmail"`**). `shapes` composes up to 4 primitives (`{ kind, x?, y?, size? }`) with a polynomial smooth minimum, `smoothness` (`0..2`) being its blend radius. `colorMode` is `"solid" \| "gradient" \| "polar" \| "iridescent" \| "brand"` (`"brand"` uses authentic multi-zone icon palettes and surface details). `finish` is `"jelly"` (studio key/fill dome, default `bevel = 0.34`) or `"luminous"` (self-lit jewel face with razor-crisp bevel specular streaks and local-colour bloom, default `bevel = 0.14`). `squash` is `[x, y]` soft-body stretch, `rotation` Z degrees, `spinY` Y-axis 3D turn degrees, `glow` accepts reactive accessors. Draws into a `width` x `height` SkSL canvas that defaults to the composition size — put it in a `<View>` with an explicit box. |
| `GooeyMorph` | `<GooeyMorph from to progress gooiness? = 1 morphStyle? = "gooey" finish? = "jelly" fromColors? toColors? fromColorMode? toColorMode? colorAngle? squash? rotation? spinY? scale? bevel? gloss? rim? glow? smoothness? opacity? width? height? style? />` | Liquid-glass morph between two `JellyShape` values (`from`, `to`, colours and colour modes all accept reactive accessors) driven by `progress` (`0..1`). `morphStyle="gooey"` blends via a gooiness-weighted smooth-minimum bridge; `morphStyle="marble"` contracts `from` into a glossy 3D spherical marble around `progress = 0.5` with dome specular and chromatic Fresnel before blooming out into `to`. |
| `GlassPill` | `<GlassPill theme? = "auto" tint? edge? blur? = 22 radius? width? height? = 84 paddingX? gap? = 12 rimColor? rimColors? rimIntensity? = 0.8 shadow? = 1 style?>children</GlassPill>` | Frosted capsule HUD: backdrop blur and saturation, hairline border, directional top sheen, centered top specular hairline (optionally 3-stop chromatic via `rimColors={[left, center, right]}`) and a centered blurred **top-rim light bleed** cast by the glossy icon hovering above. `theme="auto"` reads `useTheme()` ground luminance. `width`/`height`/`radius` are reactive, so the pill can grow into new copy. Children mount in the audio pass, so audio inside a pill is never dropped. |
| `BlurRevealText` | `<BlurRevealText text progress mode? = "word" maxBlur? = 10 driftX? = 0 driftY? = 6 spread? = 0.55 style? />` | Directional left-to-right reveal: each word (or `mode="char"`) de-blurs, fades and drifts into place on a staggered window, earlier units locking crisp while trailing ones still move. Non-whitespace units are aligned against Skia's `text-units` layout so word spaces never collapse in `"char"` mode and there is zero layout jitter. `spread` (`0..0.95`) is the share of `progress` spent staggering, `style` is the full `<Text>` typography. |

```tsx
<View style={{ position: "absolute", left: 540 - 260, top: 150, width: 520, height: 520 }}>
  <GlossyJelly
    kind="pin"
    width={520}
    height={520}
    colorMode="polar"
    colors={["#ffe9a8", "#ffb340", "#c2410c"]}
    glow={0.55}
    squash={() => [1 + 0.04 * Math.sin(frame() / 8), 1 - 0.04 * Math.sin(frame() / 8)]}
  />
</View>

<GlassPill theme="dark" width={660} height={120} rimColor="#22c55e" rimIntensity={1.15}>
  <BlurRevealText
    text="Planning your route"
    progress={() => interpolate(frame(), [0, 24], [0, 1], { extrapolateRight: "clamp" })}
    style={{ fontSize: 46, fontWeight: 700, color: "#f8fafc" }}
  />
</GlassPill>

<GooeyMorph from="pin" to="bag" progress={() => frame() / 30} gooiness={1} width={520} height={520} />
```

- **Route the medium first.** A glossy 3D icon, badge or liquid morph is `GlossyJelly`/`GooeyMorph`; a real object with real light is `<Scene3D>`; a flat logo or silhouette is a clean cubic-Bezier `<Svg>`; a photograph is an explicit high-res `<Img>` asset. Never fake a 3D icon out of clip paths or stacked blurs, and never fake type with traced outlines.
- **Canvas size is the art direction.** The jelly fills its box from a normalised `[-1, 1]` square, so a square `width`/`height` keeps the silhouette round; a wider box plus `squash` is what reads as soft-body weight.
- **`glow` is the floating cue.** Keep it near `0.5` over a dark ground and drop it to `0` when the object sits on a lit surface; the halo multiplies the palette, so it never turns grey.

## 8. Artistic Shaders, Ripples & Sakura

Procedural water ripples, impasto oil paint, ink wash, two-plate risograph, and sakura petal fall (`tsx/artistic.tsx`). All numeric shader options accept `number | AnimatedNode` (with `useBaked` or `useAnimatedFrame`), and omitting `time` binds `FrameContext().animated` in seconds automatically.

| Export | Signature | Notes |
|---|---|---|
| `rippleField` | `(options?: RippleFieldOptions) => Effect` | Analytic WGSL water surface with up to 4 `sources` (`{ x, y, phase?, frequency?, amplitude? }`), seeded `rainRate` (`0..10`), refraction, chromatic dispersion, specular highlights, and caustic web (`highlightColor?`, `time?`). |
| `rippleBakeSpec` | `(options?: RippleBakeOptions) => GridSimOptions` | Builds a `gridSim` `"ripple"` spec (`width = 256`, `height = 144`, `seed`, `speed`, `damping`, `drops?`, `circles?`, `stepsPerFrame?`, `colors?`) for `<Composition bakes>` and `<RippleSurface mode="grid">`. |
| `RippleSurface` | `<RippleSurface mode? = "shader" bake? sources? rainRate? seed? amplitude? wavelength? speed? damping? refraction? chromatic? specular? caustics? highlightColor? time? style?>children?</RippleSurface>` | Full-bleed water refraction layer. `"shader"` drives `rippleField` with reactive `AnimatedNode` time; `"grid"` samples `useBake(bake ?? "ripples")` heightfield maps. Renders a radial pond bed when `children` is omitted. |
| `SakuraFall` | `<SakuraFall count? = 140 seed? = 2026 speed? = 1 wind? = 0.09 turbulence? = 0.045 flutter? = 1 bokeh? = 1 glow? = 0.55 colors? style? />` | Deterministic 2D `<Canvas>` sakura petal storm with curl-noise drift, 3D-projected pitch/roll flutter, depth-of-field bokeh halos, and CPU/GPU parity. For 3D scenes, use `SakuraPoints3D` (`reference/three.md`). |
| `oilPaint` | `(options?: OilPaintOptions) => Effect` | Structure-tensor anisotropic Kuwahara brush filter (`radius` `1..4`, `brushScale`, `impasto`, `canvasGrain`, `anisotropy`, `lightAngle` degrees, `time?`). |
| `inkWash` | `(options?: InkWashOptions) => Effect` | Sumi-e ink diffusion and paper granulation (`edgeStrength`, `bleed`, `granulate`, `paperColor?`, `inkColor?`, `time?`). |
| `risograph` | `(options?: RisographOptions) => Effect` | Two-plate halftone dot screen with plate misregistration and paper grain (`dotSize`, `angleA`, `angleB`, `misregister`, `grain`, `paperColor?`, `inkA?`, `inkB?`). |
| `ArtisticFx` | `{ rippleField, oilPaint, inkWash, risograph }` | Namespace grouping the artistic `<Effects>` chain builders. |

For 3D artistic primitives (`SakuraPoints3D`, `MechaRig`, `MechaPart`, `mechaTitaniumMaterial`, `mechaAnodizedMaterial`, `mechaEmissiveMaterial`, `mechaMaterials`), see `reference/three.md`.
