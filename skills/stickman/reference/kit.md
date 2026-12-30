# The kit

Import everything from `kit/index`. Drawing functions take a `Pen` first and return an SVG string. Join strings to layer them: later is in front.

```tsx
<Drawing style={STICK_STYLES["pop-panel"]} draw={(p) => backdrop(p, ground) + floor(p, ground) + figure(p, { x: 540, y: 1330 })} />
```

`p.frame` is the current frame. The canvas is 1080 x 1920. `p.wobble(seed)` is the hand-drawn jitter; give each limb its own seed, and each figure a `seed` at least 40 apart.

## `figure(p, {...})`

`x` and `y` are the ground point between the feet. At `scale: 1` a round head is 434 tall and a `burst` is 596.

| Prop | Values |
|---|---|
| `head` | `round`, `box`, `burst` |
| `wear` | `none`, `propeller`, `star`, `loops` |
| `arms` | `rest`, `hips`, `think`, `folded`, `flinch`, `cheer`, `shrug`, `point`, or `{ left, right }` |
| `legs` | `stand`, `{ walk: phase }`, `{ run: phase }`; `frame * 0.42` is a brisk walk |
| `face` | `eyes`: `calm open wide squeeze shut goofy stern`; `look`: `[-1..1, -1..1]`; `mouth`: `smile flat frown wavy goofy`; `open`: 0 to 1 |
| `lean`, `tilt`, `squash` | head offset in points, head angle in degrees, stretch around 1 |
| `scale`, `flip`, `seed`, `fill`, `soot` | `soot` is 0 to 1 |

A custom hand is `{ to: [x, y], bend, inFront, hold }`, measured from the feet before scaling. `hold` is a drawing placed at the hand. Move `to` between two points with `lerp` and `smooth` to act; the named poses are for holds.

## Props

- `aimedGun(p, { target, angle, sinceShot, untilShot, seed })` returns `{ drawing, hand, muzzle }`. `angle` points from the target out to the gun, clockwise, 0 to the right. It handles recoil, climb and flash. Draw the arm to `hand`.
- `gun`, `flash`, `lollipop`, `shatteredLollipop(p, since)`, `notepad`, `bigButton(p, pressed)`: drawn at the origin. Position them with `group(place(x, y, rotation, scale), drawing)`.

## Effects

`since` is frames since the event and may be negative, which draws nothing.

| Function | Draws |
|---|---|
| `hit(since)` | a number: 1 for the hit-stop, then a decaying swing |
| `splatter(p, since, angle, seed)` | marker strokes flying away from `angle` |
| `smoke(p, since, at, seed, size)` | puffs, from 3 to 42 frames |
| `shockRing`, `dust`, `sweat`, `questionMarks` | small accents |
| `impactFrame(p, center)` | a full-frame burst that replaces the backdrop |
| `sceneWipe(p, cut, color)` | a torn slab that covers the frame at `cut`; swap scenes on that frame |

## Stage and camera

- `backdrop`, `floor`: use one ground per beat. `spotlight(p, x, feet)`: a dark set for the turn.
- `cameraAt(keys, frame, hits, strength)` eases between keys and shakes after each hit. Two keys one frame apart make a cut.
- `filmed(view, drawing)` applies it. `filmed(distant(view), backdrop)` gives parallax.
- For a close-up of two figures at `scale: 1`, zoom to about 1.8.

## Text

`HeadlineCard`, `Bubble` and `ShoutWord` are components in screen space, so the camera does not move them. Bubbles take `\n` for a second row. Work out a `tail` from the camera: `540 + (x - view.x) * view.zoom`.

## Already in supermotion

Use `Callout` for a clean, still bubble, `shake` for a smooth shake, and `visemes` or `supermotion lipsync` for mouth shapes from words. Run `supermotion find` before you add anything to the kit.
