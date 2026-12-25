# Physics: Falling, Colliding and Jointed Bodies

`physics()` simulates rigid bodies (objects that move and collide but do not bend) and soft ones (cloth, ropes, jellies, balloons) once, as a bake, and every frame reads the saved result. Declaring it on the composition and reading it with `useBake` are described under "Bakes" in [api.md](api.md). Cloth can tear; there is no shattering.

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
| `drag` | 1 | How hard the air of `wind` (below) pulls a dynamic body; 0 leaves it alone. |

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

## Wind

`wind` on `physics()` is a list of the fields `fieldOf` takes (`wind`, `noise`, `vortex`, `point`; [api.md](api.md)), summed and read as the velocity of the air in m/s, at the simulated time in seconds. Without `wind` there is no air at all; `wind: []` is still air, which slows what moves.

```tsx
physics({
  wind: [
    { type: "wind", x: 7, y: 0, z: 2 },
    { type: "noise", scale: 0.7, strength: 3, speed: 0.8, seed: "gust" },
  ],
  cloth: { flag: { size: [2.1, 1.3], position: [0, 2.3, 0], segments: [21, 13], density: 0.2, pins: ["left"] } },
})
```

Each body group, cloth, rope and jelly has its own `drag` (default 1, 0 = untouched):

| What | Force | Notes |
|---|---|---|
| `cloth`, `jelly` | `drag` x area x the part of (air - surface velocity) across each triangle | Air along a surface does nothing. |
| dynamic body | `drag` x (air - velocity), at its centre | In newtons per m/s whatever the size, so light bodies follow the air and heavy ones hardly move. |
| `softRope` | the same, for the whole rope, shared by its particles | |

- A flag at the default `density` of 1 is heavy and sags; 0.2 flies.
- `noise` blows in x and y only. A cloth facing +Z is pushed by air with a `z` part, so give a `wind` field one.
- A drag too strong for the mass cannot carry anything past the air's own speed.
- In a flat scene the fields are written in pixels, y down: positions and radii in pixels, the air in pixels per second. `scale` of a `noise` field is per pixel.

## Sound on impact

A `hit` event is the moment two things, at least one of them a body, start to push on each other; passing close is not one, and two that part and meet again make another. `strength` is their closing speed just before contact in m/s (estimated from the push when a row is struck all within one step), `a` and `b` are item names (`b` is null for the floor or a wall), and `frame` plus `sub` is when they touch. Tune them with `events: { minStrength, limit, cooldownFrames }`: 0.5 m/s, the 500 strongest (20,000 at most) and 6 frames between two hits of the same pair.

```tsx
{pile.events({ kind: "hit" }).map((hit) => (
  <Sequence from={hit.frame}><Audio src="clack.wav" volume={Math.min(1, hit.strength / 6)} /></Sequence>
))}
```

## Soft bodies

`cloth`, `softRope`, `jelly` and `balloon` sit beside `bodies` in `physics()`, each an object of named things. They are made of particles (points with mass), fall onto the ground, walls, rigid bodies and each other, and need a 3D scene. They are all there from frame 0.

```tsx
bakes={() => ({
  room: physics({
    ground: true,
    bodies: { rod: { shape: "box", size: [2.5, 0.06, 0.06], type: "kinematic", path: rodPath } },
    cloth: { curtain: { size: [2.4, 1.8], position: [0, 1.6, 0], segments: [24, 16], attach: [{ point: "top", to: "rod" }] } },
    softRope: { cord: { from: [2, 2.6, 0], to: [3.4, 2.6, 0], segments: 24, pins: ["start"] } },
    jelly: { cube: { size: [0.9, 0.9, 0.9], position: [1, 2, 0.6] } },
  }),
})}
// in the component
<CustomMesh3D positions={() => room.points("curtain", frame())} indices={room.indices("curtain.faces")} material={{ color: "#f87171", doubleSided: true }} />
```

| Kind | Placed by | Grid (`segments`, 200 a side at most) | Saved as |
|---|---|---|---|
| `cloth` | `size: [w, h]`, `position` (centre), `rotation`. Unturned it stands facing +Z, as a plane mesh does; `rotation: [-90, 0, 0]` lays it flat. | `[20, 20]` | points `name`, triangles `name.faces` |
| `softRope` | `from`, `to` | `20` | points `name`, in order from `from` to `to` |
| `jelly` | `size: [x, y, z]`, `position` (centre), `rotation` | `[3, 3, 3]` | points `name`, outer triangles `name.faces` |
| `balloon` | `radius`, `position` (centre) | One number from 1 to 4, default 2: 42, 162, 642 or 2562 particles | points `name`, triangles `name.faces` |

| Field | Default | Notes |
|---|---|---|
| `density` | 1 | kg per square metre of cloth or balloon skin, per metre of rope, per cubic metre of jelly. |
| `friction` | 0.5 | |
| `stiffness` | 30, jelly 4 | Spring frequency in Hz; lower is stretchier and wobblier. |
| `damping` | 1, jelly 0.2 | 0 keeps wobbling; 1 stops at once. It does not slow a swing. |
| `pressure` (balloon) | 1 | The volume it holds, as a multiple of the sphere of `radius`: 1.5 swells it, 0.5 leaves it soft and flat. |
| `tearStrain` (cloth) | none | How far a thread may stretch before it snaps: 0.4 is 40% longer than at rest. |
| `thickness` (cloth, jelly, balloon), `radius` (rope) | 0.02 | How far other things are kept from a particle, in metres. |
| `pins` | `[]` | Particles that never move. |
| `attach` | `[]` | `{ point, to }`: ties particles to a rigid body, from the moment it starts, keeping the offset they have then. Attach to a `kinematic` body to move an edge. |

A particle in `pins` or `attach` is named by a side or given as a number. Cloth sides are `top`, `bottom`, `left`, `right`, `topLeft`, `topRight`, `bottomLeft` and `bottomRight` (before `rotation`); rope ends are `start` and `end`; jelly faces are `top`, `bottom`, `left`, `right`, `front` and `back`; a balloon has `top` and `bottom`, its highest and lowest particle. Cloth particle numbers run down each column, then left to right: `column * (rows + 1) + row`, which is also the order to write `uvs` in.

- An attached particle still collides with its body, so end a rope at the body's surface rather than its centre.
- A cloth does not collide with itself. Only cloth tears.
- A balloon is a skin that holds its volume. It does not float: it falls like a beach ball.
- Soft bodies make no `hit` events, including a rigid body striking one.
- 10,000 particles in all. A 40 by 40 cloth took 3.7 s to simulate 3 s in an unoptimised build on an M3 Max.

Draw a rope with `Tube3D`, reading its points as rows:

```tsx
const cord = room.useTrack("cord");
{() => {
  const path = cord(frame()) as Vec3[];
  return path.length > 1 ? <Tube3D path={path} radius={0.025} /> : null;
}}
```

The types are `PhysicsCloth`, `PhysicsClothPoint`, `PhysicsRope`, `PhysicsJelly`, `PhysicsBalloon` and `PhysicsAttachment`.

## Tearing

With `tearStrain` a cloth splits where it is pulled too far, for instance by a `kinematic` body it is attached to.

```tsx
cloth: { banner: { size: [1.6, 2], position: [0, 1.5, 0], segments: [16, 20], tearStrain: 0.35, pins: ["top"],
  attach: [{ point: "bottom", to: "puller" }] } }
// in the component
{room.events({ kind: "tear" }).map((tear) => (
  <Sequence from={tear.frame}><Audio src="rip.wav" /></Sequence>
))}
```

- Draw it as any cloth. `name.faces` then changes from frame to frame, with the same number of triangles throughout.
- The points track holds the grid's particles first, then one for every split. Before its split a spare one sits on the particle it came from.
- The number of points depends on what tore, so leave `uvs` and `colors` off a torn cloth.
- A `tear` event has the cloth's name as `a`, no `b`, the speed in m/s of the fastest split particle as `strength`, and the middle of the split as `position`. `cooldownFrames` merges a running crack into one event and `limit` counts tears with hits; `minStrength` does not apply to them.
- Pinned particles never split.
- A body overlapping the cloth at the start can push hard enough to tear it at once: leave a gap between them.

## What was run

- `physics-tear` in `examples/features/physics.tsx` (a banner pulled apart and a balloon) rendered 90 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `physics-wind` in `examples/features/physics.tsx` (a flag, a rope and two light balls in a gusty wind) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `physics-soft` in `examples/features/physics.tsx` (a curtain on a moving rod, a rope with a weight, a jelly cube) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.

- `physics-flat` in the same file (24 discs in a box) rendered 90 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/physics.tsx` (dominoes, a Newton's cradle, falling letter blocks) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- This was on macOS (Apple silicon). Equal results on Linux and Windows have not been checked.
