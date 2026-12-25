import {
  AbsoluteFill,
  Audio,
  Composition,
  CustomMesh3D,
  Light,
  Mesh,
  physics,
  Scene3D,
  Sequence,
  svgTexture,
  Tube3D,
  useBake,
  useCurrentFrame,
  type PhysicsOptions,
  type Vec3,
} from "supermotion";
import { mount } from "nsh";
import tick from "./assets/tick.wav";

const DOMINOES = 14;
const CRADLE = 5;
const RADIUS = 0.25;
const BAR = 2.6;
const WORD = "PHYSICS".split("");

const dominoes: Vec3[] = Array.from({ length: DOMINOES }, (_, item) => [-4.6 + item * 0.32, 0.4, 1.4]);
const swing = (item: number): Vec3 => [2 + item * (RADIUS * 2 + 0.005), BAR - 1.4, 0];
const pulled: Vec3 = [swing(0)[0] - 1.4 * Math.sin(1), BAR - 1.4 * Math.cos(1), 0];
const cradle: Vec3[] = Array.from({ length: CRADLE }, (_, item) => (item === 0 ? pulled : swing(item)));
const pins: Vec3[] = Array.from({ length: CRADLE }, (_, item) => [swing(item)[0], BAR, 0]);

const scene: PhysicsOptions = {
  ground: true,
  events: { minStrength: 0.4, limit: 120, cooldownFrames: 4 },
  bodies: {
    domino: { shape: "box", size: [0.08, 0.8, 0.4], positions: dominoes, friction: 0.4 },
    pusher: { shape: "sphere", radius: 0.2, positions: [-5.6, 0.6, 1.4], velocity: [4, 0, 0], density: 4 },
    pin: { shape: "sphere", radius: 0.04, positions: pins, type: "fixed" },
    bob: { shape: "sphere", radius: RADIUS, positions: cradle, restitution: 1, friction: 0, density: 1000 },
    letter: {
      shape: "box",
      size: [0.7, 0.7, 0.7],
      positions: WORD.map((_, item): Vec3 => [-3.6 + item * 0.72, 3 + (item % 3) * 0.6, -0.8]),
      rotations: WORD.map((_, item): Vec3 => [0, 0, ((item * 5) % 7) * 6 - 18]),
      start: WORD.map((_, item) => item * 6),
      restitution: 0.2,
    },
  },
  joints: pins.map((_, item) => ({ type: "rope", a: `pin[${item}]`, b: `bob[${item}]` })),
};

function face(letter: string) {
  return svgTexture(
    `<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128"><rect width="128" height="128" fill="#fbbf24"/><text x="64" y="96" font-size="92" font-weight="700" text-anchor="middle" fill="#0b1120" transform="matrix(1 0 0 -1 0 128)">${letter}</text></svg>`,
    128,
    128,
  );
}

function Toys() {
  const toys = useBake("toys");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [0, 3.6, 8.5], target: [0, 1, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        <Mesh geometry="box" instances={toys.instances("domino", frame())} material={{ color: "#f1f5f9" }} />
        <Mesh geometry="sphere" instances={toys.instances("pusher", frame())} material={{ color: "#f87171" }} />
        <Mesh geometry="sphere" instances={toys.instances("bob", frame())} material={{ color: "#cbd5e1", metalness: 1, roughness: 0.2 }} />
        <Mesh geometry="box" position={[swing(2)[0], BAR, 0]} scale={[3, 0.06, 0.06]} material={{ color: "#64748b" }} />
        {WORD.map((letter, item) => (
          <Mesh geometry="box" baked={() => toys.transform("letter", item, frame())} material={{ map: face(letter) }} />
        ))}
      </Scene3D>
      {toys.events({ kind: "hit" }).map((hit) => (
        <Sequence from={hit.frame} durationInFrames={15}>
          <Audio src={tick} volume={Math.min(1, hit.strength / 6)} />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

const BALLS = Array.from({ length: 24 }, (_, item): [number, number] => [200 + (item % 8) * 120 + (item % 3) * 14, 60 + Math.floor(item / 8) * 90]);

const pit: PhysicsOptions = {
  plane: { pixelsPerMetre: 100 },
  walls: { x: [40, 1240], y: [-400, 680] },
  bodies: { ball: { shape: "sphere", radius: 40, positions: BALLS, restitution: 0.6 } },
};

function Pit() {
  const balls = useBake("pit").useTrack("ball");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      {BALLS.map((_, item) => (
        <AbsoluteFill
          style={() => {
            const row = balls(frame())[item];
            if (!row) return { display: "none" };
            const [x, y, angle] = row;
            return {
              left: x - 40,
              top: y - 40,
              width: 80,
              height: 80,
              borderRadius: 40,
              backgroundImage: "linear-gradient(180deg, #fbbf24 50%, #f87171 50%)",
              transform: `rotate(${angle}deg)`,
            };
          }}
        />
      ))}
    </AbsoluteFill>
  );
}

const SHEET: [number, number] = [24, 16];

const soft: PhysicsOptions = {
  ground: true,
  bodies: {
    rod: {
      shape: "box",
      size: [2.5, 0.06, 0.06],
      type: "kinematic",
      path: [
        { frame: 0, position: [-1.6, 2.6, -0.4] },
        { frame: 45, position: [-1.6, 2.6, -0.4] },
        { frame: 75, position: [-1, 2.6, -0.4] },
      ],
    },
    throw: { shape: "sphere", radius: 0.3, positions: [-1.6, 1.6, 3], velocity: [0, 4, -5], density: 2, start: 30 },
    weight: { shape: "sphere", radius: 0.22, positions: [3.62, 2.6, 0], density: 20 },
  },
  cloth: {
    curtain: { size: [2.4, 1.8], position: [-1.6, 1.64, -0.4], segments: SHEET, attach: [{ point: "top", to: "rod" }] },
  },
  softRope: {
    cord: { from: [2, 2.6, 0], to: [3.4, 2.6, 0], segments: 24, pins: ["start"], attach: [{ point: "end", to: "weight" }] },
  },
  jelly: { cube: { size: [0.9, 0.9, 0.9], position: [1, 2, 0.6], rotation: [12, 20, 8] } },
};

const breeze: PhysicsOptions = {
  ground: true,
  wind: [
    { type: "wind", x: 7, y: 0, z: 2 },
    { type: "noise", scale: 0.7, strength: 3, speed: 0.8, seed: "gust" },
  ],
  bodies: {
    pole: { shape: "cylinder", radius: 0.04, height: 3, type: "fixed", positions: [-1.8, 1.5, 0] },
    balloon: { shape: "sphere", radius: 0.22, density: 0.3, drag: 0.02, positions: [[-3, 1.2, 0.5], [-2.6, 2.2, -0.6]], start: [0, 20] },
  },
  cloth: {
    flag: { size: [2.1, 1.3], position: [-0.71, 2.3, 0], segments: [21, 13], density: 0.2, pins: ["left"] },
  },
  softRope: { streamer: { from: [1.6, 2.6, 0], to: [1.6, 1.2, 0], segments: 20, density: 0.1, drag: 0.3, pins: ["start"] } },
};

function Breeze() {
  const air = useBake("air");
  const streamer = air.useTrack("streamer");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [0, 2.2, 6.5], target: [0, 1.6, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        <Mesh geometry="cylinder" args={[0.04, 3]} baked={() => air.transform("pole", 0, frame())} material={{ color: "#94a3b8" }} />
        <CustomMesh3D
          positions={() => air.points("flag", frame())}
          indices={air.indices("flag.faces")}
          material={{ color: "#f87171", roughness: 0.8, doubleSided: true }}
        />
        <Mesh geometry="sphere" instances={air.instances("balloon", frame())} material={{ color: "#38bdf8" }} />
        <Mesh geometry="box" args={[0.06, 0.06, 0.06]} position={[1.6, 2.6, 0]} material={{ color: "#94a3b8" }} />
        {() => {
          const path = streamer(frame()).map((row) => row as Vec3);
          return path.length > 1 ? <Tube3D path={path} radius={0.025} material={{ color: "#fbbf24" }} /> : null;
        }}
      </Scene3D>
    </AbsoluteFill>
  );
}

const rip: PhysicsOptions = {
  ground: true,
  bodies: {
    puller: {
      shape: "box",
      size: [1.7, 0.1, 0.1],
      type: "kinematic",
      path: [{ frame: 0, position: [-1, 0.4, 0] }, { frame: 20, position: [-1, 0.4, 0] }, { frame: 80, position: [-1, 0.05, 1.6] }],
    },
  },
  cloth: {
    banner: {
      size: [1.6, 2],
      position: [-1, 1.5, 0],
      segments: [16, 20],
      tearStrain: 0.35,
      pins: ["top"],
      attach: [{ point: "bottom", to: "puller" }],
    },
  },
  balloon: { ball: { radius: 0.5, position: [1.3, 2.2, 0], pressure: 1.2 } },
};

function Rip() {
  const hall = useBake("hall");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [2.2, 2.2, 5], target: [0, 1.2, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        <Mesh geometry="box" args={[1.7, 0.1, 0.1]} baked={() => hall.transform("puller", 0, frame())} material={{ color: "#64748b" }} />
        <CustomMesh3D
          positions={() => hall.points("banner", frame())}
          indices={hall.indices("banner.faces")}
          material={{ color: "#f87171", roughness: 0.8, doubleSided: true }}
        />
        <CustomMesh3D
          positions={() => hall.points("ball", frame())}
          indices={hall.indices("ball.faces")}
          material={{ color: "#38bdf8", roughness: 0.3 }}
        />
      </Scene3D>
    </AbsoluteFill>
  );
}

function Soft() {
  const room = useBake("room");
  const cord = room.useTrack("cord");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [0, 2.4, 7], target: [0, 1.3, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        <Mesh geometry="box" args={[2.5, 0.06, 0.06]} baked={() => room.transform("rod", 0, frame())} material={{ color: "#64748b" }} />
        <CustomMesh3D
          positions={() => room.points("curtain", frame())}
          indices={room.indices("curtain.faces")}
          material={{ color: "#f87171", roughness: 0.8, doubleSided: true }}
        />
        <Mesh geometry="sphere" instances={room.instances("throw", frame())} material={{ color: "#cbd5e1", metalness: 1, roughness: 0.2 }} />
        <Mesh geometry="sphere" instances={room.instances("weight", frame())} material={{ color: "#38bdf8" }} />
        {() => {
          const path = cord(frame()).map((row) => row as Vec3);
          return path.length > 1 ? <Tube3D path={path} radius={0.025} material={{ color: "#f1f5f9" }} /> : null;
        }}
        <CustomMesh3D
          positions={() => room.points("cube", frame())}
          indices={room.indices("cube.faces")}
          material={{ color: "#4ade80", roughness: 0.25 }}
        />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => (
  <>
    <Composition id="physics" width={1280} height={720} fps={30} durationInFrames={150} component={Toys} bakes={{ toys: physics(scene) }} />
    <Composition id="physics-flat" width={1280} height={720} fps={30} durationInFrames={90} component={Pit} bakes={{ pit: physics(pit) }} />
    <Composition id="physics-soft" width={1280} height={720} fps={30} durationInFrames={120} component={Soft} bakes={{ room: physics(soft) }} />
    <Composition id="physics-tear" width={1280} height={720} fps={30} durationInFrames={90} component={Rip} bakes={{ hall: physics(rip) }} />
    <Composition id="physics-wind" width={1280} height={720} fps={30} durationInFrames={120} component={Breeze} bakes={{ air: physics(breeze) }} />
  </>
));
