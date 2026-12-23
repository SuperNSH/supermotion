import { mount, Text, View, type TextStyle } from "nsh";
import { AbsoluteFill, Composition, CueText, MotionText, useCurrentFrame } from "supermotion";

const LONG = "The quick brown fox jumps over the lazy dog while seven wizards box with five heavy jugs";

function Page(props: { children: JSX.Element }) {
  return <AbsoluteFill style={{ backgroundColor: "#20304a" }}>{props.children}</AbsoluteFill>;
}

function Growing(props: { style?: TextStyle; lines?: number; left?: number; children: JSX.Element }) {
  const frame = useCurrentFrame();
  return (
    <Page>
      <View style={{ position: "absolute", left: 20 + (props.left ?? 0) * frame(), top: 20, width: 200 + frame() * 0.13, backgroundColor: "#803040" }}>
        <Text numberOfLines={props.lines} style={{ fontSize: 22, color: "#ffffff", ...props.style }}>
          {props.children}
        </Text>
      </View>
    </Page>
  );
}

function Columns() {
  const frame = useCurrentFrame();
  return (
    <Page>
      <View style={{ position: "absolute", left: 20, top: 20, width: 300 + frame() * 0.13, flexDirection: "row", gap: 7.3 }}>
        {["one two", "three four", "six"].map((text) => (
          <View style={{ flex: 1, backgroundColor: "#803040" }}>
            <Text style={{ fontSize: 22, color: "#ffffff", textAlign: "center" }}>{text}</Text>
          </View>
        ))}
      </View>
    </Page>
  );
}

function Middle() {
  const frame = useCurrentFrame();
  return (
    <Page>
      <View style={{ position: "absolute", left: 20, top: 20, width: 200 + frame() * 0.13, height: 80 + frame() * 0.13, justifyContent: "center", backgroundColor: "#803040" }}>
        <Text style={{ fontSize: 22, color: "#ffffff", textAlign: "center" }}>Middle</Text>
      </View>
    </Page>
  );
}

function Cues() {
  const frame = useCurrentFrame();
  return (
    <Page>
      <CueText mode="karaoke" cues={[{ from: 0, to: 90, text: "Captions follow the voice" }]} style={{ fontSize: 22, textAlign: "center", width: 200 + frame() * 0.13 }} />
    </Page>
  );
}

function Motion() {
  const frame = useCurrentFrame();
  return (
    <Page>
      <MotionText style={{ fontSize: 22, color: "#ffffff", textAlign: "center", width: 200 + frame() * 0.13 }} outline={{ color: "#c01010", width: 2 }}>
        Motion text
      </MotionText>
    </Page>
  );
}

const CASES: Record<string, () => JSX.Element> = {
  centre: () => <Growing style={{ textAlign: "center" }}>Centred text</Growing>,
  right: () => <Growing style={{ textAlign: "right" }}>Right text</Growing>,
  "centre-wrapped": () => <Growing style={{ textAlign: "center" }}>{LONG}</Growing>,
  justified: () => <Growing style={{ textAlign: "justify" }}>{LONG}</Growing>,
  spaced: () => <Growing style={{ textAlign: "center", letterSpacing: 1.7 }}>Spaced</Growing>,
  "right-to-left": () => <Growing style={{ writingDirection: "rtl" }}>{"\u05e9\u05dc\u05d5\u05dd"}</Growing>,
  moving: () => <Growing left={0.03} style={{ textAlign: "center" }}>Centred moving</Growing>,
  "fixed-height": () => <Growing style={{ height: 220 }}>{LONG}</Growing>,
  "cut-by-height": () => <Growing style={{ height: 60 }}>{LONG}</Growing>,
  "two-lines": () => <Growing lines={2}>{LONG}</Growing>,
  inline: () => (
    <Growing style={{ textAlign: "center" }}>
      Mark <View style={{ width: 14, height: 14, backgroundColor: "#ffcc33" }} /> here
    </Growing>
  ),
  columns: Columns,
  middle: Middle,
  cues: Cues,
  motion: Motion,
};

mount(() => [
  <Composition id="centre" width={360} height={260} fps={30} durationInFrames={400} component={CASES.centre} />,
  <Composition id="right" width={360} height={260} fps={30} durationInFrames={400} component={CASES.right} />,
  <Composition id="centre-wrapped" width={360} height={260} fps={30} durationInFrames={400} component={CASES["centre-wrapped"]} />,
  <Composition id="justified" width={360} height={260} fps={30} durationInFrames={400} component={CASES.justified} />,
  <Composition id="spaced" width={360} height={260} fps={30} durationInFrames={400} component={CASES.spaced} />,
  <Composition id="right-to-left" width={360} height={260} fps={30} durationInFrames={400} component={CASES["right-to-left"]} />,
  <Composition id="moving" width={360} height={260} fps={30} durationInFrames={400} component={CASES.moving} />,
  <Composition id="fixed-height" width={360} height={260} fps={30} durationInFrames={400} component={CASES["fixed-height"]} />,
  <Composition id="cut-by-height" width={360} height={260} fps={30} durationInFrames={400} component={CASES["cut-by-height"]} />,
  <Composition id="two-lines" width={360} height={260} fps={30} durationInFrames={400} component={CASES["two-lines"]} />,
  <Composition id="inline" width={360} height={260} fps={30} durationInFrames={400} component={CASES.inline} />,
  <Composition id="columns" width={360} height={260} fps={30} durationInFrames={400} component={CASES.columns} />,
  <Composition id="middle" width={360} height={260} fps={30} durationInFrames={400} component={CASES.middle} />,
  <Composition id="cues" width={360} height={260} fps={30} durationInFrames={400} component={CASES.cues} />,
  <Composition id="motion" width={360} height={260} fps={30} durationInFrames={400} component={CASES.motion} />,
]);
