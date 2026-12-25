import { mount, View } from "nsh";
import { AbsoluteFill, Composition, GradientText, LayeredText, OutlineText } from "supermotion";

const FONT = { fontSize: 32, fontWeight: 700 };

function Scene(props: { which: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <View style={{ position: "absolute", left: 200, top: 40 }}>
        {props.which === "layered" ? (
          <LayeredText {...FONT} strokes={[{ width: 3, color: "#ffffff" }]} color="#38bdf8">
            Clipped title
          </LayeredText>
        ) : null}
        {props.which === "outline" ? (
          <OutlineText {...FONT} strokeWidth={3} strokeColor="#ffffff" color="#38bdf8">
            Clipped title
          </OutlineText>
        ) : null}
        {props.which === "gradient" ? (
          <GradientText {...FONT} colors={["#ffffff", "#38bdf8"]}>
            Clipped title
          </GradientText>
        ) : null}
      </View>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="main"
    width={320}
    height={180}
    fps={30}
    durationInFrames={30}
    defaultProps={{ which: "layered" }}
    component={Scene}
  />
));
