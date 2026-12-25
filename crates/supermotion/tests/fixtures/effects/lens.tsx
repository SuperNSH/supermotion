import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

function Square() {
  return <View style={{ position: "absolute", left: 130, top: 60, width: 60, height: 60, backgroundColor: "#ffffff" }} />;
}

function Full() {
  return <AbsoluteFill style={{ backgroundColor: "#ffffff" }} />;
}

function Framed() {
  return <View style={{ position: "absolute", left: 20, top: 20, width: 280, height: 140, backgroundColor: "#ffffff" }} />;
}

function Stripes() {
  return (
    <AbsoluteFill>
      {Array.from({ length: 20 }, (_, i) => (
        <View style={{ position: "absolute", left: i * 16, top: 0, width: 8, height: 180, backgroundColor: "#ffffff" }} />
      ))}
    </AbsoluteFill>
  );
}

const SHOTS: Record<string, readonly [() => ReturnType<typeof Full>, readonly Effect[]]> = {
  square: [Square, []],
  full: [Full, []],
  framed: [Framed, []],
  stripes: [Stripes, []],
  "lens-none": [Framed, [Fx.lens({ distortion: 0 })]],
  barrel: [Full, [Fx.lens({ distortion: -0.5 })]],
  pincushion: [Framed, [Fx.lens({ distortion: 0.5 })]],
  "pinch-none": [Square, [Fx.pinch(0)]],
  pinch: [Square, [Fx.pinch(0.8)]],
  bulge: [Square, [Fx.pinch(-0.8)]],
  "wave-start": [Stripes, [Fx.shockwave({ progress: 0 })]],
  wave: [Stripes, [Fx.shockwave({ progress: 0.5 })]],
  "wave-corner": [Stripes, [Fx.shockwave({ at: [0, 0], progress: 0.5 })]],
  "wave-end": [Stripes, [Fx.shockwave({ progress: 1 })]],
};

const REFUSED: Record<string, () => Effect> = {
  "bad-distortion": () => Fx.lens({ distortion: 2 }),
  "bad-strength": () => Fx.pinch(-1.5),
  "bad-progress": () => Fx.shockwave({ progress: 1.5 }),
  "bad-at": () => Fx.shockwave({ at: [0.5] as unknown as [number, number], progress: 0.5 }),
};

function Moving() {
  const frame = useCurrentFrame();
  return (
    <Effects chain={[Fx.lens({ distortion: frame() / 40 }), Fx.pinch(0.4), Fx.shockwave({ progress: frame() / 19 })]}>
      <Stripes />
    </Effects>
  );
}

const shot = (id: string, content: () => ReturnType<typeof Full>, chain: () => readonly Effect[]) => (
  <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={chain()}>{content()}</Effects>
    </AbsoluteFill>
  )} />
);

mount(() => [
  <Composition id="moving" width={320} height={180} fps={30} durationInFrames={20} component={Moving} />,
  ...Object.entries(SHOTS).map(([id, [content, chain]]) => shot(id, content, () => chain)),
  ...Object.entries(REFUSED).map(([id, effect]) => shot(id, Full, () => [effect()])),
]);
