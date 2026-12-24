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
  "wrong-type": [Fx.custom({ source: FADE, uniforms: { amount: "#ff0000" } })],
  misspelled: [Fx.custom({ source: FADE, uniforms: { amuont: 1 } })],
  missing: [Fx.custom({ source: FADE })],
};

const COMMENTED = `// fn shade inverts
/* struct Uniforms { /* nested */ } is not needed */
${INVERT}`;

const CLASHING = `const fx_custom = 1.0;
fn shade(uv: vec2f) -> vec4f { return sample_content(uv) * fx_custom; }`;

function Split(props: { source: string }) {
  return (
    <Effects split={0.5} chain={[Fx.custom({ source: props.source })]}>
      <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />
    </Effects>
  );
}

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
  <Composition id="split-commented" width={320} height={180} fps={30} durationInFrames={20} component={() => <Split source={COMMENTED} />} />,
  <Composition id="split-clashing" width={320} height={180} fps={30} durationInFrames={20} component={() => <Split source={CLASHING} />} />,
  <Composition id="null-uniform" width={320} height={180} fps={30} durationInFrames={20} component={() => (
    <Effects chain={[Fx.custom({ source: FADE, uniforms: { amount: null as unknown as number } })]}>
      <Half />
    </Effects>
  )} />,
]);
