import { mount } from "nsh";
import { AbsoluteFill, CodeTyping, Composition, Terminal } from "supermotion";

function Scene(props: { which: string; text: string }) {
  return (
    <AbsoluteFill>
      {props.which === "terminal" ? <Terminal lines={[{ command: props.text }]} cps={30} /> : null}
      {props.which === "typing" ? <CodeTyping source={props.text} lang="txt" cps={30} /> : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="clusters"
    width={640}
    height={120}
    fps={30}
    durationInFrames={120}
    component={Scene}
    defaultProps={{ which: "terminal", text: "" }}
  />
));
