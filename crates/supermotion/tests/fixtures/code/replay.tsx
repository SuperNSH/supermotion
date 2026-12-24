import { mount } from "nsh";
import { AbsoluteFill, Composition, TerminalReplay } from "supermotion";
import demo from "./replay.cast?url";
import early from "./replay-early.cast?url";
import late from "./replay-late.cast?url";

const RECORDINGS = { demo, early, late };

type Props = { which?: keyof typeof RECORDINGS; speed?: number };

function Scene(props: Props) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <TerminalReplay src={RECORDINGS[props.which ?? "demo"]} speed={props.speed} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="replay" width={640} height={300} fps={30} durationInFrames={60} component={Scene} />);
