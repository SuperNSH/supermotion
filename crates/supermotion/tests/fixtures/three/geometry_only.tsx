import { mount } from "nsh";
import { Composition, Mesh, Scene3D, type MeshProps } from "supermotion";

const MODEL_ONLY: Record<string, Partial<MeshProps>> = {
  reach: { reach: [{ end: "Hand", target: [0, 1, 0] }] },
  lookAt: { lookAt: [{ node: "Head", target: [0, 1, 0] }] },
  morphWeights: { morphWeights: { smile: 1 } },
  materialOverrides: { materialOverrides: { Body: { color: "#ff0000" } } },
  clip: { animation: "Walk", animationTime: 0.5 },
  off: { lights: false, reach: undefined },
};

function Scene(props: { which: string }) {
  return (
    <Scene3D width={64} height={48} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }}>
      <Mesh {...MODEL_ONLY[props.which]} geometry="box" />
    </Scene3D>
  );
}

mount(() => <Composition id="main" width={64} height={48} fps={30} durationInFrames={2} defaultProps={{ which: "off" }} component={Scene} />);
