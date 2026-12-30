import { computed, mount, View, type JSX } from "nsh";
import {
  AxesHelper3D,
  Composition,
  ContactShadows3D,
  CustomMesh3D,
  Edges3D,
  Emitter3D,
  Extrude3D,
  GridHelper3D,
  Group3D,
  Lathe3D,
  Light,
  Line3D,
  LineSegments3D,
  Mesh,
  Points3D,
  Polygon3D,
  Reflector3D,
  Ring3D,
  Scene3D,
  Sprite3D,
  Surface3D,
  Text3D,
  Tube3D,
  Volume3D,
  Water3D,
  composeMatrix,
  useCurrentFrame,
  type AxesHelper3DProps,
  type Camera3D,
  type ColorInput3D,
  type ContactShadows3DProps,
  type CustomMesh3DProps,
  type Edges3DProps,
  type Emitter3DProps,
  type Extrude3DProps,
  type GridHelper3DProps,
  type GroupProps,
  type Instances3D,
  type Lathe3DProps,
  type LightProps,
  type Line3DProps,
  type LineSegments3DProps,
  type Material3D,
  type MeshProps,
  type Points3DProps,
  type Polygon3DProps,
  type Reflector3DProps,
  type Ring3DProps,
  type Scene3DProps,
  type Sprite3DProps,
  type Surface3DProps,
  type Text3DProps,
  type Tube3DProps,
  type Vec2,
  type Vec3,
  type Volume3DProps,
  type Water3DProps,
} from "supermotion";

const TILE_WIDTH = 48;
const TILE_HEIGHT = 36;
const FORMS = ["inline", "function", "spread", "conditional"] as const;

type Form = (typeof FORMS)[number];
type Place = "object" | "group" | "light" | "scene" | "blurred" | "beside";
type Change = {
  at: (t: number) => unknown;
  base?: Record<string, unknown>;
  closure?: (t: () => number) => unknown;
  absent?: Record<string, unknown>;
};
type Changes<P, K extends keyof P> = { [N in Exclude<K, "children">]-?: Change } & { children?: Change };
type Subject = {
  id: string;
  component: (props: Record<string, unknown>) => unknown;
  place: Place;
  base: Record<string, unknown>;
  changes: [string, Change][];
};

function subject<P extends object, K extends keyof P = keyof P>(
  id: string,
  place: Place,
  component: (props: P) => unknown,
  base: P,
  changes: Changes<P, K>,
): Subject {
  return {
    id,
    place,
    component: component as unknown as Subject["component"],
    base: base as Record<string, unknown>,
    changes: Object.entries(changes),
  };
}

function step<T>(before: T, after: T): Change {
  return { at: (t) => (t < 0.5 ? before : after) };
}

function ramp(from: number, to: number): Change {
  return { at: (t) => from + (to - from) * t };
}

const BLUE: Material3D = { color: "#38bdf8", roughness: 0.5, doubleSided: true };
const RED: Material3D = { color: "#ef4444", roughness: 0.5, doubleSided: true };

const position: Change = { at: (t): Vec3 => [t - 0.5, 0.2, 0] };
const rotation: Change = { at: (t): Vec3 => [20, 30 + t * 40, t * 30] };
const scale: Change = { at: (t) => 0.7 + t * 0.6 };
const material: Change = { at: (t): Material3D => ({ ...BLUE, color: [1 - t, 0.4, t] }) };
const instances: Change = {
  at: (t): Instances3D => ({
    matrices: [composeMatrix({ position: [-0.6, t * 0.5, 0], scale: 0.5 }), composeMatrix({ position: [0.6, 0, 0], scale: 0.5 })],
  }),
};
const castShadow = step(true, false);
const receiveShadow: Change = { ...step(true, false), base: { position: [0.6, -0.25, 0.3], scale: 0.8 } };
const color = step<ColorInput3D>("#ef4444", "#22c55e");
const lightGroup = step("other", "cast");
const soft: Change = { ...ramp(0, 1.5), base: { position: [0, -0.7, 0] } };
const place = { position, rotation, scale };
const solid = { ...place, material, castShadow, receiveShadow, lightGroup };

const TRIANGLE: Vec2[] = [[-0.8, -0.6], [0.8, -0.6], [0, 0.8]];
const PROFILE: Vec2[] = [[0.2, -0.6], [0.7, 0], [0.3, 0.6]];
const PATH: Vec3[] = [[-0.9, -0.3, 0], [0, 0.5, 0], [0.9, -0.2, 0]];
const CLOUD: Vec3[] = [[-0.6, 0, 0], [0, 0.4, 0], [0.6, 0, 0]];
const QUAD: Vec3[] = [[-0.8, -0.6, 0], [0.8, -0.6, 0], [0.8, 0.6, 0], [-0.8, 0.6, 0]];
const QUAD_INDICES = [0, 1, 2, 0, 2, 3];
const MODEL = { geometry: undefined, args: undefined, src: "slider.gltf" };
const DOT = `<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="4" height="8" fill="#ffffff"/></svg>`;
const map: Change = { at: (t) => ({ svg: DOT, width: 8, height: 8, offset: [t * 0.5, 0] }) };

let embeddedFont: string | undefined;

const SKY = { background: "environment", environment: { src: "studio.hdr" } };
const TURNED = { rotation: [20, 30, 0] as Vec3 };

const SUBJECTS: Subject[] = [
  subject<MeshProps>("Mesh", "object", Mesh, { geometry: "box", args: [1, 1, 1], material: BLUE, ...TURNED }, {
    ...solid,
    instances,
    geometry: { ...step("box", "sphere"), base: { args: undefined } },
    args: { at: (t) => [1, 0.6 + t, 1] },
    src: { ...step("slider.gltf", "gltf_exts.gltf"), base: { geometry: undefined, args: undefined, material: undefined }, absent: { geometry: "box" } },
    animation: { ...step("Slide", "Spin"), base: { ...MODEL, animationTime: 0.4 } },
    animationTime: { ...ramp(0, 0.7), base: { ...MODEL, animation: "Slide" }, absent: { animationTime: 0 } },
    animationLoop: { ...step(true, false), base: { ...MODEL, animation: "Slide", animationTime: 1.3 } },
    materialOverrides: { at: (t) => ({ 0: { color: [t, 0, 1 - t] } }), base: MODEL },
    nodeOverrides: { at: (t) => ({ 0: composeMatrix({ position: [t * 0.6, 0, 0] }) }), base: MODEL },
    colors: { at: (t) => Array.from({ length: 24 }, () => [t, 1 - t, 0.3]), base: { material: { color: "#ffffff" } } },
  }),
  subject<Lathe3DProps>("Lathe3D", "object", Lathe3D, { points: PROFILE, material: BLUE }, {
    ...solid,
    instances,
    points: { at: (t) => [[0.2, -0.6], [0.4 + t * 0.6, 0], [0.3, 0.6]] },
    segments: step(4, 24),
    phiStart: { ...ramp(0, 2), base: { phiLength: 3 } },
    phiLength: ramp(2, 6),
    colors: { at: (t) => PROFILE.map(() => [t, 1 - t, 0.3]), base: { material: { color: "#ffffff", doubleSided: true } } },
  }),
  subject<Ring3DProps>("Ring3D", "object", Ring3D, { material: BLUE }, {
    ...solid,
    instances,
    innerRadius: ramp(0.2, 0.8),
    outerRadius: ramp(0.7, 1.2),
    segments: step(4, 32),
  }),
  subject<Polygon3DProps>("Polygon3D", "object", Polygon3D, { points: TRIANGLE, material: BLUE }, {
    ...solid,
    instances,
    points: { at: (t) => [[-0.8, -0.6], [0.8, -0.6], [t, 0.8]] },
  }),
  subject<Tube3DProps>("Tube3D", "object", Tube3D, { path: PATH, radius: 0.2, material: BLUE }, {
    ...solid,
    instances,
    path: { at: (t) => [[-0.9, -0.3, 0], [0, 0.5 - t, 0], [0.9, -0.2, 0]] },
    radius: ramp(0.1, 0.35),
    tubularSegments: step(2, 32),
    radialSegments: { ...step(3, 16), base: { radius: 0.35 } },
    closed: step(false, true),
  }),
  subject<Extrude3DProps>("Extrude3D", "object", Extrude3D, { contours: [TRIANGLE], depth: 0.5, material: BLUE, ...TURNED }, {
    ...solid,
    instances,
    contours: { at: (t) => [[[-0.8, -0.6], [0.8, -0.6], [t, 0.8]]] },
    depth: ramp(0.2, 1.2),
    bevelSize: ramp(0.01, 0.2),
    bevelSegments: { ...step(1, 6), base: { bevelSize: 0.2 } },
  }),
  subject<CustomMesh3DProps>("CustomMesh3D", "object", CustomMesh3D, { positions: QUAD, indices: QUAD_INDICES, material: BLUE }, {
    ...solid,
    instances,
    positions: { at: (t) => [[-0.8, -0.6, 0], [0.8, -0.6, 0], [0.8, 0.6 - t, 0], [-0.8, 0.6, 0]] },
    indices: step([0, 1, 2], QUAD_INDICES),
    normals: { at: (t) => QUAD.map(() => [t, 0.2, 1 - t * 0.8]) },
    uvs: {
      at: (t) => [[t * 0.5, 0], [1 + t * 0.5, 0], [1 + t * 0.5, 1], [t * 0.5, 1]],
      base: { material: { unlit: true, doubleSided: true, map: { svg: DOT, width: 8, height: 8 } } },
    },
    colors: { at: (t) => QUAD.map(() => [t, 1 - t, 0.3]), base: { material: { color: "#ffffff", doubleSided: true } } },
  }),
  subject<Surface3DProps>("Surface3D", "object", Surface3D, { fn: (u, v) => [u - 0.5, Math.sin(u * 6) * 0.3, v - 0.5], steps: 12, material: BLUE }, {
    ...solid,
    fn: {
      at: (t) => (u: number, v: number): Vec3 => [u - 0.5, Math.sin(u * 6 + t * 3) * 0.3, v - 0.5],
      closure: (t) => (u: number, v: number): Vec3 => [u - 0.5, Math.sin(u * 6 + t() * 3) * 0.3, v - 0.5],
    },
    u: { at: (t) => [0, 1 + t] },
    v: { at: (t) => [0, 1 + t] },
    steps: step(2, 24),
    colorBy: { ...step("none", "height"), base: { material: { color: "#ffffff" } } },
  }),
  subject<Water3DProps>("Water3D", "object", Water3D, { size: 1.6, segments: 24, height: 0.2, wavelength: 1, foam: 0.5, material: BLUE, rotation: [50, 0, 0] }, {
    ...solid,
    size: ramp(0.8, 1.8),
    segments: step(8, 48),
    waves: step(1, 8),
    height: ramp(0.02, 0.3),
    wavelength: ramp(0.5, 1.5),
    direction: ramp(0, 90),
    foam: ramp(0, 1),
    seed: step(0, 5),
    time: ramp(0, 1),
  }),
  subject<Volume3DProps>("Volume3D", "object", Volume3D, { kind: "fire", size: 1.8 }, {
    ...place,
    kind: step("fire", "cloud"),
    size: ramp(1, 2),
    density: ramp(0.3, 2),
    seed: step(0, 5),
    time: ramp(0, 1),
    steps: step(2, 48),
    color: { ...color, base: { kind: "smoke" } },
    colors: step(["#ef4444"], ["#38bdf8", "#ffffff"]),
    glow: ramp(0.5, 8),
    light: step<boolean | number>(false, 4),
  }),
  subject<Line3DProps>("Line3D", "object", Line3D, { points: PATH, width: 0.1 }, {
    ...place,
    points: { at: (t) => [[-0.9, -0.3, 0], [0, 0.5 - t, 0], [0.9, -0.2, 0]] },
    width: ramp(0.05, 0.3),
    color,
  }),
  subject<LineSegments3DProps>("LineSegments3D", "object", LineSegments3D, { segments: [[PATH[0], PATH[1]]], width: 0.1 }, {
    ...place,
    segments: { at: (t) => [[PATH[0], [0, 0.5 - t, 0]], [PATH[1], PATH[2]]] },
    width: ramp(0.05, 0.3),
    color,
  }),
  subject<ContactShadows3DProps>("ContactShadows3D", "beside", ContactShadows3D, { position: [0, -0.7, 0], opacity: 1 }, {
    position: { at: (t) => [t, -0.7, 0] },
    size: ramp(0.6, 3),
    height: ramp(0.4, 3),
    blur: ramp(0, 1),
    opacity: ramp(0.2, 1),
    color,
  }),
  subject<GridHelper3DProps>("GridHelper3D", "object", GridHelper3D, { size: 2, divisions: 4, lineWidth: 0.06 }, {
    ...place,
    size: ramp(1, 3),
    divisions: step(2, 6),
    colorCenter: { ...color, base: { lineWidth: 0.2 } },
    colorGrid: color,
    lineWidth: ramp(0.03, 0.12),
  }),
  subject<AxesHelper3DProps>("AxesHelper3D", "object", AxesHelper3D, { lineWidth: 0.1 }, {
    ...place,
    size: ramp(0.4, 1.2),
    lineWidth: ramp(0.05, 0.2),
  }),
  subject<Points3DProps>("Points3D", "object", Points3D, { positions: CLOUD, size: 0.4 }, {
    ...place,
    positions: { at: (t) => [[-0.6, 0, 0], [0, 0.4 - t, 0], [0.6, 0, 0]] },
    colors: { at: (t) => CLOUD.map(() => [t, 1 - t, 0.3]) },
    sizes: { at: (t) => [0.2 + t * 0.4, 0.3, 0.3] },
    size: ramp(0.2, 0.7),
    color,
    opacity: ramp(0.2, 1),
    sizeAttenuation: { ...step(true, false), base: { size: 4 } },
    blending: { ...step("normal", "additive"), base: { color: "#7f1d1d" } },
    soft,
    map,
  }),
  subject<Emitter3DProps>("Emitter3D", "object", Emitter3D, { rate: 40, life: 2, time: 0.8, size: 0.3, opacity: 1, colors: ["#38bdf8"] }, {
    ...place,
    rate: step(4, 60),
    burst: step(1, 30),
    duration: step(0.1, 0.8),
    life: step(0.3, 2),
    time: ramp(0.2, 1.4),
    origin: {
      at: (t): Vec3 => [t - 0.5, 0, 0],
      closure: (t) => (): Vec3 => [t() - 0.5, 0, 0],
    },
    direction: { at: (t): Vec3 => [t * 2 - 1, 1, 0], base: { spread: 10 } },
    spread: ramp(0, 180),
    speed: { at: (t): Vec2 => [0.2 + t, 0.5 + t * 1.5] },
    gravity: ramp(0, 4),
    drag: ramp(0, 6),
    turbulence: { at: (t) => ({ scale: 1, strength: t }) },
    toward: { at: (t) => ({ position: [0.8, 0.6, 0], strength: t }) },
    floor: { at: (t) => ({ y: t * 0.5 - 0.5, bounce: 0.5 }), base: { gravity: 6 } },
    size: ramp(0.1, 0.6),
    opacity: ramp(0.2, 1),
    colors: { at: (t) => [[t, 1 - t, 0.3]] },
    colorOverLife: { at: (t) => ["#ffffff", [1 - t, t, 0]] },
    shape: { ...step("disc", "streak"), base: { speed: 3 } },
    blending: { ...step("normal", "additive"), base: { colors: ["#7f1d1d"] } },
    soft,
    seed: step(1, 5),
    map,
  }),
  subject<Sprite3DProps>("Sprite3D", "object", Sprite3D, { size: [1.2, 0.6], color: "#38bdf8" }, {
    position,
    scale,
    size: { at: (t) => [0.6 + t, 0.6] },
    center: { at: (t) => [t, 0.5] },
    rotation: ramp(0, 60),
    color,
    opacity: ramp(0.2, 1),
    sizeAttenuation: { ...step(true, false), base: { size: 5 } },
    blending: { ...step("normal", "additive"), base: { color: "#7f1d1d" } },
    soft,
    depthTest: { ...step(true, false), base: { position: [0, -1.2, 0] } },
    map,
  }),
  subject<Reflector3DProps>("Reflector3D", "beside", Reflector3D, { width: 3, depth: 3, position: [0, -0.6, 0], reflectivity: 0.9 }, {
    position: { at: (t) => [0, -0.6 + t * 0.4, 0] },
    rotation: { at: (t) => [t * 20, 0, 0] },
    scale,
    width: ramp(1, 4),
    depth: ramp(1, 4),
    color,
    reflectivity: ramp(0.1, 1),
    fresnel: ramp(0, 1),
    roughness: ramp(0, 1),
  }),
  subject<Edges3DProps>("Edges3D", "object", Edges3D, { geometry: "box", args: [1, 1, 1], width: 0.08, ...TURNED }, {
    ...place,
    geometry: { ...step("box", "octahedron"), base: { args: undefined } },
    args: { at: (t) => [1, 0.5 + t, 1] },
    src: { ...step("slider.gltf", "gltf_exts.gltf"), base: { geometry: undefined, args: undefined }, absent: { geometry: "box" } },
    threshold: { ...step(1, 100), base: { geometry: "cylinder", args: undefined } },
    color,
    width: ramp(0.04, 0.2),
    opacity: ramp(0.2, 1),
  }),
  subject<Text3DProps>("Text3D", "object", Text3D, { children: "AB", size: 1, depth: 0.2, material: BLUE }, {
    ...solid,
    children: step("AB", "CD"),
    size: ramp(0.6, 1.3),
    depth: { ...ramp(0.1, 0.9), base: TURNED },
    bevelSize: ramp(0.005, 0.04),
    bevelSegments: { ...step(1, 6), base: { bevelSize: 0.06, size: 2 } },
    lineHeight: { ...ramp(0.6, 1.2), base: { children: "A\nB" } },
    font: step("Inter", "Oswald"),
    fontFamily: step("Inter", "Oswald"),
    fontWeight: step(400, 700),
    fontPath: step(undefined, "Oswald.ttf"),
    fontSrc: step(undefined, "Oswald.ttf"),
    fontData: { at: (t) => (t < 0.5 ? undefined : embeddedFont) },
    align: step("left", "right"),
  }),
  subject<GroupProps>("Group3D", "group", Group3D, {}, { ...place, lightGroup }),
  subject<LightProps>("Light", "light", Light, { type: "spot", position: [1, 3, 2], intensity: 20, shadowMapSize: 128 }, {
    type: step("spot", "point"),
    color,
    groundColor: { ...color, base: { type: "hemisphere", intensity: 1 } },
    intensity: ramp(5, 40),
    position: { at: (t) => [1 - t * 2, 3, 2] },
    target: { at: (t) => [t, 0, 0] },
    angle: ramp(8, 40),
    cone: ramp(8, 40),
    width: { ...ramp(0.3, 4), base: { type: "rectArea", intensity: 3 } },
    height: { ...ramp(0.3, 4), base: { type: "rectArea", intensity: 3 } },
    shadowMapSize: step(64, 512),
    shadowSoftness: ramp(0, 8),
    shadowStrength: ramp(0.1, 1),
    shadowRadius: ramp(0, 0.6),
    shadowBias: ramp(0, 0.5),
    shadowBounds: { ...ramp(1, 4), base: { type: "directional", intensity: 2 } },
    penumbra: ramp(0.1, 1),
    distance: ramp(3, 9),
    castShadow,
    only: step("other", "cast"),
    except: step("other", "cast"),
  }),
  subject<Scene3DProps>("Scene3D", "scene", Scene3D, { width: 48, height: 36, camera: { position: [0, 1, 4], target: [0, 0, 0] }, antialias: 1 }, {
    width: step(40, 48),
    height: step(28, 36),
    camera: { at: (t): Camera3D => ({ position: [t, 1, 4], target: [0, 0, 0] }) },
    background: color,
    environment: step("studio", "sunset"),
    envIntensity: ramp(0.2, 2),
    envRotation: ramp(0, 2),
    backgroundRotation: { ...ramp(0, 2), base: SKY },
    backgroundBlurriness: { ...ramp(0, 1), base: SKY },
    shadows: step(false, true),
    antialias: step(1, 4),
    toneMapping: step("aces", "linear"),
    exposure: ramp(0.3, 2),
    fog: { at: (t) => ({ type: "exp2", density: 0.05 + t * 0.4, color: "#ffffff" }) },
    bloom: { at: (t) => ({ threshold: 0.2, intensity: t * 2, radius: 0.1 }) },
    ssao: step(false, true),
    dof: { at: (t) => ({ focusDistance: 1 + t * 3, aperture: 0.3 }) },
    post: { at: (t) => ({ saturation: t * 2 }) },
    motionBlur: { at: (t) => ({ samples: 4, shutterAngle: 360 * t }) },
  }),
  subject<MeshProps, "position" | "rotation" | "material">("Blurred", "blurred", Mesh, { geometry: "box", args: [1, 1, 1], material: BLUE }, {
    position: { at: (t): Vec3 => [t * 6 - 3, 0.2, 0] },
    rotation: { at: (t): Vec3 => [0, t * 400, 0] },
    material: { at: (t): Material3D => ({ color: [t, 1 - t, 0] }) },
  }),
  subject<MeshProps, "material">("SoftMaterial", "object", Mesh, { geometry: "plane", args: [1.6, 1.6], position: [0, -0.7, 0], material: BLUE }, {
    material: { at: (t): Material3D => ({ ...BLUE, opacity: 0.8, soft: t * 1.5 }) },
  }),
];

const CAMERA: Camera3D = { position: [0, 1, 4], target: [0, 0, 0] };

function Stage(props: { place: Place; children?: JSX.Element }) {
  const lit = props.place === "light";
  return (
    <Scene3D
      width={TILE_WIDTH}
      height={TILE_HEIGHT}
      camera={CAMERA}
      background="#334155"
      environment="none"
      shadows
      antialias={1}
      motionBlur={props.place === "blurred" ? { samples: 4, shutterAngle: 360 } : null}
    >
      <Light type="ambient" intensity={lit ? 0.1 : 0.5} />
      {lit ? null : <Light type="directional" position={[2, 4, 3]} intensity={2} shadowMapSize={128} />}
      {lit ? null : <Light type="point" position={[0, 2, 3]} color="#f59e0b" intensity={30} castShadow={false} only="cast" />}
      <Mesh geometry="box" args={[6, 0.1, 6]} position={[0, -0.9, 0]} material={{ color: "#e2e8f0" }} />
      {lit || props.place === "beside" ? <Mesh geometry="box" args={[0.8, 0.8, 0.8]} position={[0, 0, 0]} material={BLUE} lightGroup="cast" /> : null}
      {props.children}
    </Scene3D>
  );
}

function SceneContent() {
  const frame = useCurrentFrame();
  return (
    <>
      <Light type="directional" position={[2, 4, 3]} intensity={2} shadowMapSize={128} />
      <Mesh geometry="box" args={[6, 0.1, 6]} position={[0, -0.9, 0]} material={{ color: "#e2e8f0" }} />
      <Mesh geometry="sphere" args={[0.7]} position={[frame() / 20, 0, 0]} material={{ color: "#ef4444", metalness: 0.5, roughness: 0.2 }} />
    </>
  );
}

function Placed(props: { subject: Subject; name: string; change: Change; form: Form; clock: () => number }) {
  const { subject: owner, name, change, form, clock } = props;
  const Component = owner.component as (props: Record<string, unknown>) => never;
  const base: Record<string, unknown> = { ...owner.base, ...change.base };
  if (owner.place === "group") {
    Object.defineProperty(base, "children", { enumerable: true, get: () => <Mesh geometry="box" args={[0.8, 0.8, 0.8]} material={BLUE} /> });
  }
  if (owner.place === "scene") Object.defineProperty(base, "children", { enumerable: true, get: () => <SceneContent /> });
  const inline = Object.defineProperties({}, { ...Object.getOwnPropertyDescriptors(base) });
  if (form === "inline") {
    Object.defineProperty(inline, name, { enumerable: true, configurable: true, get: () => change.at(clock()) });
    return <Component {...inline} />;
  }
  if (form === "function") {
    const value = change.closure === undefined ? () => change.at(clock()) : change.closure(clock);
    Object.defineProperty(inline, name, { enumerable: true, configurable: true, value });
    return <Component {...inline} />;
  }
  if (form === "spread") return <Component {...inline} {...{ [name]: change.at(clock()) }} />;
  return <Component {...inline} {...(clock() < 0.5 ? (change.absent ?? {}) : { [name]: change.at(clock()) })} />;
}

function Page(props: { subject: Subject; fontData?: string }) {
  const frame = useCurrentFrame();
  const { subject: owner } = props;
  embeddedFont = props.fontData;
  return (
    <View style={{ width: TILE_WIDTH * FORMS.length, height: TILE_HEIGHT * owner.changes.length, backgroundColor: "#000000" }}>
      {owner.changes.map(([name, change], row) =>
        FORMS.map((form, column) => {
          const memo = computed(() => frame() / 10);
          const clock = owner.id === "Blurred" && name === "rotation" ? memo : () => frame() / 10;
          const tile = () => <Placed subject={owner} name={name} change={change} form={form} clock={clock} />;
          return (
            <View
              style={{
                position: "absolute",
                left: column * TILE_WIDTH,
                top: row * TILE_HEIGHT,
                width: TILE_WIDTH,
                height: TILE_HEIGHT,
                overflow: "hidden",
              }}
            >
              {owner.place === "scene" ? tile() : <Stage place={owner.place}>{tile()}</Stage>}
            </View>
          );
        }),
      )}
    </View>
  );
}

function Literal() {
  const frame = useCurrentFrame();
  const pairs = [
    [
      () => <Mesh geometry="box" rotation={[0, frame() * 6, 0]} material={{ color: "#38bdf8" }} />,
      () => <Mesh geometry="box" rotation={() => [0, frame() * 6, 0]} material={{ color: "#38bdf8" }} />,
    ],
    [
      () => (
        <Group3D position={[frame() / 20, 0, 0]}>
          <Mesh geometry="box" material={{ color: "#38bdf8" }} />
        </Group3D>
      ),
      () => (
        <Group3D position={() => [frame() / 20, 0, 0]}>
          <Mesh geometry="box" material={{ color: "#38bdf8" }} />
        </Group3D>
      ),
    ],
    [
      () => <Surface3D fn={(u, v) => [u - 0.5, Math.sin(u * 6 + frame() / 3) * 0.3, v - 0.5]} colorBy="height" steps={12} />,
      () => <Surface3D fn={((at) => (u: number, v: number) => [u - 0.5, Math.sin(u * 6 + at / 3) * 0.3, v - 0.5] as Vec3)(frame())} colorBy="height" steps={12} />,
    ],
    [
      () => <Text3D depth={0.1 + frame() / 40}>{"F" + frame()}</Text3D>,
      () => <Text3D depth={() => 0.1 + frame() / 40}>{() => "F" + frame()}</Text3D>,
    ],
  ];
  return (
    <View style={{ width: TILE_WIDTH * FORMS.length, height: TILE_HEIGHT * pairs.length, backgroundColor: "#000000" }}>
      {pairs.map((pair, row) =>
        [...pair, ...pair].map((shape, column) => (
          <View style={{ position: "absolute", left: column * TILE_WIDTH, top: row * TILE_HEIGHT, width: TILE_WIDTH, height: TILE_HEIGHT }}>
            <Stage place="object">{shape()}</Stage>
          </View>
        )),
      )}
    </View>
  );
}

mount(() => (
  <>
    {SUBJECTS.map((item) => (
      <Composition
        id={item.id}
        width={TILE_WIDTH * FORMS.length}
        height={TILE_HEIGHT * item.changes.length}
        fps={30}
        durationInFrames={11}
        component={(props: { fontData?: string }) => <Page subject={item} fontData={props.fontData} />}
      />
    ))}
    <Composition id="Literal" width={TILE_WIDTH * FORMS.length} height={TILE_HEIGHT * 4} fps={30} durationInFrames={11} component={Literal} />
  </>
));
