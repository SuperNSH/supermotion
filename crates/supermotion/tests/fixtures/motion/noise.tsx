import { mount } from "nsh";
import { AbsoluteFill, Composition, curlNoise2D, curlNoise3D, fieldOf, noise3D, worley2D, type FieldSpec } from "supermotion";

const STEP = 1e-3;

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion noise: ${what}`);
}

function refuses(run: () => unknown, message: string): void {
  let found = "no error";
  try {
    run();
  } catch (error) {
    found = (error as Error).message;
  }
  check(found === message, `expected "${message}", got "${found}"`);
}

function curls(): void {
  let strongest = 0;
  for (let i = 0; i < 200; i++) {
    const x = i * 0.37 - 31.3;
    const y = i * -0.53 + 17.9;
    const z = i * 0.11 - 4.2;
    const flat = (px: number, py: number) => curlNoise2D(px, py, { z, seed: "a" });
    const spread = (flat(x + STEP, y).x - flat(x - STEP, y).x + flat(x, y + STEP).y - flat(x, y - STEP).y) / (2 * STEP);
    check(Math.abs(spread) < 1e-3, `curlNoise2D diverges by ${spread} at ${x}, ${y}`);
    const spread3 =
      (curlNoise3D(x + STEP, y, z, 7).x -
        curlNoise3D(x - STEP, y, z, 7).x +
        curlNoise3D(x, y + STEP, z, 7).y -
        curlNoise3D(x, y - STEP, z, 7).y +
        curlNoise3D(x, y, z + STEP, 7).z -
        curlNoise3D(x, y, z - STEP, 7).z) /
      (2 * STEP);
    check(Math.abs(spread3) < 1e-3, `curlNoise3D diverges by ${spread3} at ${x}, ${y}, ${z}`);
    strongest = Math.max(strongest, Math.abs(flat(x, y).x), Math.abs(curlNoise3D(x, y, z, 7).z));
  }
  check(strongest > 0.5, `the curl is nearly still: ${strongest}`);
  const h = 1e-4;
  const along = (noise3D(0.3, 0.6 + h, 0, 5) - noise3D(0.3, 0.6 - h, 0, 5)) / (2 * h);
  check(curlNoise2D(0.3, 0.6, { seed: 5 }).x === along, "curlNoise2D is the turned gradient of noise3D");
  check(curlNoise2D(0.3, 0.6, { seed: "a" }).x !== curlNoise2D(0.3, 0.6, { seed: "b" }).x, "curlNoise2D follows its seed");
}

function cells(): void {
  let moved = false;
  for (let i = 0; i < 400; i++) {
    const x = i * 0.173 - 33.1;
    const y = i * -0.097 + 11.4;
    const here = worley2D(x, y, "a");
    const near = worley2D(x + 0.01, y, "a");
    check(here.f1 >= 0 && here.f1 <= here.f2, `worley2D f1 ${here.f1} is not below f2 ${here.f2}`);
    check(Math.abs(near.f1 - here.f1) <= 0.01 + 1e-12, `worley2D f1 jumps at ${x}, ${y}`);
    check(Math.abs(near.f2 - here.f2) <= 0.01 + 1e-12, `worley2D f2 jumps at ${x}, ${y}`);
    check(Number.isInteger(here.id), `worley2D id ${here.id} is not a whole number`);
    check(worley2D(x, y, "a").f1 === here.f1, "worley2D repeats");
    moved = moved || worley2D(x, y, "b").f1 !== here.f1;
  }
  check(moved, "worley2D follows its seed");
}

function fields(): void {
  const vortex = fieldOf([{ type: "vortex", x: 100, y: 100, strength: 10, radius: 100 }]);
  const east = vortex(150, 100, 0, 0);
  const south = vortex(100, 150, 0, 0);
  check(east.x === 0 && east.y === 5 && east.z === 0, `a vortex east of its centre pushes down, got ${east.x}, ${east.y}`);
  check(south.x === -5 && south.y === 0, `a vortex south of its centre pushes left, got ${south.x}, ${south.y}`);
  check(vortex(250, 100, 0, 0).y === 0 && vortex(100, 100, 0, 0).y === 0, "a vortex is still past its radius and at its centre");
  const pull = fieldOf([{ type: "point", x: 0, y: 0, z: 0, strength: 8, radius: 20 }]);
  check(pull(10, 0, 0, 0).x === -4, "a positive point pulls");
  check(pull(0, 0, -10, 0).z === 4, "a point pulls along z");
  const push = fieldOf([{ type: "point", x: 0, y: 0, strength: -8, radius: 20 }]);
  check(push(10, 0, 0, 0).x === 4, "a negative point pushes");
  const wind = fieldOf([{ type: "wind", x: 3, y: -2 }, { type: "wind", x: 1, y: 1, z: 6 }])(9, 9, 9, 9);
  check(wind.x === 4 && wind.y === -1 && wind.z === 6, "winds add up");
  const swirl = fieldOf([{ type: "noise", scale: 0.01, strength: 40, speed: 0.5, seed: "a" }])(120, 340, 9, 3);
  const curl = curlNoise2D(120 * 0.01, 340 * 0.01, { z: 3 * 0.5, seed: "a" });
  check(swirl.x === curl.x * 40 && swirl.y === curl.y * 40 && swirl.z === 0, "a noise field is scaled curl noise");
}

function refusals(): void {
  refuses(() => curlNoise2D(NaN, 0), "curlNoise2D: x must be a finite number, got NaN");
  refuses(() => curlNoise3D(0, 0, Infinity), "curlNoise3D: z must be a finite number, got Infinity");
  refuses(() => worley2D(0, 0, -1), "worley2D: seed must be an integer from 0 to 4294967295, got -1");
  refuses(
    () => fieldOf([{ type: "vortex", x: 0, y: 0, strength: 1, radius: 0 }]),
    "fieldOf: specs[0].radius must be a positive number, got 0",
  );
  refuses(() => fieldOf([{ type: "wind", x: 0, y: NaN }]), "fieldOf: specs[0].y must be a finite number, got NaN");
  refuses(
    () => fieldOf([{ type: "gust" } as unknown as FieldSpec]),
    'fieldOf: specs[0].type must be "wind", "noise", "vortex" or "point", got gust',
  );
}

function Scene() {
  curls();
  cells();
  fields();
  refusals();
  return <AbsoluteFill style={{ backgroundColor: "#000000" }} />;
}

mount(() => <Composition id="noise" width={16} height={16} fps={30} durationInFrames={1} component={Scene} />);
