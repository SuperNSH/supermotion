import { AbsoluteFill, Composition, Light, Mesh, Scene3D, useBake, useCurrentFrame } from "supermotion";
import { mount } from "nsh";

const COLORS = ["#38bdf8", "#f97316", "#a3e635"];
const STEP = [0.015625, 0.0078125];
const at = (item: number, frame: number) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, STEP[0] * frame - 1, STEP[1] * frame + item - 1, 0, 1];
const lifted = (frame: number) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, STEP[0] * frame + 1, STEP[1] * frame, 0, 1];

function Picture(props: { children: unknown }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      <Scene3D width={128} height={96} camera={{ position: [0, 0, 7], target: [0, 0, 0] }} antialias={2} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        {props.children}
      </Scene3D>
    </AbsoluteFill>
  );
}

function Baked() {
  const lines = useBake("lines");
  const frame = useCurrentFrame();
  return (
    <Picture>
      <Mesh geometry="box" args={[0.6, 0.6, 0.6]} position={[-1, -1, 0]} instances={lines.instances("lines", frame(), { colors: COLORS })} />
      <Mesh geometry="sphere" args={[0.4]} position={[1, -1, 0]} baked={lines.transform("lines", 1, frame())} />
      <Mesh geometry="box" baked={null} />
    </Picture>
  );
}

function Written() {
  const frame = useCurrentFrame();
  const boxes = () => COLORS.map((_, item) => at(item, frame()));
  return (
    <Picture>
      <Mesh geometry="box" args={[0.6, 0.6, 0.6]} instances={{ matrices: boxes(), colors: COLORS }} />
      <Mesh geometry="sphere" args={[0.4]} position={[lifted(frame())[12], lifted(frame())[13], 0]} />
    </Picture>
  );
}

const size = { width: 128, height: 96, fps: 30, durationInFrames: 140 };

mount(() => (
  <>
    <Composition id="baked" {...size} component={Baked} bakes={{ lines: { kind: "lines", tag: "draw", count: 3, step: [STEP[0], STEP[1], 0] } }} />
    <Composition id="written" {...size} component={Written} />
  </>
));
