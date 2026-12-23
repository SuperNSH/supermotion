import { mount } from "nsh";
import { Composition, Light, Scene3D, Sdf3D, sdf, useCurrentFrame } from "supermotion";

const STAR_SVG =
  "M 0 -100 C 24 -52 52 -24 100 0 C 52 24 24 52 0 100 C -24 52 -52 24 -100 0 C -52 -24 -24 -52 0 -100 Z";

const SHAPE_A = sdf.extrudeSvg(STAR_SVG, {
  depth: 0.2,
  bevel: 0.08,
  dome: 0.16,
  scale: 0.9,
  color: sdf.zones("#1670ff", [
    { position: [0, 0.9, 0], radius: 0.65, color: "#ff2040", sharpness: 1.8 },
    { position: [-0.9, 0, 0], radius: 0.65, color: "#ffd400", sharpness: 1.8 },
  ]),
});

const SHAPE_B = sdf.union(
  [
    sdf.transform(sdf.sphere(0.62, "#ff2222"), { translate: [-0.42, 0, 0] }),
    sdf.transform(sdf.sphere(0.62, "#1870ff"), { translate: [0.42, 0, 0] }),
  ],
  { smooth: 0.14, colorBlend: 0.005 },
);

function SdfDemo() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={120}
      height={120}
      background="#000000"
      environment="studio"
      envIntensity={0.3}
      toneMapping="neutral"
      antialias={1}
      camera={{ position: [0, 0, 4.6], target: [0, 0, 0], fov: 38 }}
    >
      <Light type="ambient" intensity={0.12} />
      <Light type="directional" position={[2, 3, 4]} intensity={1.6} />
      <Sdf3D
        node={() => (frame() === 0 ? SHAPE_A : sdf.morph(SHAPE_A, SHAPE_B, frame() / 2, { bulge: 0.6, colorBlend: 0.1 }))}
        resolution={36}
        rotation={() => [0, frame() * 15, 0]}
        material={{ color: "#ffffff", roughness: 0.12, clearcoat: 1, clearcoatRoughness: 0.04, emissiveFromColor: 0.55 }}
      />
    </Scene3D>
  );
}

mount(() => <Composition id="sdf" width={120} height={120} fps={30} durationInFrames={3} component={SdfDemo} />);
