import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, transitionSeries, transitionSeriesDuration, type TransitionItem } from "supermotion";

function Card(props: { title: string; detail: string; color: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: props.color }}>
      <View style={{ position: "absolute", left: 30, bottom: 28, gap: 4 }}>
        <Text style={{ color: "#ffffff", fontSize: 32, fontWeight: 700 }}>{props.title}</Text>
        <Text style={{ color: "#e2e8f0", fontSize: 9, fontWeight: 500 }}>{props.detail}</Text>
      </View>
    </AbsoluteFill>
  );
}

const ITEMS: TransitionItem[] = [
  { durationInFrames: 16, component: () => <Card title="plain" detail="a card that lies flat" color="#052e16" /> },
  { durationInFrames: 30, transition: { type: "flip", durationInFrames: 12, direction: "left" }, component: () => <Card title="flip" detail="perspective rotation about the centre" color="#172554" /> },
  { durationInFrames: 30, transition: { type: "cube", durationInFrames: 12, direction: "right" }, component: () => <Card title="cube" detail="depth-corrected cube faces" color="#3b0764" /> },
];

mount(() => (
  <Composition
    id="gpu-tilted-text"
    width={480}
    height={270}
    fps={30}
    durationInFrames={transitionSeriesDuration(ITEMS)}
    component={() => transitionSeries(ITEMS)}
  />
));
