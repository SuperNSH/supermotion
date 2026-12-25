import { AbsoluteFill, Composition, CustomMesh3D, Light, Mesh, Points3D, Scene3D, useBake, useCurrentFrame } from "supermotion";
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

const dot = (x: number, y: number, color: string) => ({ left: 64 + x * 24, top: 40 + y * 12, width: 10, height: 10, backgroundColor: color });

function Placed() {
  const rows = useBake("lines").useTrack("lines");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      {COLORS.map((color, item) => (
        <AbsoluteFill
          style={() => {
            const row = rows(frame() * 1.5 - 2)[item];
            return row ? dot(row[0], row[1], color) : { display: "none" };
          }}
        />
      ))}
    </AbsoluteFill>
  );
}

function PlacedByHand() {
  const frame = useCurrentFrame();
  const held = () => Math.min(Math.max(frame() * 1.5 - 2, 0), 139);
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      {COLORS.map((color, item) => (
        <AbsoluteFill style={() => dot(STEP[0] * held(), STEP[1] * held() + item, color)} />
      ))}
    </AbsoluteFill>
  );
}

const material = { color: "#38bdf8", side: "double", roughness: 0.6 } as const;

function Sheet() {
  const lines = useBake("lines");
  const frame = useCurrentFrame();
  const corners = () => lines.points("sheet", frame() * 1.5 - 2);
  return (
    <Picture>
      <CustomMesh3D positions={corners()} indices={lines.indices("mesh")} material={material} />
      <Points3D positions={corners()} colors={["#f97316", "#a3e635", "#ffffff", "#f87171"]} size={0.3} position={[0, 0, 0.5]} />
    </Picture>
  );
}

function SheetByHand() {
  const frame = useCurrentFrame();
  const held = () => Math.min(Math.max(frame() * 1.5 - 2, 0), 139);
  const corners = (): [number, number, number][] => [
    [-1, -1, 0],
    [1, -1, 0],
    [1, 1 + STEP[1] * held(), 0],
    [-1, 1, 0],
  ];
  return (
    <Picture>
      <CustomMesh3D positions={corners()} indices={Math.floor(held()) < 20 ? [0, 1, 2, 0, 2, 3] : [0, 1, 2, 0, 0, 0]} material={material} />
      <Points3D positions={corners()} colors={["#f97316", "#a3e635", "#ffffff", "#f87171"]} size={0.3} position={[0, 0, 0.5]} />
    </Picture>
  );
}

const size = { width: 128, height: 96, fps: 30, durationInFrames: 140 };

mount(() => (
  <>
    <Composition id="baked" {...size} component={Baked} bakes={{ lines: { kind: "lines", tag: "draw", count: 3, step: [STEP[0], STEP[1], 0] } }} />
    <Composition id="written" {...size} component={Written} />
    <Composition id="placed" {...size} component={Placed} bakes={{ lines: { kind: "lines", tag: "draw", count: 3, step: [STEP[0], STEP[1], 0] } }} />
    <Composition id="placed-written" {...size} component={PlacedByHand} />
    <Composition id="sheet" {...size} component={Sheet} bakes={{ lines: { kind: "lines", tag: "draw", count: 3, step: [STEP[0], STEP[1], 0], sheet: true } }} />
    <Composition id="sheet-written" {...size} component={SheetByHand} />
  </>
));
