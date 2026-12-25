import { mount } from "nsh";
import { AbsoluteFill, Composition, LayeredText, Path, oklabStops } from "supermotion";

const RED_TO_GREEN = ["#ff0000", "#00ff00"];

function Scene() {
  return (
    <AbsoluteFill>
      <LayeredText
        fontSize={120}
        fontWeight={700}
        color="#0000ff"
        strokes={[{ width: 6, color: "#00ff00" }, { width: 12, color: "#ff0000" }]}
        shadows={[{ x: 120, color: "#ffff00" }]}
        style={{ position: "absolute", left: 30, top: 20 }}
      >
        H
      </LayeredText>
      <Path d="M 0 180 L 320 180" stroke={{ gradient: oklabStops(RED_TO_GREEN) }} strokeWidth={20} cap="butt" />
      <Path d="M 0 220 L 320 220" stroke={{ gradient: RED_TO_GREEN }} strokeWidth={20} cap="butt" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="layered" width={320} height={240} fps={30} durationInFrames={1} background="transparent" component={Scene} />);
