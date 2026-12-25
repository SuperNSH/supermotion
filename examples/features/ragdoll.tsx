import {
  AbsoluteFill,
  Composition,
  Light,
  Mesh,
  physics,
  Scene3D,
  useBake,
  useCurrentFrame,
  type PhysicsBodies,
  type PhysicsJoint,
  type PhysicsOptions,
  type Vec3,
} from "supermotion";
import { mount } from "nsh";

const HIP: Vec3 = [0.6, 3.2, 0];

function part(size: Vec3, x: number, y: number, z = 0): PhysicsBodies {
  return { shape: "box", size, positions: [HIP[0] + x, HIP[1] + y, z] };
}

function hinge(a: string, b: string, anchorA: Vec3, anchorB: Vec3, limits: [number, number]): PhysicsJoint {
  return { type: "hinge", a, b, anchorA, anchorB, limits, multibody: true };
}

const doll: Record<string, PhysicsBodies> = {
  torso: { shape: "box", size: [0.3, 0.8, 0.4], positions: [HIP[0], HIP[1] + 0.4, 0], velocity: [1.6, 0, 0], spin: [0, 0, -60] },
  head: { shape: "sphere", radius: 0.2, positions: [HIP[0], HIP[1] + 1.03, 0] },
  armNear: part([0.14, 0.6, 0.14], 0, 0.4, 0.29),
  armFar: part([0.14, 0.6, 0.14], 0, 0.4, -0.29),
  thighNear: part([0.18, 0.55, 0.18], 0, -0.28, 0.12),
  thighFar: part([0.18, 0.55, 0.18], 0, -0.28, -0.12),
  shinNear: part([0.14, 0.55, 0.14], 0, -0.85, 0.12),
  shinFar: part([0.14, 0.55, 0.14], 0, -0.85, -0.12),
};

const limbs: PhysicsJoint[] = [
  hinge("torso", "head", [0, 0.43, 0], [0, -0.2, 0], [-35, 35]),
  ...([["Near", 1], ["Far", -1]] as const).flatMap(([side, sign]) => [
    hinge("torso", `arm${side}`, [0, 0.3, sign * 0.29], [0, 0.3, 0], [-60, 160]),
    hinge("torso", `thigh${side}`, [0, -0.41, sign * 0.12], [0, 0.27, 0], [-30, 100]),
    hinge(`thigh${side}`, `shin${side}`, [0, -0.29, 0], [0, 0.28, 0], [-120, 0]),
  ]),
];

const SHOULDER: Vec3 = [-3, 1.6, 0];
const TIP: Vec3 = [0.55, 0, 0];

const scene: PhysicsOptions = {
  ground: true,
  bodies: {
    ...doll,
    step: { shape: "box", size: [0.7, 0.3, 1.6], type: "fixed", positions: [[1.5, 1.05, 0], [2.2, 0.75, 0], [2.9, 0.45, 0], [3.6, 0.15, 0]] },
    landing: { shape: "box", size: [1.4, 1.2, 1.6], type: "fixed", positions: [0.45, 0.6, 0] },
    base: { shape: "sphere", radius: 0.18, type: "fixed", positions: SHOULDER },
    upper: { shape: "box", size: [1.1, 0.2, 0.2], positions: [SHOULDER[0] + 0.6, SHOULDER[1], 0] },
    fore: {
      shape: "box",
      size: [1.1, 0.16, 0.16],
      positions: [SHOULDER[0] + 1.8, SHOULDER[1], 0],
      density: 4,
      goal: {
        anchor: TIP,
        path: [
          { frame: 0, position: [-0.65, 1.6, 0] },
          { frame: 45, position: [-2.4, 3, 0] },
          { frame: 75, position: [-2.4, 3, 0] },
          { frame: 105, position: [-1.4, 0.45, 0] },
          { frame: 135, position: [-3.6, 0.45, 0.8] },
        ],
      },
    },
    crate: { shape: "box", size: [0.3, 0.3, 0.3], positions: [[-2.2, 0.15, 0.2], [-2.2, 0.45, 0.2], [-2.6, 0.15, 0.5]] },
  },
  joints: [
    ...limbs,
    { type: "ball", a: "base", b: "upper", anchorB: [-0.6, 0, 0], multibody: true },
    { type: "ball", a: "upper", b: "fore", anchorA: [0.6, 0, 0], anchorB: [-0.6, 0, 0], multibody: true },
  ],
};

const colours: Record<string, string> = { step: "#475569", landing: "#475569", crate: "#fbbf24", upper: "#f97316", fore: "#fb923c", base: "#94a3b8" };

function Toys() {
  const toys = useBake("toys");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [0, 3, 8], target: [0, 1.6, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        {Object.keys(scene.bodies ?? {}).map((name) => (
          <Mesh
            geometry={name === "head" || name === "base" ? "sphere" : "box"}
            instances={toys.instances(name, frame())}
            material={{ color: colours[name] ?? "#e2e8f0" }}
          />
        ))}
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="ragdoll" width={1280} height={720} fps={30} durationInFrames={150} component={Toys} bakes={{ toys: physics(scene) }} />
));
