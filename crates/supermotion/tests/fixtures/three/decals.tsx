import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, svgTexture, useCurrentFrame } from "supermotion";

const badge = svgTexture('<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#e11d48"/></svg>', 64, 64);
const ridges = svgTexture('<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#000"/><rect x="16" width="16" height="64" fill="#fff"/><rect x="48" width="16" height="64" fill="#fff"/></svg>', 64, 64);

function Badge() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={64} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="studio">
      <Light type="directional" position={[3, 1, 2]} intensity={1.5} />
      <Mesh
        geometry="sphere"
        args={[1]}
        rotation={() => [0, frame() * 8, 0]}
        material={{ color: "#cbd5e1", roughness: 0.6, bumpMap: ridges, bumpScale: 3 }}
        decals={[{ map: badge, position: [0, 0, 1], rotation: [0, 0, 20], size: [0.8, 0.6, 1] }]}
      />
    </Scene3D>
  );
}

mount(() => <Composition id="badge" width={96} height={64} fps={30} durationInFrames={4} component={Badge} />);
