import {
  AbsoluteFill,
  Composition,
  Light,
  Mesh,
  physics,
  Scene3D,
  useBake,
  useCurrentFrame,
  type PhysicsOptions,
  type Vec3,
} from "supermotion";
import { mount } from "nsh";

const RADIUS = 0.3;
const bumps: Vec3[] = [0, 1.4, 2.6, 4].map((x) => [x, -0.08, 0]);

const scene: PhysicsOptions = {
  ground: true,
  bodies: {
    car: { shape: "box", size: [2, 0.4, 1.1], positions: [-3, 0.8, 0], density: 100 },
    bump: { shape: "cylinder", radius: 0.2, height: 3, rotations: [90, 0, 0], type: "fixed", positions: bumps },
    crate: { shape: "box", size: [0.4, 0.4, 0.4], positions: [[6, 0.2, 0], [6, 0.6, 0], [6, 1, 0]], density: 10 },
  },
  vehicle: {
    chassis: "car",
    wheels: [-0.75, 0.75].flatMap((x) => [-0.65, 0.65].map((z) => ({ position: [x, -0.1, z] as Vec3, radius: RADIUS }))),
    throttle: [{ frame: 0, value: 0 }, { frame: 15, value: 0 }, { frame: 30, value: 5 }],
  },
};

function Drive() {
  const drive = useBake("drive");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [2, 4, 11], target: [2, 0.4, 0], fov: 45 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[80, 80]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        <Mesh geometry="box" instances={drive.instances("car", frame())} material={{ color: "#f97316" }} />
        <Mesh geometry="cylinder" args={[RADIUS, 0.2]} instances={drive.instances("car.wheels", frame())} material={{ color: "#94a3b8" }} />
        <Mesh geometry="cylinder" args={[0.2, 3]} instances={drive.instances("bump", frame())} material={{ color: "#475569" }} />
        <Mesh geometry="box" instances={drive.instances("crate", frame())} material={{ color: "#fbbf24" }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="vehicle" width={1280} height={720} fps={30} durationInFrames={120} component={Drive} bakes={{ drive: physics(scene) }} />
));
