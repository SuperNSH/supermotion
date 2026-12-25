import { mount, View, type JSX } from "nsh";
import {
  AbsoluteFill,
  Composition,
  Loop,
  Sequence,
  series,
  Tex,
  TexMorph,
  TexWrite,
  ThemeProvider,
  useCurrentFrame,
} from "supermotion";

const Bar = () => {
  const frame = useCurrentFrame();
  return <View style={{ position: "absolute", left: 0, top: 0, width: 10 + frame() * 10, height: 100, backgroundColor: "#ff0000" }} />;
};
const Late = () => (
  <Sequence from={3} durationInFrames={5}>
    <Bar />
  </Sequence>
);
const LateIf = () => {
  const frame = useCurrentFrame();
  return (
    <If when={frame() >= 3 && frame() < 8}>
      <Bar />
    </If>
  );
};
const LateFunction = () => {
  const frame = useCurrentFrame();
  const shown = () => frame() >= 3 && frame() < 8;
  return () => (shown() ? <Bar /> : null);
};
const LateEach = () => {
  const frame = useCurrentFrame();
  return <Each of={frame() >= 3 && frame() < 8 ? ["bar"] : []}>{() => <Bar />}</Each>;
};

const scenes: Record<string, () => JSX.Element> = {
  sequence: () => (
    <Sequence from={4}>
      <Sequence from={3} durationInFrames={5}>
        <Bar />
      </Sequence>
    </Sequence>
  ),
  component: () => <Sequence from={4}><Late /></Sequence>,
  bare: () => <Sequence from={4} layout="none"><Late /></Sequence>,
  premounted: () => <Sequence from={4} premountFor={2} postmountFor={2}><Late /></Sequence>,
  bounded: () => <Sequence from={4} durationInFrames={20}><Late /></Sequence>,
  deep: () => <Sequence from={1}><Sequence from={2}><Sequence from={1}><Late /></Sequence></Sequence></Sequence>,
  themed: () => <Sequence from={4}><ThemeProvider theme="swiss-precision"><Late /></ThemeProvider></Sequence>,
  series: () => (
    <AbsoluteFill>
      {series([
        { durationInFrames: 4, component: () => null },
        { durationInFrames: 20, component: () => <Late /> },
      ])}
    </AbsoluteFill>
  ),
  loop: () => <Sequence from={4}><Loop durationInFrames={20}><Late /></Loop></Sequence>,
  if: () => <Sequence from={4}><LateIf /></Sequence>,
  each: () => <Sequence from={4}><LateEach /></Sequence>,
  function: () => <Sequence from={4}><LateFunction /></Sequence>,
  "function-child": () => <Sequence from={4}>{(frame) => (frame === undefined ? null : <Late />)}</Sequence>,
  "function-child-no-frame": () => <Sequence from={4}>{() => <Late />}</Sequence>,
  "function-child-no-frame-bare": () => <Sequence from={4} layout="none">{() => <Late />}</Sequence>,
  "function-child-reads-frame": () => (
    <Sequence from={4}>
      {() => {
        const width = 10 + useCurrentFrame()() * 10;
        return <View style={{ position: "absolute", left: 0, top: 0, width, height: 100, backgroundColor: "#ff0000" }} />;
      }}
    </Sequence>
  ),
  tex: () => <Sequence from={4}><Tex size={80} color="#ff0000">{"x^2"}</Tex></Sequence>,
  "tex-write": () => <Sequence from={4}><TexWrite size={80} color="#ff0000" duration={2}>{"x^2"}</TexWrite></Sequence>,
  "tex-morph": () => <Sequence from={4}><TexMorph size={80} color="#ff0000" steps={["x^2", "x^3"]} at={[0, 4]} durationInFrames={4} /></Sequence>,
};

const Scene = (props: { kind: string }) => <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>{scenes[props.kind]()}</AbsoluteFill>;

mount(() => (
  <Composition
    id="nested"
    width={160}
    height={100}
    fps={30}
    durationInFrames={24}
    defaultProps={{ kind: "sequence" }}
    component={Scene}
  />
));
