# Physics: Falling, Colliding and Jointed Bodies

`physics()` simulates rigid bodies (objects that move and collide but do not bend) once, as a bake, and every frame reads the saved result. Declaring it on the composition and reading it with `useBake` are described under "Bakes" in [api.md](api.md). There are no soft bodies, cloth, tearing, wind or shattering.

For a rope or cable that only has to hang and sway, use `catenary` ([three.md](three.md)), which needs no simulation.

## Bodies

```tsx
bakes={() => ({
  pile: physics({
    ground: true,
    bodies: {
      blocks: { shape: "box", size: [0.4, 0.4, 0.4], positions: blocks, restitution: 0.1 },
      ball: { shape: "sphere", radius: 0.6, positions: [-6, 1, 0], velocity: [14, 0, 0], start: 15 },
    },
  }),
})}
// in the component
<Mesh geometry="box" instances={pile.instances("blocks", frame())} />
<Mesh geometry="sphere" instances={pile.instances("ball", frame())} />
```

Units are metres and seconds, y is up. Each body group is one pose track with the group's name; its items are `name[i]`.

| Field | Default | Notes |
|---|---|---|
| `gravity` | `[0, -9.81, 0]` | |
| `stepsPerSecond` | 240 | 60 to 960. Independent of fps: 30 and 60 fps show the same motion. |
| `ground` | false | A floor at y = 0. |
| `walls` | false | `{ x: [min, max], z: [min, max] }`: a wall at each bound, endless in the other directions. |
| `bodies.*.shape` | | `box` (`size`), `sphere` (`radius`), `capsule`, `cylinder`, `cone` (`radius`, `height`), `hull` (`points`). |
| `type` | `dynamic` | Or `fixed`, or `kinematic`: one body that follows `path` and pushes others without being pushed. |
| `path` | | Kinematic only, instead of `positions`, `rotations`, `velocity` and `spin`: `[{ frame, position, rotation? }]`, blended linearly and held at both ends. |
| `joints` | `[]` | Ties between two bodies (below), 10,000 at most. |
| `positions` | required | One `[x, y, z]` or one per body. 10,000 bodies in all, in 64 body groups at most. |
| `rotations`, `velocity`, `spin` | 0 | Degrees as in `Mesh`, m/s, degrees per second. One value or one per body. The solver caps speed at 400 m/s. |
| `density`, `friction`, `restitution` | 1, 0.5, 0 | Where two surfaces touch, their values are averaged; the floor has 0.5 and 0. |
| `start` | 0 | A frame, or one per body. Until then the body is neither in the world nor drawn. |
| `ccd` | false | For fast or thin bodies that pass through other moving ones. |

`box` and `sphere` tracks carry their size, so draw them with a `Mesh` of the default size. Give the mesh of any other shape the same size yourself: `args={[radius, height]}`, where a capsule's `height` is its straight part. A bake over 512 MiB (28 bytes per body per frame) is refused.

## Joints

A joint is `{ type, a, b, anchorA?, anchorB? }`. `a` and `b` are body names (`"ball"`, or `"blocks[3]"` for one of several) and the anchors are points from each body's centre, in its own frame. It is made when both bodies have started.

| `type` | Extra fields | Notes |
|---|---|---|
| `hinge` | `axis` ([0, 0, 1]), `limits`, `motor` | Limits and `motor.speed` are degrees and degrees per second, counted from the starting pose. |
| `slider` | `axis` ([1, 0, 0]), `limits`, `motor` | Metres and m/s along the axis. |
| `ball`, `fixed` | | |
| `rope` | `length` | At most this far apart; the starting distance by default. |
| `spring` | `length`, `stiffness` (100 N/m), `damping` (1) | `length` is the resting length, the starting distance by default. |

`motor` is `{ speed, maxForce? }`. Bodies joined by `rope` or `spring` still collide with each other; the others do not.

## Flat scenes

With `plane: { pixelsPerMetre }` the scene is flat and written in composition pixels, y down: `positions`, `velocity`, anchors and `walls: { x, y }` are `[x, y]`, `rotations` and `spin` are one clockwise angle in degrees, shapes are `box` (`size: [w, h]`), `sphere` (a disc), `capsule` and `hull`, and `gravity` stays in m/s² with y up. `ground` is refused: use a `walls.y` bound. Each body group is saved as one `[x, y, angle]` row per body, in pixels and clockwise degrees: `useBake(name).useTrack(group)` gives `(frame) => rows` to place views with (the `physics-flat` composition in `examples/features/physics.tsx`).

## Sound on impact

A `hit` event is the moment two things, at least one of them a body, start to push on each other; passing close is not one, and two that part and meet again make another. `strength` is their closing speed just before contact in m/s (estimated from the push when a row is struck all within one step), `a` and `b` are item names (`b` is null for the floor or a wall), and `frame` plus `sub` is when they touch. Tune them with `events: { minStrength, limit, cooldownFrames }`: 0.5 m/s, the 500 strongest (20,000 at most) and 6 frames between two hits of the same pair.

```tsx
{pile.events({ kind: "hit" }).map((hit) => (
  <Sequence from={hit.frame}><Audio src="clack.wav" volume={Math.min(1, hit.strength / 6)} /></Sequence>
))}
```

## What was run

- `physics-flat` in the same file (24 discs in a box) rendered 90 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/physics.tsx` (dominoes, a Newton's cradle, falling letter blocks) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- This was on macOS (Apple silicon). Equal results on Linux and Windows have not been checked.
