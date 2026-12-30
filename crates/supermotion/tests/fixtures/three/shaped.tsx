import { mount, type JSX } from "nsh";
import { ball, Composition, dent, Group3D, Light, Mesh, physics, planes, Scene3D } from "supermotion";

const SIZE = { width: 96, height: 72 };

function Stage(props: { children?: JSX.Element }) {
  return (
    <Scene3D {...SIZE} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} background="#000000" environment="none" toneMapping="linear" antialias={1}>
      {props.children}
    </Scene3D>
  );
}

function Cut() {
  return (
    <Stage>
      <Light type="ambient" intensity={1} />
      <Mesh
        geometry="box"
        material={{ color: "#ff0000", unlit: true }}
        cut={{ away: [planes([[0, 0, 1, 0]]), ball([0, 0, 0], 0.1)], inside: { color: "#00ff00", unlit: true } }}
      />
    </Stage>
  );
}

function Bent() {
  return (
    <Stage>
      <Group3D position={[-0.5, 0, 0]} deform={dent({ at: [0, 0, 0], radius: 20, push: [1.5, 0, 0] })}>
        <Light type="ambient" intensity={1} />
        <Mesh geometry="box" args={[0.6, 0.6, 0.6]} material={{ color: "#ff0000", unlit: true }} />
      </Group3D>
    </Stage>
  );
}

function Caged() {
  return (
    <Stage>
      <Mesh geometry="box" material={{ color: "#ff0000", unlit: true }} deform={{ baked: "yard", of: "cage" }} />
    </Stage>
  );
}

const yard = () => ({ yard: physics({ jelly: { cage: { size: [1, 1, 1], position: [0, 0.5, 0] } } }) });

mount(() => (
  <>
    <Composition id="cut" {...SIZE} fps={30} durationInFrames={1} component={Cut} />
    <Composition id="bent" {...SIZE} fps={30} durationInFrames={1} component={Bent} />
    <Composition id="caged" {...SIZE} fps={30} durationInFrames={10} component={Caged} bakes={yard} />
  </>
));
