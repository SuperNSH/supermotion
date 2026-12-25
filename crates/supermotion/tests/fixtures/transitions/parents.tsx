import { mount, View, type JSX, type ViewStyle } from "nsh";
import { AbsoluteFill, ClipTo, Composition, Effects, Fx, transitionSeries, type Transition } from "supermotion";

const WIPE: Transition["type"] = {
  name: "step-wipe",
  source: "fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), step(uv.x, nsh.progress)); }",
};

const TYPES: Record<string, Transition["type"]> = {
  dissolve: "dissolve",
  ripple: "ripple",
  swirl: "swirl",
  burn: "burn",
  glitch: "glitch",
  pixelate: "pixelate",
  "light-leak": "light-leak",
  wipe: WIPE,
};

const FULL: ViewStyle = { position: "absolute", left: 0, top: 0, width: 320, height: 180 };

const inside = (style: ViewStyle) => (props: { children: JSX.Element }) => <View style={{ ...FULL, ...style }}>{props.children}</View>;

const PARENTS: Record<string, (props: { children: JSX.Element }) => JSX.Element> = {
  plain: inside({}),
  scaled: inside({ transform: "scale(0.5)" }),
  turned: inside({ transform: "rotate(180deg) scale(0.5)" }),
  opacity: inside({ opacity: 0.8 }),
  brightness: inside({ filter: "brightness(0.5)" }),
  multiply: inside({ mixBlendMode: "multiply" }),
  "scaled-opacity": inside({ transform: "scale(0.5)", opacity: 0.8 }),
  blur: (props) => <Effects chain={[Fx.blur(1)]}>{props.children}</Effects>,
  clip: (props) => <ClipTo circle={1} style={FULL}>{props.children}</ClipTo>,
};

function Fill(props: { color: string }) {
  return <AbsoluteFill style={{ backgroundColor: props.color }} />;
}

function Card(props: { color: string }) {
  return <View style={{ position: "absolute", left: 80, top: 40, width: 160, height: 100, backgroundColor: props.color }} />;
}

function series(type: Transition["type"], Shape: (props: { color: string }) => JSX.Element) {
  return transitionSeries([
    { durationInFrames: 30, component: () => <Shape color="#ff0000" /> },
    { durationInFrames: 30, transition: { type, durationInFrames: 20 }, component: () => <Shape color="#0000ff" /> },
  ]);
}

function Page(props: { color?: string; children: JSX.Element }) {
  return <AbsoluteFill style={{ backgroundColor: props.color ?? "#00ff00" }}>{props.children}</AbsoluteFill>;
}

function Stripes(props: { children: JSX.Element }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
      {Array.from({ length: 32 }, (_, i) => (
        <View key={i} style={{ position: "absolute", left: i * 10, top: 0, width: 1 + (i % 7), height: 180, backgroundColor: "#008040" }} />
      ))}
      {props.children}
    </AbsoluteFill>
  );
}

const CASES: Record<string, () => JSX.Element> = {};
for (const [parent, Parent] of Object.entries(PARENTS)) {
  for (const [name, type] of Object.entries(TYPES)) {
    CASES[`${name}-${parent}`] = () => (
      <Page color={parent === "multiply" ? "#ffffff" : undefined}>
        <Parent>{series(type, Fill)}</Parent>
      </Page>
    );
    CASES[`${name}-${parent}-cards`] = () => (
      <Stripes>
        <Parent>{series(type, Card)}</Parent>
      </Stripes>
    );
  }
}

mount(() =>
  Object.entries(CASES).map(([id, Case]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={50} component={Case} />
  )),
);
