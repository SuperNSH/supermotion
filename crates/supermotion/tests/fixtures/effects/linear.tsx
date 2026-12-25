import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const block = (left: number, top: number, width: number, height: number, backgroundColor: string) => (
  <View style={{ position: "absolute", left, top, width, height, backgroundColor }} />
);

function Halves() {
  return (
    <AbsoluteFill>
      {block(0, 0, 160, 180, "#ff0000")}
      {block(160, 0, 160, 180, "#00ff00")}
    </AbsoluteFill>
  );
}

const lamp = (color: string) => () => (
  <AbsoluteFill style={{ backgroundColor: "#000000" }}>{block(130, 60, 60, 60, color)}</AbsoluteFill>
);

const line = (left: number, top: number, width: number, height: number) => () => (
  <AbsoluteFill style={{ backgroundColor: "#000000" }}>{block(left, top, width, height, "#ffffff")}</AbsoluteFill>
);

const SHOTS: Record<string, readonly [() => ReturnType<typeof Halves>, readonly Effect[], number?]> = {
  blur: [Halves, [Fx.blur(20)]],
  smear: [Halves, [Fx.directionalBlur(40)]],
  zoom: [Halves, [Fx.zoomBlur({ strength: 0.5, x: 0.25 })]],
  bloom: [lamp("#ffffff"), [Fx.bloom({ radius: 30 })]],
  "dim-bloom": [lamp("#a0a0a0"), [Fx.bloom({ radius: 30, intensity: 4 })]],
  "then-invert": [Halves, [Fx.blur(20), Fx.invert()]],
  "half": [Halves, [Fx.blur(20)], 0.25],
  "no-average": [Halves, [Fx.invert(0.3)]],
  ...Object.fromEntries(
    [60, 100, 200, 400].flatMap((radius) => [
      [`upright-${radius}`, [line(158, 0, 4, 180), [Fx.blur(radius)]] as const],
      [`level-${radius}`, [line(0, 88, 320, 4), [Fx.blur(radius)]] as const],
    ]),
  ),
};

function Moving() {
  const frame = useCurrentFrame();
  return (
    <Effects linear chain={[Fx.blur(frame()), Fx.directionalBlur(30, { angle: frame() * 9 }), Fx.kuwahara(3), Fx.ascii({ cell: 8 })]}>
      <Halves />
    </Effects>
  );
}

const shot = (id: string, content: () => ReturnType<typeof Halves>, chain: readonly Effect[], split: number | undefined, linear: boolean) => (
  <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={2} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects linear={linear} split={split} chain={chain}>{content()}</Effects>
    </AbsoluteFill>
  )} />
);

mount(() => [
  <Composition id="moving" width={320} height={180} fps={30} durationInFrames={12} component={Moving} />,
  <Composition id="bad-linear" width={320} height={180} fps={30} durationInFrames={2} component={() => (
    <Effects linear={"yes" as unknown as boolean} chain={[Fx.blur(4)]}><Halves /></Effects>
  )} />,
  ...Object.entries(SHOTS).flatMap(([id, [content, chain, split]]) => [
    shot(id, content, chain, split, false),
    shot(`${id}-linear`, content, chain, split, true),
  ]),
]);
