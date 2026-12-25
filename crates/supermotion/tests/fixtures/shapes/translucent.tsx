import { mount } from "nsh";
import { AbsoluteFill, Composition, LayeredText } from "supermotion";

const SHADOWS = [{ x: 120, color: "#ffff00" }, { x: 200, color: "#00ffff" }];

function Scene(props: { shadowed: boolean; stroked: boolean }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <LayeredText
        fontSize={120}
        fontWeight={700}
        color="rgba(255,255,255,0.3)"
        strokes={props.stroked ? [{ width: 6, color: "rgba(0,0,255,0.3)" }] : []}
        shadows={props.shadowed ? SHADOWS : []}
        style={{ position: "absolute", left: 30, top: 20 }}
      >
        H
      </LayeredText>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="translucent" width={360} height={180} fps={30} durationInFrames={1} component={Scene} defaultProps={{ shadowed: true, stroked: false }} />);
