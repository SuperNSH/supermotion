import { mount } from "nsh";
import { Composition, Mesh, Scene3D, useCurrentFrame, useScatter } from "supermotion";

const flat = { unlit: true, color: "#ff0000", doubleSided: true };

function Field() {
  const frame = useCurrentFrame();
  const floor = useScatter({ fn: (u, v) => [u * 2 - 1, v * 2 - 1, 0], steps: 4 }, { count: 60, seed: 4, distance: 0.2 });
  const ball = useScatter({ geometry: "sphere", args: [0.5] }, { count: 40, scale: [0.5, 1] });
  const card = useScatter({ src: "morph.gltf" }, { count: 30, upright: true, density: { scale: 0.5, seed: 2 } });
  return (
    <Scene3D width={96} height={96} background="#000000" camera={{ position: [0, 0, 5], target: [0, 0, 0], orthoHeight: 2.4 }}>
      <Mesh geometry="box" args={[0.1, 0.1, 0.1]} instances={floor().instances} rotation={() => [0, 0, frame() * 30]} material={flat} />
      <Mesh geometry="box" args={[0.05, 0.05, 0.05]} instances={card().instances} material={{ ...flat, color: "#0000ff" }} />
      <Mesh geometry="box" args={[0.04, 0.04, 0.04]} instances={ball().instances} material={{ ...flat, color: "#00ff00" }} />
    </Scene3D>
  );
}

mount(() => <Composition id="scatter" width={96} height={96} fps={30} durationInFrames={3} component={Field} />);
