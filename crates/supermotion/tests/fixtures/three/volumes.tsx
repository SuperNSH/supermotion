import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, Volume3D, useCurrentFrame } from "supermotion";

function Fire() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={64} camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 45 }} environment="studio">
      <Light type="directional" position={[3, 5, 2]} intensity={2} />
      <Volume3D kind="smoke" size={[2, 3, 2]} position={[-1.2, 0, 0]} seed={4} time={() => frame() / 10} />
      <Volume3D kind="fire" size={2} position={[1.2, 0, 0]} density={1.5} steps={32} time={() => frame() / 10} />
    </Scene3D>
  );
}

function Around({ width = 128 }: { width?: number }) {
  return (
    <Scene3D width={width} height={64} camera={{ position: [0, 0, 0], target: [0, 0, -1], projection: "equirect" }} environment="none">
      <Mesh geometry="sphere" args={[1.2]} position={[4, 0, 0]} material={{ color: "#ff0000", unlit: true }} />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="fire" width={96} height={64} fps={30} durationInFrames={6} component={Fire} />
    <Composition id="around" width={128} height={64} fps={30} durationInFrames={1} component={Around} />
    <Composition id="lopsided" width={129} height={64} fps={30} durationInFrames={1} component={Around} defaultProps={{ width: 129 }} />
  </>
));
