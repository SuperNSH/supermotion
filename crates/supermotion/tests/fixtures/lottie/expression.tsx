import { mount } from "nsh";
import { AbsoluteFill, Composition, Lottie } from "supermotion";
import sample from "./expression.json";

function Scene(props: { expression: string }) {
  const layers = sample.layers.map((layer) =>
    layer.nm === "Ball" ? { ...layer, ks: { ...layer.ks, o: { a: 0, k: 100, x: props.expression } } } : layer,
  );
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Lottie data={{ ...sample, layers }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="expression" width={640} height={360} fps={30} durationInFrames={30} component={Scene} defaultProps={{ expression: "wiggle(3, 10)" }} />);
