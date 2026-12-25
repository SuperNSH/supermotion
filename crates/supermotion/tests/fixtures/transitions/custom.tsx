import { mount } from "nsh";
import { AbsoluteFill, Composition, linearTiming, transitionSeries, type Transition, type TransitionShader } from "supermotion";

const WIPE: TransitionShader = {
  name: "step-wipe",
  source: "fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), step(uv.x, nsh.progress)); }",
};

const EDGE: TransitionShader = {
  name: "param-wipe",
  source: `struct Uniforms { edge: f32, tint: vec4f }
fn shade(uv: vec2f) -> vec4f {
  if (uv.y < 0.25) { return uniforms.tint; }
  return mix(sample_from(uv), sample_to(uv), step(uv.x, uniforms.edge));
}`,
  params: { edge: 0.25, tint: "#00ff00" },
};

const TIMED: TransitionShader = {
  name: "timed",
  source: "fn shade(uv: vec2f) -> vec4f { return sample_to(uv) * fract(nsh.time); }",
};

const BROKEN: TransitionShader = { name: "broken", source: "fn shade(uv: vec2f) -> vec4f { return nothing; }" };

const BAD_PARAM: TransitionShader = { name: "bad-param", source: WIPE.source, params: { turns: Number.NaN } };

const WRONG_TYPE: TransitionShader = { ...EDGE, params: { edge: "#ffffff", tint: "#00ff00" } };

const MISSPELLED: TransitionShader = { ...EDGE, params: { egde: 0.5, tint: "#00ff00" } };

const MISSING: TransitionShader = { ...EDGE, params: { tint: "#00ff00" } };

const CASES: Record<string, Transition> = {
  "wrong-type": { type: WRONG_TYPE, durationInFrames: 20 },
  misspelled: { type: MISSPELLED, durationInFrames: 20 },
  missing: { type: MISSING, durationInFrames: 20 },
  wipe: { type: WIPE, timing: linearTiming({ durationInFrames: 20 }) },
  params: { type: EDGE, durationInFrames: 20 },
  timed: { type: TIMED, durationInFrames: 20 },
  broken: { type: BROKEN, durationInFrames: 20 },
  "bad-param": { type: BAD_PARAM, durationInFrames: 20 },
  "with-direction": { type: WIPE, durationInFrames: 20, direction: "left" },
};

function Scene(props: { transition: Transition }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {transitionSeries([
        { durationInFrames: 30, component: () => <AbsoluteFill style={{ backgroundColor: "#ff0000" }} /> },
        { durationInFrames: 30, transition: props.transition, component: () => <AbsoluteFill style={{ backgroundColor: "#0000ff" }} /> },
      ])}
    </AbsoluteFill>
  );
}

mount(() =>
  Object.entries(CASES).map(([id, transition]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={50} component={() => <Scene transition={transition} />} />
  )),
);
