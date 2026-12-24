import { mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
  createRandom,
  curlNoise2D,
  curlNoise3D,
  fbm,
  fieldOf,
  noise2D,
  noise3D,
  type FbmOptions,
  type FieldSpec,
  type Seed,
} from "supermotion";

type Props = {
  randoms: [Seed, number[]][];
  noise2d: [number, number, number, number][];
  noise3d: [number, number, number, number, number][];
  fbm: [number, number, FbmOptions, number][];
  curl2d: [number, number, number, Seed, number[]][];
  curl3d: [number, number, number, Seed, number[]][];
  fields: [FieldSpec[], [number, number, number, number, number[]][]][];
};

function same(found: number[], wanted: number[], what: string): void {
  if (found.length !== wanted.length || found.some((value, i) => value !== wanted[i])) {
    throw new Error(`motion parity: ${what}: TSX [${found.join(", ")}], Rust [${wanted.join(", ")}]`);
  }
}

function Scene(props: Props) {
  if (props.noise2d.length === 0 || props.fields.length === 0) throw new Error("motion parity: no values were passed");
  for (const [seed, wanted] of props.randoms) {
    const random = createRandom(seed);
    same(wanted.map(() => random.next()), wanted, `random ${seed}`);
  }
  for (const [x, y, seed, wanted] of props.noise2d) same([noise2D(x, y, seed)], [wanted], `noise2D(${x}, ${y}, ${seed})`);
  for (const [x, y, z, seed, wanted] of props.noise3d) {
    same([noise3D(x, y, z, seed)], [wanted], `noise3D(${x}, ${y}, ${z}, ${seed})`);
  }
  for (const [x, y, options, wanted] of props.fbm) same([fbm(x, y, options)], [wanted], `fbm(${x}, ${y})`);
  for (const [x, y, z, seed, wanted] of props.curl2d) {
    const at = curlNoise2D(x, y, { z, seed });
    same([at.x, at.y], wanted, `curlNoise2D(${x}, ${y}, ${z}, ${seed})`);
  }
  for (const [x, y, z, seed, wanted] of props.curl3d) {
    const at = curlNoise3D(x, y, z, seed);
    same([at.x, at.y, at.z], wanted, `curlNoise3D(${x}, ${y}, ${z}, ${seed})`);
  }
  for (const [specs, samples] of props.fields) {
    const field = fieldOf(specs);
    for (const [x, y, z, time, wanted] of samples) {
      const at = field(x, y, z, time);
      same([at.x, at.y, at.z], wanted, `field ${specs.map((spec) => spec.type).join("+")} at ${x}, ${y}, ${z}, ${time}`);
    }
  }
  return <AbsoluteFill style={{ backgroundColor: "#000000" }} />;
}

mount(() => <Composition id="parity" width={16} height={16} fps={30} durationInFrames={1} component={Scene} />);
