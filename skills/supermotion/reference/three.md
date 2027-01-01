# Three: 3D Scenes, Physics & Contact Math

`<Scene3D>` renders one PBR frame via `supermotion-3d`: on `wgpu` under `--renderer gpu` (or `auto` on frames with a 3D scene), drawing the GPU texture directly without a CPU copy, or on the CPU rasterizer under `--renderer cpu`. On one machine, frames are byte-identical at any worker count; GPU vs CPU and cross-machine float math can differ in the last bit, so compare 3D renders with `supermotion diff --threshold 0.98`.

Path tracing and caustics on the CPU stop with `ERR_MOTION_SLOW_CPU` unless `--allow-slow-cpu`, `SUPERMOTION_ALLOW_SLOW_CPU=1` or MCP `allow_slow_cpu: true` is set (or confirmed with `y` on an interactive terminal). Single pictures and runs under 10 frames without path tracing render directly; heavy non-pathtraced 3D videos of 10 or more frames warn once on stderr and continue.

Every prop of `Scene3D` and of the 3D components takes a value or a function returning one. An expression that reads the frame (`rotation={[0, frame() * 1.2, 0]}`), the function form (`rotation={() => [0, frame() * 1.2, 0]}`), a spread and a prop that is present on some frames only all animate and render the same pixels. `Surface3D`'s `fn` may read `frame()` too. A part whose props do not change between frames is built once and reused, so split a heavy constant mesh from the props that move it (`position`, `rotation` and `scale` never rebuild geometry). Destructuring props or reading `frame()` into a constant in the component body reads the value once, and it stays at that frame.

## 1. Coordinate System, Primitive Axes & Floor Contact Math

- **Axes:** `+Y` is up, camera looks down `-Z`, world units are meters, `rotation` is `[rx, ry, rz]` in **degrees**.
- **Never guess resting heights.** Every primitive is centered on its local origin. When resting objects on a plinth whose top face sits at `plinthTop = plinthY + plinthHeight / 2`, compute exact `y` from the geometry arguments so nothing sinks or floats:

| Geometry | `args` (defaults) | Default Orientation | Exact `y` Resting on `plinthTop` |
|---|---|---|---|
| `box` | `[w, h, d]` (`1, 1, 1`) | Axis-aligned, centered | `plinthTop + h / 2` |
| `roundedBox` | `[w, h, d, r]` (`1, 1, 1, 0.15`) | Axis-aligned, centered (`r <= min/2`) | `plinthTop + h / 2` |
| `sphere` | `[r]` (`1`) | Centered | `plinthTop + r` |
| `cylinder` | `[r, h]` (`0.5, 1`) | Upright along `+Y` | `plinthTop + h / 2` |
| `cone` | `[r, h]` (`0.5, 1`) | Upright along `+Y`, base at `-h/2` | `plinthTop + h / 2` |
| `capsule` | `[r, length]` (`0.4, 1`) | Upright along `+Y`, total height `length + 2r` | `plinthTop + length / 2 + r` |
| `torus` | `[R, tube]` (`1, 0.35`) | **Lies FLAT in horizontal XZ plane!** | Flat: `plinthTop + tube` · **Upright (`rotation={[90, 0, 0]}`): `plinthTop + R + tube`** |
| `plane` | `[w, h]` (`1, 1`) | **Vertical in XY plane, normal `+Z`!** | Floor: `rotation={[-90, 0, 0]}`, `position={[0, plinthTop, 0]}` |
| `icosahedron` | `[r, detail]` (`1, 0`; detail `0..4`) | Centered | `plinthTop + r` |
| `tetrahedron` | `[r, detail]` (`1, 0`; detail `0..4`) | Centered | `plinthTop + r / Math.sqrt(3)` (detail `0`; `plinthTop + r` subdivided) |
| `octahedron` | `[r, detail]` (`1, 0`; detail `0..4`) | Centered | `plinthTop + r` |
| `dodecahedron` | `[r, detail]` (`1, 0`; detail `0..4`) | Centered | `plinthTop + r * ((1 + Math.sqrt(5)) / (2 * Math.sqrt(3)))` (detail `0`; `plinthTop + r` subdivided) |
| `torusKnot` | `[R, minor, p, q, tube]` (`1, 0.4, 2, 3, 0.12`) | Centered in XY (`p, q` in `1..512`) | `plinthTop + R + minor + tube` |
| `ring` | `[inner, outer, segments]` (`0.5, 1, 32`) | Flat in XY plane, normal `+Z` | Flat (`rotation={[-90, 0, 0]}`): `plinthTop` |
| `frustum` | `[bottomRadius, topRadius, height, segments]` (`0.5, 0.25, 1, 32`) | Upright along `+Y`, centered (`segments` `3..512`, cap omitted when radius `0`) | `plinthTop + height / 2` |
| `circle` | `[radius, segments]` (`1, 32`) | Flat in XY plane, normal `+Z` (`segments` `3..512`) | Flat (`rotation={[-90, 0, 0]}`): `plinthTop` |

**Common contact bugs to avoid:**
- A `torus` without `rotation={[90, 0, 0]}` lies flat like a coaster; placing an upright `torus` at `plinthTop + tube` sinks half the ring through the plinth.
- A `plane` without `rotation={[-90, 0, 0]}` stands vertically like a wall.
- For a floating plinth slab (`roundedBox` of height `0.4` centered at `y = 0`), `plinthTop = 0.2`.

## 2. Camera Framing, Studio Lighting & Callouts

### Elevated 3/4 Framing (Never Flat Eye-Level)
- **Elevation (`EL`):** `16°–22°` above the subject's center (`height = radius * Math.sin(el)`). Flat shots (`EL < 12°`) hide the plinth plane, flatten spatial depth, and crop tall monoliths against the top frame edge.
- **Field of view (`fov`):** `34°–36°` for product and architectural studio shots (minimal perspective distortion; avoid wide-angle `> 50°`).
- **Floating plinth island:** Size the plinth (`5.2 x 0.45 x 3.6`, dark matte stone `#151922`, roughness `0.72`) and pull the camera back enough (`radius ~ 7.5–9.5`) so the whole island silhouette floats cleanly inside dark studio space with breathing room above every monolith.
- **Ease camera sweeps:** Never run `turntable` or `orbit` at flat constant speed (reads as a screensaver). Pass an eased frame via `interpolate(..., Easing.inOut(Easing.cubic))` and turn `45°–150°` rather than spinning endlessly.

### Physical Lighting Calibration
- **Key light:** `<Light type="directional" intensity={2.2–2.8} position={[4, 7, 4]} />`. With `shadows` on, every directional, spot and point light casts a PCF shadow map and `castShadow={false}` opts one out. A directional or spot light takes one map, a point light six 90° faces; `shadowMapSize` (`64..4096`) defaults to `2048` for a directional light and `1024` for a spot light or each point-light face.
- **Ambient fill:** Subtle `<Light type="ambient" intensity={0.15–0.35} />` so dark studio troughs stay rich.
- **Rim & accent point/spot lights:** Point and spot lights use **physical inverse-square attenuation** (`intensity / distance²`). At `3–4` world units from the subject, use **`intensity` `12–20`** (e.g., cool `#38bdf8` rim left-back + warm `#f59e0b` rim right-back) so colored specular highlights read cleanly on metals and clearcoat. Intensities of `1–2` at distance `4` are practically invisible (`2 / 16 = 0.125`).
- **Studio softboxes (`rectArea`):** `<Light type="rectArea" width={4} height={0.6} position={[0, 2.4, 3]} target={[0, 0, 0]} intensity={2} />` places a single-sided rectangular emitter at `position` aimed toward `target` (default `width = 1`, `height = 1`). Front-face emission only; `width`, `height`, `position`, and `target` can be reactive functions.
- **Light groups:** `lightGroup="cast"` (or a list of names) on a `Group3D` or a mesh names it, and `<Light only="cast" />` or `<Light except="cast" />` picks what the light shines on. `only` lights objects in at least one of the named groups; `except` lights all others, those in no group included. Give one of the two. Children take the group's names, and their own `lightGroup` replaces them. A name that no object has is not an error. This decides only what is lit: a skipped object still casts that light's shadow (`castShadow={false}` turns that off), and a `shadowCatcher` shows only the shadows of lights that reach it. `environment`, `LightProbe3D`, emissive colour and the lights of a model file reach everything, a `Volume3D` takes light whatever the groups, and unlit things (points, sprites, lines, `unlit` materials) ignore `lightGroup`. In path mode a skipped object can still get the light by way of another surface, `caustics` with `only` or `except` fails the render, and the scene is traced on the CPU.
- **Lens instead of angles:** `camera={{ position, target, focalLength: 50, sensorWidth: 36, fStop: 1.8 }}`. `focalLength` and `sensorWidth` (default `36`) are millimetres; the vertical field of view comes from them and the picture's aspect (50 mm at 16:9 is 22.9°). `fStop` needs `dof={{ focusDistance }}` and sets the aperture, taking one world unit as one metre; `maxBlur` still caps the blur. Give `fov` or `focalLength`, and `aperture` or `fStop`, not both. `sceneDesc` does not know the picture size, so a `focalLength` camera there is an error; `sceneTexture` works.
- **Tone mapping:** `"aces"` (default, filmic AP1 RRT+ODT, rich contrast on dark studio scenes), `"neutral"` (Khronos PBR Neutral, preserves brand hues on light grounds, crushes darks below `#505050`), `"agx"` (very bright light rolls off softly towards white instead of saturating; flatter than `aces`), `"linear"` (exact hex match for unlit/emissive graphics). Multiply `exposure` (default `1`) to fine-tune.

### Side outputs: depth, normals, ids and mattes

`output` on `Scene3D` (or in a `sceneDesc` scene) draws data about the front-most surface in place of the picture. Give surfaces an id with `objectId={1..255}` on any object or `Group3D`; children inherit it and their own wins.

| `output` | Picture |
|---|---|
| `"color"` (default) | The normal render |
| `{ kind: "depth", near, far }` | Grey by distance along the view: black at `near`, white at `far` and for the background |
| `"normal"` | View-space normal as `n·0.5+0.5`; transparent background |
| `"objectId"` | Grey level equal to the id, background `0`, never anti-aliased |
| `{ kind: "matte", ids: [1] }` | White, with alpha equal to the visible coverage of those ids |

The result is an ordinary image, so a `Layer` matte or a shader effect can read it. Text behind an object is the scene, then the text, then the same scene again masked by its matte:

```tsx
<Scene3D width={1280} height={720} camera={camera}>{objects}</Scene3D>
<Title />
<Layer matte={{ element: <Scene3D width={1280} height={720} camera={camera} output={{ kind: "matte", ids: [1] }}>{objects}</Scene3D> }}>
  <Scene3D width={1280} height={720} camera={camera}>{objects}</Scene3D>
</Layer>
```

- Lights, shadows, fog, bloom, ambient occlusion, depth of field, `post` and tone mapping do not apply.
- A surface under half opacity is not there; shadow catchers and contact shadows never are.
- Eight bits of depth are coarse: keep `near` and `far` close around the subject.
- With `motionBlur`, depth, normal and id use the middle sub-frame; a matte is blurred.
- `normal` shows the mesh's own normals: `normalMap` and `bumpMap` do not show in it.
- A `shaderMaterial` or `surfaceMaterial` is drawn as a solid surface (its `discard` and alpha are not seen); one with `vertexWgsl` is an error.
- Each `Scene3D` with an `output` draws the scene once more. To use several pictures of one scene, name them in `outputs`:

```tsx
<Scene3D width={1280} height={720} camera={camera} outputs={{ ink: "normal", hero: { kind: "matte", ids: [1] } }}>
  {objects}
  <SceneOutput of="ink" style={{ opacity: 0.4 }} />
</Scene3D>
```

- `outputs` maps a name to any `output` value. The `Scene3D` still shows its normal picture; `SceneOutput` shows a named one on top of it, at the same place and size unless `style` says otherwise. It can sit in a `Layer`, a `ShaderEffect` or a `View` inside the `Scene3D`.
- A named picture is the one its own `Scene3D output` would draw: the same bytes on the CPU. On the GPU the named pictures share one extra pass, up to what the graphics card takes at once (at most 5), and the rest are drawn alone.
- With `motionBlur`, a `matte` in `outputs` still draws every sub-frame on the GPU. An equirectangular scene draws each named picture alone.
- Set `outputs` when the `Scene3D` mounts; its names and values may change later. Names start with a letter and hold letters, digits, `_` and `-`; `color` is taken by the normal picture. A `SceneOutput` with an unknown name or outside a `Scene3D` fails the render.

### Path-traced mode: `quality`

```tsx
<Scene3D width={1920} height={1080} camera={camera} environment="studio" quality={{ mode: "path", samples: 64, bounces: 4, seed: 0 }}>
```

`quality` follows light paths instead of rasterising: colour bounces between surfaces, emissive surfaces light their surroundings, metal mirrors the other objects and glass shows the glass behind it. Without `quality` nothing changes.

- `denoise` (default `true`) smooths the grain of a frame after tracing it, keeping edges it can tell apart by depth, surface direction and colour. It looks at one frame only, so grain that moves between frames (a `seed` that follows the frame) still flickers a little. Fine shadow detail can soften; `denoise: false` leaves the raw samples.
- `caustics: true` traces light forward from each shadow-casting lamp through solid glass (`transmission` above 0 and `thickness` above 0), so a glass ball or lens focuses it into bright shapes. Without it, light passes straight through glass, tinted. Light from the environment and from emissive surfaces reaches through glass either way. The patterns are smoothed over 1/40 of the size of all solid glass in the scene taken together, so a pane cut into pieces lets the same light through as a whole one, and a small bead beside a large ball gets a soft spot. Default `false`.
- `samples` (1 to 4096, default 64) is the number of paths per pixel: fewer is faster and grainier. `bounces` (1 to 16, default 4) does not count glass surfaces; a path crosses up to 16 of those on top. The grain stays still on screen unless `seed` follows the frame.
- Under `--renderer gpu` or `auto` the graphics card traces it, close to the CPU's picture but not byte for byte. The CPU traces it instead, and the picture is uploaded, when the scene has `caustics`, a `lens`, a light `map`, a `LightProbe3D`, a `Light` with `only` or `except`, an `aoMap`, an `alphaMap`, a clearcoat, sheen or other extra surface map, `anisotropy`, `iridescence` or `dispersion`, or when the frame does not fit the card's buffers. A nested `sceneTexture` is drawn on the CPU too, unless it holds a `shaderMaterial` or `surfaceMaterial`: those need the GPU renderer, which then draws every nested scene of that `Scene3D`.
- Path tracing and caustics on the CPU (including `--renderer auto` with no GPU) fail with `ERR_MOTION_SLOW_CPU` unless you pass `--allow-slow-cpu`, set `SUPERMOTION_ALLOW_SLOW_CPU=1`, pass MCP `allow_slow_cpu: true`, or confirm on an interactive terminal.
- Drawn: diffuse, metal and rough surfaces, smooth glass, emissive and unlit surfaces, all light types, the environment, alpha and clip planes, the normal, roughness, emissive and specular maps, `clearcoat` and `sheen` with their maps, `dof`, `bloom`, tone mapping, `post`, `motionBlur`. Side outputs are drawn as without `quality`.
- The render fails, naming it, on `shaderMaterial`, `surfaceMaterial`, matcap, `subsurface`, `toonSteps`, `wireframe`, `shadowCatcher`, `fur`, additive blending, `Line3D`, `LineSegments3D`, `Edges3D`, `GridHelper3D`, `AxesHelper3D`, `Points3D`, `Emitter3D`, `Sprite3D`, `LensFlare3D`, `material.soft`, `Reflector3D` (use a metal plane), `ContactShadows3D`, `fog`, `ssao`, `godRays`, `Volume3D`, `projection: "triplanar"` and `dof` with `blades` or `squeeze`.
- Ignored: `anisotropy`, `iridescence`, `dispersion`, `aoMap`, `receiveShadow`, a mesh's `castShadow`, `antialias`, a light's `shadowMapSize`, `shadowSoftness`, `shadowStrength`, `shadowRadius`, `shadowBias`, `shadowBounds` and `shadowSamples`, and the scene's `shadows`, `shadowSoftness`, `shadowStrength`, `shadowRadius` and `shadowBias`. Light shadows are always traced; `castShadow={false}` on a light turns its own off.
- Glass with `roughness` above 0.05 is frosted: it blurs what shows through it (the default material `roughness` is 0.5, so set it low for clear glass). Lamp light crosses a thin frosted pane unblurred. `thickness={0}` is a thin pane; above 0 the mesh is a solid and should be closed, the tint follows the distance travelled inside it, and `thicknessMap` is ignored.
- What is seen through glass that hits nothing is the `background`, the colour or the environment backdrop with its rotation and blur, as without `quality`. With no `background` the glass is see-through there, so what lies behind the `Scene3D` shows. Reflections show the lighting environment.
- `dof` blur stops at `maxBlur`, as without `quality`.
- `ambient` and `hemisphere` light arrive only along paths that reach the sky, so an enclosed room gets none. A small bright sun in an HDR environment stays grainy at low sample counts.
- Time: one 1920x1080 frame of two spheres (metal and glass) on a floor, with one `rectArea` light and `environment="studio"`, took 35 s at 64 samples and 4 bounces and 8.5 s at 16 samples, about 210 CPU-seconds at 64. Measured with a release build on a 16-core Apple M3 Max that was busy with other work.

### Volumes: cloud, smoke, fire

```tsx
<Volume3D kind="cloud" size={[4, 2.4, 3]} position={[-3, 1, 0]} density={1.2} seed={3} time={() => frame() / fps} />
```

- A box of mist marched in `steps` fixed steps along each view ray, the same way by both renderers. Meshes in front hide it and it covers what is behind.
- `cloud` and `smoke` take the colour and direction of the first `directional` light, plus ambient light from the environment, hemisphere and ambient lights. `color` changes their own colour; the defaults are a near white cloud and dark grey smoke.
- `fire` glows by itself. `colors` gives it 1 to 4 colours from the coolest part to the hottest, and `glow` the brightness of the hottest part, before exposure.
- `light` on a `fire` adds one point light at the fire's brightest place, with its colour and strength, so it flickers as `time` changes. A number scales it; `{ intensity, castShadow, only, except }` also gives it a shadow (off by default) or limits it to light groups. It counts as one of the scene's lights. It lights meshes, not clouds or smoke.
- `cloud` drifts towards `+X`, `smoke` and `fire` rise along the box's `+Y`, all only when `time` changes.
- Volumes are drawn after every mesh, transparent ones included, so a volume shows over glass that stands in front of it. Overlapping volumes are layered by the distance of their centres, not mixed.
- They cast and receive no shadows, take no fog, and do not appear in reflections, through glass or in side outputs. With `dof`, they blur by the depth of what is behind them.
- Cost grows with the pixels covered times `steps`; the CPU renderer is much slower at it than the GPU.

### 360 output: `camera.projection`

```tsx
<Scene3D width={3840} height={1920} camera={{ position: [0, 1.6, 0], target: [0, 1.6, -1], projection: "equirect" }}>
```

- The picture is an equirectangular panorama: `target` is its centre, the left and right edges are the direction behind. `width` must be twice `height`; a `--scale` that rounds the output one pixel off 2:1 still renders.
- The scene is drawn six times, once per cube face, and the faces are joined on the CPU, also with the GPU renderer.
- The render fails on `lens`, `bloom`, `dof`, `ssao`, `godRays`, `motionBlur`, `post` `vignette`, `chromaticAberration` and `halation`, the `normal` and `depth` outputs, and matcap materials, which would show the face edges. `fov`, `focalLength`, `orthoHeight` and `projectToScreen` do not apply. A camera from a model file (`src`) does not take `projection` and fails too.
- Sprites, lines, points, glass and mirrors are drawn per face and can show a seam.
- No 360 metadata is written to the video file.

### Clamped 2-Line `projectToScreen` Callouts
Always check visibility (`!Number.isNaN(pt.depth)`) and clamp label coordinates inside safe margins (`96 pt` at 1080p) so callouts never clip or orphan their leader line:

```tsx
const pt = projectToScreen([1.1, PLINTH_TOP + 1.38, 0], { camera: cam, width: 1920, height: 1080 });
const visible = !Number.isNaN(pt.depth);
const cardX = Math.max(96, Math.min(1920 - 96 - 260, pt.x + 48));
const cardY = Math.max(96, Math.min(1080 - 96 - 76, pt.y - 68));
```

Format callouts as crisp 2-line spec badges (`TITLE` uppercase mono + `MATERIAL · ROUGHNESS 0.16`) connected to `(pt.x, pt.y)` with a `1px` hairline leader and a `6 pt` anchor dot.

## 3. Exports

| Export | Signature | Purpose |
|---|---|---|
| `Scene3D` | `({ width, height, camera, lens?, background?, environment?, envIntensity?, envRotation?, backgroundRotation?, backgroundBlurriness?, shadows?, antialias?, toneMapping?, exposure?, fog?, bloom?, ssao?, dof?, godRays?, post?, motionBlur?, quality?, output?, outputs?, children })` | Renders its 3D children at `width x height` points (`antialias`: `1`, `2` preview, `4` final). `environment` is a preset (`"studio"`, `"sunset"`, `"night"`, `"none"`), `{ src }` with a Radiance `.hdr` or PNG/JPEG/WebP equirectangular map, `{ sky }` for a physical sky, or `{ base, panels }` for light panels over one of those. `envIntensity` scales the environment (`0` turns it off, backdrop included); reactive `envRotation` (radians around `+Y`) turns the map for reflections and, unless `backgroundRotation` is set, for the backdrop. `background="environment"` paints the tone-mapped map behind the objects, turned by reactive `backgroundRotation` (radians around `+Y`, default `envRotation`) and softened by reactive `backgroundBlurriness` (`0..1`, default `0` is sharp) through the map's mip chain; a colour or omitting it is as before. Set `camera.orthoHeight` for orthographic/isometric projection. `motionBlur` (`{ samples?, shutterAngle? }`) evaluates centered subframes and accumulates pre-tonemap linear HDR radiance before bloom, tone mapping, and `post`. |
| `SceneOutput` | `({ of, style? })` | Inside a `Scene3D` with `outputs`, shows the picture named `of` (see "Side outputs"). |
| `Mesh` | `({ geometry \| src, args?, colors?, instances?, cut?, deform?, decals?, fur?, position?, rotation?, scale?, material?, materialOverrides?, morphWeights?, subdivide?, nodeOverrides?, hide?, only?, reach?, lookAt?, floor?, poseStep?, variant?, lights?, animation?, animationTime?, animationLoop?, animations?, baked?, nodes?, castShadow?, receiveShadow?, children? })` | Primitive geometry or a model from `src`: glTF/GLB (its PBR textures and the extensions listed in Section 4), OBJ with its MTL, STL or PLY, with optional per-vertex `colors` and GPU-instanced `instances`. `rotation` in degrees. `animationTime` plays a glTF animation clip and `animations` mixes several (Section 8). `materialOverrides` and `nodeOverrides` restyle or move single parts of a `src` model (Section 4). `hide`, `only` and `children` leave out nodes and attach things to them (Section 8). `baked={pile.transform(track, item, at)}` poses the mesh from a bake, inside its own `position`, `rotation` and `scale`; an item that has not started, or `null`, is not drawn. `instances={pile.instances(track, at)}` draws a whole pose track (see "Bakes" in `reference/api.md`), and a list of objects gives each copy its own place, clip, variant, `hide` and materials (Section 8, "Copies in different poses"). `subdivide` (`0..4`) rounds off the shape by Loop subdivision. |
| `useModelInfo` | `(src) => () => ModelInfo3D` | Getter of what a model file holds: `clips` (`{ name, duration, stride }`: seconds, and the meters one loop walks, measured from nodes whose names contain `foot`, else `ankle`; `null` without such nodes or when they do not travel), `variants`, `cameras`, `lights`, `materials`, `nodes`, `rig` (`{ name, parent, position }` per named node, the position at rest in model space), `morphs` (morph target names, or indexes where the file gives none), `parts`, `vertices`, `triangles` and `bounds` (`{ min, max }`, ready for `fitCamera`). Empty lists in the audio pass. |
| `useModelPose` | `(src, posing?) => () => ModelNodes3D` | Getter of `{ [node]: matrix }`: where each named node of a model is, as 16 column-major numbers in the space the `Mesh` stands in (elements 12 to 14 are the position). `posing` is an object or a function returning one, with the `Mesh` props that pose it (`ModelPosing3D`): `position`, `rotation`, `scale`, the `animation` props, `animations`, `nodeOverrides`, `reach`, `lookAt`, `floor`. Pass the same values as the `Mesh` to get the matrices it is drawn with. Of nodes that share a name the first is returned. Empty in the audio pass. |
| `sunDirection` | `(elevation, azimuth) => [x, y, z]` | Unit vector towards the sun of a physical sky, both angles in degrees; use it to aim a directional light. `Sky3D` and `Panel3D` type the `sky` and `panels` of `environment`. |
| `Lathe3D` | `({ points, segments?, phiStart?, phiLength?, colors?, instances?, cut?, deform?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Revolves a 2D `[radius, y]` profile around `+Y` with optional per-ring or per-vertex `colors`. |
| `Ring3D` | `({ innerRadius?, outerRadius?, segments?, instances?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Annulus disc in the XY plane (`+Z` normal). |
| `Polygon3D` | `({ points, instances?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Ear-clipped 2D polygon mesh in the XY plane. |
| `Tube3D` | `({ path, radius, draw?, caps?, tubularSegments?, radialSegments?, closed?, instances?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Parallel-transport circular tube swept along a 3D polyline `path`. `radius` is a number, or a list spread evenly along the length. `draw` (`p` or `[from, to]`, `0..1` by length) keeps that part without turning it; an empty range draws nothing. `caps` closes the ends. |
| `Extrude3D` | `({ contours, depth, bevelSize?, bevelSegments?, instances?, cut?, deform?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Extrudes 2D contour rings with optional rounded bevels (`bevelSize`, `bevelSegments`). |
| `Sdf3D` | `({ node, resolution?, bounds?, instances?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Extracts a watertight vertex-colored 3D mesh from a signed distance field tree (`node`, built with `sdf.*`) via Surface Nets on a grid of `resolution` (`8..160`, default `64`) inside `bounds` (auto-fitted when omitted). Supports reactive `node`, `resolution`, `bounds`, and transforms; cached by node digest. |
| `sdf` | `{ sphere, box, capsule, torus, cylinder, ellipsoid, extrudeSvg, extrudePolygon, transform, twist, round, union, subtract, intersect, morph, linear, radial, polar, zones }` | Pure builders for `<Sdf3D>` geometry nodes and spatial color fields. `extrudeSvg` and `extrudePolygon` accept `depth`, `bevel`, and pillow `dome` (plus SVG/polygon holes). `union`, `intersect`, and `morph` separate geometric `smooth`/`bulge` from `colorBlend` so lobes can merge physically while keeping crisp distinct colors. |
| `CustomMesh3D` | `({ positions, indices?, normals?, uvs?, colors?, instances?, cut?, deform?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Arbitrary indexed/non-indexed mesh with auto-computed normals if omitted and optional vertex `colors`. `positions` and `indices` can also come from a bake (`points` and `indices` under "Bakes" in `reference/api.md`). |
| `Group3D` | `({ position?, rotation?, scale?, objectId?, lightGroup?, deform?, node?, nodeScale?, children })` | Hierarchical transform pivot (place at hinges/joints). Children take its `objectId` and `lightGroup` unless they set their own. `deform` bends all children together (Section 4). Inside a `<Mesh src>`, `node` puts it on a node of the model (Section 8). |
| `Light` | `({ type, color?, groundColor?, intensity?, position?, target?, angle?, penumbra?, distance?, width?, height?, castShadow?, shadowMapSize?, shadowSoftness?, shadowStrength?, shadowRadius?, shadowSamples?, shadowBias?, shadowBounds?, map?, mapTime?, only?, except? })` | `directional`, `point`, `spot` (`angle` in degrees from the axis to the edge, default `30`; `cone` is an alias), `ambient`, `hemisphere` (`color` sky + `groundColor`), or `rectArea` (`width`, `height` in world units, default `1`, oriented from `position` toward `target`). The shadow controls apply to that light; a light that casts a shadow needs a direction (directional and spot: `position` ≠ `target`; point: a finite `position`). `only` and `except` name the light groups it reaches or skips. A scene takes 128 lights besides ambient ones on both renderers; one more fails the render. |
| `LightProbe3D` | `({ coefficients, intensity? })` | Spherical-harmonic L2 diffuse irradiance probe (`coefficients`: 9 RGB triples). |
| `Surface3D` | `({ fn, u?, v?, steps?, colorBy?, material?, position?, rotation?, scale?, castShadow?, receiveShadow? })` | Parametric surface `fn(u, v) => [x, y, z]`, sampled on a grid of `steps` cells per side (`1..512`, `32`). `fn` may read `frame()`: the grid is sampled again whenever something it read changes. |
| `Fluid3D` | `({ baked, of, at?, material?, instances?, position?, rotation?, scale?, castShadow?, receiveShadow?, objectId?, lightGroup? })` | Draws one [physics water fill](physics.md#water). `baked` names the bake and `of` names the fill. `at` defaults to the current local frame. The mesh cache uses the bake key, track and frame, including subframes. |
| `Water3D` | `({ size?, segments?, waves?, height?, wavelength?, direction?, foam?, seed?, time?, material?, instances?, position?, rotation?, scale?, castShadow?, receiveShadow? })` | Level sea in the XZ plane moved by Gerstner waves. `size` is a number or `[width, depth]` (`10`), `segments` grid cells per side (`8..400`, `128`), `waves` `1..32` (`8`), `height` the most a crest can rise (`0.2`), `wavelength` the longest wave (`4`), `direction` the travel of that wave in degrees (`0` towards `+X`, `90` towards `+Z`), `foam` `0..1` (`0`) whitens crests, `seed` a whole number picking the other waves, `time` seconds: pass `time={() => frame() / fps}` or the sea stands still. It mirrors the `environment` as its material says (lower `roughness`), not the other objects. |
| `Volume3D` | `({ kind, size?, density?, seed?, time?, steps?, color?, colors?, glow?, light?, position?, rotation?, scale? })` | Cloud, smoke or fire in a box (see "Volumes"). `kind` is `"cloud"`, `"smoke"` or `"fire"`, `size` a number or `[width, height, depth]` (`2`), `density` 0 or above (`1`), `seed` a whole number (`0`), `time` seconds (`0`), `steps` `1..256` (`64`). `color` is for cloud and smoke; `colors` (1 to 4), `glow` 0 or above (`4`) and `light` (`false`, `true`, a number or `{ intensity, castShadow, only, except }`) are for fire. Also `kind: "volume"` with `type` in `ObjectDesc3D`. |
| `Line3D` | `({ points, width?, color?, draw?, position?, rotation?, scale? })` | Camera-facing mitred ribbon through `>= 2` world points. `draw` works as on `Tube3D`. |
| `LineLoop3D` | `({ points, width?, color?, draw?, position?, rotation?, scale? })` | Closed camera-facing `Line3D` loop (`Omit<Line3DProps, "closed">`). |
| `LineSegments3D` | `({ segments, width?, color?, position?, rotation?, scale? })` | Separate unlit camera-facing segments, `segments: [Vec3, Vec3][]`, in one object (`width` default `0.05` world units, `color` `"#ffffff"`). Use it instead of many `Line3D`s for grids, rays, ticks and wire diagrams; an empty list draws nothing. Also `kind: "lineSegments"` in `ObjectDesc3D`. |
| `GridHelper3D` | `({ size?, divisions?, colorCenter?, colorGrid?, lineWidth?, position?, rotation?, scale? })` | Horizontal XZ grid (`y = 0`) built from `LineSegments3D` (`size` default `10`, `divisions` `10` in `1..200`, `lineWidth` `0.02`). The two lines through the centre take `colorCenter` (default `"#64748b"`), the rest `colorGrid` (default `"#334155"`); an odd `divisions` has no centre line. |
| `AxesHelper3D` | `({ size?, lineWidth?, position?, rotation?, scale? })` | RGB XYZ axes helper (`+X` `#ef4444`, `+Y` `#22c55e`, `+Z` `#3b82f6`, `size` default `1`, `lineWidth` `0.03`). |
| `Edges3D` | `({ geometry \| src, args?, threshold?, color?, width?, opacity?, position?, rotation?, scale? })` | Crisp CAD/blueprint crease and boundary edge overlay extracted from a primitive geometry or glTF `src` model (dihedral angle `>= threshold`, default `15°`, `0..180`; `width` default `0.02`, `color` default `"#ffffff"`, `opacity` default `1`). |
| `Points3D` | `({ positions, colors?, sizes?, size?, color?, opacity?, sizeAttenuation?, blending?, soft?, map?, position?, rotation?, scale? })` | Camera-facing billboard particle cloud with soft circular discs or textured sprites (`size` default `0.1` in world units when `sizeAttenuation` is `true`, viewport pixels when `false`). |
| `Emitter3D` | `({ rate?, burst?, duration?, life?, time?, origin?, direction?, spread?, speed?, gravity?, drag?, turbulence?, toward?, floor?, size?, opacity?, colors?, colorOverLife?, shape?, map?, blending?, soft?, seed?, position?, rotation?, scale? })` | Particles thrown from a point or a moving source: sparks, dust, smoke puffs, trails (see "Particles from a source"). |
| `Sprite3D` | `({ position?, size?, center?, rotation?, color?, opacity?, sizeAttenuation?, blending?, soft?, depthTest?, map?, scale? })` | Camera-facing unlit billboard card (`size` `number \| [w, h]`, default `[1, 1]`; `center` anchor in `0..=1`, default `[0.5, 0.5]`; `rotation` in degrees rolled in-plane around camera view axis; `depthTest` default `true`). |
| `Reflector3D` | `({ width?, depth?, color?, reflectivity?, fresnel?, roughness?, position?, rotation?, scale? })` | Planar mirror quad in local XZ (`+Y` normal; defaults `10 x 10`, white tint, `reflectivity: 0.6`, `fresnel: 0.5`, `roughness: 0`) drawing a clipped, screen-space-matched reflection overlay over opaques on CPU and GPU. |
| `ContactShadows3D` | `({ position?, size?, height?, blur?, opacity?, color? })` | Soft shadow under the objects standing on a horizontal plane, with no light needed. `size` (`4`, or `[width, depth]`), `height` (`2`) and `blur` (`0.4`) are in scene units; `opacity` is `0.4`, `color` black, `position` `[0, 0.002, 0]`. |
| `Text3D` | `({ children, size?, depth?, bevelSize?, bevelSegments?, lineHeight?, align?, font?, fontFamily?, fontWeight?, fontPath?, fontSrc?, fontData?, letter?, path?, pathOffset?, cut?, deform?, position?, rotation?, scale?, material?, castShadow?, receiveShadow? })` | Extruded 3D text with optional bevels, multiline strings (`\n`, `lineHeight` default `1.25`, `align`: `"left" \| "center" \| "right"`), registered families, local/asset TTF/OTF (`fontPath`/`fontSrc`), or base64/`data:` URIs (`fontData`). `fontWeight` (default `700`) picks the registered or bundled face of the family closest by CSS weight matching, and moves the `wght` axis of a variable font. `letter={(l) => ({ position, rotation, scale })}` places each letter on its own, turning about its centre; `l` is `{ index, count, line, char }`, spaces count in `index` and `count` but are not passed in, and a letter with a `scale` of 0 is not drawn. It may read the frame. With a registered or bundled family, lines are kerned and shaped, and a ligature moves as its first letter; a `fontPath` or `fontData` font is placed letter by letter, without kerning. `path={points}` puts the baseline on a polyline of `Vec3`: each letter stands on it at its own distance along, `align` picks the start, middle or end, and `pathOffset` (a fraction of the length, value or function) slides the text; letters past either end come round. End the list on its first point to close a ring. `letter` poses are then relative to the path. The live preview does not apply `path`. |
| `projectToScreen` | `(point, { camera, width, height }) => { x, y, depth }` | Projects a world point to 2D frame pixels; `depth` is `NaN` behind the camera. |
| `pixelSize` | `(camera, worldPoint, worldDiameter, viewportHeight, viewportWidth?) => number` | Returns the projected height in viewport pixels of a `worldDiameter` span at `worldPoint` (`0` behind camera). A `focalLength` camera needs `viewportWidth`. |
| `composeMatrix` | `({ position?, rotation?, scale? }) => number[]` | Builds a column-major 4x4 transform matrix for `instances.matrices`. |
| `sceneDesc` | `(desc: Scene3DDesc) => Scene3DDesc` | Normalizes a nested 3D scene description (CSS colors, transforms, lights, materials) for `sceneTexture` or SVG `embeds`. Passing a normalized description on is safe. `ObjectDesc3D` has a `kind` for each component, including `"surface"` (`columns`, `rows`, row-major `points`, `colorBy?`). |
| `svgTexture` | `(svg, width, height, { embeds?, repeat?, offset?, rotation? }?) => TextureSource3D` | Builds a rasterized SVG texture spec with optional `<image href="embed:<id>" />` embeds (disk images or nested 3D scenes) and UV transforms (`repeat`, `offset`, `rotation`). An animated SVG is drawn still, with a warning. |
| `proceduralTexture` | `(kind, { seed?, size?, colors?, repeat?, offset?, rotation?, wrap?, filter? }) => TextureSource3D` | A drawn square picture that tiles: `kind` is `"wood"`, `"marble"`, `"brick"` or `"concrete"`. Use it as any material map. |
| `spriteFrame` | `(src, { columns, rows, frame }) => TextureSource3D` | One cell of a sprite sheet image (PNG, JPEG, WebP or KTX2), counted along the row and then down; `frame` is floored and loops. Use it as any material or `Sprite3D` `map`. Cells touch, so leave a margin inside them if a neighbour shows at an edge. |
| `sceneTexture` | `(scene, width, height, { repeat?, offset?, rotation? }?) => TextureSource3D` | Builds a nested 3D scene texture spec (rendered on GPU when GPU renderer is active, CPU otherwise; max depth 6) with optional UV transforms (`repeat`, `offset`, `rotation`). |
| `orbit` | `(frame, { radius, height, speed, start?, target? }) => Camera3D` | Orbits `target` at `speed` radians/frame from `start` (default `0`). |
| `turntable` | `(frame, durationInFrames, { radius?, height? }) => Camera3D` | One full `2π` turn over `durationInFrames`. |
| `dollyZoom` | `(camera, { distance }) => Camera3D` | Moves the camera to `distance` from its target and changes `fov` (or `focalLength`) so the subject at the target keeps its size. |
| `stereoCameras` | `(camera, { separation }) => [left, right]` | Two cameras `separation` world units apart, looking the same way. Draw each in its own `Scene3D`. |
| `catmullRom3` | `(points, { segments?, closed?, tension? }?) => Vec3[]` | Deterministic centripetal Catmull-Rom spline sampler (`tension` default `0.5` in `0..1`, `0` uniform, `1` chordal; `segments` default `16`, capped at 65,536 points). |
| `cubicBezier3` | `(p0, p1, p2, p3, segments?) => Vec3[]` | Deterministic cubic Bézier sampler (`segments` default `24` in `1..1024`). |
| `pointOnPath3` | `(path, t) => { position, rotation }` | The place a fraction `t` (`0..1`, by length) along a polyline of `Vec3`, with the rotation that turns local `+X` along it. Up stays `+Y` on level paths and is carried through bends and vertical parts without flipping. |
| `pathInstances` | `(path, { count, offset?, spacing?, scale?, closed? }) => Instances3D` | `count` copies along the polyline, turned as `pointOnPath3` turns them: spread over the whole length, or `spacing` units apart. `offset` is a fraction of the length; places past either end come round. `closed` adds the side back to the start. Use `catmullRom3` first for a smooth curve. |
| `useImageGrid` | `(src, { columns, rows }) => () => ImageGrid` | A PNG, JPEG or WebP cut into `columns` x `rows` cells (`1..256` each), row `0` at the top. A JPEG or WebP is turned as its EXIF orientation says, like `<Img>`. `grid().colors` is the box average of each cell as `#rrggbb` (`#rrggbbaa` when not opaque) and `grid().values` its brightness `0..1` times its opacity. Both are empty until the picture is read. |
| `gridSample` | `(grid, u, v) => number` | The `values` blended between cells, `u` left to right and `v` top to bottom, both clamped to `0..1`. Terrain: `<Surface3D fn={(u, v) => [u * 4 - 2, gridSample(grid(), u, v), v * 4 - 2]} />`. |
| `voxelInstances` | `(grid, { height? }) => Instances3D` | One coloured block per cell that is not fully transparent, for `<Mesh geometry="box" args={[1, 1, 1]} instances>`. Blocks are one unit apart, centred on x and z and standing on `y = 0`. `height` (default `1`, not below) is how tall the brightest cell is; black cells stay `1` tall. Up to 10000 blocks. |
| `useScatter` | `(source, { count, seed?, distance?, density?, upright?, scale? }) => () => Scatter3D` | `count` (up to 10000) places spread by area over `source`: `{ src }` (a model file at rest), `{ geometry, args? }` or `{ fn, u?, v?, steps? }` as `Surface3D` takes them. `s().instances` goes to `Mesh instances`, `s().positions` to `Points3D`, both in the source's own space. Copies turn at random about their up, which is the face normal, or `+Y` with `upright`. On a `fn` surface the normal is du × dv, so `x = u, z = v` points down: use `upright` or swap them. A larger `count` keeps the earlier places. `distance` keeps places that far apart and `density` (`{ scale, seed? }`, `scale` the size of a clump) gathers them in patches; both may give fewer than `count`. `scale` is `[smallest, largest]`. The source is read once, so `fn` cannot follow `frame()`. |
| `ringInstances` | `(count, radius, { y?, faceCenter?, scale?, colors? }?) => Instances3D` | Builds `Instances3D` arranged on an XZ circle (`faceCenter` aims `-Z` toward `[0, y, 0]`). |
| `gridInstances` | `(rows, cols, spacing?, { y?, scale?, colors? }?) => Instances3D` | Builds a centered XZ `Instances3D` grid (`spacing` default `1` or `[sx, sz]`). |
| `lookAtAngles` | `(from, to) => Vec3` | Returns `[rx, ry, 0]` degrees orienting local `-Z` at `from` toward `to`. |
| `fitCamera` | `({ min, max }, { fov?, aspect?, direction?, padding? }?) => Camera3D` | Frames an axis-aligned `{ min, max }` box along `direction` (default `[0.6, 0.4, 1]`) with `padding` (default `1.2`, `fov` `45`, `aspect` `16/9`). |
| `materials` | `Record<"chrome" \| "gold" \| "plastic" \| "matte" \| "glass", Material3D>` | Built-in PBR presets. `glass` is real transmission (`transmission: 1, ior: 1.5, thickness: 0.5`): it refracts the opaque scene and the backdrop on both renderers, casts no shadow, and does not show other glass behind it. For see-through tint without refraction use `{ color, opacity }`. |
| `planes`, `ball`, `cylinder`, `block`, `wedge` | `planes([[nx, ny, nz, d]])`, `ball(center, radius)`, `cylinder(from, to, radius)`, `block(size, { position?, rotation? })`, `wedge({ from, to, axis?, at? })` | Tools for `cut` ("Cutting a model" in Section 4). |
| `fracture`, `Pieces3D` | `fracture(src, { pieces?, at?, spread?, size?, grain?, seed?, thickness?, fill? })`, `<Pieces3D of baked inside? insideScale? at? />` | Cuts a model file into pieces that `physics()` knocks apart, and draws them ("Breaking a model" in [physics.md](physics.md)). |
| `bend`, `dent`, `squash`, `smear`, `wave`, `twist`, `lattice` | `bend({ at, along, toward, angle, length })`, `dent({ at, radius, push })`, `squash({ at, axis, amount })`, `smear({ at, along, amount, ragged? })`, `wave({ at, radius, width, height })`, `twist({ at, axis, perUnit })`, `lattice({ box, points })` | Steps for `deform` ("Bending a model" in Section 4). |
| `shaderMaterial` | `(wgsl, options?) => Material3D` | Builds a custom WGSL fragment material (`fn shade_custom(input: CustomInput) -> vec4f`) with `time`, up to 16 `uniforms`, `vertexWgsl`, `transparent`, `blending`, `doubleSided`, `map`, `clipPlane`, `wireframe`, `flatShading`, `renderOrder`, and `depthWrite` (GPU renderer only). |
| `surfaceMaterial` | `(wgsl, { time?, uniforms?, map? }?) => Material3D` | A lit material whose surface your WGSL changes: `fn surface(input: CustomInput, s: Surface) -> Surface` (GPU renderer only). |
| `lambertMaterial` / `phongMaterial` / `depthMaterial` / `normalMaterial` | `(options?) => Material3D` | Material presets (`lambertMaterial`, `phongMaterial`, `depthMaterial`, `normalMaterial`). |
| `canvasTexture` / `compileShaderDefines` | `(source, opts?) => TextureSource3D` / `(wgsl, defines) => string` | Uses an animated Canvas/image source as a 3D map (`canvasTexture`) and prepends shader `#define` toggles (`compileShaderDefines`). |
| `quadraticBezier3` / `sampleQuadraticBezier3` / `lineCurve3` / `ellipseCurve` / `arcCurve` / `createCurvePath` / `sampleCurvePath` | `(…) => Curve \| Vec3[]` | 3D/2D parametric curve constructors and samplers (`quadraticBezier3`, `sampleQuadraticBezier3`, `lineCurve3`, `ellipseCurve`, `arcCurve`, `createCurvePath`, `sampleCurvePath`). |
| `box3FromPoints` / `box3Expand` / `box3Center` / `box3Size` / `box3ContainsPoint` / `box3IntersectsBox` | `(…) => Box3 \| Vec3 \| boolean` | Axis-aligned `Box3` bounds builders and queries (`box3FromPoints`, `box3Expand`, `box3Center`, `box3Size`, `box3ContainsPoint`, `box3IntersectsBox`). |
| `sphereFromPoints` / `sphereIntersectsSphere` / `sphereContainsPoint` | `(…) => Sphere \| boolean` | Bounding `Sphere` builder and intersection/containment tests (`sphereFromPoints`, `sphereIntersectsSphere`, `sphereContainsPoint`). |
| `unprojectFromScreen` / `rayFromScreen` / `intersectRayPlane` / `intersectRaySphere` / `intersectRayBox` / `intersectRayTriangle` | `(…) => Vec3 \| Ray3 \| null` | Screen-to-world picking rays and analytic ray intersections (`unprojectFromScreen`, `rayFromScreen`, `intersectRayPlane`, `intersectRaySphere`, `intersectRayBox`, `intersectRayTriangle`). |
| `shapeArea` / `isClockWise` / `triangulateShape` | `(contour, holes?) => number \| boolean \| number[]` | 2D polygon signed area, winding check, and earcut triangulation (`shapeArea`, `isClockWise`, `triangulateShape`). |
| `SakuraPoints3D` | `<SakuraPoints3D count? = 180 seed? = 91 bounds? center? speed? wind? turbulence? size? opacity? colors? time? />` | GPU billboard petal cloud inside `<Scene3D>` using `Points3D` with curl-noise drift and WGSL petal flutter (`reference/media-fx.md` covers 2D `SakuraFall`). |
| `MechaRig` / `MechaPart` | `<MechaRig position? rotation? scale? pose? palette? time? thrusterIntensity? visorIntensity? panelScale?>children?</MechaRig>` | Articulated 3D mecha rig and `<MechaPart pivot? position? rotation? scale?>` hinge wrapper (`MechaPoseMap` supports `position`, `rotation`, and `scale` per joint). |
| `mechaTitaniumMaterial` / `mechaAnodizedMaterial` / `mechaEmissiveMaterial` / `mechaMaterials` | `(options?) => Material3D` / preset map | Procedural WGSL `surfaceMaterial` builders for brushed panel-seamed titanium, anodized alloy, animated visor/thruster emissives, and ready-made `mechaMaterials` presets (`titanium`, `anodized`, `crimson`, `cobalt`, `gold`, `frame`, `visor`, `thruster`). Requires `--renderer gpu`. |

Types: `Vec2`, `Vec3`, `ImageGrid`, `ColorInput3D`, `Blending3D`, `Camera3D` (`position`, `projection?`, `target`, `up?`, `fov?`, `focalLength?`, `sensorWidth?`, `fStop?`, `orthoHeight?`, `near?`, `far?`), `ModelCamera3D` (`src`, `camera?` and the props under "glTF cameras"), `AnimationLayer3D` (`clip`, `time`, `loop?`, `weight?`, `additive?`), `ModelInfo3D`, `ModelPosing3D`, `ModelNodes3D`, `Watch3D` (the fields under "Watch a subject"), `Material3D` (`color`, `metalness`, `roughness`, `clearcoat`, `clearcoatRoughness`, `sheen`, `sheenColor`, `sheenRoughness`, `toonSteps`, `anisotropy`, `anisotropyRotation`, `iridescence`, `iridescenceIor`, `iridescenceThickness`, `iridescenceThicknessMin`, `specular`, `specularColor`, `transmission`, `ior`, `dispersion`, `thickness`, `attenuationColor`, `attenuationDistance`, `emissive`, `emissiveIntensity`, `emissiveFromColor`, `opacity`, `wireframe`, `flatShading`, `doubleSided`, `unlit`, `blending`, `alphaMode`, `alphaCutoff`, `map`, `emissiveMap`, `normalMap`, `bumpMap`, `bumpScale`, `roughnessMap`, `metalRoughMap`, `aoMap`, `clearcoatMap`, `clearcoatRoughnessMap`, `clearcoatNormalMap`, `sheenColorMap`, `sheenRoughnessMap`, `iridescenceMap`, `iridescenceThicknessMap`, `anisotropyMap`, `transmissionMap`, `thicknessMap`, `specularMap`, `specularColorMap`, `shadowCatcher`, `clipPlane`, `projection`, `projectionScale`, `shader`), `ShaderMaterial3D`, `ShaderMaterialOptions3D`, `ShaderUniformValue3D`, `TextureSource3D`, `TextureWrap3D` (`"repeat" | "clamp" | "mirror"`), `TextureFilter3D` (`"linear" | "nearest"`), `AlphaMode3D` (`"auto" | "opaque" | "mask" | "blend"`), `SvgEmbed3D`, `Instances3D`, `ScatterSource3D`, `ScatterOptions3D`, `Scatter3D`, `Sdf3DProps`, `SdfNode3D`, `SdfColor3D`, `SdfColorStop3D`, `SdfColorZone3D`, `GridHelper3DProps`, `AxesHelper3DProps`, `Points3DProps`, `Sprite3DProps`, `Reflector3DProps`, `Edges3DProps`, `LineSegments3DProps`, `ContactShadows3DProps`, `Water3DProps`, `Volume3DProps`, `VolumeKind3D`, `VolumeLight3D`, `Emitter3DProps`, `Decal3D` (`map`, `position?`, `rotation?`, `size`), `Cut3D` (`away?`, `keep?`, `inside?`, `insideScale?`, `thickness?`, `fill?`, `space?`), `Tool3D`, `Plane3D`, `Deform3D`, `DeformStep3D`, `Bend3D`, `Dent3D`, `Squash3D`, `Smear3D`, `Wave3D`, `Twist3D`, `Lattice3D`, `Cage3D` (`baked`, `of`, `at?`, `box?`), `Scene3DDesc`, `LightDesc3D`, `ObjectDesc3D`, `Geometry`, `Environment3D` (`"studio" | "sunset" | "night" | "none" | { src: string } | { sky: Sky3D } | { base?, panels: Panel3D[] }`, where `base` is any of the other forms), `Sky3D`, `Panel3D`, `ToneMapping3D` (`"aces" | "neutral" | "agx" | "linear"`), `Output3D`, `Quality3D` (`{ mode: "path", samples?, bounces?, seed? }`), `Fog3D`, `Bloom3D`, `Ssao3D`, `Dof3D`, `GodRays3D`, `MotionBlur3D`, `PostFx3D`, `ShadowFlags3D`, `Fur3D` (`length`, `density?`, `shells?`, `seed?`), `Lens3D` (`{ type: "radial", k1?, k2? } | { type: "panini", amount }`), `LensFlare3DProps`, `ProceduralKind3D` (`"wood" | "marble" | "brick" | "concrete"`), `ProceduralOptions3D`, `ScreenPoint`.

### Hanging ropes and cables

`catenary(a, b, { length, segments, swing? })` returns `segments + 1` points of a chain hanging between `a` and `b`, spaced evenly along it, with no simulation. Call it inside a function to move the ends.

- `a` and `b` are both `[x, y]` (screen coordinates, the rope sags down the screen) or both `[x, y, z]` (3D, it sags toward `-y`). `segments` is 1 to 10000.
- A `length` no longer than the distance between the ends gives a straight line.
- `swing: { amplitude, frequency, time, decay? }` adds a damped sway that is zero at both ends: `time` in seconds, `frequency` in swings per second, `amplitude` in the units of the points. 2D points sway along `x`, 3D points across the line between the ends. The sway changes the arc length.

```tsx
<Tube3D path={catenary([-2, 2, 0], [2, 2, 0], { length: 6, segments: 40 })} radius={0.08} />
<Path d={() => ropePath(catenary([40, 30], [600, 60], { length: 700, segments: 40 }))} stroke="#111111" strokeWidth={4} />
```

`ropePath` turns 2D points into an SVG path string. A rope that has to swing under gravity or collide is a chain of `physics()` bodies.

### Watch a subject

`watch` on a `Mesh` or a `Group3D` names something the viewer has to see. It changes nothing in the picture; `supermotion check` measures it every tenth checked frame and on both sides of a camera cut.

```tsx
<Group3D watch="hero">{hero}</Group3D>
<Mesh src="assets/mayor.glb" watch={{ name: "mayor", node: "Head", visible: 0.8, size: 0.02, light: 0.12 }} />
```

| Field | Default | Meaning |
|---|---|---|
| `name` | required | Objects with the same name count as one |
| `node` | whole object | Only this node of the model and its children |
| `visible` | `0.5` | Smallest share that no other object hides |
| `inside` | `0.9` | Smallest share inside the picture |
| `size` | `0` | Smallest share of the picture it fills |
| `light` | `0` | Smallest average brightness, `0` to `1`, in the finished picture |
| `frames` | all | `[first, last]`, or a list of them, in composition frames |

A scene takes up to 254 names. An object under 50% opacity hides nothing. A texture painted by a `<Canvas>` or another scene counts as opaque.

To find a camera instead of guessing one, run `supermotion frame scene.tsx --at 96 --subjects hero:1,mayor:0.8 -o cameras.png`. It prints `camera={{ ... }}` props, best first. The number after a name is the share of the picture's height it should reach. For a moving shot add `--until 140`: it searches both ends and keeps the camera on one side of the line between the first two subjects. The score knows nothing about the story or the light, so look at the sheet before you paste one.

## 4. PBR Look, Materials, Nested Textures, Fog, Bloom, Depth of Field, Post-Processing & glTF

- **Environment IBL:** `"studio"` provides a dark studio with angled rectangular softboxes, roughness-convolved IBL, and multi-scattering GGX so metals hold deep troughs and razor highlights. Also `"sunset"`, `"night"`, `"none"`. Scale IBL with `envIntensity` (default `1`, `0` turns off IBL).
- **Rectangular area lights (`type="rectArea"`):** Analytic front-face-only studio softboxes with clipped polygon diffuse irradiance and Karis representative-point GGX specular (including clearcoat), matching across CPU and GPU with zero noise or LUTs. Supports reactive `position`, `target`, `width`, and `height` (`> 0`, `position != target`).
- **Custom HDRI (`.hdr`) and equirectangular maps:** `environment={{ src: "assets/studio.hdr" }}` (or `assets/sky.png`, `.jpg`, `.webp`; an asset path relative to the app directory, an `asset:/` URL from `import studio from "./studio.hdr?url"`, or a `data:` URI) lights the scene from that map on the CPU and the GPU: diffuse light comes from a 9-coefficient spherical-harmonic projection, reflections from a solid-angle-weighted mip chain sampled trilinearly at `roughness x (mip count - 1)`, so rough metals are smooth and a polished one mirrors the map's sun. The map wraps seamlessly in longitude and clamps at the poles; row 0 is the zenith. Maps are at most 8192x4096 (33,554,432 texels) with 8192 on a side, values above 65504 clamp (the GPU stores half floats), and `.hdr` files must be `FORMAT=32-bit_rle_rgbe` with `-Y +X` resolution lines (flat and RLE scanlines). `envRotation` turns reflections and, by default, the backdrop; `backgroundRotation` turns the backdrop alone.
- **Physical sky (`environment={{ sky: { sunElevation, sunAzimuth, turbidity } }}`):** a daylight sky (the Preetham model) with a sun disc, built as a 512x256 map, so it lights and reflects like any `.hdr` map; add `background="environment"` to see it. `sunElevation` is `-90..90` degrees above the horizon, `sunAzimuth` is degrees from `+Z` towards `+X`, `turbidity` (haze) is `2..10`, default `3`. Towards sunset it turns warm yellow, then dim mustard and olive; it does not turn orange or red (for that, use a `{ src }` map of a red sunset). It is nearly black from `-6` degrees down. It casts no sharp shadow by itself: aim a directional light with `position={sunDirection(elevation, azimuth)}` and `target={[0, 0, 0]}` (`envRotation` turns the sky but not that light). Animate the sun by giving `environment` a new value each frame.
- **Light panels (`environment={{ base: "studio", panels: [...] }}`):** up to 16 glowing rectangles, `{ direction, width, height, color?, intensity? }`. `direction` points from the scene to the panel, `width` and `height` are the angles it covers in degrees (`0.1..170`), `color` defaults to white and `intensity` (`0` or more) to `1`. Later panels cover earlier ones. They show in reflections and light the scene, and are infinitely far away: they are not objects in the room and do not move with parallax. `base` is a preset, `{ src }` or `{ sky }` (default `"studio"`). A preset base is drawn into a 512x256 map, so a panelled `"studio"` reflects a little differently from plain `"studio"`.
- **Cost:** a sky or panel map is rebuilt only when its values change. On the machine this was written on, a release build took about 15 ms for a new sky and 17 ms for new panels over `"studio"`, on one thread.
- **Sky backdrop:** `background="environment"` paints the map behind the objects through the same camera ray, tone mapping and exposure as the scene. It follows `envIntensity` and `envRotation` until `backgroundRotation` (radians around `+Y`) turns it on its own. `backgroundBlurriness` (`0..1`, default `0`) samples the map's mip chain trilinearly at `blurriness x (mip count - 1)`, the same level on the CPU and the GPU, so `1` is the map's flat mean. Both take getters and animate every frame; a non-finite rotation or a blurriness outside `0..1` fails the render naming `Scene3D`. Without a map it is an error (`background "environment" needs environment: { src }, { sky } or { panels }`); `background={null}` or a colour behaves as before. Under an orthographic camera every pixel sees the forward direction, at the same level and rotation.
- **Self-lit vertex colors (`emissiveFromColor`):** `material.emissiveFromColor` (`>= 0`, default `0`) adds `albedo * emissiveFromColor` to the material's emissive output in linear space on both CPU and GPU, preserving saturated per-vertex or textured colors in shadow without washing out specular highlights. At `0` it is bit-identical to the default PBR path.
- **3D Signed Distance Fields (`<Sdf3D>` + `sdf.*`):** Build procedural 3D solids, SVG-extruded pillow shapes, boolean cutouts, and topology-changing liquid morphs directly inside `<Scene3D>`:
  - Primitives: `sdf.sphere(radius, color?)`, `sdf.box(size, { radius?, color? })`, `sdf.capsule(from, to, radius, color?)`, `sdf.torus(major, minor, color?)`, `sdf.cylinder(radius, height, { bevel?, color? })`, `sdf.ellipsoid(radii, color?)`.
  - 2D-to-3D extrusions: `sdf.extrudeSvg(path, { depth, bevel?, dome?, scale?, normalize?, color? })` (supports `M/L/H/V/C/S/Q/T/A/Z` and multi-contour holes; `dome > 0` inflates the center into a rounded pillow) and `sdf.extrudePolygon(points, { holes?, depth, bevel?, dome?, color? })`.
  - Modifiers & CSG: `sdf.transform(child, { translate?, rotate?, scale?, color? })`, `sdf.twist(child, axis, angle, color?)`, `sdf.round(child, radius, color?)`, `sdf.union(children, { smooth?, colorBlend?, color? })`, `sdf.subtract(base, cut, { smooth?, color? })`, `sdf.intersect(a, b, { smooth?, colorBlend?, color? })`, `sdf.morph(from, to, t, { bulge?, colorBlend?, color? })`.
  - Color fields: any `ColorInput3D`, `sdf.linear(from, to, stops)`, `sdf.radial(center, radius, stops)`, `sdf.polar(stops, { center?, angleOffset? })`, `sdf.zones(base, [{ position, radius, color, sharpness? }])`.
  - Set `smooth > 0` with small `colorBlend` (e.g. `0.004`) on `sdf.union` for immiscible multi-colored lobes; pair with `material={{ color: "#ffffff", clearcoat: 1, clearcoatRoughness: 0.03, emissiveFromColor: 0.5 }}` and narrow `rectArea` lights for glossy liquid icons.
- **Clearcoat, Anisotropy, Sheen, Iridescence, Toon, Unlit & Additive:** `material.clearcoat` (`0..1`) and `clearcoatRoughness` add a glossy coat. `anisotropy` (`0..1`, default `0`) stretches direct-light GGX specular highlights (`directional`, `point`, `spot`, `rectArea`; clearcoat stays isotropic) into brushed-metal streaks using a world-derived tangent frame (`+Y` up, `+X` fallback when `|n.y| > 0.99`), rotated in the tangent plane by `anisotropyRotation` (radians, default `0`, matching `envRotation` and texture `rotation`). `sheen` (`0..1`), `sheenColor` (default `"#ffffff"`), and `sheenRoughness` (`0..1`, default `0.5`, clamped internally to `>= 0.04`) add a cloth/velvet Charlie microfacet grazing lobe and ambient/IBL rim. `iridescence` (`0..1`, default `0`), `iridescenceIor` (`1..2.5`, default `1.3`), and `iridescenceThickness` (`0..1200` nm, default `380`) add thin-film Airy interference (Belcour & Barla / `KHR_materials_iridescence`) shifting specular Fresnel tint across viewing angle and film thickness for soap bubbles, AR coatings, and anodized shells (`0` leaves base PBR bit-identical). `toonSteps` (`0` for PBR, or `2..16`) quantizes each direct light's `N·L` diffuse term via `ceil(saturate(N·L) * steps) / steps` (keeping `N·L <= 0` at `0`) with a crisp `smoothstep` cel specular highlight when glossy (`roughness < 0.8`), composing cleanly with `clearcoat`, `shadows`, `clipPlane`, and `emissive`. `unlit: true` bypasses PBR lighting for crisp UI/display screens; `blending: "additive"` adds RGB glow without writing depth.
- **Custom WGSL shader materials (`shaderMaterial` / `material.shader`):** Provide WGSL helper functions and `fn shade_custom(input: CustomInput) -> vec4f` (max 32 KiB; `@group`, `@binding`, `@vertex`, `@fragment`, `@compute`, `@workgroup_size`, `enable`, `diagnostic`, and `requires` are rejected). `CustomInput` supplies `world: vec3f`, `normal: vec3f`, `uv: vec2f`, `color: vec4f`, `view_dir: vec3f`, `time: f32`, `eye: vec3f`, and `front_facing: bool`; `sample_map(uv)` samples `material.map` (white when unbound) via `textureSampleLevel` and `normalize_or(v, fallback)` normalizes safely. Pass up to 16 `uniforms` as either a named object (sorted deterministically, exposed as typed `params.u.<name>` for `f32`, `vec2f`, `vec3f`, `vec4f`, or linear-converted CSS color strings) or an array (`params.u[i]: vec4f`). Use `material={() => shaderMaterial(WGSL, { time: frame() / fps, uniforms: { ... } })}` to animate every frame without recompiling the cached pipeline (LRU cap 64). Custom shaders integrate with depth testing, `clipPlane`, `fog`, HDR `bloom`, tone mapping, `transparent`, `discard`, `blending: "additive"`, `doubleSided`, `wireframe`, `InstancedMesh`, and `Reflector3D`. Validation runs under `wgpu` error scopes without panicking or poisoning the device. Custom WGSL shaders require `--renderer gpu` (`--renderer auto` picks GPU when available); `--renderer cpu` fails naming `shader` and `--renderer gpu`.
- **Matcap (`material={{ matcap: texture }}`):** the material takes its look from a picture of a lit ball: the middle of the image is what faces the camera, its top what faces up. Lights, shadows, the environment, `metalness` and `roughness` are ignored, and emissive is not drawn. `color`, `map`, vertex colours, `opacity`, `normalMap`, fog and tone mapping still apply (`toneMapping="linear"` keeps the image's colours). The other meshes still receive its shadow. Both renderers. It cannot be combined with `shader`, `transmission` or `shadowCatcher`.
- **Subsurface (`material={{ subsurface, subsurfaceColor }}`):** for wax, leaves, skin and jade. `subsurface` (`0..1`, default `0`) lets direct light wrap a little past the shadow edge of the surface and show through from behind. The light that gets in is tinted by the material colour times `subsurfaceColor` (default white). How much shows through depends on `thickness` (in metres, default `0`, a thin sheet; it halves every `0.25`) and `thicknessMap` (green), which you give yourself: the renderer does not measure the mesh. Directional, point, spot and rectArea lights count; this added light ignores shadows, so a wall behind the object does not block it. It costs one more pass over the lights per pixel. Both renderers; path mode refuses it, and it cannot be combined with `matcap`.
- **Lit surface hook (`surfaceMaterial`):** `material={surfaceMaterial(WGSL, { time, uniforms, map })}` keeps lights, shadows and the environment and lets `fn surface(input: CustomInput, s: Surface) -> Surface` change the surface first. `Surface` has `albedo`, `alpha`, `roughness`, `metalness`, `emissive` and `normal` (world space), each already read from the material and its maps. `CustomInput`, `params`, `sample_map`, the size limit and the name checks are those of `shaderMaterial`; your source also shares one module with the built-in shader, so a helper named like one of its functions fails the render and says which. `alpha` of `0` cuts a hole; partial alpha blends only when the material is transparent (spread it with `alphaMode: "blend"`). Shadow maps do not run the hook, so a cut hole still casts a shadow. It cannot be combined with `unlit`, `wireframe`, `transmission` or `shadowCatcher`, and `--renderer cpu` fails with `surfaceMaterial requires the GPU renderer (--renderer gpu)`.

```tsx
const SCAN_LINES = `
fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  out.emissive += vec3f(0.0, 0.5, 1.0) * step(0.9, fract(input.world.y * 8.0 - input.time));
  return out;
}
`;
<Mesh geometry="sphere" material={() => surfaceMaterial(SCAN_LINES, { time: frame() / fps })} />
```
- **Vertex displacement (`vertexWgsl`):** `shaderMaterial(WGSL, { vertexWgsl })` moves vertices before the camera sees them. The source defines `fn displace_vertex(input: VertexInput) -> VertexOutput`; `VertexInput` has `position`, `normal`, `uv`, `color` and `time`, and `VertexOutput(position, normal)` returns both in the mesh's own space, also for instances and transparent meshes. `params` and `normalize_or` work here; `sample_map` does not. The two sources share one module, so a name declared in both fails the render and says which. Every shadow, contact shadow and reflection uses the displaced shape, and a displaced mesh is never culled. Shadow maps are fitted to the undisplaced bounds plus half their diagonal: set the light's `shadowBounds` when vertices travel further. Transparent triangles are sorted by where they were before displacement.
- **Contact shadows (`ContactShadows3D`):** the plane looks up at the scene from below and darkens where an object is close: full strength at the plane, fading to nothing at `height`. It follows moving objects, and every prop can be reactive. Only solid meshes count: not transparent, wireframe or `castShadow={false}` ones. A mesh that never rises above the plane is taken for the floor and ignored; a mesh that joins floor and objects needs `castShadow={false}`. Keep the plane a hair above the floor. It is visible from above only, is refracted by glass, and does not show in a `Reflector3D`. Put it in a `Group3D` to tilt it.
- **Particle clouds (`Points3D`):** `<Points3D positions={...} />` renders unlit camera-facing billboard quads sorted back-to-front by camera depth with deterministic point-index tie-breaking, depth-tested against opaque geometry (`depthWrite: false`). Without `map`, points shade as soft circular discs (`smoothstep` radial falloff); `map` multiplies by sampled texture RGBA across UV `0..1`. Reactive `positions`, `colors`, `sizes`, `size`, `color`, and `opacity` animate per frame; `sizeAttenuation` (default `true`) switches between world-unit perspective sizing and viewport pixel sizing (`false`), and `blending` supports `"normal"` and `"additive"`. Also accepted in `ObjectDesc3D` (`kind: "points"`).
- **Particles from a source (`Emitter3D`):** `<Emitter3D rate={200} life={1.5} speed={[2, 5]} gravity={9.8} floor={{ y: 0 }} shape="streak" colors={["#ffd27a"]} />` throws sparks that bounce on the ground. Units are world units and seconds.
  - Births: `rate` a second (`60`) for `duration` seconds (no end), plus `burst` (`0`) at time 0. Each lives `life` seconds (`2`, `0.01..600`). `rate` × the shorter of `life` and `duration`, plus `burst`, is at most 5000. `time` defaults to the frame divided by fps.
  - Start: `direction` (`[0, 1, 0]`) is the middle of a cone, `spread` its full angle in degrees (`40`), and `speed` one number or `[slowest, fastest]` (`[1, 3]`).
  - `origin` (`[0, 0, 0]`) is a point or `(frame) => [x, y, z]`. The function is called with whole frame numbers and particles born between two frames start between the two points, so a moving source leaves a trail. It is sampled for one `life`, at most 600 frames. Move the source with `origin`: `position` moves the particles that already left too.
  - Flight: `gravity` (`0`) is a number that pulls down (negative lifts) or `[x, y, z]`; `drag` (`0..100`, `0`) slows. `turbulence={{ scale, strength }}` pushes each particle off its path by curl noise times `strength`, growing with age. `toward={{ position, strength }}` (`strength` `0..1`) pulls it to a point by the end of its life.
  - `floor={{ y, bounce, friction }}` (`0`, `0.4`, `0.2`) is a level floor in the emitter's own space, not a mesh of the scene. A particle bounces up to 8 times and then lies still.
  - Look: `size` (`[0.1, 0]`) and `opacity` (`[1, 0]`) are one number or `[at birth, at death]`. Each particle takes one of `colors` (white), times `colorOverLife`, a list run through from birth to death. `shape` is `"disc"` or `"streak"`, drawn along the last 0.05 seconds of flight; `map` puts a picture on discs. `blending` works as on `Points3D`.
  - A frame is worked out from its time alone, so the same `seed` gives the same picture from any start frame. For particles over a flat picture use `Emitter` (`reference/media-fx.md`).
- **Soft edges (`soft`):** `soft={0.5}` on `Points3D`, `Emitter3D` or `Sprite3D`, or in a `material`, fades a see-through surface where it comes within that many world units of an opaque surface behind it, so a smoke card shows no hard line on the floor. `0` (the default) is off. Give smoke about half the size of a puff. Only opaque and cut-out surfaces count as behind; a card with `depthTest={false}` does not fade. A mesh with `soft` is drawn as see-through. It cannot be combined with a custom shader, `transmission` or `shadowCatcher`, and path mode refuses it.
- **Lens bend (`lens={{ type, ... }}` on `Scene3D`):** `{ type: "radial", k1, k2? }` bends straight lines as a lens does: positive `k1` bulges the picture out (barrel, fisheye), negative `k1` pinches it (pincushion). The radius is 1 at the corner, so `k1: 0.1` shows at the corner what was 10% further out. `{ type: "panini", amount }` (`0..1`) is for very wide views: it keeps vertical lines straight and stops the sides from stretching; it needs a perspective camera. The scene is drawn on a larger canvas and then remapped, both renderers, so the edges show more of the scene and are not black; `post` is applied after the bend. A bend that folds the picture over itself, or that needs a canvas more than 3 times as wide or tall, fails the render. `projectToScreen` and `LensFlare3D` positions do not include the bend (the flare's sprites are bent with the picture).
- **Lens flare (`LensFlare3D`, `<LensFlare3D light camera width height />`):** a glow at the world point `light` and coloured discs and a ring along the line from it through the middle of the picture, drawn with additive `Sprite3D`s inside the same `Scene3D`. Give it the camera, width and height of that scene (a `Camera3D`, not a model camera). `color` (default `"#ffd9a6"`) tints it and `intensity` (default `1`, `0` hides it) scales its opacity. It is drawn over everything, so it shows when the light is behind an object; it fades out as the light leaves the picture and is gone behind the camera. It is made of sprites: path mode refuses it, and depth, normal and matte outputs can pick up its bright middle.
- **Billboard sprites (`Sprite3D`):** `<Sprite3D map={...} />` renders a camera-facing unlit RGBA quad (`color * map`, `depthWrite: false`) for floating icons, lens flares, SVG cards (`svgTexture`), and callouts across perspective and orthographic cameras. `size` (`number | [w, h]`, default `[1, 1]`) sets world units when `sizeAttenuation` is `true` or viewport logical pixels when `false`; `center` (`[x, y]`, default `[0.5, 0.5]`, `0..=1` corners) shifts the anchor point; `rotation` rolls in-plane around the camera view axis (**degrees** in TSX, converted to radians for the engine); `depthTest` (default `true`) tests against opaque geometry or draws on top when `false`; `blending` supports `"normal"` and `"additive"`. Reactive `position`, `size`, `rotation`, `color`, `opacity`, and `scale` animate per frame. Also accepted in `ObjectDesc3D` (`kind: "sprite"`).
- **Planar mirror reflections (`Reflector3D`):** `<Reflector3D width={10} depth={10} reflectivity={0.6} fresnel={0.5} roughness={0} />` renders a planar mirror in the local XZ plane (`+Y` normal, transformed by `position`, `rotation`, `scale`) using a reflected virtual camera (`view_projection * R`, keeping world geometry, lights, shadows, and environment in place while flipping culling/winding) clipped to the front side of the plane (`n · world - n · origin >= 0`, composing with per-material `clipPlane`). Strength scales as `clamp(reflectivity * (1 + fresnel * (1 - N·V)^5), 0, 1)`; `reflectivity: 0` skips the pass bit-identically. The reflected linear HDR snapshot builds a box-filtered mip chain only when `roughness > 0`, sampling trilinearly at `roughness × (mip count − 1)` for glossy floor blur. The reflector quad draws after opaques and before transparents/refraction, depth-tested and writing depth, blending `sample.rgb * color * strength` with premultiplied alpha `sample.a * strength` over whatever lies beneath (transparent void stays transparent). All props accept reactive functions in TSX; also accepted in `ObjectDesc3D` (`kind: "reflector"`).
- **Crease & boundary edges (`Edges3D`):** `<Edges3D geometry="box" />` or `<Edges3D src="model.glb" />` extracts boundary edges (1 adjacent face) and crease edges whose dihedral angle is `>= threshold` (degrees in `0..180`, default `15`, excluding coplanar triangulation splits) and draws them as unlit camera-facing line ribbons (`width` default `0.02`, `color` default `"#ffffff"`, `opacity` default `1`, capped at 16,384 segments). `threshold`, `color`, `width`, `opacity`, `position`, `rotation`, and `scale` can be reactive functions. Also accepted in `ObjectDesc3D` (`kind: "edges"`).
- **PBR multi-maps & UV transforms:** `map`, `emissiveMap`, `normalMap`, `roughnessMap` (green channel), `metalRoughMap` (glTF G=roughness, B=metalness), `aoMap` (red channel) and the coat, sheen and glass maps below all accept a path/`data:` URI, `{ src, repeat?, offset?, rotation? }`, `svgTexture(...)`, or `sceneTexture(...)`. UV transforms apply in `scale -> rotate -> translate` order around `(0, 0)` with `rotation` in radians (`rot(uv * repeat) + offset`); omitting `offset` and `rotation` leaves `uv * repeat` unchanged.
- **Maps for coat, sheen, film, glass and specular:** each multiplies the value it is named after, in the channel glTF uses: `clearcoatMap` (red), `clearcoatRoughnessMap` (green), `clearcoatNormalMap`, `sheenColorMap`, `sheenRoughnessMap` (alpha), `iridescenceMap` (red), `iridescenceThicknessMap` (green, from `iridescenceThicknessMin`, default `100`, to `iridescenceThickness`), `anisotropyMap` (red and green are the direction, blue the strength), `transmissionMap` (red), `thicknessMap` (green), `specularMap` (alpha) and `specularColorMap`. A map does nothing while its value is 0.
- **Specular and dispersion:** `specular` (`0..1`, default `1`) and `specularColor` (default white) scale and tint the reflection of a non-metal. `dispersion` (`0` or more, default `0`) spreads refracted light into colours; `0.33` is diamond, and it needs `transmission` and `thickness`.
- **Normal maps** are read the glTF and OpenGL way, with green pointing up the image. Flip the green channel of a DirectX map before you use it.
- **Fur (`<Mesh fur={{ length, density, shells, seed }}>`):** hair, grass or felt on a primitive or a model, drawn as `shells` copies of the mesh pushed out along its normals, each cut to the hairs that reach that high. `length` is in the mesh's own units, before `scale`. `density` (`1..256`, default `64`) is the number of hairs across one unit of UV, `shells` (`1..64`, default `24`) the number of layers, `seed` picks the hairs. The mesh needs UVs and an opaque material; a cut-out one (`alphaMode: "mask"`) is an error too. `map` still colours the hairs, resampled to `density` × 8 pixels over UV `0..1`; the roots are drawn darker. `decals` lie on the tips of the hairs. Triangles drawn are the mesh's times `shells` + 1. The shells cast no shadow (the mesh under them does), and gaps can open along hard edges such as a box's. It cannot be combined with `shader`, `matcap`, triplanar, `wireframe` or `shadowCatcher`. Both renderers, but not path mode, which refuses it; above `antialias={1}` the CPU renderer smooths hair edges more than the GPU one.
- **Decals (`<Mesh decals={[{ map, position, rotation, size: [width, height, depth] }]}>`):** a sticker or logo laid on a mesh or a model. Each entry is a box in the mesh's own space (`rotation` in degrees); the image lies on the box's local XY plane and is projected along its -Z, so turn the box to reach a side. The triangles inside the box that face +Z are cut out and drawn just above the surface, taking the mesh's `roughness`, `metalness`, `unlit` and `opacity`; transparent parts of the image stay see-through. They move with the mesh, and on a skinned or morphed model they are cut from the default pose and follow the surface. At most 16 per mesh. With `instances`, each copy carries the decal in the image's own colours: the instance colour tints the mesh, and only its alpha also fades the decal. They cast no shadow of their own. They work on `<Mesh>` only; on a `sceneDesc` object of another kind they are an error, and so are decals on a surface whose shaderMaterial has `vertexWgsl`. Cutting is done each time the scene is read, so very dense meshes cost more.
- **Smoothing (`<Mesh subdivide={2} />`):** Loop subdivision, `0..4`, on a primitive or on every part of a `src` model, after clips, morph targets and skinning. Each level makes four times the triangles and moves the points towards a smooth surface, so a box turns into a rounded blob that is smaller than the box. Points at the same place move together, which keeps a closed shape closed; an open edge is smoothed along itself, so the corners of a plane round off. On a morphed or skinned model, "same place" is read from the undeformed mesh and needs the same morph and skin data, so lips that a pose brings together do not fuse. A face drawn with both windings keeps two sides, each smoothed as an open sheet. Texture coordinates and vertex colours are interpolated, and normals are recomputed smooth, so hard edges are lost. More than 500000 triangles for one mesh fails the render with the count. The result is built on the host, again for each frame the shape changes.
- **Bump maps (`material={{ bumpMap, bumpScale }}`):** a grey height image (the red channel is read) is turned into a normal map when the scene is read, so both renderers draw it. `bumpScale` (default `1`) is how high white stands above black, measured in texels of the image, so a smooth gradient on a large image needs a larger value than a sharp edge; a negative value sinks it. It takes the same sources and UV transforms as `normalMap`; giving both is an error. In `materialOverrides` it replaces the model's own normal map. An MTL `map_Bump` whose image is grey is read the same way, with `-bm` as the scale.
- **Procedural textures (`proceduralTexture(kind, { seed, size, colors })`):** wood, marble, brick or concrete drawn by the host, so both renderers get the same picture and no image file is needed. `size` is the side in pixels (`16..2048`, default `512`), `seed` changes the pattern, and `colors` is two colours: light and dark for wood, stone and vein for marble, brick and mortar for brick, base and mottle for concrete. The picture repeats without a seam, so `repeat` can tile it, and it works as any map (`map`, `roughnessMap`, `bumpMap`, a spot light's `map`, `Sprite3D`).
- **Texture wrap, filter & mipmaps:** every texture source object also takes `wrap` (`"repeat"` default, `"clamp"`, `"mirror"`, both axes), `filter` (`"linear"` default, `"nearest"` for pixel art), `mipmaps` (default `true` for `"linear"`, `false` for `"nearest"`) and `maxAnisotropy` (up to `16`, default `8` when mipmaps are enabled), as do the options of `svgTexture` and `sceneTexture`: `map={{ src: "tiles.png", repeat: [4, 4], wrap: "mirror", filter: "nearest" }}`. A texture holds at most 8192x8192 pixels; a larger one is an error.
- **Alpha modes:** `material.alphaMode` is `"auto"` (default: blends when `opacity` is below 1 or the map has alpha), `"opaque"` (ignores alpha), `"mask"` (drops pixels under `alphaCutoff`, `0..1`, default `0.5`, and writes depth, so foliage and decals sort correctly; its shadow is that of the full shape, cut-out parts included) or `"blend"` (always sorted and blended, no depth write). `alphaCutoff` has no effect in the other modes.
- **Nested SVG & 3D scene textures:** `svgTexture(svg, w, h, { embeds, repeat, offset, rotation })` rasterizes SVG via Skia using all bundled and registered fonts; `<image href="embed:<id>" />` (or `<image href="<id>" />` matching `embeds` keys, plus relative asset paths) resolves embedded disk images or rendered child 3D scenes (`{ scene, width, height }`). `sceneTexture(scene, w, h, { repeat, offset, rotation })` renders a child 3D scene directly onto any material map (max nesting depth 6).
- **Glass (transmission):** `material={{ transmission: 1, ior: 1.5, thickness: 0.4, roughness: 0, attenuationColor: "#30ff90", attenuationDistance: 0.8 }}` is real screen-space refraction on the CPU rasterizer and the GPU renderer: the opaques and the backdrop (a colour, `background="environment"` or nothing for `background={null}`) are rendered first into a linear HDR snapshot with a box-filtered mip chain; each transmissive fragment bends the view ray by Snell's law (`refract(-V, N, 1 / ior)`), marches it `thickness` world units to the exit point, projects that to screen UV (clamped to the frame) and samples the snapshot trilinearly at `roughness × (mip count − 1)`, so `roughness: 0.5` frosts it. `attenuationColor` (an sRGB colour, default white) is reached after `attenuationDistance` (default `Infinity`, or `"infinity"` from TSX) and tints the transmitted light by Beer-Lambert (`c^(thickness / attenuationDistance)`), multiplied by the base colour. The result is energy-conserving: `(1 − transmission) × diffuse + transmission × refracted × baseColor`, plus Fresnel GGX specular from lights and the environment, clearcoat, emissive and fog. `transmission` is `0..1` (default `0`), `ior` is `1..2.5` (default `1.5`), `thickness` is `0` or more (default `0`: no displacement and no tint, the glass just shows what is behind it), `attenuationDistance` is above `0`. A material with `transmission > 0` draws after the opaques, never writes depth and does not cast shadows; `opacity` still scales its coverage. Over `background={null}` the glass keeps its specular reflections and rim (their brightness becomes alpha), and over a coloured backdrop its alpha stays 1 at `transmission: 1`. A scene without transmissive materials renders bit-identically to before on both renderers.
- **Shadow catcher & tuning:** `material={{ shadowCatcher: 0.4 }}` (`0..1` opacity) on a floor plane (`rotation={[-90, 0, 0]}`) draws only the shadow in black and stays transparent where lit; with several lights it shows every casting light's shadow. Tune each light's shadow map with `shadowMapSize` (`64..4096`, default `2048` for a directional light, `1024` for a spot light or a point-light face), `shadowSoftness` (default `1`), `shadowStrength` (`0..1`), `shadowRadius` (default `0`, uniform PCF; `> 0` enables variable-penumbra PCSS across directional, spot, and point lights), `shadowBias` (`0` or above, in shadow-map depth where the light's range is `0..1`; unset picks a bias automatically; raise it against striping, lower it when a shadow detaches from its object), and `shadowBounds` (world radius).
- **Soft area shadows:** `<Light type="rectArea" shadowSamples={8} />` draws that many shadow maps (`1..16`, default `0`: no shadow) from points across the rectangle and averages them, so the shadow sharpens where an object touches the floor and spreads further away. Few samples show as separate overlapping shadows; raise the count for a large panel. Each sample is one of the 24 shadow layers and `1024x1024` unless `shadowMapSize` says otherwise.
- **Light maps (gobos):** `<Light type="spot" map={texture} />` throws an image through the cone, as blinds or a leaf stencil do: the light is multiplied by the image's colour, upright as seen from the light. The image covers the square around the cone, and takes the same `{ src, repeat?, offset?, rotation?, wrap?, filter? }`, `svgTexture` or `sceneTexture` sources as a material map, so animate `offset` to move it. `map="caustics"` is a built-in moving water-light pattern; drive it with `mapTime` in seconds (`mapTime={frame() / fps}`, default `0`). It is a drawn pattern, not light focused by a water surface. At most 4 lights in a scene take a `map`, only spot lights, on both renderers.
- **Triplanar maps:** `material={{ map, projection: "triplanar", projectionScale: 2 }}` lays `map`, `roughnessMap` and `metalRoughMap` over a mesh from three sides, so a mesh without UVs (an `<Sdf3D>`, a `<CustomMesh3D>`) shows them. `projectionScale` is the size of one copy of the image in the mesh's own units (default `1`), before its `scale`; the pattern moves, turns and scales with the object. Where a surface faces between two axes the copies blend. Other maps still use the mesh's UVs; `bumpMap` or `normalMap` with `projection: "triplanar"` on a mesh without UVs is an error. Both renderers.
- **Spot edge & light range:** `penumbra` (`0..1`, spot only) is the share of the cone that fades out: `1` fades from the axis, `0` is a hard edge, and unset is `0.2`. `distance` (above `0`, point and spot only) fades the light smoothly to nothing at that many world units; unset leaves pure inverse-square falloff.
- **Clipping plane (`clipPlane`):** `material={{ clipPlane: [nx, ny, nz, d], doubleSided: true }}` discards fragments where `dot(normal, worldPos) + d < 0` in both the main pass and the shadow map pass (so clipped parts leave no ghost shadows). Normal `[nx, ny, nz]` must be finite with length at least `1e-6` and is normalized automatically; pass `material={() => ({ ..., clipPlane: [0, -1, 0, cutY()] })}` to animate cross-section cutaways and reveals. `clipPlanes` on a material takes up to four such planes and cuts its shadow the same way. `clipPlanes` on `Scene3D` cut only the picture: shadows keep their full shape.
- **Cutting a model (`cut`):** `<Mesh src="cake.glb" cut={{ away: [wedge({ from: 35, to: 95 })], fill: true, inside: { color: "#ffe2a0" } }} />` changes the triangles themselves and closes the hole with new faces, where `clipPlane` leaves it hollow. It works on `Mesh`, `CustomMesh3D`, `Extrude3D`, `Text3D` and `Lathe3D`.
  - `away` is a tool or a list of up to 32 whose inside is removed; `keep` is one tool, and only what is inside it stays.
  - Tools: `planes` (each keeps the sign rule of `clipPlane`: inside is `dot(normal, p) + d >= 0`), `ball` (96 flat faces), `cylinder` (32 sides), `block`, and `wedge` (degrees around `axis`, default `"y"`, through `at`, at most 180; around `y`, 0 points to `+Z` and 90 to `+X`).
  - `inside` is the material of the cut faces; the default is the model's own without its textures. `insideScale` (default `1`) is the world size of one repeat of `inside.map`.
  - A closed shape is filled by itself. An open one, such as a house made of single-sided walls, is only cut: `thickness` gives it a back and a rim that deep, and `fill: true` closes outlines that have a gap with a straight line.
  - `space: "object"` (default) moves the tools with the model, measured before its own `position`, `rotation` and `scale`. `"world"` holds them still while the model moves through.
  - Errors: a tool with no volume, `instances`, and a material with `vertexWgsl`. Equal cuts are kept between frames; a model with a running clip is cut again every frame.
- **Bending a model (`deform`):** `<Group3D deform={bend({ at: [0, 0, 0], along: [0, 0, -1], toward: [0, 1, 0], angle: 70, length: 90 })}>` takes one step or a list of up to 8, run in order, before `cut`. On a `Mesh`, `CustomMesh3D`, `Extrude3D`, `Text3D` or `Lathe3D`, places are in the space the object stands in (its group's, or the world's). On a `Group3D` they are in the group's own space, and all children bend together; `Light` children move with it.
  - `bend` curls what lies past `at` into an arc of `angle` degrees over `length`, then goes straight on. `dent` moves points near `at` by `push`, fading to nothing at `radius`. `squash` scales by `amount` along `axis` and swells across it, so the volume stays. `smear` pulls what lies behind `at` out against `along`; `ragged: { width, seed? }` cuts it into streaks. `wave` lifts a ring of `radius` by `height` along `+Y`. `twist` turns by `perUnit` degrees per unit along `axis`. `lattice` takes `box: [low, high]` and `points[x][y][z]`, 2 to 5 on a side, the places the even grid moves to.
  - Long triangles are split in half up to 4 times where a step curves them, so a plain floor bends.
  - **Jelly cage:** `deform={{ baked: "yard", of: "cage" }}` lets the `cage` jelly of a `physics()` bake named `yard` carry the model. The model's own box is fitted to the jelly at rest, or `box: [low, high]` when given; a `Group3D` needs `box`. `at` is the bake frame, by default the current one. The jelly sets the place, so give the model no `position` of its own unless `box` counts it in.
  - Errors: a `Sprite3D`, `Volume3D`, `Reflector3D`, `ContactShadows3D` or `instances` under a `deform`, and a direction of zero length. A `sceneDesc` object takes `cut` and `deform` too, but no cage.
- **Bloom:** `bloom={{ threshold: 1, intensity: 0.6, radius: 0.02 }}` extracts bright pixels above `threshold` (after exposure) with a hue-preserving soft knee and a Gaussian blur (`radius` as fraction of viewport height, `0..1`). A radius above 16 px is blurred at a half, a quarter or less of the size, so wide glows stay smooth. Glow spills cleanly onto transparent pixels. Push emissive meshes past threshold with `emissiveIntensity`.
- **How strong the blur is (`dof={{ focusDistance: 5, aperture: 1, maxBlur: 0.02 }}`):** the blur radius at a distance `d` is `maxBlur` × picture height × `aperture` × |`d` − `focusDistance`| / `d`, never more than `maxBlur` × picture height. The values shown are the defaults. At 1080p they give 5 px at `d` = 4, 11 px at `d` = 10 and up to 22 px far away. `aperture` (0 or more) sets how fast things blur: `0.3` is slight, `2` keeps only a thin layer sharp, and below about `0.1` nothing visible happens. `maxBlur` (`0..0.1`) sets how soft the softest part gets: `0.04` doubles every radius.
- **Bokeh shape (`dof={{ blades, bladeRotation, squeeze }}`):** `blades` (`3..16`, default `0` is round) turns out-of-focus points into that polygon, one corner up; `bladeRotation` (radians) turns it counter-clockwise; `squeeze` (`1..4`, default `1`) makes it that many times narrower than tall, like an anamorphic lens. With the default 32 samples a large shape looks soft and grainy at its corners; raise `samples`.
- **Blur samples (`dof={{ samples }}`):** a whole number `8..128`, default `32`. Small bright points far out of focus show the samples as separate dots; `64` to `128` smooths them. The time the blur takes grows with the number. `quality={{ mode: "path" }}` shoots lens rays and ignores it.
- **What `dof` measures:** each surface is blurred by its own distance, see-through surfaces and glass too. Where a surface is partly see-through, its blur is mixed with that of what is behind it by its opacity. What is seen through glass is as sharp as the glass. Additive surfaces, `ContactShadows3D` and `Volume3D` are blurred by the depth of what is behind them.
- **God rays (`godRays={{ position, intensity, decay, samples }}`):** beams from the backdrop around a light at `position` (a point in the world; put it far away for a sun), cut by whatever stands in front. `intensity` defaults to `1`, `decay` (`0..1`, the share kept from one sample to the next, default `0.97`) sets the beam length, `samples` (`1..256`, default `64`). It needs a `background` colour or `background="environment"`, because the beams are that backdrop smeared towards the light: over a dark one they are faint. Only the sky within half the picture height of the light feeds them. They fade as the light leaves the frame and are gone half a picture height outside it, or behind the camera. With an environment backdrop, `bloom` also sees the sky.
- **Motion blur (`motionBlur`):** `motionBlur={{ samples: 4, shutterAngle: 180 }}` (defaults: `samples: 4`, integer `1..16`; `shutterAngle: 180`, finite `0..360`; accepts a reactive function on `<Scene3D>`). Evaluates cameras, reactive transforms, lights, particles, and glTF `animationTime` at centered subframe times `frame + ((i + 0.5) / samples - 0.5) * (shutterAngle / 360)` and averages pre-tonemap linear HDR radiance (including `background="environment"` sky rays, SSAO, and DoF) before bloom, tone mapping, and `post`, keeping bright highlights luminous instead of greying them like sRGB frame averaging. The clip's first and last frame are held: no subframe is before frame 0 or after the last frame, except in a composition of one frame. At the first and last frame of a `<Sequence>` subframes do fall outside it. A subframe that cannot be drawn, such as one where a fade leaves 0 to 1, shows the whole frame. A whole-number prop that follows the frame is rounded, so `grainSeed: frame()` and a path `seed: frame()` keep the whole frame's number. Static subframes deduplicate to a single render, and omitting `motionBlur`, passing `null`, `samples: 1`, or `shutterAngle: 0` takes the single-scene path bit-identically. Prefer this over `<Composition motionBlur>` when you want crisp 2D overlays and HDR 3D trails; a `computed()` holds one value for the whole frame, so motion read through one is not blurred: read `frame()` in the prop itself.
- **Post-Processing (`post`):** `post={{ vignette: 0.4, chromaticAberration: 0.015, saturation: 1.15, contrast: 1.1, lut: "assets/grade.cube", lutIntensity: 0.8, grain: 0.05, grainSeed: frame() }}` (accepts a reactive function `post={() => ...}` on `<Scene3D>`). Applied in display output space after tone mapping across CPU and GPU (`vignette` `0..1`, `chromaticAberration` `0..0.05`, `saturation` `0..3`, `contrast` `0..3`, `lut` asset path / `asset:/` URL / `data:` URI pointing to an Adobe/IRIDAS 3D `.cube` file with `LUT_3D_SIZE` in `2..=65` and optional `DOMAIN_MIN`/`DOMAIN_MAX`, `lutIntensity` `0..1` default `1`, `halation` `0..1` (default `0`) with `halationThreshold` `0..1` (default `0.8`) for a warm red-orange film glow around pixels brighter than the threshold, `grain` `0..0.5`, `grainSeed` whole number `0..4294967295`; alpha preserved untouched; omitting `post`, passing `null`, or keeping all fields at defaults / `lutIntensity: 0` skips the pass bit-identically).
- **Fog:** `{ type: "linear", near, far, color? }`, `{ type: "exp2", density, color? }`, or `{ type: "height", density, baseY?, falloff?, color? }` (defaults: `baseY: 0`, `falloff: 1`, `color: "#ffffff"`; `density >= 0`, `falloff > 0`, `density: 0` skips fog bit-identically), applied in linear HDR space before exposure/tone mapping on both CPU and GPU using closed-form exponential ray integration above `baseY`.
- **glTF & textures:** `material.map` accepts PNG, JPEG, and WebP (asset/file paths or `data:` URIs). glTF/GLB models keep base-color, emissive, normal, metallic-roughness, and occlusion textures (embedded bufferViews, `data:` URIs, files beside the model), sampler wrap/filter modes, `KHR_texture_transform` (`offset`, `scale`, `rotation` in radians around `(0, 0)`, preserving sampler wrap modes and distinct per-material transforms on shared images), `alphaMode` (`Auto`/`Opaque`/`Mask`/`Blend`), metalness, roughness, `normalTexture.scale`, `occlusionTexture.strength`, emissive factors, each map's own UV set (`texCoord`), node transforms and multi-primitive meshes. `KHR_materials_sheen`, `KHR_materials_anisotropy`, `KHR_materials_iridescence`, `KHR_materials_transmission`, `KHR_materials_ior`, `KHR_materials_volume`, `KHR_materials_dispersion`, `KHR_materials_specular` and `KHR_materials_clearcoat` map to the `Material3D` fields of the same name, textures included (Section 7); out-of-range, non-finite, or malformed extension fields fail the load naming the material; the glTF `alphaMode` and base colour are kept. Passing `material` on `<Mesh src={...} />` replaces every glTF material; `materialOverrides` changes single ones. `animation` and `animationTime` play the file's animation clips, skinned ones included (Section 8).
- **glTF extensions:** these load, also when a file lists them in `extensionsRequired`: `KHR_draco_mesh_compression`, `EXT_meshopt_compression` and `KHR_meshopt_compression` (every mode and filter, so `gltfpack -c` and `-cc` work), `KHR_mesh_quantization`, `KHR_texture_basisu` (KTX2 with ETC1S or UASTC, Zstandard included), `EXT_texture_webp`, `KHR_texture_transform`, `KHR_lights_punctual`, `KHR_materials_variants`, `KHR_materials_anisotropy`, `KHR_materials_clearcoat`, `KHR_materials_dispersion`, `KHR_materials_emissive_strength`, `KHR_materials_ior`, `KHR_materials_iridescence`, `KHR_materials_sheen`, `KHR_materials_specular`, `KHR_materials_transmission`, `KHR_materials_unlit` and `KHR_materials_volume`. Sparse accessors and all component types are read. A file that requires any other extension fails the load naming it. A material's maps can use two UV sets; a map on a third is skipped. Whatever is skipped is printed once per model on stderr, naming the file, the material and the field.
- **Material variants:** `<Mesh src="shoe.glb" variant="Red" />` picks a variant of `KHR_materials_variants` by name or index. Without `variant` the file's own materials show. A name the file lacks fails the render and lists the ones it has.
- **glTF lights:** `<Mesh src="set.glb" lights />` adds the model's `KHR_lights_punctual` lights to the scene, where the mesh puts them. They are off by default. glTF counts in lux and candela, and Blender exports large numbers: `lights={0.01}` scales them. They cast shadows like any `<Light>` and count toward the same limits.
- **glTF cameras:** `camera={{ src: "set.glb", camera: "Shot 1" }}` looks through a camera of the file (name or index, default the first). `near` and `far` replace the file's; `position`, `rotation` and `scale` should be those of the `<Mesh>` that shows the model. `animation`, `animationTime`, `animationLoop`, `animations` and `nodeOverrides` move it as they move the mesh. `projectToScreen` and `pixelSize` need numbers, so give them an entry of `useModelInfo(src)().cameras`, which is the camera at rest.
- **OBJ, STL and PLY:** `<Mesh src>` reads these too, and tells them apart by their content. The OBJ loader takes polygons, negative indices, smoothing groups, normals, UVs and vertex colours, and the `.mtl` beside it: `Kd`, `Ke`, `Ns`, `Ni`, `d`/`Tr`, the PBR fields `Pr`, `Pm`, `Pc`, `Pcr` and `Ps`, and `map_Kd`, `map_Ke`, `map_Pr`, `map_Pm`, `map_d`, `norm` with `-s`, `-o`, `-bm` and `-clamp`. A missing `.mtl` or texture is a warning. STL is ASCII or binary and flat-shaded. PLY is ASCII or binary, with normals, colours, UVs and a `TextureFile` comment. None of them says its unit or which axis is up, and CAD tools often write millimetres with Z up: set `scale` and `rotation={[-90, 0, 0]}`. Points and lines in these files are not drawn. `materialOverrides` keys are OBJ material and object names.
- **Files beside a model:** a `.gltf` can keep its `.bin` and textures in separate files. Their paths are relative to the model and must stay inside the model's folder or the app directory; absolute paths and other URL schemes fail. A model loaded from an `https://` URL must be a self-contained `.glb`.
- **Changing parts of a model:** `<Mesh src="laptop.glb" materialOverrides={{ Screen: { color: "#00ff88" } }} nodeOverrides={{ Lid: matrix }} />`. Both take a value or a function, and an unknown key fails the render listing the valid ones.
  - These two, `morphWeights`, `reach`, `lookAt`, `floor`, `variant`, `hide`, `only`, `lights` and the `animation` props need `src`: a mesh with `geometry` has no named parts, nodes or clips, so setting one there fails the render and names it.
  - A `materialOverrides` key is a material name, else a mesh name, else a node name, else a part index (`"0"`). The fields you give are merged over the imported material (or over `material` when that is set too), so `{ color }` keeps the textures. A replaced map keeps the UV set of the map it replaces. When two keys reach the same part, a part index wins over a node name, that over a mesh name, and that over a material name.
  - A `nodeOverrides` key is a node name, else a mesh name, else a part index; the value is a 16-number column-major matrix applied in the node's own space, after its animation. The node's children and any skin bound to it move along.
  - A key that matches nothing fails the render and lists the names the model has.
- **`ior`:** besides bending light through glass, `ior` sets how much a non-metal reflects head-on, `((ior - 1) / (ior + 1))²`: 4 % at the default 1.5, 17 % at diamond's 2.4.

## 5. Complete Studio Example

Elevated 3/4 studio plinth (`EL 19°`, `FOV 35°`), exact surface-contact math, inverse-square rim lights, and clamped 2-line `projectToScreen` callout:

```tsx
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, Easing, Light, Mesh, Scene3D, interpolate, materials, projectToScreen, useCurrentFrame } from "supermotion";

const PLINTH_H = 0.44;
const PLINTH_TOP = PLINTH_H / 2;
const TORUS_R = 0.52;
const TORUS_TUBE = 0.14;

function Studio() {
  const frame = useCurrentFrame();
  const az = () => interpolate(frame(), [0, 150], [-0.45, 0.35], { easing: Easing.inOut(Easing.cubic), extrapolateRight: "clamp" });
  const radius = 8.4;
  const el = (19 * Math.PI) / 180;
  const cam = () => ({
    position: [Math.sin(az()) * radius * Math.cos(el), Math.sin(el) * radius + 0.3, Math.cos(az()) * radius * Math.cos(el)] as [number, number, number],
    target: [0, 0.65, 0] as [number, number, number],
    fov: 35,
  });
  const anchor = () => projectToScreen([1.15, PLINTH_TOP + TORUS_R * 2 + TORUS_TUBE, 0], { camera: cam(), width: 1920, height: 1080 });

  return (
    <AbsoluteFill style={{ backgroundColor: "#0a0d14" }}>
      <Scene3D width={1920} height={1080} camera={cam} environment="studio" shadows antialias={4} toneMapping="aces" bloom={{ threshold: 1.1, intensity: 0.45, radius: 0.025 }}>
        <Light type="directional" intensity={2.5} position={[4, 7.5, 4.5]} />
        <Light type="ambient" intensity={0.22} />
        <Light type="point" color="#38bdf8" intensity={18} position={[-3.4, 2.6, -2.6]} />
        <Light type="point" color="#f59e0b" intensity={14} position={[3.6, 2.0, -2.2]} />
        <Mesh geometry="roundedBox" args={[5.4, PLINTH_H, 3.6, 0.05]} position={[0, 0, 0]} castShadow={false} material={{ color: "#151922", roughness: 0.72, metalness: 0.1 }} />
        <Mesh geometry="sphere" args={[0.56]} position={[-1.25, PLINTH_TOP + 0.56, 0.1]} material={{ color: "#e8ecf2", roughness: 0.24, clearcoat: 1, clearcoatRoughness: 0.06 }} />
        <Mesh geometry="cylinder" args={[0.42, 1.35]} position={[0, PLINTH_TOP + 1.35 / 2, -0.35]} material={materials.chrome} />
        <Mesh geometry="torus" args={[TORUS_R, TORUS_TUBE]} rotation={[90, 0, 0]} position={[1.15, PLINTH_TOP + TORUS_R + TORUS_TUBE, 0]} material={materials.gold} />
      </Scene3D>
      <View style={{ position: "absolute", left: Math.max(96, Math.min(1560, anchor().x + 36)), top: Math.max(96, Math.min(900, anchor().y - 52)), padding: 14, borderRadius: 10, backgroundColor: "rgba(12,16,26,0.82)", borderWidth: 1, borderColor: "rgba(255,255,255,0.16)" }}>
        <Text style={{ color: "#f8fafc", fontSize: 20, fontWeight: 700 }}>BRUSHED GOLD TORUS</Text>
        <Text style={{ color: "#94a3b8", fontSize: 16 }}>METALLIC 1.0 · R 0.18</Text>
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="studio" width={1920} height={1080} fps={30} durationInFrames={150} component={Studio} />);
```

## 6. Limits

- Both renderers take up to 128 lights per scene and fail above that. Every light counts, the `light` of a `Volume3D` too, except a plain `ambient` one; an `ambient` light with `only` or `except` counts too.
- With `shadows` on, every directional, spot and point light casts a shadow unless it sets `castShadow={false}` (a `rectArea` light only with `shadowSamples` above 0): one orthographic map per directional light (default `2048x2048`), one perspective map per spot light fitted to its cone (default `1024x1024`), six 90° perspective faces per point light (`1024x1024` each); `shadowMapSize` `64..4096` overrides per light. A scene takes at most 24 shadow layers (a point light counts six); more fail the render naming the light. A light that casts a shadow with a zero direction or a non-finite position fails the render naming it too. Wireframe and transparent meshes do not cast shadows. A scene with a single directional light renders bit-identically to the earlier single-map renderer on the CPU and the GPU.
- Scene description cap: 8 MiB per scene; a scene over it fails the render naming its largest components. The store retains the 128 most recent scenes up to 64 MiB. In a render, the points of `Surface3D`, the lists of `CustomMesh3D`, and the positions, colours and sizes of `Points3D` do not count once a list is over 64 KiB of text: they are kept apart, the most recent up to 256 MiB, and a mounted scene keeps its own. Point `attributes` and `instances` still count. The live preview sends every list inside the scene, so its cap covers them (about 3 `Surface3D` grids of 256 steps).
- Camera view parallel to `up` automatically falls back to `Z` (or `X`), so straight-down top views render cleanly.
- Native Studio live preview (`supermotion preview`) renders `<Scene3D>` (including `<Text3D>`) through a persistent `supermotion preview-3d` helper subprocess, capped at 960 px on the longest side (aspect ratio preserved, never upscaled) on the GPU with automatic CPU fallback (helpers exported for preview tests: `previewPathsFrom`, `createPreview3dClient`, `previewBaker`, `previewKit`, `Preview3dPaths`, `Preview3dTransport`, `Preview3dClient`). Embedded `<Player>` outside `supermotion preview` still draws an empty box.
- GPU vs CPU bloom matches to ~48 dB (float texture vs f32), not byte-for-byte; a scene lit by an environment map with a sky backdrop matched to 65-68 dB on the test maps, and a turned or blurred backdrop 56-70 dB (hard-edged test bands at the half-blur are the low end). Errors fail the render naming the component (`Mesh: unknown geometry "blob"`).
- Not read from glTF: a third UV set per material, `KHR_animation_pointer`, `EXT_mesh_gpu_instancing`, points and lines. From MTL, `map_d` and `map_Pm` count only when they name the same file as `map_Kd` and `map_Pr`, and a grey height map in `map_Bump` is skipped. Per-facet colours in STL are ignored.
- glTF animation plays node TRS clips, morph target `weights` channels and skins; a model without clips fails the render when `animationTime` is given. A primitive takes at most 64 morph targets and 64 MiB of position and normal deltas; a `mesh.weights` or `node.weights` array whose length differs from the mesh's morph target count, and a `weights` channel whose output is not one weight per target per keyframe (three for `CUBICSPLINE`), fail the render naming the clip, node or mesh.
- Transmission is one screen-space layer: a transmissive mesh refracts the opaque geometry and the backdrop rendered before it, not other glass (glass behind glass sees the opaque scene; the nearer glass blends over), not the caustics it would cast, and not standard transparent objects behind it; the refracted sample clamps at the frame edge. `quality={{ mode: "path" }}` draws glass behind glass, and `caustics: true` there draws the light glass focuses. GPU glass matches the CPU to 44-60 dB PSNR depending on antialiasing, like the rest of the 3D pipeline.
- `<Reflector3D>` renders one mirror pass per visible reflector (`reflectivity > 0`, camera on the `+Y` front side), excluding other reflectors, transmissive glass (`transmission > 0`), contact shadows and shadow catchers to prevent recursion. Reflected pixels reuse the main viewport projection and clamp at screen edges; objects already using `material.clipPlane` are clipped by both planes.

## 7. External Assets: Sculta CAD, Baku Blender, and Bob

### Sculta → `supermotion`
Sculta (`npx -y sculta-3d`, a WASM CLI, zero install) turns a parametric script into a watertight mesh, a `.glb` and a dimensioned 3-view `.svg` blueprint in one call:

```sh
npx -y sculta-3d eval --strict --scene --out assets/rotor.glb --draw assets/rotor-blueprint.svg rotor.sculta
```

- `--scene` exports every named part as its own node, so each keeps the material from `mat(name, color=(r,g,b), metallic=, roughness=)`. Prefix throwaway cutters with `_` (or `del()` them) or they ship too; without `--scene` only the last part is written.
- Sculta is Z-up in the script's unit (`units("mm")`); the `.glb` is already Y-up in metres, so a 140 mm flange arrives as 0.14 units. Scale it in the scene (`<Mesh src="assets/rotor.glb" scale={7} />`), not in the script.
- `--draw` writes a light 1200×900 sheet with FRONT/RIGHT/TOP/ISO views, dimension lines and a title block (`SIZE`, `VOL`, `GENUS`, `WATERTIGHT`). Import it as an image asset (`import bp from "./assets/rotor-blueprint.svg"`, keys `url` and `size`, 1200×900 pt) and place it with `<Img src={bp} />` on a light card over the dark studio; `<Svg src>` takes SVG markup, not a path.

```tsx
<View style={{ position: "absolute", left: 96, top: 150, width: 1040, height: 780, borderRadius: 6, overflow: "hidden" }}>
  <Img src={bp} style={{ width: "100%", height: "100%" }} />
</View>
<Scene3D width={1920} height={1080} camera={cam} environment="studio" shadows antialias={4}>
  <Light type="directional" intensity={2.5} position={[4, 7, 4]} />
  <Light type="point" color="#38bdf8" intensity={18} position={[-3.4, 2.6, -2.6]} />
  <Mesh geometry="plane" args={[12, 12]} rotation={[-90, 0, 0]} material={{ shadowCatcher: 0.4 }} />
  <Mesh src="assets/rotor.glb" scale={7} rotation={() => [0, frame() * 1.2, 0]} />
</Scene3D>
```

### Baku → `supermotion`
Baku (`curl -fsSL https://anoma.ly/release/baku/cli/stable/install | sh`, then `ba`) drives a headless Blender 5.3 daemon with Psychoscript (bpy-identical JavaScript, no Python). One named session per asset, shut down when done:

```sh
ba --session knot session.reset --width 1920 --height 1080 --samples 160
ba --session knot script.run --path knot-scene.js            # D.objects, D.materials, bpy.ops.mesh.primitive_*, bulk.mesh_upload
ba --session knot camera.fit --camera Cam --objects '["Knot","Plinth"]' --fill 0.78 --apply true
ba --session knot export.glb --path assets/knot.glb --objects '["Knot","Plinth"]'
ba --session knot render.frame --preset scene --camera Cam --engine CYCLES --device GPU --samples 160 --film_transparent true --width 1920 --height 1080 --path assets/knot-cycles-rgba.png
ba --session knot session.shutdown
```

- `export.glb` writes a native Y-up GLB: node translations kept (not baked), `doubleSided`, plus `KHR_materials_transmission`, `KHR_materials_ior` and `KHR_materials_clearcoat` when the Principled BSDF uses Transmission Weight or Coat Weight. Inside `script.run` the write needs `--root`; the CLI writes anywhere.
- `render.frame --film_transparent true` writes a straight-alpha RGBA PNG; `--engine CYCLES --device GPU` gives real refraction (EEVEE glass needs `material.use_raytrace_refraction` and `scene.eevee.use_raytracing`). An `is_shadow_catcher` floor grounds the object inside the alpha. Check framing with `--preset workbench` first; it costs ~50 ms.
- Load the `.glb` with `<Mesh src="assets/knot.glb" />` for a live, rotating asset and composite the Cycles pass with `<Img src={cycles} />` (`import cycles from "./assets/knot-cycles-rgba.png"`; a plain path string draws nothing); cross-dissolving between them shows the same asset in both engines.
- Always end with `ba --session <name> session.shutdown`, or the Blender daemon stays resident. `session.ping` on a shut-down name starts a fresh daemon, so verify with `ps`, not `ping`.

### Bob → `supermotion`
Bob ([`Bndrwe/bob`](https://github.com/Bndrwe/bob), ~1.2 MB static binary with no dependencies) evaluates short `.pipe` scripts into validated solid geometry, Y-up `.glb`/`.stl`/`.obj` exports, and path-traced renders (physical sky, HDRI, metals, glass, subsurface scattering, DOF). Prebuilt release binaries target Linux x86_64; on Apple Silicon macOS (13+), `BOB_NATIVE=1` builds the native Metal ray-tracing binary from source in ~15 s (needs Rust, Xcode Command Line Tools, `patch`, and arm64 Python 3.9+), and on Windows use `tools/install.ps1` or WSL:

```sh
curl -fsSL https://raw.githubusercontent.com/bndrwe/bob/main/tools/install.sh | BOB_NATIVE=1 sh
bob devices                                          # verifies CPU threads and Metal ray tracing
bob spec                                             # one-screen language grammar
bob eval --json assets/part.pipe                     # watertight, volume, bbox, genus, and warnings
bob eval --preview --render assets/part-prev.png assets/part.pipe
bob eval --scene --out assets/part.glb --render assets/part.png assets/part.pipe
```

- Fix every warning reported by `bob eval --json` (missed cuts, disjoint parts, near-touches, non-watertight shells, invalid material presets) before exporting.
- `--out` writes the final part as a Y-up `.glb`; add `--scene` to export every part with its PBR materials, lights, and camera.
- Load the `.glb` with `<Mesh src="assets/part.glb" />` for live motion in `<Scene3D>`, and optionally composite the path-traced pass via `<Img src={bobRender} />` (`import bobRender from "./assets/part.png"`).

```tsx
import bobRender from "./assets/part.png";

<Img src={bobRender} style={{ position: "absolute", inset: 0, width: "100%", height: "100%" }} />
<Scene3D width={1920} height={1080} camera={cam} environment="studio" shadows antialias={4}>
  <Light type="directional" intensity={2.5} position={[4, 7, 4]} />
  <Mesh geometry="plane" args={[12, 12]} rotation={[-90, 0, 0]} material={{ shadowCatcher: 0.4 }} />
  <Mesh src="assets/part.glb" rotation={() => [0, frame() * 1.2, 0]} />
</Scene3D>
```

### glTF glass in `supermotion-3d`
`<Scene3D>` refracts `KHR_materials_transmission` glass in real time (Section 4): `transmissionFactor` becomes `transmission`, `KHR_materials_ior` becomes `ior`, `KHR_materials_volume` becomes `thickness`, `attenuationColor` and `attenuationDistance`, and `KHR_materials_clearcoat` becomes `clearcoat` and `clearcoatRoughness`; the material's `alphaMode` and base colour stay as exported. Clear glass (`transmissionFactor: 1`) is visible, bends what is behind it by `ior` over `thickness` units and takes the volume's tint, on the CPU and the GPU, byte-identical at 1 and 4 workers. A glTF with an out-of-range value (for example `ior` below `1`) fails the load naming the material. Baku's `export.glb` writes these extensions from the Principled BSDF's Transmission Weight, IOR and Volume, so a Blender glass arrives as `supermotion-3d` glass. Without `quality`, `supermotion-3d` refracts one layer per pixel and does not cast light through glass; `quality={{ mode: "path" }}` (Section 2) traces multi-bounce refraction and glass behind glass. Add `caustics: true` there for focused lamp light.

## 8. glTF Animation Playback

`<Mesh src="hero.glb" animation="Walk" animationTime={() => frame() / fps} />` plays a glTF 2.0 clip: node `translation`, `rotation` and `scale` keyframes (`LINEAR` with slerp, `STEP`, `CUBICSPLINE` with Hermite tangents; a spline rotation is renormalized) through the node hierarchy, morph target `weights` keyframes (`LINEAR`, `STEP`, `CUBICSPLINE`), and skinned meshes (`skins` with `JOINTS_0`, `WEIGHTS_0` and `inverseBindMatrices`) with linear-blend skinning of positions and normals. The model is parsed once per `src` and posed per frame on the host, before the scene reaches the CPU rasterizer or the GPU renderer, so the frames are byte-identical at any worker count and the GPU matches the CPU as for any 3D scene.

- `animation`: a clip name (`"Walk"`) or its index (`0`); without it the first clip plays. A name the file lacks fails the render listing its clips (`Mesh: a model has no animation named "Run"; its animations are Idle, Walk`); an index past the end names the count.
- `animationTime`: seconds into the clip, read on every frame when it is a function, so `() => frame() / fps` plays the clip at the composition's frame rate and `() => interpolate(frame(), [30, 90], [0, 2], { extrapolate: "clamp" })` scrubs it. `animation` without `animationTime` fails the render.
- `animationLoop` (default `true`): wraps the time into `[0, duration)`, so `t = duration` shows the first pose again; `false` holds the first and last keyframes outside the clip.
- `position`, `rotation`, `scale` and `material` apply on top of the pose, and the material replaces every glTF material. Rigid node animation reuses the parsed mesh; only skinned meshes and morphed meshes with a non-zero weight are deformed per frame.
- Without `animationTime` a skinned model stands in its skeleton's rest pose, and `Edges3D src` outlines that pose.
- `animations` plays several clips at once, instead of `animation`: a list of `{ clip, time, loop?, weight?, additive? }`. Each layer keeps its own time. Weights are relative when they add up to 1 or more, so `1 - t` and `t` crossfade two clips; below 1 the rest pose fills in. A clip moves only the nodes it has keys for. `additive: true` adds what the clip changes since its first frame on top of the others, times `weight`: a nod or a breath over a walk.
- `useModelInfo(src)` lists the clips with their lengths in seconds, for example to time a sequence by them.
- Morph targets: a still `<Mesh src="face.glb" />` bakes the file's default weights (`node.weights` replaces `mesh.weights`; without either, every weight is 0), displacing positions and normals by `weight × delta` and renormalizing the normals. A `weights` channel drives the same weights per frame and replaces the static ones from its first key on. Displacements are applied before skinning, so a morphed skinned mesh is skinned in its morphed shape; a primitive without normals is flat-shaded, so its face normals follow the morphed triangles. `TANGENT` deltas are ignored. Primitives of one mesh must agree on their morph target count (primitives without targets are fine), and every primitive with targets follows the node's weights. `<Mesh morphWeights={{ smile: 0.8, blink: b }}>` sets targets by name (glTF `extras.targetNames`) or index, in every part that has them; a given target replaces the clip's value and the others keep animating. Weights must be finite and are not clamped, and an unknown target fails the render listing the ones the model has.
- `<Mesh reach={[{ end: "LeftHand", target, pole?, weight? }]}>` (each entry is a `Reach3D`) bends the two parents of `end` (more with `chain`) so it lands on `target`, a world point. A target out of reach gives a straight limb. `pole` is a world point the middle joint bends towards; give one for a limb that is straight in the pose. `weight` (0..1, default 1) moves the goal from the posed place to the target.
- `chain` on a `reach` entry (2 to 32, default 2) is how many parents of `end` bend, for tails, tentacles and spines. Above 2 the posed chain is curled or straightened as a whole until its end is as far from the root as the target, then turned onto it, so it lands on the target and follows a moving one smoothly. It takes no `pole`. It curls to the side the pose already bends, and a straight chain picks one, so a clip that swings the chain through straight flips the curl. A target that moves across the axis of the bend (straight out of the plane the chain curls in) spins the chain, and one nearer the root than the bones can fold is missed.
- `<Mesh lookAt={[{ node: "Head", target, weight? }]}>` (each entry is a `LookAt3D`) turns a node so that what faces the model's +Z at rest (the front of a glTF model) faces `target`.
- `floor={0}` stops a reached end going below that world height. It does not lock a foot in place while walking.
- `reach` and `lookAt` are solved on every frame after the clips and `nodeOverrides`, all `lookAt` entries before all `reach` entries, and the skin follows. They need a glTF model. On a `Mesh` with `instances` they go in the entries, not on the `Mesh`. An unknown node fails the render listing the nodes the model has.
- Children of a `<Mesh src>` are drawn in the model's own space, right after it. `<Group3D node="Hand">` among them puts its children, lights included, on that node after the clips, `lookAt` and `reach`: `<Mesh src="hero.glb" animation="Walk" animationTime={t}><Group3D node="Hand"><Mesh src="sword.glb" /></Group3D></Mesh>`. `position`, `rotation` and `scale` on that group are in the node's space.
- `nodeScale="ignore"` takes the place and turn of the node but not its scale, for a prop sized in world units on a rig exported at 0.01. The default `"keep"` follows the scale; children of a node scaled to 0 are not drawn.
- Models with children nest up to 4 levels. `node` outside a `<Mesh src>`, `node` inside another `Group3D` with `node`, an unknown node, and children on a mesh with `instances` or `geometry` fail the render.
- `hide={["Head"]}` leaves out the named nodes, their children and the skin bound to them; they cast no shadow either. `only` is the reverse, and the two cannot be used together. A skinned triangle belongs to the nodes that hold more than half the weight of its three corners. Lights in the file and things attached to a hidden node are still drawn.
- `nodes={{ baked: "hair" }}` (`BakedNodes3D`) turns nodes by a `springs` or `rig` bake ([physics.md](physics.md)). `at` is the frame, by default the current one, and `rig: "mia"` picks one rig of several. The baked poses replace those of the clips, keep each node's scale, and come before `nodeOverrides`, `reach` and `lookAt`. Objects held by a `Group3D node` follow them.
- Blender's glTF exporter (*Animation* on) and Sketchfab downloads keep their clips inside the `.glb`; a file with several clips needs `animation` to pick one, otherwise the first plays. Convert an FBX with Blender first.

```tsx
const frame = useCurrentFrame();
const { fps } = useVideoConfig();
<Scene3D width={1920} height={1080} camera={cam} environment="studio" shadows antialias={4}>
  <Light type="directional" intensity={2.5} position={[4, 7, 4]} />
  <Mesh src="assets/hero.glb" animation="Walk" animationTime={() => frame() / fps} />
</Scene3D>
```

A walk that turns into a run over the first second, with a wave added on top:

```tsx
const model = useModelInfo("assets/hero.glb");
const fade = () => interpolate(frame(), [0, fps], [0, 1], { extrapolateRight: "clamp" });
const wave = () => model().clips.find((clip) => clip.name === "Wave")?.duration ?? 1;
<Mesh
  src="assets/hero.glb"
  animations={() => [
    { clip: "Walk", time: frame() / fps, weight: 1 - fade() },
    { clip: "Run", time: frame() / fps, weight: fade() },
    { clip: "Wave", time: Math.min(frame() / fps, wave()), loop: false, additive: true },
  ]}
/>
```

### Copies in different poses

`instances` on a `<Mesh src>` takes a list of objects (each a `PosedInstance3D`) as well as matrices:

```tsx
<Mesh
  src="cast/kai.glb"
  instances={() => people.map((p) => ({
    position: p.at,
    rotation: [0, p.turn, 0],
    scale: p.tall,
    animations: [{ clip: p.clip, time: frame() / fps + p.offset }],
    variant: p.face,
    lookAt: { Head: hero() },
  }))}
/>
```

- An entry takes `position`, `rotation` (degrees), `scale`, `animations`, `variant`, `reach`, `lookAt`, `hide`, `materialOverrides` and `objectId`. All are optional, and what an entry leaves out comes from the `Mesh`. `lookAt` is a list of `LookAt3D` or a record of node to world point.
- Copies with the same clips, times, variant, `reach` and `lookAt` share one pose, and those that also share materials and `objectId` are drawn as one instanced mesh. A `lookAt` or `reach` depends on where the copy stands, so each such copy usually has a pose of its own.
- `poseStep` on the `Mesh` (seconds, default `1 / 60`) is what clip times are rounded to before they are compared. `1 / 15` poses fewer characters for a crowd far away; `0` does not round.
- `animations`, `variant`, `reach`, `lookAt`, `hide`, `materialOverrides` and `objectId` need a `Mesh` with `src`. Entries that only place a copy work on every mesh that takes `instances`. Model `lights` cannot be used with posed entries.

### Crowds: `crowd()` and `Crowd3D`

`crowd()` (`CrowdOptions`) is a bake (see "Bakes" in `reference/api.md`): it walks people over the floor `y = 0` once, and `Crowd3D` draws them.

```tsx
<Composition
  id="street" component={Street} width={1920} height={1080} fps={30} durationInFrames={300}
  bakes={{
    street: crowd({
      people: 60,
      area: [[-20, -8], [20, 8]],
      speed: [1.1, 1.7],
      seed: 3,
      avoid: { hero: heroPath, stall: { circle: [4, 0], radius: 2 } },
      events: [{ frame: 96, at: [2, 0], react: "scare", speed: 40, radius: 15, then: "away" }],
    }),
  }}
/>

<Scene3D width={1920} height={1080} camera={cam} shadows>
  <Crowd3D
    baked="street"
    cast={["cast/kai.glb", "cast/mia.glb"]}
    clips={{ walk: "Walk", run: "Run", idle: "Idle", scare: "Scare" }}
  />
</Scene3D>
```

Points on the floor (`CrowdPoint`) are `[x, z]` or `[x, y, z]` (the `y` is ignored), in meters. A path is a list of `{ frame, position }` keys (`CrowdPathKey`). The other types are `CrowdObstacle` for an entry of `avoid`, `CrowdEvent` for one of `events`, `CrowdClip` and `CrowdClips` for `clips`, and `Crowd3DProps`.

| `crowd()` option | Default | Meaning |
|---|---|---|
| `people` | required | 1 to 1000 |
| `area` | required | Two corners. People start and wander inside it; avoiding others can push them slightly over the edge |
| `speed` | `[1, 1.6]` | Meters per second, one number or slow to fast |
| `radius` | `0.35` | Room a person takes. Centres stay twice this apart |
| `seed` | `0` | Same seed, same crowd |
| `goals` | `"wander"` | `"wander"`, a list of points to walk between, or a list of paths to follow (a path that ends where it starts is a loop) |
| `avoid` | none | By name: `{ circle, radius }`, a path, or `{ path, radius }`. People step aside for a moving one |
| `events` | none | Reactions, below |

An event reaches a person at `frame + distance / speed` plus a seeded wait of up to `delay` seconds. That person stops, turns to `at` and plays the clip named by `react` for `seconds`; then `then: "back"` walks on and `"away"` runs from `at`. `speed` (default 20) is how fast the wave travels in meters per second, `radius` how far it goes (default everyone), `delay` defaults to 0.25 and `seconds` to 1.5. `useBake("street").events({ kind: "scare" })` lists who reacted and when, for sounds.

| `Crowd3D` prop | Default | Meaning |
|---|---|---|
| `baked` | required | Name of the bake |
| `cast` | required | Model files, dealt out in turn. Each must face +Z |
| `clips` | `walk` required | Clip names for `walk`, `run`, `idle` and each `react`, the same for the whole cast. Without `idle` people who stand hold the walk clip; a reaction without a clip shows what they did before |
| `scale` | `1` | Size of the models |
| `runFrom` | `2.2` | People at this pace in meters per second or more use `run` |

- Clip time follows the distance walked, so feet keep pace with the ground on a straight path. The length of one loop is `stride` from `useModelInfo`. The clip must walk on the spot. When the model has no foot nodes the render fails and asks for `walk: { clip: "Walk", stride: 1.4 }`, in meters per loop at scale 1.
- The bake holds two tracks for your own drawing: `people` (poses) and `motion`, five numbers per person: meters walked, speed, pace, how far into a reaction (0 to 1) and the frame the last one began.
- People do not climb, sit or hold things, and the floor is flat. Feet slide a little in sharp turns.

## 9. Shot Helpers: Looks, Ink, Portals, Faces, Impacts

`GroupLook3D`, `RegionLook3D`, `Ink3D`, `Portal3D` and `Shake3D` stand in for `<Scene3D>`. Give them the settings as `scene={{ width, height, camera, ... }}` (type `Shot3D`: every `Scene3D` prop but `output`) and the objects as children. The children are built once per picture, so put them in a component. Working scenes: `examples/features/helpers3d.tsx`.

| Export | Use | Notes |
|---|---|---|
| `GroupLook3D` | `<GroupLook3D scene ids={[1]} look? rest?>` | `look` is the `Fx` chain on the objects with those `objectId`s, `rest` the chain on everything else. Give at least one. Draws the scene 4 times. |
| `RegionLook3D` | `<RegionLook3D scene region={{ kind: "ball", position, radius }} look? rest?>` | The same, inside and outside a `"disc"` (faces +Z, turned by `rotation`) or a `"ball"` in the world. Objects in front of it hide it. Animate `radius` to grow it. |
| `Ink3D` | `<Ink3D scene width? color? ids? crease? wobble? boil? seed? depthRange?>` | Lines where the `objectId` changes, where the surface turns by more than `crease` degrees (30) and where the depth jumps. `width` (2, up to 12) is how far a line reaches to each side of an edge, in points. `ids={[1, 2]}` inks only those, `ids={{ 1: 4, 2: 1.5 }}` gives each its width. `wobble` (0) bends lines by that many widths; `boil` redraws the wobble that many times a second. Draws the scene 4 times. |
| `Portal3D` | `<Portal3D scene doors={[{ a: { at, yaw }, b: { at, yaw }, size: [w, h] }]} depth?>` | `at` is the middle of the sill, `yaw` the way the door faces (0 is +Z). Both sides of a door work. `depth` (1 to 4) is how many doors deep you see. Draw the frames yourself. |
| `carry` | `carry({ position, rotation? }, door, { end?, side? }?)` | `{ here, there }`, each `{ position, rotation, clipPlane }`: draw the traveller twice, with `clipPlane` on its materials. `end` is the door it enters (`"a"`), `side` the side it comes from (`"front"`). |
| `faceRig` | `faceRig({ part, frame, fps, cues?, look?, mood?, seed?, alive?, skin?, pupil?, brow?, size? })` | Returns `{ [part]: { map } }` for `materialOverrides`, or `faceRig(...).face` for a `material` (on a plane or box the face is upside down without `flipY: true` on its `map`). `cues` come from `visemes` or `supermotion lipsync`. `look` is `[right, up]` from -1 to 1, or `{ from, to, facing? }` with world points and the head's yaw. `mood` is `neutral`, `happy`, `sad`, `angry`, `wow`, `sleepy` or weights of them. `seed` picks the blinks and eye darts; `alive={false}` stops them. Set `skin` to the model's colour. |
| `shake3` | `shake3({ seed, amp, freq?, roll?, hits?, fade? })` | `(frame, camera) => Camera3D`. `amp` is in world units, `roll` in degrees (1). Without `hits` it shakes all the time; each `{ frame, strength }` fades over `fade` frames (20), squared. The events of `useBake(name).events()` fit `hits`. |
| `Shake3D` | `<Shake3D scene seed amp ...>` | A `Scene3D` with `shake3` on its camera. |
| `cameraPath3D` | `cameraPath3D([{ frame, position, target, fov?, easing? }])` | `(frame) => Camera3D` through every key on a `catmullRom3` curve. `easing` shapes the way to the next key. |
| `Trail3D` | `<Trail3D base={(frame) => Vec3} tip={(frame) => Vec3} frames? fade? color? material?>` | A ribbon between the two points over the last `frames` (8). Inside a `Scene3D`. |
| `hitStop` | `hitStop(frame, hits, hold)` | The frame to show when time stops for `hold` frames at each hit, for `<Freeze frame>`. |

- Ids 254 and 255 are taken by these helpers for their mattes; number your own objects from 1 to 253.
- Light does not pass through a portal, and a scene's `clipPlanes` leave shadows whole, so a cut traveller casts the shadow of all of it.
- A portal's own cut takes one of the 4 clip planes of a scene. `Portal3D` needs a `{ position, target }` camera.
- `Ink3D` reads its pictures from a tiled layer of at most 4096 device pixels a side, so a composition over 2048 device pixels a side fails.
- Each picture is a full draw of the scene. One pair of doors with both in view takes 13 at `depth={2}`.

Types: `Shot3D`, `GroupLook3DProps`, `Region3D`, `RegionLook3DProps`, `Ink3DProps`, `Portal3DProps`, `PortalDoor3D`, `PortalEnd3D`, `CarriedPose3D`, `CarryOptions3D`, `FaceMood3D`, `FaceLook3D`, `FaceRigOptions3D`, `ShakeHit3D`, `Shake3DOptions`, `Shake3DProps`, `CameraKey3D`, `Trail3DProps`.
