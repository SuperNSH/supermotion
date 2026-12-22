import { mount } from "nsh";
import { AbsoluteFill, Composition, Lottie } from "supermotion";
import sample from "./blend.json";

function Scene(props: { mode: number }) {
  const [top, base] = sample.layers;
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Lottie data={{ ...sample, layers: [{ ...top, bm: props.mode }, base] }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="blend" width={640} height={360} fps={30} durationInFrames={30} component={Scene} defaultProps={{ mode: 0 }} />
));
