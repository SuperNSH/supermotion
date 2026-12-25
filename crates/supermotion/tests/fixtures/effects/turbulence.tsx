import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, type Effect } from "supermotion";

function Square() {
  return (
    <View style={{ position: "absolute", left: 100, top: 40, width: 100, height: 100, backgroundColor: "#ffffff" }}>
      <View style={{ position: "absolute", left: 50, top: 0, width: 50, height: 100, backgroundColor: "#ff0000" }} />
    </View>
  );
}

const CHAINS: Record<string, readonly Effect[]> = {
  plain: [],
  turbulent: [Fx.turbulentDisplace({ amount: 16, size: 24, seed: 3 })],
  "turbulent-seed": [Fx.turbulentDisplace({ amount: 16, size: 24, seed: 4 })],
  "turbulent-none": [Fx.turbulentDisplace({ amount: 0, size: 24, seed: 3 })],
  "turbulent-still": [Fx.turbulentDisplace({ amount: 16, size: 24, seed: 3, speed: 0 })],
  rough: [Fx.roughenEdges({ amount: 8, seed: 3 })],
  "rough-seed": [Fx.roughenEdges({ amount: 8, seed: 4 })],
};

const REFUSED: Record<string, () => Effect> = {
  "bad-amount": () => Fx.roughenEdges({ amount: 300 }),
  "bad-size": () => Fx.turbulentDisplace({ size: 0 }),
  "bad-seed": () => Fx.turbulentDisplace({ seed: 1.5 }),
};

const shot = (id: string, chain: () => readonly Effect[]) => (
  <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={chain()}>
        <Square />
      </Effects>
    </AbsoluteFill>
  )} />
);

mount(() => [
  ...Object.entries(CHAINS).map(([id, chain]) => shot(id, () => chain)),
  ...Object.entries(REFUSED).map(([id, effect]) => shot(id, () => [effect()])),
]);
