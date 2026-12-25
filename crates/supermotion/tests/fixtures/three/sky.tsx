import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, sunDirection, useCurrentFrame } from "supermotion";

const [x, y, z] = sunDirection(30, 90);
if (Math.abs(x - Math.sqrt(3) / 2) > 1e-9 || Math.abs(y - 0.5) > 1e-9 || Math.abs(z) > 1e-9) {
  throw new Error(`sunDirection(30, 90) is ${[x, y, z]}`);
}

function Sunset() {
  const frame = useCurrentFrame();
  const elevation = () => 40 - frame() * 18;
  return (
    <Scene3D
      width={96}
      height={64}
      camera={{ position: [0, 0.6, 4], target: [0, 0.3, 0], fov: 50 }}
      environment={{ sky: { sunElevation: elevation(), sunAzimuth: 200 } }}
      background="environment"
      antialias={1}
    >
      <Light type="directional" position={sunDirection(elevation(), 200)} target={[0, 0, 0]} intensity={1.5} />
      <Mesh geometry="sphere" args={[0.8]} material={{ metalness: 1, roughness: 0.1 }} />
    </Scene3D>
  );
}

function Strips() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={96}
      height={64}
      camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }}
      environment={{
        base: "none",
        panels: [{ direction: [frame() - 1, 0, 1], width: 20, height: 90, color: "#00ff00", intensity: 2 }],
      }}
      background="environment"
      toneMapping="linear"
      antialias={1}
    >
      <Mesh geometry="sphere" args={[0.8]} material={{ metalness: 1, roughness: 0.1 }} />
    </Scene3D>
  );
}

function Both() {
  return (
    <Scene3D
      width={96}
      height={64}
      camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }}
      environment={{ src: "nope.png", sky: { sunElevation: 5, sunAzimuth: 0 } }}
    >
      <Mesh geometry="sphere" />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="sunset" width={96} height={64} fps={30} durationInFrames={3} component={Sunset} />
    <Composition id="strips" width={96} height={64} fps={30} durationInFrames={3} component={Strips} />
    <Composition id="both" width={96} height={64} fps={30} durationInFrames={1} component={Both} />
  </>
));
