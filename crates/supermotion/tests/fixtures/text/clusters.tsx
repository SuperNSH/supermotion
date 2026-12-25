import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Scramble, type ScrambleProps } from "supermotion";

function Scene(props: { plain: string; text: string; charset: string; options: Partial<ScrambleProps> }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff", padding: 12 }}>
      {props.plain !== "" ? (
        <Text style={{ color: "#000000", fontSize: 48 }}>{props.plain}</Text>
      ) : (
        <Scramble fontSize={48} color="#000000" durationInFrames={10} charset={props.charset} {...props.options}>
          {props.text}
        </Scramble>
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="clusters"
    width={800}
    height={96}
    fps={30}
    durationInFrames={20}
    component={Scene}
    defaultProps={{ plain: "", text: "", charset: "x", options: {} }}
  />
));
