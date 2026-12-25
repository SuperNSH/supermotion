import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, type Effect } from "supermotion";

const block = (left: number, top: number, width: number, height: number, backgroundColor: string) => (
  <View style={{ position: "absolute", left, top, width, height, backgroundColor }} />
);

function Tones() {
  return (
    <AbsoluteFill>
      {block(0, 0, 100, 180, "#000000")}
      {block(100, 0, 100, 180, "#808080")}
      {block(200, 0, 120, 180, "#ffffff")}
    </AbsoluteFill>
  );
}

function Swatches() {
  return (
    <AbsoluteFill>
      {block(0, 0, 100, 180, "#c04040")}
      {block(100, 0, 100, 180, "#b03030")}
      {block(200, 0, 120, 180, "#00ff00")}
    </AbsoluteFill>
  );
}


function Speck() {
  return (
    <AbsoluteFill>
      {block(160, 0, 160, 180, "#ffffff")}
      {block(60, 90, 2, 2, "#ffffff")}
    </AbsoluteFill>
  );
}


const SHOTS: Record<string, readonly [() => ReturnType<typeof Tones>, () => readonly Effect[]]> = {
  "gradient-map": [Tones, () => [Fx.gradientMap(["#000080", "#ff0066", "#ffffff"])]],
  replace: [Swatches, () => [Fx.colorReplace({ from: "#c04040", to: "#4040c0" })]],
  "replace-exact": [Swatches, () => [Fx.colorReplace({ from: "#c04040", to: "#4040c0", tolerance: 0 })]],
  hatch: [Tones, () => [Fx.crosshatch()]],
  oil: [Speck, () => [Fx.kuwahara(4)]],
  text: [Tones, () => [Fx.ascii({ cell: 10 })]],
  "text-green": [Swatches, () => [Fx.ascii({ cell: 10 })]],
};

const REFUSED: Record<string, () => Effect> = {
  "one-stop": () => Fx.gradientMap(["#000000"]),
  "nine-stops": () => Fx.gradientMap(Array.from({ length: 9 }, () => "#000000")),
  "bad-stop": () => Fx.gradientMap(["#000000", "nope"]),
  "wide-tolerance": () => Fx.colorReplace({ from: "#c04040", to: "#4040c0", tolerance: 2 }),
  "no-target": () => Fx.colorReplace({ from: "#c04040" } as { from: string; to: string }),
  "tight-hatch": () => Fx.crosshatch(1),
  "wide-oil": () => Fx.kuwahara(9),
  "tiny-text": () => Fx.ascii({ cell: 3 }),
};

const shot = (id: string, content: () => ReturnType<typeof Tones>, chain: () => readonly Effect[]) => (
  <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={2} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={chain()}>{content()}</Effects>
    </AbsoluteFill>
  )} />
);

mount(() => [
  ...Object.entries(SHOTS).map(([id, [content, chain]]) => shot(id, content, chain)),
  ...Object.entries(REFUSED).map(([id, effect]) => shot(id, Tones, () => [effect()])),
]);
