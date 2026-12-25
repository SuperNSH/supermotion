import { mount, View, type JSX } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, type Effect } from "supermotion";

function Square() {
  return <View style={{ position: "absolute", left: 100, top: 80, width: 10, height: 10, backgroundColor: "#ff0000" }} />;
}

const line = { position: "absolute", backgroundColor: "#ff0000" } as const;

function Thin() {
  return [
    <View style={{ ...line, left: 40, top: 40, width: 1, height: 1 }} />,
    <View style={{ ...line, left: 100, top: 90, width: 100, height: 1 }} />,
  ];
}

const THIN: Record<string, readonly Effect[]> = {
  "thin-outline": [Fx.outline({ width: 8, color: "#00ff00" })],
  "thin-glow": [Fx.edgeGlow({ width: 24, color: "#0000ff" })],
};

const CHAINS: Record<string, readonly Effect[]> = {
  plain: [],
  grow: [Fx.grow(4)],
  shrink: [Fx.shrink(2)],
  outline: [Fx.outline({ width: 8, color: "#00ff00" })],
  glow: [Fx.edgeGlow({ width: 24, color: "#0000ff" })],
};

const REFUSED: Record<string, () => Effect> = {
  "wide-outline": () => Fx.outline({ width: 65 }),
  "wide-grow": () => Fx.grow(65),
  "wide-glow": () => Fx.edgeGlow({ width: 65 }),
  "bad-color": () => Fx.outline({ color: "green-ish" }),
};

const shot = (id: string, chain: () => readonly Effect[], Content: () => JSX.Element = Square) => (
  <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={chain()}>
        <Content />
      </Effects>
    </AbsoluteFill>
  )} />
);

mount(() => [
  ...Object.entries(CHAINS).map(([id, chain]) => shot(id, () => chain)),
  ...Object.entries(THIN).map(([id, chain]) => shot(id, () => chain, Thin)),
  ...Object.entries(REFUSED).map(([id, effect]) => shot(id, () => [effect()])),
]);
