import { mount, View } from "nsh";
import { AbsoluteFill, Composition, TextBox } from "supermotion";

const TEXT = "A much longer first line\nhi\nAnd another long line here";

function Scene(props: { align: "left" | "center" }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: 40, top: 40 }}>
        <TextBox
          text={TEXT}
          fontSize={40}
          lineHeight={60}
          textAlign={props.align}
          padding={10}
          radius={16}
          color="#ffffff"
          background="#ff0000"
        />
      </View>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="textbox"
    width={640}
    height={360}
    fps={30}
    durationInFrames={4}
    component={Scene}
    defaultProps={{ align: "left" }}
  />
));
