import { mount } from "nsh";
import { AbsoluteFill, Composition, Lottie } from "supermotion";
import sample from "./layer_style.json";

function Scene(props: { style: Record<string, unknown> }) {
  const [card] = sample.layers;
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Lottie data={{ ...sample, layers: [{ ...card, sy: [props.style] }] }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="layer_style" width={640} height={360} fps={30} durationInFrames={30} component={Scene} defaultProps={{ style: { ty: 1, nm: "Drop Shadow" } }} />);
