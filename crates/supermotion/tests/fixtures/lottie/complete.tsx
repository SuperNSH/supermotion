import { mount } from "nsh";
import { AbsoluteFill, Composition, Lottie } from "supermotion";
import animation from "./complete.json";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1020" }}>
      <Lottie data={animation} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="complete" width={640} height={360} fps={30} durationInFrames={60} component={Scene} />);
