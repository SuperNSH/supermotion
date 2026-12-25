import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx } from "supermotion";

function spikes(size: number, red: number, green: number, blue: number): string {
  const rows = [`LUT_3D_SIZE ${size}`];
  for (let b = 0; b < size; b++) {
    for (let g = 0; g < size; g++) {
      for (let r = 0; r < size; r++) rows.push(`${r === red ? 1 : 0} ${g === green ? 1 : 0} ${b === blue ? 1 : 0}`);
    }
  }
  return rows.join("\n");
}

const SMALL = spikes(17, 4, 12, 7);
const MEDIUM = spikes(33, 8, 24, 13);
const LARGE = spikes(65, 17, 47, 26);

function Graded(props: { cube: string; left: number; width: number; color: string }) {
  return (
    <Effects chain={[Fx.lut({ cube: props.cube })]} style={{ position: "absolute", left: props.left, top: 0, width: props.width, height: 100 }}>
      <View style={{ position: "absolute", left: 0, top: 0, width: props.width, height: 100, backgroundColor: props.color }} />
    </Effects>
  );
}

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Graded cube={SMALL} left={0} width={200} color="rgb(64, 191, 111)" />
      <Graded cube={MEDIUM} left={200} width={300} color="rgb(64, 191, 104)" />
      <Graded cube={LARGE} left={500} width={600} color="rgb(68, 187, 104)" />
      <Graded cube={MEDIUM} left={1100} width={100} color="rgb(64, 191, 104)" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="lut-sharp" width={1200} height={200} fps={30} durationInFrames={4} component={Scene} />);
