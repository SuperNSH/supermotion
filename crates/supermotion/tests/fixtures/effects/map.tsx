import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const INVERT_WHERE_WHITE = `fn shade(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  return vec4f(mix(c.rgb, 1.0 - c.rgb, sample_map(uv).r), c.a);
}`;

const PASS = "fn shade(uv: vec2f) -> vec4f { return sample_content(uv) + 0.0 * sample_map(uv); }";

const SIZE = `fn shade(uv: vec2f) -> vec4f {
  return vec4f(nsh.size.x / 640.0, nsh.size.y / 360.0, uv.y, 1.0 + 0.0 * sample_map(uv).r);
}`;

function Halves() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: 160, top: 0, width: 160, height: 180, backgroundColor: "#ffffff" }} />
    </AbsoluteFill>
  );
}

function Blocks() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff0000" }}>
      <View style={{ position: "absolute", left: 37, top: 23, width: 111, height: 71, borderRadius: 9, backgroundColor: "#00ff00" }} />
    </AbsoluteFill>
  );
}

function Sliding() {
  const frame = useCurrentFrame();
  return (
    <Effects chain={[Fx.custom({ source: INVERT_WHERE_WHITE, map: () => <Halves /> })]}>
      <View style={{ position: "absolute", left: frame() * 8, top: 40, width: 100, height: 80, backgroundColor: "#ff0000" }} />
    </Effects>
  );
}

const CHAINS: Record<string, readonly Effect[]> = {
  plain: [],
  halves: [Fx.custom({ source: INVERT_WHERE_WHITE, map: () => <Halves /> })],
  pass: [Fx.custom({ source: PASS, map: () => <Halves /> })],
  size: [Fx.custom({ source: SIZE, map: () => <Halves /> })],
  "pass-plain": [Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { return sample_content(uv); }" })],
  "size-plain": [Fx.custom({ source: SIZE.replace(" + 0.0 * sample_map(uv).r", "") })],
};

const REFUSED: Record<string, () => readonly Effect[]> = {
  "no-map": () => [Fx.custom({ source: PASS })],
  "map-element": () => [Fx.custom({ source: PASS, map: "noise.png" as unknown as () => never })],
};

mount(() => [
  <Composition id="sliding" width={320} height={180} fps={30} durationInFrames={20} component={Sliding} />,
  ...Object.entries(CHAINS).map(([id, chain]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
      <Effects chain={chain}>
        <Blocks />
      </Effects>
    )} />
  )),
  ...Object.entries(REFUSED).map(([id, chain]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
      <Effects chain={chain()}>
        <Blocks />
      </Effects>
    )} />
  )),
  <Composition id="split" width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <Effects split={0.75} chain={[Fx.custom({ source: INVERT_WHERE_WHITE, map: () => <Halves /> })]}>
      <Blocks />
    </Effects>
  )} />,
]);
