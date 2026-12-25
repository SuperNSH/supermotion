import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, useCurrentFrame } from "supermotion";

function Softbox() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={96}
      height={64}
      camera={{ position: [0, 5, 0.01], target: [0, 0, 0], fov: 45 }}
      shadows
      antialias={1}
    >
      <Light type="rectArea" width={3} height={3} position={[0, 4, 0]} intensity={2} shadowSamples={frame() * 9} />
      <Mesh geometry="box" args={[6, 0.1, 6]} position={[0, -0.05, 0]} />
      <Mesh geometry="box" args={[1, 0.1, 1]} position={[0, 1, 0]} />
    </Scene3D>
  );
}

mount(() => <Composition id="softbox" width={96} height={64} fps={30} durationInFrames={3} component={Softbox} />);
