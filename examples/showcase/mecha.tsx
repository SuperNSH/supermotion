import { mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
  ContactShadows3D,
  Easing,
  Light,
  MechaRig,
  Mesh,
  Ring3D,
  Scene3D,
  interpolate,
  mechaTitaniumMaterial,
  useCurrentFrame,
  useVideoConfig,
  type Camera3D,
  type Dof3D,
  type Material3D,
  type MechaPoseMap,
} from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

const FLOOR_MAT: Material3D = {
  color: "#d4e0f0",
  metalness: 0.42,
  roughness: 0.62,
  clearcoat: 0.36,
  clearcoatRoughness: 0.16,
  projection: "triplanar",
  projectionScale: 0.38,
  map: { procedural: "concrete", seed: 7, size: 512, colors: ["#060b14", "#121b2d"], wrap: "repeat" },
  roughnessMap: { procedural: "concrete", seed: 19, size: 512, colors: ["#323232", "#949494"], wrap: "repeat" },
};

const RING_TRIM_MAT = mechaTitaniumMaterial({
  color: "#152033",
  accent: "#38bdf8",
  panelScale: 0.5,
  roughness: 0.26,
  metalness: 0.9,
});

const RING_INNER_MAT: Material3D = {
  color: "#10283d",
  emissive: "#38bdf8",
  emissiveIntensity: 1.45,
  metalness: 0.85,
  roughness: 0.2,
};

const RING_OUTER_MAT: Material3D = {
  color: "#0e2236",
  emissive: "#38bdf8",
  emissiveIntensity: 1.15,
  metalness: 0.85,
  roughness: 0.22,
};

function MechaShowcase() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const progress = () => frame() / (DURATION - 1);
  const smooth = () => Easing.inOut(Easing.cubic)(progress());
  const azimuth = () => interpolate(smooth(), [0, 1], [-0.82, 0.88]);
  const camera = (): Camera3D => {
    const az = azimuth();
    const radius = interpolate(smooth(), [0, 0.5, 1], [7.6, 7.15, 7.45]);
    const height = interpolate(smooth(), [0, 1], [0.82, 1.24]);
    return {
      position: [Math.sin(az) * radius, height, Math.cos(az) * radius],
      target: [0, 0.58, 0],
      fov: 34,
    };
  };
  const dof = (): Dof3D => {
    const cam = camera();
    const dx = cam.position[0] - cam.target[0];
    const dy = cam.position[1] - cam.target[1];
    const dz = cam.position[2] - cam.target[2];
    return {
      focusDistance: Math.hypot(dx, dy, dz),
      aperture: 0.45,
      maxBlur: 0.006,
      blades: 6,
    };
  };
  const spool = () =>
    Easing.inOut(Easing.cubic)(
      interpolate(frame(), [10, 54], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }),
    );
  const pose = (): MechaPoseMap => {
    const t = frame() / fps;
    const ready = Easing.inOut(Easing.quad)(Math.min(1, frame() / 42));
    const thrust = spool();
    const breath = Math.sin(t * 2.4);
    const torsoYaw = -7 * ready;
    const trackYaw = ((azimuth() * 180) / Math.PI) * 0.46 - torsoYaw * 0.65;
    return {
      root: { position: [0, breath * 0.025, 0] },
      torso: { rotation: [breath * 1.6 - 4.5 * ready - 1.5 * thrust, torsoYaw, 0] },
      head: { rotation: [-4 - 2 * ready + Math.sin(t * 1.8) * 2.2, trackYaw, 0] },
      rightShoulder: { rotation: [-14 * ready, 0, -12 - 14 * ready] },
      rightUpperArm: { rotation: [-20 * ready, 12 * ready, -8] },
      rightForearm: { rotation: [-44 * ready, 0, 14 * ready] },
      leftShoulder: { rotation: [8 * ready, 0, 12 + 8 * ready] },
      leftUpperArm: { rotation: [-12 * ready, -8 * ready, 8] },
      leftForearm: { rotation: [-28 * ready, 0, -10] },
      leftThigh: { rotation: [-6 * ready, 6, -5] },
      leftShin: { rotation: [10 * ready, 0, 0] },
      rightThigh: { rotation: [8 * ready, -7, 5] },
      rightShin: { rotation: [7 * ready, 0, 0] },
      leftThruster: { rotation: [10 + 14 * thrust, -10 - 6 * thrust, -6 - 8 * thrust] },
      rightThruster: { rotation: [10 + 14 * thrust, 10 + 6 * thrust, 6 + 8 * thrust] },
    };
  };
  const thrusterPower = () => {
    const t = frame() / fps;
    const base = interpolate(frame(), [0, 18, 44, 72, 89], [1.6, 2.5, 4.3, 3.7, 4.0]);
    return base + Math.sin(t * 9.5) * 0.22 * spool();
  };
  const time = () => frame() / fps;
  return (
    <AbsoluteFill style={{ backgroundColor: "#060a14" }}>
      <Scene3D
        width={WIDTH}
        height={HEIGHT}
        camera={camera}
        background="#060a14"
        environment={{
          base: "night",
          panels: [
            { direction: [-2.5, 3, 2.5], width: 4.5, height: 6, color: "#bae6fd", intensity: 3.6 },
            { direction: [3.2, 2.4, -2.5], width: 5, height: 4.5, color: "#fb923c", intensity: 3.2 },
            { direction: [0, 5, -3], width: 6, height: 3, color: "#60a5fa", intensity: 2.6 },
          ],
        }}
        envIntensity={1.05}
        shadows
        antialias={4}
        toneMapping="aces"
        exposure={1.12}
        fog={{ type: "exp2", density: 0.014, color: "#060a14" }}
        bloom={{ threshold: 1.0, intensity: 0.6, radius: 0.028 }}
        ssao={{ radius: 0.42, intensity: 0.55, bias: 0.025 }}
        dof={dof}
        post={{
          aa: "smaa",
          vignette: 0.34,
        }}
      >
        <Light type="directional" color="#e0f2fe" intensity={3.1} position={[4.2, 6.8, 5.2]} castShadow shadowMapSize={2048} />
        <Light type="directional" color="#fb923c" intensity={3.2} position={[-5.2, 3.6, -4.4]} castShadow={false} />
        <Light type="directional" color="#60a5fa" intensity={2.5} position={[5.0, 4.0, -4.8]} castShadow={false} />
        <Light type="point" color="#38bdf8" intensity={4.2} position={[0, 0.35, 2.5]} distance={9.5} castShadow={false} />
        <Light type="hemisphere" color="#1e3a5f" groundColor="#0a1628" intensity={0.55} />
        <Mesh
          geometry="cylinder"
          args={[18, 0.14]}
          position={[0, -1.26, 0]}
          castShadow={false}
          receiveShadow
          material={FLOOR_MAT}
        />
        <ContactShadows3D position={[0, -1.186, 0]} size={4.6} height={2.4} blur={0.65} opacity={0.55} color="#02050b" />
        <Ring3D
          innerRadius={1.71}
          outerRadius={1.88}
          segments={96}
          position={[0, -1.185, 0]}
          rotation={[-90, 0, 0]}
          castShadow={false}
          receiveShadow
          material={RING_TRIM_MAT}
        />
        <Ring3D
          innerRadius={1.765}
          outerRadius={1.825}
          segments={96}
          position={[0, -1.181, 0]}
          rotation={[-90, 0, 0]}
          castShadow={false}
          receiveShadow={false}
          material={RING_INNER_MAT}
        />
        <Ring3D
          innerRadius={2.61}
          outerRadius={2.75}
          segments={96}
          position={[0, -1.185, 0]}
          rotation={[-90, 0, 0]}
          castShadow={false}
          receiveShadow
          material={RING_TRIM_MAT}
        />
        <Ring3D
          innerRadius={2.655}
          outerRadius={2.705}
          segments={96}
          position={[0, -1.181, 0]}
          rotation={[-90, 0, 0]}
          castShadow={false}
          receiveShadow={false}
          material={RING_OUTER_MAT}
        />
        <MechaRig
          position={[0, 0, 0]}
          pose={pose}
          time={time}
          thrusterIntensity={thrusterPower}
          visorIntensity={3.4}
          panelScale={0.95}
          palette={{
            primary: "#dde6f2",
            secondary: "#192338",
            frame: "#2c374b",
            accent: "#eab949",
            visor: "#22d3ee",
            thruster: "#38bdf8",
          }}
        />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="mecha" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} component={MechaShowcase} />
));
