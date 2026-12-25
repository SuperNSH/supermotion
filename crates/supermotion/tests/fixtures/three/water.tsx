import { mount } from "nsh";
import { Composition, Light, Scene3D, Water3D, useCurrentFrame } from "supermotion";

function Sea() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={64} camera={{ position: [0, 2.5, 7], target: [0, 0, 0], fov: 45 }} environment="studio">
      <Light type="directional" position={[3, 5, 2]} intensity={1.5} />
      <Water3D size={[12, 12]} segments={64} height={0.35} foam={0.5} seed={3} time={() => frame() / 10} material={{ color: "#0e7490", roughness: 0.15 }} />
    </Scene3D>
  );
}

mount(() => <Composition id="sea" width={96} height={64} fps={30} durationInFrames={6} component={Sea} />);
