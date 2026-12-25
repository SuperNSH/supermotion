import { mount, View } from "nsh";
import { AbsoluteFill, Composition, TextBox } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#1d4ed8", justifyContent: "center", alignItems: "center" }}>
      <View>
        <TextBox text={"A much longer first line\nhi\nAnd another long line here"} fontSize={40} textAlign="center" />
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="text-box" width={640} height={360} fps={30} durationInFrames={4} component={Scene} />);
