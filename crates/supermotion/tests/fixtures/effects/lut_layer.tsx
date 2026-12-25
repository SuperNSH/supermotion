import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, type Effect } from "supermotion";

function cube(size: number, level: (value: number) => number): string {
  const rows = [`LUT_3D_SIZE ${size}`];
  for (let b = 0; b < size; b++) {
    for (let g = 0; g < size; g++) {
      for (let r = 0; r < size; r++) rows.push([r, g, b].map((v) => level(v / (size - 1))).join(" "));
    }
  }
  return rows.join("\n");
}

const INVERT = cube(17, (value) => 1 - value);

const IDENTITY = cube(33, (value) => value);

function Step(props: { chain: readonly Effect[]; linear?: boolean }) {
  return (
    <Effects linear={props.linear} chain={props.chain}>
      <View style={{ position: "absolute", left: 0, top: 0, width: 200, height: 100, backgroundColor: "#000000" }} />
      <View style={{ position: "absolute", left: 100, top: 0, width: 100, height: 100, backgroundColor: "#ffffff" }} />
    </Effects>
  );
}

function Turned(props: { transform: string; split?: number }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
      <View style={{ position: "absolute", left: 40, top: 20, width: 120, height: 60, transform: props.transform }}>
        <Effects split={props.split} chain={[Fx.lut({ cube: IDENTITY })]}>
          <View style={{ width: 120, height: 20, backgroundColor: "#808080" }} />
        </Effects>
      </View>
    </AbsoluteFill>
  );
}

const CASES = {
  "blur-lut": () => <Step chain={[Fx.blur(6), Fx.lut({ cube: INVERT })]} />,
  "blur-lut-linear": () => <Step linear chain={[Fx.blur(6), Fx.lut({ cube: INVERT })]} />,
  rotated: () => <Turned transform="rotate(10deg)" />,
  scaled: () => <Turned transform="scale(0.77)" />,
  split: () => <Turned transform="rotate(10deg)" split={0.5} />,
};

mount(() =>
  Object.entries(CASES).map(([id, Case]) => (
    <Composition key={id} id={id} width={200} height={100} fps={30} durationInFrames={1} component={Case} />
  )),
);
