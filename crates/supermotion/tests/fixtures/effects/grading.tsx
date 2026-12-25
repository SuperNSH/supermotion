import { mount, View, type ViewStyle } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const RAMP = "linear-gradient(90deg, #000000, #ff4020, #20ff60, #2060ff, #ffffff)";

const PASSTHROUGH = Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { return sample_content(uv); }" });

function tile(index: number): ViewStyle {
  return { position: "absolute", left: (index % 5) * 100, top: Math.floor(index / 5) * 100, width: 100, height: 100 };
}

function Tile({ index, color, chain }: { index: number; color: string; chain: readonly Effect[] }) {
  return (
    <Effects chain={chain} style={tile(index)}>
      <View style={{ position: "absolute", left: 0, top: 0, width: 100, height: 100, backgroundColor: color }} />
    </Effects>
  );
}

function Picture(props: { chain: readonly Effect[] }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={props.chain}>
        <View style={{ position: "absolute", left: 0, top: 0, width: 256, height: 64, backgroundImage: RAMP }} />
      </Effects>
    </AbsoluteFill>
  );
}

function Grade() {
  const blue = Fx.hsl({ hue: [190, 250], saturation: -1 });
  const red = [350, 10] as const;
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Tile index={0} color="#2060ff" chain={[blue]} />
      <Tile index={1} color="#ff0000" chain={[blue]} />
      <Tile index={2} color="#404040" chain={[Fx.cdl({ slope: [2, 1, 1] })]} />
      <Tile index={3} color="#404040" chain={[Fx.cdl({ offset: [0, 0.25, 0] })]} />
      <Tile index={4} color="#808080" chain={[Fx.cdl({ power: [2, 2, 2] })]} />
      <Tile index={5} color="#ff0000" chain={[Fx.cdl({ saturation: 0 })]} />
      <Tile index={6} color="#808080" chain={[Fx.curves({ master: [[0, 0], [0.5, 0.75], [1, 1]] })]} />
      <Tile index={7} color="#ff8000" chain={[Fx.curves({ red: [[0, 1], [1, 0]] })]} />
      <Tile index={8} color="#808080" chain={[Fx.curves({ master: [[0, 0], [0.4, 0.5], [0.6, 0.5], [1, 1]] })]} />
      <Tile index={9} color="#ff0000" chain={[Fx.hsl({ hue: red, hueShift: 120 })]} />
      <Tile index={10} color="#800000" chain={[Fx.hsl({ hue: red, lightness: 0.5 })]} />
      <Tile index={11} color="#808080" chain={[Fx.hsl({ hue: red, lightness: 1 })]} />
      <Tile index={12} color="#808080" chain={[Fx.hsl({ lightness: 1 })]} />
      <Tile index={13} color="#404040" chain={[Fx.curves({ master: [[0.5, 0.5], [1, 1]] })]} />
      <Tile index={14} color="#ff0000" chain={[Fx.curves({ master: [[0, 0], [1, 0.5]], red: [[0, 0], [0.5, 1], [1, 1]] })]} />
    </AbsoluteFill>
  );
}

function Moving() {
  const frame = useCurrentFrame();
  const at = () => frame() / 7;
  return (
    <Picture
      chain={[
        Fx.cdl({ offset: [at() * 0.2, 0, 0], saturation: 1 + at() }),
        Fx.curves({ master: [[0, 0], [0.5, 0.7], [1, 1]] }),
        Fx.hsl({ hue: [90, 270], hueShift: at() * 180 }),
      ]}
    />
  );
}

mount(() => [
  <Composition id="grade" width={500} height={300} fps={30} durationInFrames={1} component={Grade} />,
  <Composition id="passed" width={256} height={64} fps={30} durationInFrames={1} component={() => <Picture chain={[PASSTHROUGH]} />} />,
  <Composition id="identity" width={256} height={64} fps={30} durationInFrames={1} component={() => <Picture chain={[Fx.cdl(), Fx.curves(), Fx.hsl()]} />} />,
  <Composition id="moving" width={256} height={64} fps={30} durationInFrames={8} component={Moving} />,
]);
