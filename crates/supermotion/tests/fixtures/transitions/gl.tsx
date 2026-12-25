import { mount, View, type JSX, type ViewStyle } from "nsh";
import { AbsoluteFill, Composition, Sequence, glTransition, transitionSeries, type GlTransitionName, type Transition } from "supermotion";

const NAMES: GlTransitionName[] = [
  "Accordion",
  "ApertureWipe",
  "BokehDissolve",
  "BookFlip",
  "BrushWipe",
  "CircleBurst",
  "ColorPanelWipe",
  "Crumple",
  "CurtainRise",
  "Curtains",
  "CylinderRoll",
  "DirectionalWarp",
  "Disintegrate",
  "Doorway",
  "FlameWipe",
  "FlowDissolve",
  "Globe",
  "GooeyWipe",
  "HeartWipe",
  "Honeycomb",
  "InkBleed",
  "InsideCube",
  "InvertedPageCurl",
  "LightWipe",
  "LiquidFill",
  "PaintDissolve",
  "PaperFold",
  "PaperPlane",
  "PaperTear",
  "PetalGust",
  "Puzzle",
  "Shatter",
  "SketchDissolve",
  "SplitFlap",
  "StarWipe",
  "TvTurnOff",
  "Umbrella",
  "WarpSpeed",
  "WaterDrop",
  "WaveWipe",
  "WhipSpin",
];

const FULL: ViewStyle = { position: "absolute", left: 0, top: 0, width: 320, height: 180 };

function Block(props: { left: number; top: number; width: number; height: number; color: string }) {
  const { left, top, width, height, color } = props;
  return <View style={{ position: "absolute", left, top, width, height, backgroundColor: color }} />;
}

function First() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff0000" }}>
      <Block left={20} top={16} width={90} height={40} color="#800000" />
      <Block left={200} top={110} width={60} height={50} color="#ff8000" />
    </AbsoluteFill>
  );
}

function Second() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0000ff" }}>
      <Block left={30} top={90} width={50} height={70} color="#000080" />
      <Block left={180} top={20} width={110} height={44} color="#0080ff" />
    </AbsoluteFill>
  );
}

function Card(props: { color: string }) {
  return <Block left={80} top={40} width={160} height={100} color={props.color} />;
}

function Page(props: { style?: ViewStyle; children: JSX.Element }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#00ff00" }}>
      <View style={{ ...FULL, ...props.style }}>{props.children}</View>
    </AbsoluteFill>
  );
}

function change(type: Transition["type"], easing?: (progress: number) => number) {
  return transitionSeries([
    { durationInFrames: 25, component: First },
    { durationInFrames: 25, transition: { type, durationInFrames: 20, easing }, component: Second },
  ]);
}

function Every(props: { style?: ViewStyle; easing?: (progress: number) => number }) {
  return (
    <AbsoluteFill>
      {NAMES.map((name, index) => (
        <Sequence from={index * 30} durationInFrames={30}>
          <Page style={props.style}>{change(glTransition(name), props.easing)}</Page>
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

const CASES: Record<string, () => JSX.Element> = {
  "wrong-name": () => <Page>{change(glTransition("PageCurl" as GlTransitionName))}</Page>,
  "wrong-param": () => <Page>{change(glTransition("Shatter", { shard: 4 } as object))}</Page>,
  "no-params": () => <Page>{change(glTransition("InvertedPageCurl", { curl: 1 } as object))}</Page>,
  "out-of-range": () => <Page>{change(glTransition("Shatter", { shards: 40 }))}</Page>,
  "not-whole": () => <Page>{change(glTransition("Accordion", { pleats: 2.5 }))}</Page>,
  "short-vector": () => <Page>{change(glTransition("Shatter", { center: [0.5] }))}</Page>,
  "bad-color": () => <Page>{change(glTransition("TvTurnOff", { color: "greenish" }))}</Page>,
  "not-boolean": () => <Page>{change(glTransition("CylinderRoll", { downward: 1 } as object))}</Page>,
  "zero-cells": () => <Page>{change(glTransition("SplitFlap", { size: [0, 6] }))}</Page>,
  params: () => <Page>{change(glTransition("TvTurnOff", { color: "#ffff00", glow: 0 }))}</Page>,
  cards: () => (
    <Page style={{ opacity: 0.8 }}>
      {transitionSeries([
        { durationInFrames: 25, component: () => <Card color="#ff0000" /> },
        { durationInFrames: 25, transition: { type: glTransition("HeartWipe", { glow: 0 }), durationInFrames: 20 }, component: () => <Card color="#0000ff" /> },
      ])}
    </Page>
  ),
};

const EVERY: Record<string, () => JSX.Element> = {
  plain: () => <Every />,
  edges: () => <Every easing={(progress) => (progress < 0.5 ? 0 : 1)} />,
  turned: () => <Every style={{ transform: "rotate(180deg)" }} />,
  faded: () => <Every style={{ opacity: 0.8 }} />,
  scaled: () => <Every style={{ transform: "scale(0.5)" }} />,
};

const lengths = [...Object.entries(CASES).map(([id, Case]) => [id, Case, 30] as const), ...Object.entries(EVERY).map(([id, Case]) => [id, Case, 30 * NAMES.length] as const)];

mount(() =>
  lengths.map(([id, Case, durationInFrames]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={durationInFrames} component={Case} />
  )),
);
