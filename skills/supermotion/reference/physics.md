# Physics: Falling, Colliding and Jointed Bodies

`physics()` simulates rigid bodies (objects that move and collide but do not bend), liquids and soft bodies (cloth, ropes, jellies, balloons) once, as a bake, and every frame reads the saved result. Declaring it on the composition and reading it with `useBake` are described under "Bakes" in [api.md](api.md). A bake is as long as the composition unless `physics({ frames: 240, ... })` says otherwise, and holds its last state after that. Cloth can tear, a car can drive, `shatter` cuts a card into pieces that fall, and `fracture` does the same to a model.

For a rope or cable that only has to hang and sway, use `catenary` ([three.md](three.md)), which needs no simulation.

## Water

Give a 3D physics bake one or more named fills. The floor, walls and rigid bodies contain or displace the water. The water pushes dynamic bodies back. Its density is 1,000 kg/m³. Try a sphere of density 650 to float or 1,500 to sink.

```tsx
bakes={() => ({
  tank: physics({
    ground: true,
    walls: { x: [-1.8, 1.8], z: [-1.2, 1.2] },
    bodies: {
      ball: { shape: "sphere", radius: 0.42, density: 650, positions: [-0.4, 3, 0.1], velocity: [0.8, -5, 0] },
    },
    water: {
      pool: { fill: { box: [3.6, 1, 2.4], position: [0, 0.5, 0] }, drop: 0.06, settle: 75 },
    },
  }),
})}
```

Inside `Scene3D`, draw the liquid and the sphere from the same bake.

```tsx
<Fluid3D baked="tank" of="pool" material={{ color: "#54bbd6", transmission: 0.85, ior: 1.33, thickness: 0.4 }} />
<Mesh geometry="sphere" instances={() => tank.instances("ball", frame())} material={{ color: "#ef4444" }} />
```

Read `const tank = useBake("tank")` in the component for the sphere. `Fluid3D` reads the local frame, as `tank()` does, so `Sequence`, `Freeze` and a hit stop hold both together. Pass `at` to show another frame.

| Field | Default | Meaning |
|---|---|---|
| `fill` | required | A centred `{ box: [width, height, depth], position }`, `{ ball: radius, position }` or upright `{ cylinder: [radius, height], position }`. A spout is shown below. |
| `drop` | 0.1 | Particle radius in metres. Halving it costs roughly eight times as many particles. Fills with equal radii interact. Different radii use separate solvers and share the rigid bodies. |
| `thickness` | 0.5 | Viscosity. Use 0 for thin water, 10 for honey or 100 for slime. Material `thickness` controls how light travels through the surface. |
| `start` | 0 | First frame of the fill or stream. |
| `settle` | 60 | Pre-roll frames for a volume present at frame zero. Colliders stay still. Spouts and later fills start fresh. |
| `smooth` | 1 | Multiplier for the surface reconstruction radius. Increase it to blend nearby drops. |

A spout emits a disc of drops every particle diameter of travel from `start` up to but excluding `until`. Speed is in metres per second. The direction is normalized.

```tsx
water: {
  jet: { fill: { spout: { at: [0, 2, 0], direction: [1, -1, 0], radius: 0.24, speed: 3, until: 45 } } },
}
```

The bake can hold 60,000 water particles across all fills, including emitted drops. Each particle takes 12 bytes per frame for three lossless 32-bit coordinates. At that limit, 150 frames take 108 MB before headers and other tracks. The whole bake must fit in 512 MiB. The default 240 physics steps per second can subdivide further for fast flow.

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
```

Inside the component

```tsx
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
| `burst` | `[]` | Pushes away from a point (below), 1,000 at most. |
| `positions` | required | One `[x, y, z]` or one per body. 10,000 bodies in all, in 256 body groups at most. |
| `rotations`, `velocity`, `spin` | 0 | Degrees as in `Mesh`, m/s, degrees per second. One value or one per body. The solver caps speed at 400 m/s. |
| `density`, `friction`, `restitution` | 1, 0.5, 0 | Where two surfaces touch, their values are averaged; the floor has 0.5 and 0. |
| `start` | 0 | A frame, or one per body. Until then the body is neither in the world nor drawn. |
| `release` | 0 | Dynamic only: a frame, or one per body. Until then the body is drawn and solid but held still; `velocity` and `spin` apply when it is let go. Or `{ hit, minStrength? }`: held until a body of the group `hit` strikes it ("Release on a hit" below). |
| `supports` | false | Held bodies only: let go when no chain of `neighbors` links it to a `fixed` body any more. |
| `neighbors` | `[]` | Names of the bodies this one leans on or carries. Only for a group of one body; a link counts both ways. |
| `ccd` | false | For fast or thin bodies that pass through other moving ones. |
| `drag` | 1 | How hard the air of `wind` (below) pulls a dynamic body; 0 leaves it alone. |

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

`multibody: true` on a `hinge`, `slider`, `ball` or `fixed` joint makes `b` a link that hangs from `a`. Such a chain cannot stretch or come apart, however heavy or fast it is, and otherwise swings as it would without `multibody`. Use it for a ragdoll or an arm, with `limits` on hinges to stop elbows bending backwards.

The chain must be a tree: a body hangs from one parent at most, and a joint that closes a loop stays without `multibody`. `b` is dynamic with no `velocity` or `spin`; give those to the first body and the whole chain is thrown. Neither end takes a `release`, and `a` cannot be kinematic (tie a moving body to the chain with an ordinary joint). Any joint without `multibody`, `rope` and `spring` included, may tie another body to a link. A rope or spring between two links of one chain cannot fold it while the chain is dead straight, so start it slightly bent. Cloth, soft ropes, jellies and balloons land on the links as on any other body, and `attach` ties them to one.

A body that hangs in a chain can take a `goal` (a `PhysicsGoal`): `{ path: [{ frame, position }], anchor? }`. The joints above it turn so the point `anchor` (from the body's centre, in its own frame) follows the path, and what the arm hits is pushed. A single key is a fixed target. The arm jumps to wherever the path is, so start the path where the anchor is. A target out of reach leaves the arm stretched towards it, and joint limits still hold. A goal overrides the motors of the joints it turns.

```tsx
joints: [
  { type: "ball", a: "base", b: "upper", anchorB: [-0.6, 0, 0], multibody: true },
  { type: "ball", a: "upper", b: "fore", anchorA: [0.6, 0, 0], anchorB: [-0.6, 0, 0], multibody: true },
],
```

In `bodies`

```tsx
fore: {
  shape: "box", size: [1.1, 0.16, 0.16], positions: [-1.2, 1.6, 0],
  goal: { anchor: [0.55, 0, 0], path: [{ frame: 0, position: [-0.65, 1.6, 0] }, { frame: 45, position: [-2.4, 3, 0] }] },
},
```

## Characters: `rig` and falling

`rig(src, { prefix, clips, ... })` returns an entry for `bodies`: one capsule per limb of a character model, which follows the model's clips and pushes whatever it meets. `release` lets go of it, and it falls as a ragdoll.

```tsx
const clips = [{ clip: "Walk" }];
// declared on the composition
bakes={() => ({
  fall: physics({
    ground: true,
    bodies: {
      ...rig("cast/mia.glb", { prefix: "mia", clips, release: { hit: "ball" }, rise: { after: 60 } }),
      ball: { shape: "sphere", radius: 0.2, density: 40, positions: [0, 1.3, 3], velocity: [0, 1, -8] },
    },
    cloth: { cape: { size: [0.5, 0.9], position: [0, 1, -0.2], attach: [{ point: "top", to: "mia.Spine2" }] } },
  }),
})}
// in the component
<Mesh src="cast/mia.glb" animations={playClips(clips, frame(), fps)} nodes={{ baked: "fall" }} />
```

| Field (`PhysicsRigOptions`) | Default | Notes |
|---|---|---|
| `prefix` | required | The rig's name. Each limb is a body `mia.LeftArm`, named after its node without a namespace such as `mixamorig:`. `attach`, `joints` and `hit` take these names. |
| `clips` | none (rest pose) | `[{ clip, time?, timeScale?, loop?, weight?, additive? }]`, as in the `animations` of `Mesh`, except that `time` is the clip's time at frame 0 and `weight` may be `[[frame, weight], ...]`. `playClips` turns the list into the `animations` for a frame: `playClips(clips, frame, fps)`. |
| `at`, `path` | origin | `at: { position?, rotation?, scale? }` places the model, `path: [{ frame, position, rotation? }]` moves it. Give the `Mesh` the same place. |
| `bones` | found by name | Node names to use. Without it, names like `Hips`, `Spine`, `LeftArm`, `thigh_l` or `J_Bip_L_UpperArm` are recognised. They must hang from one root. |
| `thickness` | 1 | Scales the capsules' radii, which are a share of each bone's length or of the torso. They are not fitted to the skin. |
| `release` | never | A frame, or `{ hit: name, minStrength? }`: when that body, group or other rig first strikes a limb at `minStrength` (2 m/s) or more. The limbs keep the speed the clip gave them, and the hit pushes the limb it struck once. |
| `rise` | stays down | `{ after, frames? }`: `after` frames from the release, the model blends from where it lies back into its clips over `frames` (15). |
| `density`, `friction`, `restitution`, `drag`, `ccd` | as for a body | |

A rig writes two tracks. `mia` holds the capsules, and `mia.nodes` the pose of the nodes, which `nodes={{ baked: "fall" }}` on `Mesh` reads (add `rig: "mia"` when a bake holds several; [three.md](three.md)). Both count towards the 64 body groups. Limbs of one rig pass through each other until it falls, and those that overlap at that moment keep doing so. A rig needs a 3D scene and a self-contained model file. A ragdoll does not try to keep its balance, and `rise` is a blend, so the model does not push itself up with its hands.

## Hair and tails: `springs`

`springs()` is a bake of its own. It lets chains of a model's nodes trail behind its clips and swing back.

```tsx
bakes={() => ({
  hair: springs({
    model: "cast/mia.glb",
    clips,
    chains: { tail: { from: "Hair_01", stiffness: 0.35, damping: 0.5, gravity: 0.3, radius: 0.02 } },
    colliders: ["Head", "Spine2"],
  }),
})}
<Mesh src="cast/mia.glb" animations={playClips(clips, frame(), fps)} nodes={{ baked: "hair" }} />
```

`clips`, `at`, `path` and `wind` are written as for `rig` and `physics`. Pass the `path` the model walks along, or its hair will not trail behind the walk.

| Field of a chain (`SpringChain`) | Default | Notes |
|---|---|---|
| `from`, `to` | `to`: the end of the chain | The first and last node. `to` is needed where the nodes branch. |
| `tail` | 0 | Metres past the last node, which only turns if this is above 0. |
| `stiffness` | 0.3 | 0 to 1: how hard it returns to the clip's pose. |
| `damping` | 0.5 | 0 swings on, 1 returns without overshooting. |
| `gravity` | 0 | 1 is real gravity. It acts as the model leans away from its rest pose, so an upright model keeps the hair as modelled. |
| `radius` | 0 | Metres kept from colliders. |
| `limit` | none | Degrees a node may turn away from the clip's pose. |
| `drag` | 1 | How hard `wind` pulls. |

A collider (`SpringCollider`) is a node name (a capsule along that bone), `{ node, radius? }`, `{ position, radius }`, `{ from, to, radius }`, or a plane `{ normal, distance? }`; the last three stay where they are in the scene. The joints of the hair are kept out of them, not the stretch between two joints. Chains do not collide with each other.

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
```

Inside the component

```tsx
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
| `stiffness` | 30, jelly 4 | Spring frequency in Hz for the default grid along the longest side; lower is stretchier and wobblier. Finer or coarser `segments` keep the same stretch: the frequency of each spring follows its length. |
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
- `segments` sets how finely a thing folds and what it costs, not how firm it is. A grid with more than 20 segments along a side also takes more solver passes.
- 10,000 particles in all. A 40 by 40 cloth took 1.2 s to simulate 3 s in a development build on an M3 Max.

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
```

Inside the component

```tsx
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

## Vehicles

`vehicle` (a `PhysicsVehicle`) puts wheels on one box or other dynamic body and drives it: a car over bumps.

```tsx
bodies: { car: { shape: "box", size: [2, 0.4, 1.1], positions: [-4, 0.8, 0], density: 100 } },
vehicle: {
  chassis: "car",
  wheels: [-0.75, 0.75].flatMap((x) => [-0.65, 0.65].map((z) => ({ position: [x, -0.1, z], radius: 0.3 }))),
  throttle: [{ frame: 0, value: 0 }, { frame: 30, value: 2.5 }],
},
```

Inside the component

```tsx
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

In 3D, each piece is one `hull` body group, held with `release` until the hit. A bake holds 256 tracks, so keep the pieces and everything else within that. A body group takes one track; a cloth, jelly or balloon takes two.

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
```

Declare `bakes={{ world: physics({ ground: true, bodies: shards }) }}`, then draw each piece.

```tsx
<Extrude3D contours={[piece.outline]} depth={0.06} instances={world.instances(`shard${item}`, frame())} />
```

For a flat card, draw one copy of the card per piece with `clipPath: piece.clipPath` and move each with a `transform` around `center`. To let physics move them, make each piece a `hull` group in a flat scene, with `points: piece.points.map(([x, y]) => [x - piece.center[0], y - piece.center[1]])` and `positions` at the card's top left plus `piece.center`. Then `const [x, y, angle] = useBake(name).useTrack(group)(frame())[0]` gives the piece's `translate(x - center[0], y - center[1]) rotate(angle)`; the row is missing until the preview has baked. Adjacent clipped copies leave hairline seams, so show the whole card until it breaks.

## Release on a hit

`release: { hit: "ball", minStrength: 3 }` (a `PhysicsRelease`) holds a body until one of the group `ball` strikes it at 3 m/s or more; `minStrength` is 2 by default. `hit` names another group of dynamic bodies. The body moves on the frame after the touch, and a heavy striker keeps the rest of its speed and goes on through.

Touching held bodies waiting for the same group cascade-release in the same step when pushed by the striker or by anything that group freed (including pieces freed through lost support), provided the push leaves the released piece at least `minStrength` m/s faster than it began (not counting gravity). A push too weak to reach `minStrength` leaves the piece held and stops what pushed it.

With `supports: true`, every release is followed by a check: a held body that no chain of held `neighbors` ties to a `fixed` body is let go too, so a roof comes down when its walls are gone.

Each body with a `release` that is let go gives a `release` event: `a` is the body, `b` the striker or the piece that pushed it (null for a frame or a lost support), `strength` the closing speed on a direct strike or the speed gained in m/s when pushed (0 without a striker), and `position` the body's origin. `events` settings do not apply to it.

## Bursts

`burst: [{ frame, position, strength, radius, lineOfSight? }]` (each a `PhysicsBurst`) pushes every free dynamic body away from `position` at the start of `frame`. `strength` is the push in newton seconds at the point itself and falls evenly to 0 at `radius`, so light bodies fly further. With `lineOfSight: true` a body behind another one is not pushed. A held body is not pushed, so set the burst a few frames after the release. Soft bodies are not pushed.

## Breaking a model

`fracture(src, options?)` cuts a model file into solid pieces, `bodies()` turns them into body groups, and `Pieces3D` draws them. Call `fracture` at the top of the file: it reads the model while the composition loads.

```tsx
const house = fracture("house.glb", { pieces: 40, at: [0.9, 3, 2.5], spread: 1.4, seed: 4 });

const crash = () => ({
  crash: physics({
    ground: true,
    bodies: {
      ball: { shape: "sphere", radius: 0.5, density: 12, positions: [5, 3.6, 14], velocity: [-10, 1, -28], ccd: true },
      ...house.bodies({ density: 0.4, release: { hit: "ball" }, supports: true, fixedBelow: 1.2 }),
    },
  }),
});
// in the component, with bakes={crash} on the composition
<Pieces3D of={house} baked="crash" inside={{ color: "#ffdf9a" }} />
```

| `FractureOptions` | Default | Notes |
|---|---|---|
| `name` | file stem | Prefix for the piece names (`name-0`, `name-1`). Give each a `name` when a bake holds more than one of the same file. Files with the same name in different folders clash too. |
| `pieces` | 24 | 2 to 200. Fewer come back when a piece would hold no surface. |
| `at` | the middle | Half the pieces gather round this point, so they are smaller there. Put it where the hit lands. |
| `spread` | a quarter of `size` | How far from `at` they gather: a number, or one per axis. |
| `size` | the model's own | The box around the model's middle in which the pieces start. The whole model is cut whatever it is. |
| `grain` | `[1, 1, 1]` | How long pieces are along each axis: `[1, 4, 1]` gives upright splinters. |
| `seed` | 1 | A whole number or text. The same model and options give the same pieces. |
| `thickness`, `fill` | 0, false | As in `cut` ([three.md](three.md)), for models made of single-sided walls. |

The model is cut in its rest pose and its own units, so `Pieces3D` takes no `deform`, and `bodies()` places the pieces where the file has them.

A `Fracture` has `pieces`, a list of `FracturePiece`: `name` (`house-0`, also the name of its body group), `center`, `points` (up to 64 corners from `center`), `planes`, `volume` and `neighbors`. `pieces` and `bodies()` can be read inside `bakes` and in the component, not at the top of the file. `bodies` takes `density`, `friction`, `restitution`, `drag`, `ccd`, `velocity`, `spin`, `release` and `supports` for all pieces (`FractureBodies`), and `fixedBelow`: pieces whose centre is lower than this stay `fixed`.

`Pieces3D` (`Pieces3DProps`) draws the uncut model until the first piece is released, so nothing gives the cuts away, and the pieces after that. `inside` and `insideScale` are the material of the broken faces, `at` is the frame to draw (default: the current one), and the other props are those of `Mesh`. Every piece is a cut of the whole model, so a dense model with many pieces takes long to prepare.

Pieces collide as their convex hulls: a piece of a hollow wall is solid to the others. `examples/features/break.tsx` adds dust, thuds, marks on the ground, a flash and a camera shake, all read from the bake's events.

## What was run

- `physics-tear` in `examples/features/physics.tsx` (a banner pulled apart and a balloon) rendered 90 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `physics-wind` in `examples/features/physics.tsx` (a flag, a rope and two light balls in a gusty wind) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `physics-soft` in `examples/features/physics.tsx` (a curtain on a moving rod, a rope with a weight, a jelly cube) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.

- `rig` and `springs` have tests in the repository; no example with them has been rendered yet.
- `physics-flat` in the same file (24 discs in a box) rendered 90 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/physics.tsx` (dominoes, a Newton's cradle, falling letter blocks) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/shatter.tsx` (a 3D pane hit by a ball, 75 frames, and a flat card, 45 frames) rendered on the CPU with equal frame hashes at 1 and 8 workers.
- A scene that drops three copies of a small OBJ model onto the floor rendered 60 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/ragdoll.tsx` (a ragdoll thrown down steps and an arm that follows a goal through crates) rendered 150 frames on the CPU with equal frame hashes at 1 and 8 workers.
- `examples/features/vehicle.tsx` (a car driving over bumps into crates) rendered 120 frames on the CPU with equal frame hashes at 1 and 8 workers.
- The runs above were on macOS (Apple silicon).
- On Linux (Ubuntu 24.04, NVIDIA L4) nine physics scenes, water included, rendered 150 frames each on the GPU and on the CPU. The bakes and the GPU frame hashes were equal at 1 and 4 workers.
- A bake can differ between systems. Seven of the nine were equal on Linux and macOS; the balloon moved by up to 1.9 cm, and the pieces of the broken pane landed in other places. Render every part of a video on the same system.
- Windows, Intel Macs and other GPUs have not been checked.
