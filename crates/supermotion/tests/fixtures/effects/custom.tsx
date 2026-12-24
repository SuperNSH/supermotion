import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const INVERT = "fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(1.0 - c.rgb, c.a); }";

const FADE = `struct Uniforms { amount: f32 }
fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(c.rgb * uniforms.amount, c.a); }`;

function Half() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ff0000" }}>
      <View style={{ position: "absolute", left: 160, top: 0, width: 160, height: 180, backgroundColor: "#0000ff" }} />
    </AbsoluteFill>
  );
}

function Stepped() {
  const frame = useCurrentFrame();
  return (
    <Effects chain={[Fx.custom({ source: FADE, uniforms: { amount: frame() / 10 } })]}>
      <Half />
    </Effects>
  );
}

const CHAINS: Record<string, readonly Effect[]> = {
  invert: [Fx.custom({ source: INVERT })],
  chained: [Fx.blur(8), Fx.custom({ source: INVERT }), Fx.brightness(0.5)],
  broken: [Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { return nothing; }" })],
  timed: [Fx.custom({ source: "fn shade(uv: vec2f) -> vec4f { return sample_content(uv) * fract(nsh.time); }" })],
};

mount(() => [
  <Composition id="animated" width={320} height={180} fps={30} durationInFrames={20} component={Stepped} />,
  ...Object.entries(CHAINS).map(([id, chain]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={20} component={() => (
      <Effects chain={chain}>
        <Half />
      </Effects>
    )} />
  )),
  <Composition id="split" width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <Effects split={0.5} chain={[Fx.custom({ source: INVERT }), Fx.custom({ source: FADE, uniforms: { amount: 0.5 } })]}>
      <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />
    </Effects>
  )} />,
]);
