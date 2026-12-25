import { mount, View } from "nsh";
import { AbsoluteFill, Composition, transitionSeries, type Transition } from "supermotion";

const STRIPES = Array.from({ length: 16 }, (_, index) => index * 20);

function Striped(props: { color: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {STRIPES.map((left) => (
        <View key={left} style={{ position: "absolute", left, top: 0, width: 10, height: 180, backgroundColor: props.color }} />
      ))}
    </AbsoluteFill>
  );
}

const CASES: Record<string, Transition> = {
  whip: { type: "whip", durationInFrames: 20, direction: "left" },
  slide: { type: "slide", durationInFrames: 20, direction: "left" },
};

mount(() =>
  Object.entries(CASES).map(([id, transition]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={50} component={() => (
      <AbsoluteFill>
        {transitionSeries([
          { durationInFrames: 30, component: () => <Striped color="#ff0000" /> },
          { durationInFrames: 30, transition, component: () => <Striped color="#0000ff" /> },
        ])}
      </AbsoluteFill>
    )} />
  )),
);
