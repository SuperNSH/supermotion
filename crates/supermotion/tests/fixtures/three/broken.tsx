import { mount, type JSX } from "nsh";
import { Composition, fracture, Light, Mesh, physics, Pieces3D, Scene3D } from "supermotion";

const SIZE = { width: 96, height: 72 };
const block = fracture("block.obj", { pieces: 12, seed: 3 });

const crash = () => ({
  crash: physics({
    bodies: {
      ball: { shape: "sphere", radius: 0.5, density: 20, positions: [-4, 0, 0], velocity: [12, 0, 0] },
      ...block.bodies({ release: { hit: "ball" } }),
    },
  }),
});

function Stage(props: { children?: JSX.Element }) {
  return (
    <Scene3D {...SIZE} camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }} background="#000000" environment="none" toneMapping="linear" antialias={1}>
      <Light type="directional" position={[2, 4, 6]} intensity={2} />
      {props.children}
    </Scene3D>
  );
}

const Whole = () => (
  <Stage>
    <Mesh src="block.obj" material={{ color: "#ff0000" }} />
  </Stage>
);

const Broken = () => (
  <Stage>
    <Pieces3D of={block} baked="crash" material={{ color: "#ff0000" }} inside={{ color: "#00ff00", unlit: true }} />
  </Stage>
);

mount(() => (
  <>
    <Composition id="whole" {...SIZE} fps={30} durationInFrames={24} component={Whole} />
    <Composition id="broken" {...SIZE} fps={30} durationInFrames={24} component={Broken} bakes={crash} />
  </>
));
