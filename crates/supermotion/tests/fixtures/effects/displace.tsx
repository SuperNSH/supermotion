import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const solid = (color: string) => () => <AbsoluteFill style={{ backgroundColor: color }} />;

function Square() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: 100, top: 60, width: 41, height: 41, borderRadius: 9, backgroundColor: "#ffffff" }} />
    </AbsoluteFill>
  );
}

const CHAINS: Record<string, readonly Effect[]> = {
  same: [Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { return sample_content(uv); }" })],
  grey: [Fx.displace({ map: solid("#808080"), x: 30, y: 30 })],
  clear: [Fx.displace({ map: solid("rgba(255, 0, 0, 0)"), x: 30, y: 30 })],
  right: [Fx.displace({ map: solid("#ff8080"), x: 40, y: 0 })],
  left: [Fx.displace({ map: solid("#008080"), x: 40, y: 0 })],
  down: [Fx.displace({ map: solid("#80ff80"), x: 0, y: 40 })],
};

function Moving() {
  const frame = useCurrentFrame();
  return (
    <Effects chain={[Fx.displace({ map: solid("#ff8080"), x: frame() * 4, y: 0 })]}>
      <Square />
    </Effects>
  );
}

mount(() => [
  <Composition id="moving" width={320} height={180} fps={30} durationInFrames={20} component={Moving} />,
  ...Object.entries(CHAINS).map(([id, chain]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
      <Effects chain={chain}>
        <Square />
      </Effects>
    )} />
  )),
  <Composition id="no-map" width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <Effects chain={[Fx.displace({ x: 10 } as unknown as Parameters<typeof Fx.displace>[0])]}>
      <Square />
    </Effects>
  )} />,
]);
