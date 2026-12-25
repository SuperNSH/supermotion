import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx } from "supermotion";

const BAD = {
  order: () => Fx.curves({ master: [[0, 0], [0.5, 0.5], [0.5, 1]] }),
  short: () => Fx.curves({ green: [[0, 0]] }),
  slope: () => Fx.cdl({ slope: [1, 1] as unknown as [number, number, number] }),
  hue: () => Fx.hsl({ hue: [0, 400] }),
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
