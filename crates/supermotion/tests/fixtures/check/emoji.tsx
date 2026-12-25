import { mount, Text } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <Text style={{ position: "absolute", left: 24, top: 24, color: "#f8fafc", fontSize: 24 }}>{"Hi \u{1F600}"}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={2} component={Scene} />);
