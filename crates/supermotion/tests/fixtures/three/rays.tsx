import { mount } from "nsh";
import { Composition, Mesh, Scene3D, useCurrentFrame } from "supermotion";

function Beams() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={96}
      height={64}
      camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 45 }}
      environment="studio"
      background="#1e293b"
      godRays={() => ({ position: [frame() - 3, 1, -20], intensity: 6 })}
      dof={{ focusDistance: 2, aperture: 1, maxBlur: 0.08, blades: 6, bladeRotation: 0.3, squeeze: 1.5 }}
    >
      <Mesh geometry="box" args={[1, 2, 0.4]} material={{ color: "#f59e0b" }} />
    </Scene3D>
  );
}

mount(() => <Composition id="beams" width={96} height={64} fps={30} durationInFrames={6} component={Beams} />);
