import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, Sdf3D, sdf, svgTexture, useCurrentFrame } from "supermotion";

const bars = svgTexture(
  '<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#ff0000"/><rect x="4" width="4" height="8" fill="#ffffff"/></svg>',
  8,
  8,
  { filter: "nearest" },
);

function Stripes() {
  return (
    <Scene3D width={96} height={64} camera={{ position: [4, 4, 4], target: [0, 0, 0], fov: 40 }} antialias={1} toneMapping="linear">
      <Sdf3D
        node={sdf.box([2, 2, 2])}
        material={{ unlit: true, map: bars, projection: "triplanar", projectionScale: 2 }}
      />
    </Scene3D>
  );
}

function Pool() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={64} camera={{ position: [0, 6, 0.01], target: [0, 0, 0], fov: 45 }} antialias={1}>
      <Light type="spot" position={[0, 4, 0]} angle={40} intensity={3} map="caustics" mapTime={frame() / 2} />
      <Mesh geometry="box" args={[8, 0.1, 8]} />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="stripes" width={96} height={64} fps={30} durationInFrames={1} component={Stripes} />
    <Composition id="pool" width={96} height={64} fps={30} durationInFrames={3} component={Pool} />
  </>
));
