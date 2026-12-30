import { mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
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
  type MechaPoseMap,
} from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

const RING_MAT = mechaTitaniumMaterial({ color: "#38bdf8", accent: "#e0f2fe", panelScale: 0.4, roughness: 0.18, metalness: 0.92 });

function MechaShowcase() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const progress = () => frame() / (DURATION - 1);
  const smooth = () => Easing.inOut(Easing.cubic)(progress());
  const camera = (): Camera3D => {
    const az = interpolate(smooth(), [0, 1], [-0.95, 1.05]);
    const radius = interpolate(smooth(), [0, 0.5, 1], [6.75, 6.3, 6.65]);
    const height = interpolate(smooth(), [0, 1], [1.2, 1.82]);
    return {
      position: [Math.sin(az) * radius, height, Math.cos(az) * radius],
      target: [0, 0.44, 0],
      fov: 37,
    };
  };
  const pose = (): MechaPoseMap => {
    const t = frame() / fps;
    const ready = Easing.inOut(Easing.quad)(Math.min(1, frame() / 42));
    const breath = Math.sin(t * 2.4);
    return {
      root: { position: [0, breath * 0.03, 0] },
      torso: { rotation: [breath * 1.8 - 5 * ready, -8 * ready, 0] },
      head: { rotation: [-4 + Math.sin(t * 1.8) * 3, interpolate(smooth(), [0, 1], [-18, 20]), 0] },
      rightShoulder: { rotation: [-16 * ready, 0, -14 - 14 * ready] },
      rightUpperArm: { rotation: [-22 * ready, 12 * ready, -8] },
      rightForearm: { rotation: [-46 * ready, 0, 14 * ready] },
      leftShoulder: { rotation: [10 * ready, 0, 12 + 8 * ready] },
      leftUpperArm: { rotation: [-12 * ready, -8 * ready, 8] },
      leftForearm: { rotation: [-30 * ready, 0, -10] },
      leftThigh: { rotation: [-8 * ready, 6, -6] },
      leftShin: { rotation: [12 * ready, 0, 0] },
      rightThigh: { rotation: [10 * ready, -8, 6] },
      rightShin: { rotation: [8 * ready, 0, 0] },
      leftThruster: { rotation: [12 + 8 * ready, -12, -8] },
      rightThruster: { rotation: [12 + 8 * ready, 12, 8] },
    };
  };
  const thrusterPower = () => interpolate(frame(), [0, 35, 70, 89], [2.2, 3.8, 3.2, 3.6]);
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
        exposure={1.08}
        fog={{ type: "exp2", density: 0.02, color: "#060a14" }}
        bloom={{ threshold: 0.96, intensity: 0.44, radius: 0.026 }}
        post={{
          aa: "smaa",
          vignette: 0.34,
        }}
      >
        <Light type="directional" color="#e0f2fe" intensity={2.5} position={[4, 7, 5]} castShadow shadowMapSize={2048} />
        <Light type="directional" color="#fb923c" intensity={2.1} position={[-5, 3.5, -4]} castShadow={false} />
        <Light type="point" color="#38bdf8" intensity={5.2} position={[0, 0.35, 2.4]} distance={9} castShadow={false} />
        <Mesh geometry="cylinder" args={[6.2, 0.14]} position={[0, -1.26, 0]} material={{ color: "#0c1322", metalness: 0.65, roughness: 0.36 }} />
        <Ring3D innerRadius={1.75} outerRadius={1.84} segments={64} position={[0, -1.18, 0]} rotation={[-90, 0, 0]} material={RING_MAT} />
        <Ring3D innerRadius={2.65} outerRadius={2.71} segments={64} position={[0, -1.18, 0]} rotation={[-90, 0, 0]} material={RING_MAT} />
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
