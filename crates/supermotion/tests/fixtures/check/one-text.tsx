import { mount, Text, View } from "nsh";
import {
  AbsoluteFill,
  CodeMorph,
  Composition,
  RollingText,
  TextAnimator,
  transitionSeries,
  useCurrentFrame,
  wigglySelector,
} from "supermotion";

type Props = { which: "wiggle" | "roll" | "morph" | "cut" | "twoWords" | "titleOverCut" };

const STEPS = ["const width = paint(frame);", "return encode(width, frame);"];

function Wiggle(props: { word: string }) {
  return (
    <TextAnimator fontSize={44} color="#ffffff" selectors={[wigglySelector({ frequency: 0.1 })]} change={{ y: 20, rotate: 20 }}>
      {props.word}
    </TextAnimator>
  );
}

function Card(props: { word: string; color: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: props.color, alignItems: "center", justifyContent: "center" }}>
      <Text style={{ color: "#ffffff", fontSize: 44 }}>{props.word}</Text>
    </AbsoluteFill>
  );
}

function Cut() {
  return (
    <AbsoluteFill>
      {transitionSeries([
        { durationInFrames: 36, component: () => <Card word="Before" color="#0b1220" /> },
        {
          durationInFrames: 36,
          transition: { type: "wipe", durationInFrames: 12 },
          component: () => <Card word="After" color="#7f1d1d" />,
        },
      ])}
    </AbsoluteFill>
  );
}

function Scene(props: Props) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220", alignItems: "center", justifyContent: "center" }}>
      {props.which === "wiggle" ? <Wiggle word="Wiggle" /> : null}
      {props.which === "roll" ? (
        <RollingText from="1234" to="5678" fontSize={44} color="#ffffff" duration={50} stagger={0} />
      ) : null}
      {props.which === "morph" ? <CodeMorph steps={STEPS} at={frame() / 59} fontSize={16} /> : null}
      {props.which === "cut" || props.which === "titleOverCut" ? <Cut /> : null}
      {props.which === "titleOverCut" ? (
        <Text style={{ position: "absolute", left: 90, top: 62, color: "#ffffff", fontSize: 44 }}>Title</Text>
      ) : null}
      {props.which === "twoWords"
        ? ["Wiggle", "Jiggle"].map((word) => (
            <View style={{ position: "absolute", left: 60, top: 60 }}>
              <Wiggle word={word} />
            </View>
          ))
        : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="main"
    width={320}
    height={180}
    fps={30}
    durationInFrames={60}
    defaultProps={{ which: "wiggle" } as Props}
    component={Scene}
  />
));
