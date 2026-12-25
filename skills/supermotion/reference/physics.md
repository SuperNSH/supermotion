# Physics: Falling, Colliding and Jointed Bodies

`physics()` simulates rigid bodies (objects that move and collide but do not bend) once, as a bake, and every frame reads the saved result. Declaring it on the composition and reading it with `useBake` are described under "Bakes" in [api.md](api.md). There are no soft bodies, cloth, tearing or wind.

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
| `bodies.*.shape` | | `box` (`size`), `sphere` (`radius`), `capsule`, `cylinder`, `cone` (`radius`, `height`), `hull` (`points`), or `{ hull: "rock.glb" }`: the convex hull of a model file (below). |
| `type` | `dynamic` | Or `fixed`, or `kinematic`: one body that follows `path` and pushes others without being pushed. |
| `path` | | Kinematic only, instead of `positions`, `rotations`, `velocity` and `spin`: `[{ frame, position, rotation? }]`, blended linearly and held at both ends. |
| `joints` | `[]` | Ties between two bodies (below), 10,000 at most. |
| `vehicle` | | Wheels and a throttle for one body (below). |
| `positions` | required | One `[x, y, z]` or one per body. 10,000 bodies in all, in 64 body groups at most. |
| `rotations`, `velocity`, `spin` | 0 | Degrees as in `Mesh`, m/s, degrees per second. One value or one per body. The solver caps speed at 400 m/s. |
| `density`, `friction`, `restitution` | 1, 0.5, 0 | Where two surfaces touch, their values are averaged; the floor has 0.5 and 0. |
| `start` | 0 | A frame, or one per body. Until then the body is neither in the world nor drawn. |
| `release` | 0 | Dynamic only: a frame, or one per body. Until then the body is drawn and solid but held still; `velocity` and `spin` apply when it is let go. |
| `ccd` | false | For fast or thin bodies that pass through other moving ones. |

`box` and `sphere` tracks carry their size, so draw them with a `Mesh` of the default size. Give the mesh of any other shape the same size yourself: `args={[radius, height]}`, where a capsule's `height` is its straight part. A bake over 512 MiB (28 bytes per body per frame) is refused.

### Model files as hulls

`shape: { hull: "rock.glb" }` wraps the convex hull around the model's vertices in its rest pose, in the model's own units and around its own origin, so `<Mesh src="rock.glb" instances={pile.instances("rocks", frame())} />` lines up with it. The file must be self-contained (no `data:` URI and no file beside it). Changing the file bakes again. Hollows are filled in: a cup collides as if it were closed. Flat scenes do not take a model.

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

## Ragdolls and robot arms

`multibody: true` on a `hinge`, `slider`, `ball` or `fixed` joint makes `b` a link that hangs from `a`. Such a chain cannot stretch or come apart, however heavy or fast it is. Use it for a ragdoll or an arm, with `limits` on hinges to stop elbows bending backwards.

The chain must be a tree: a body hangs from one parent at most, and a joint that closes a loop stays without `multibody`. `b` is dynamic with no `velocity` or `spin`; give those to the first body and the whole chain is thrown. Neither end takes a `release`, and `a` cannot be kinematic (tie a moving body to the chain with an ordinary joint).

A body that hangs in a chain can take a `goal` (a `PhysicsGoal`): `{ path: [{ frame, position }], anchor? }`. The joints above it turn so the point `anchor` (from the body's centre, in its own frame) follows the path, and what the arm hits is pushed. A single key is a fixed target. The arm jumps to wherever the path is, so start the path where the anchor is. A target out of reach leaves the arm stretched towards it, and joint limits still hold. A goal overrides the motors of the joints it turns.

```tsx
joints: [
  { type: "ball", a: "base", b: "upper", anchorB: [-0.6, 0, 0], multibody: true },
  { type: "ball", a: "upper", b: "fore", anchorA: [0.6, 0, 0], anchorB: [-0.6, 0, 0], multibody: true },
],
// in bodies
fore: {
  shape: "box", size: [1.1, 0.16, 0.16], positions: [-1.2, 1.6, 0],
  goal: { anchor: [0.55, 0, 0], path: [{ frame: 0, position: [-0.65, 1.6, 0] }, { frame: 45, position: [-2.4, 3, 0] }] },
},
```

## Flat scenes

With `plane: { pixelsPerMetre }` the scene is flat and written in composition pixels, y down: `positions`, `velocity`, anchors and `walls: { x, y }` are `[x, y]`, `rotations` and `spin` are one clockwise angle in degrees, shapes are `box` (`size: [w, h]`), `sphere` (a disc), `capsule` and `hull`, and `gravity` stays in m/s² with y up. `ground` is refused: use a `walls.y` bound. Each body group is saved as one `[x, y, angle]` row per body; no TSX call reads those rows yet, only the events do.

## Sound on impact

A `hit` event is the moment two things, at least one of them a body, start to push on each other; passing close is not one, and two that part and meet again make another. `strength` is their closing speed just before contact in m/s (estimated from the push when a row is struck all within one step), `a` and `b` are item names (`b` is null for the floor or a wall), and `frame` plus `sub` is when they touch. Tune them with `events: { minStrength, limit, cooldownFrames }`: 0.5 m/s, the 500 strongest (20,000 at most) and 6 frames between two hits of the same pair.

```tsx
{pile.events({ kind: "hit" }).map((hit) => (
  <Sequence from={hit.frame}><Audio src="clack.wav" volume={Math.min(1, hit.strength / 6)} /></Sequence>
))}
```

## Vehicles

`vehicle` (a `PhysicsVehicle`) puts wheels on one box or other dynamic body and drives it: a car over bumps.

```tsx
bodies: { car: { shape: "box", size: [2, 0.4, 1.1], positions: [-4, 0.8, 0], density: 100 } },
vehicle: {
  chassis: "car",
  wheels: [-0.75, 0.75].flatMap((x) => [-0.65, 0.65].map((z) => ({ position: [x, -0.1, z], radius: 0.3 }))),
  throttle: [{ frame: 0, value: 0 }, { frame: 30, value: 2.5 }],
},
// in the component
<Mesh geometry="cylinder" args={[0.3, 0.2]} instances={drive.instances("car.wheels", frame())} />
```

| Field | Notes |
|---|---|
| `chassis` | The name of a body group with one dynamic body. The car faces its +x. |
| `wheels` | 1 to 16 of `{ position, radius }`. `position` is where the spring is fixed, from the chassis' centre in its own frame; unloaded, the wheel's middle hangs `radius` below it. |
| `throttle` | `[{ frame, value }]`, blended linearly and held at both ends. `value` is the push in m/s², shared by all wheels; below 0 it drives backwards, and at 0 the car coasts. |

The wheels are a pose track named after the chassis, `car.wheels`, that turns as they roll and suits a `cylinder` mesh. A wheel is a ray to whatever is under it, not a solid, so only the chassis bumps into things. There is no steering or brake, and flat scenes take no vehicle. The chassis can be either end of a joint, `multibody` ones too, to hang something on the car.

## Shattering

`shatter` (`shatter({ width, height, pieces, seed, impact? })`, a `ShatterOptions`) returns a `ShatterPiece[]`: it cuts a card or pane into convex pieces that cover it exactly once. `pieces` is 1 to 1,000. The same arguments give the same pieces. `impact` is a point `[x, y]` on the card that the pieces crowd around.

| Piece field | Notes |
|---|---|
| `center` | The middle of the piece, `[x, y]` from the card's top left, y down, in the units of `width`. |
| `points` | Its corners in the same coordinates, for SVG or `Path`. |
| `outline` | Its corners from `center`, y up, for `Extrude3D contours` and `hull` points. |
| `clipPath` | A CSS `polygon()` in pixels that cuts the piece out of a view the size of the card. |

In 3D, each piece is one `hull` body group, held with `release` until the hit. A bake holds 64 body groups, so keep the pieces and everything else within that.

```tsx
const pane = shatter({ width: 5, height: 3, pieces: 48, seed: "pane", impact: [2.2, 1.3] });
const shards = Object.fromEntries(
  pane.map((piece, item) => [`shard${item}`, {
    shape: "hull",
    points: [0, 0.06].flatMap((z) => piece.outline.map(([x, y]) => [x, y, z])),
    positions: [piece.center[0] - 2.5, 3.8 - piece.center[1], 0],
    release: 13,
  }]),
);
// declare bakes={{ world: physics({ ground: true, bodies: shards }) }}, then draw each piece
<Extrude3D contours={[piece.outline]} depth={0.06} instances={world.instances(`shard${item}`, frame())} />
```

For a flat card, draw one copy of the card per piece with `clipPath: piece.clipPath` and move each with a `transform` around `center`. A flat `physics` scene cannot move them yet, because no TSX call reads its rows. Adjacent clipped copies leave hairline seams, so show the whole card until it breaks.

## What was run

- `examples/features/physics.tsx` (dominoes, a Newton's cradle, falling letter blocks) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/shatter.tsx` (a 3D pane hit by a ball, 75 frames, and a flat card, 45 frames) rendered on the CPU with equal frame hashes at 1 and 8 workers.
- A scene that drops three copies of a small OBJ model onto the floor rendered 60 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/ragdoll.tsx` (a ragdoll thrown down steps and an arm that follows a goal through crates) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/vehicle.tsx` (a car driving over bumps into crates) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.
- This was on macOS (Apple silicon). Equal results on Linux and Windows have not been checked.
