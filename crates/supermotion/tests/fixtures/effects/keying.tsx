import { mount, View, type ViewStyle } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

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

function Square(props: { index: number; color: string; chain: readonly Effect[] }) {
  return (
    <Effects chain={props.chain} style={tile(props.index)}>
      <View style={{ position: "absolute", left: 40, top: 40, width: 20, height: 20, backgroundColor: props.color }} />
    </Effects>
  );
}

function Key() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff00ff" }}>
      <Tile index={0} color="#008000" chain={[Fx.key()]} />
      <Tile index={1} color="#ff0000" chain={[Fx.key()]} />
      <Tile index={2} color="#40c040" chain={[Fx.key()]} />
      <Tile index={3} color="#40c040" chain={[Fx.key({ despill: 0 })]} />
      <Tile index={4} color="#808080" chain={[Fx.key()]} />
      <Tile index={5} color="#4040c0" chain={[Fx.key({ color: "#0000ff" })]} />
      <Tile index={6} color="#000000" chain={[Fx.lumaKey()]} />
      <Tile index={7} color="#808080" chain={[Fx.lumaKey()]} />
      <Tile index={8} color="#808080" chain={[Fx.lumaKey({ invert: true })]} />
      <Tile index={9} color="#808080" chain={[Fx.lumaKey({ low: 0.4, high: 0.6 })]} />
    </AbsoluteFill>
  );
}

function Choke() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Square index={0} color="#ffffff" chain={[Fx.matteChoke()]} />
      <Square index={1} color="#ffffff" chain={[Fx.matteChoke({ shrink: 1 })]} />
      <Square index={2} color="#ff0000" chain={[Fx.matteChoke({ shrink: -1 })]} />
      <Square index={3} color="#ffffff" chain={[Fx.matteChoke({ feather: 4 })]} />
      <Square index={4} color="#ffffff" chain={[Fx.matteChoke({ shrink: 1.5 })]} />
    </AbsoluteFill>
  );
}

function Grow() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff00ff" }}>
      <Effects chain={[Fx.key({ color: "#00b140" }), Fx.matteChoke({ shrink: -6 })]} style={{ position: "absolute", left: 0, top: 0, width: 200, height: 200 }}>
        <View style={{ position: "absolute", left: 0, top: 0, width: 200, height: 200, backgroundColor: "#00b140" }} />
        <View style={{ position: "absolute", left: 30, top: 50, width: 140, height: 100, borderRadius: 50, backgroundColor: "#d8a070" }} />
      </Effects>
    </AbsoluteFill>
  );
}

function GrowThin() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff00ff" }}>
      <Effects chain={[Fx.key({ color: "#00b140" }), Fx.matteChoke({ shrink: -4 })]} style={{ position: "absolute", left: 0, top: 0, width: 100, height: 100 }}>
        <View style={{ position: "absolute", left: 0, top: 0, width: 100, height: 100, backgroundColor: "#00b140" }} />
        <View style={{ position: "absolute", left: 48, top: 10, width: 3, height: 80, backgroundColor: "#d8a070", transform: [{ rotate: "12deg" }] }} />
      </Effects>
    </AbsoluteFill>
  );
}

function Moving() {
  const frame = useCurrentFrame();
  const at = () => frame() / 7;
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Square
        index={0}
        color="#40c040"
        chain={[
          Fx.key({ despill: at(), tolerance: 0.1 + at() * 0.1 }),
          Fx.lumaKey({ high: 0.1 + at() * 0.5 }),
          Fx.matteChoke({ shrink: at() * 6 - 3, feather: at() * 3 }),
        ]}
      />
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition id="key" width={500} height={200} fps={30} durationInFrames={1} component={Key} />,
  <Composition id="choke" width={500} height={100} fps={30} durationInFrames={1} component={Choke} />,
  <Composition id="grow" width={200} height={200} fps={30} durationInFrames={1} component={Grow} />,
  <Composition id="grow-thin" width={100} height={100} fps={30} durationInFrames={1} component={GrowThin} />,
  <Composition id="moving" width={100} height={100} fps={30} durationInFrames={8} component={Moving} />,
]);
