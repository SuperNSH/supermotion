import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx } from "supermotion";

const BAD = {
  despill: () => Fx.key({ despill: 2 }),
  color: () => Fx.key({ color: "green-ish" }),
  luma: () => Fx.lumaKey({ low: 0.5, high: 0.5 }),
  choke: () => Fx.matteChoke({ shrink: 100 }),
  feather: () => Fx.matteChoke({ feather: -1 }),
};

mount(() =>
  Object.entries(BAD).map(([id, build]) => (
    <Composition id={id} width={64} height={64} fps={30} durationInFrames={1} component={() => (
      <AbsoluteFill>
        <Effects chain={[build()]}>
          <View />
        </Effects>
      </AbsoluteFill>
    )} />
  )),
);
