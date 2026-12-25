import { mount } from "nsh";
import { AbsoluteFill, Composition, LayeredText } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <LayeredText
        style={{ position: "absolute", left: 200, top: 40 }}
        fontSize={32}
        fontWeight={700}
        strokes={[{ width: 3, color: "#ffffff" }]}
        color="#38bdf8"
      >
        Clipped title
      </LayeredText>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={30} component={Scene} />);
