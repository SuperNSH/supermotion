import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, rangeSelector, TextAnimator, wigglySelector, type TextChange, type TextSelector } from "supermotion";

type Props = { mode: string; text: string; change: TextChange };

const all: TextSelector = () => 1;

function selectors(mode: string): TextSelector[] {
  if (mode === "rest") return [() => 0];
  if (mode === "ramp") return [rangeSelector({ start: 0, end: () => 50, shape: "ramp-down" })];
  if (mode === "both") return [rangeSelector({ start: 0, end: 50, shape: "ramp-down" }), () => 0];
  if (mode === "wiggly") return [wigglySelector({ frequency: 0.2, seed: 3 })];
  if (mode === "bad-shape") return [rangeSelector({ shape: "saw" as "smooth" })];
  if (mode === "bad-weight") return [() => 2];
  return [all];
}

function Scene(props: Props) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", padding: 40 }}>
      {props.mode === "plain" ? (
        <Text style={{ color: "#ffffff", fontSize: 80 }}>{props.text}</Text>
      ) : (
        <TextAnimator fontSize={80} color="#ffffff" selectors={selectors(props.mode)} change={props.change}>
          {props.text}
        </TextAnimator>
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="animator"
    width={480}
    height={240}
    fps={30}
    durationInFrames={60}
    component={Scene}
    defaultProps={{ mode: "plain", text: "HHHH", change: {} }}
  />
));
