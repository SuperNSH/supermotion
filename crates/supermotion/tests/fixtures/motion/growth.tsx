import { mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
  differentialGrowth,
  lSystem,
  lightning,
  pathBounds,
  pathLength,
  spaceColonization,
  type PathData,
} from "supermotion";

const BOX = { width: 200, height: 200 };

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion growth: ${what}`);
}

function near(a: number, b: number, within = 1e-6): boolean {
  return Math.abs(a - b) < within;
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

const text = (path: unknown) => JSON.stringify(path);
const segments = (path: PathData) => path.reduce((sum, sub) => sum + sub.curves.length, 0);
const KOCH = { axiom: "F", rules: { F: "F+F--F+F" }, angle: 60, step: 9 };

function systems(): void {
  const koch = lSystem({ ...KOCH, iterations: 2 });
  check(segments(koch) === 16 && koch.length === 1, "Koch iteration 2 is one line of 16 segments");
  check(near(pathLength(koch), 16 * 9), "each segment is one step");
  const end = koch[0].curves[15];
  check(near(end[4], 81) && near(end[5], 0), "Koch ends three thirds to the right");
  const turn = lSystem({ axiom: "F+F", rules: {}, iterations: 0, angle: 90, step: 10 })[0].curves[1];
  check(near(turn[4], 10) && near(turn[5], 10), "+ turns clockwise on screen");
  const fork = lSystem({ axiom: "F[-F]+FfF", rules: {}, iterations: 0, angle: 90, step: 10 });
  check(fork.length === 3 && segments(fork) === 4, "a bracket returns and f jumps");
  check(near(fork[1].x, 10) && near(fork[1].y, 0), "the second branch starts at the fork");
  const bush = (seed: number) =>
    lSystem({ axiom: "F", rules: { F: ["F[+F]F", "F[-F]F"] }, iterations: 4, angle: 25, step: 4, seed });
  check(text(bush(1)) === text(bush(1)), "the same seed gives the same plant");
  check(text(bush(1)) !== text(bush(2)), "another seed gives another plant");
}

function bolts(): void {
  const from = { x: 100, y: 10 };
  const to = { x: 100, y: 190 };
  const bolt = lightning(from, to, { seed: 4, detail: 5, branches: 3 });
  const main = bolt[0];
  check(bolt.length === 4 && main.curves.length === 32, "a main bolt of 32 segments and three branches");
  check(main.x === 100 && main.y === 10, "starts at from");
  check(near(main.curves[31][4], 100) && near(main.curves[31][5], 190), "ends at to");
  check(main.curves.some((c) => Math.abs(c[4] - 100) > 3), "it is jagged");
  const joints = main.curves.map((c) => `${c[4]},${c[5]}`);
  check(bolt.slice(1).every((sub) => joints.includes(`${sub.x},${sub.y}`)), "branches leave the main bolt");
  check(text(bolt) === text(lightning(from, to, { seed: 4, detail: 5, branches: 3 })), "same seed, same bolt");
  check(text(bolt) !== text(lightning(from, to, { seed: 5, detail: 5, branches: 3 })), "other seed, other bolt");
  check(lightning(from, to, { branches: 0 }).length === 1, "no branches");
}

function veins(): void {
  const grow = (seed: number) => spaceColonization({ box: BOX, attractors: 200, roots: [{ x: 100, y: 200 }], seed });
  const tree = grow(1);
  check(text(tree) === text(grow(1)), "same seed, same tree");
  check(text(tree) !== text(grow(2)), "other seed, other tree");
  const bounds = pathBounds(tree);
  check(bounds.width > 150 && bounds.height > 150, `the tree fills the box, got ${bounds.width} x ${bounds.height}`);
  check(tree[0].x === 100 && tree[0].y === 200, "growth starts at the root");
  const reached = new Set(["100,200"]);
  for (const sub of tree) {
    check(reached.has(`${sub.x},${sub.y}`), "every branch starts on wood that already grew");
    for (const c of sub.curves) reached.add(`${c[4]},${c[5]}`);
  }
  const straight = spaceColonization({ box: BOX, attractors: [{ x: 100, y: 20 }], roots: [{ x: 100, y: 180 }] });
  check(straight.length === 1 && near(pathBounds(straight).width, 0) && pathBounds(straight).height > 120, "one target");
  const pair = [{ x: 40, y: 100 }, { x: 160, y: 100 }];
  check(spaceColonization({ box: BOX, attractors: pair, roots: [{ x: 100, y: 100 }] }).length === 2, "opposite pulls");
}

function coral(): void {
  const start = "M 130 100 A 30 30 0 1 1 70 100 A 30 30 0 1 1 130 100 Z";
  const grow = (seed: number) => differentialGrowth({ start, iterations: 120, snapshots: 4, seed });
  const shots = grow(1);
  check(shots.length === 4 && shots.every((shot) => shot.length === 1 && shot[0].closed), "four closed outlines");
  check(near(pathLength(shots[0]), pathLength(start), 2), "the first snapshot is the start");
  const lengths = shots.map((shot) => pathLength(shot));
  check(lengths.every((length, i) => i === 0 || length > lengths[i - 1]), `it keeps growing, got ${lengths}`);
  check(text(shots) === text(grow(1)), "same seed, same growth");
  check(text(shots) !== text(grow(2)), "other seed, other growth");
  const line = differentialGrowth({ start: "M 20 100 L 180 100", iterations: 40, snapshots: 1 });
  check(line.length === 1 && !line[0][0].closed && line[0][0].x === 20, "an open line keeps its ends");
}

function refusals(): void {
  refuses(
    () => lSystem({ ...KOCH, axiom: "F".repeat(100001), iterations: 0 }),
    "lSystem: segments must be at most 100000, got more",
  );
  refuses(() => lSystem({ ...KOCH, iterations: 9 }), "lSystem: symbols must be at most 500000, got more");
  refuses(
    () => lSystem({ axiom: "F", rules: { F: "++++++++F" }, iterations: 101, angle: 1, step: 1 }),
    "lSystem: iterations must be a whole number from 0 to 100, got 101",
  );
  refuses(() => lSystem({ ...KOCH, iterations: 1, step: 0 }), "lSystem: step must be a positive number, got 0");
  refuses(() => lSystem({ ...KOCH, axiom: "]", iterations: 0 }), "lSystem: ] has no matching [");
  refuses(
    () => lightning({ x: 0, y: 0 }, { x: 0, y: 1 }, { detail: 11 }),
    "lightning: detail must be a whole number from 1 to 10, got 11",
  );
  refuses(
    () => spaceColonization({ box: BOX, attractors: 2001, roots: [{ x: 0, y: 0 }] }),
    "spaceColonization: attractors must be a whole number from 1 to 2000, got 2001",
  );
  refuses(
    () => spaceColonization({ box: BOX, attractors: 5, roots: [] }),
    "spaceColonization: roots must hold from 1 to 100 points, got 0",
  );
  refuses(
    () => differentialGrowth({ start: "M 0 0 L 9 0", iterations: 601, snapshots: 1 }),
    "differentialGrowth: iterations must be a whole number from 0 to 600, got 601",
  );
  refuses(
    () => differentialGrowth({ start: "M 0 0 L 9 0", iterations: 1, snapshots: 0 }),
    "differentialGrowth: snapshots must be a whole number from 1 to 100, got 0",
  );
}

function Scene() {
  systems();
  bolts();
  veins();
  coral();
  refusals();
  return <AbsoluteFill />;
}

mount(() => <Composition id="growth" width={200} height={200} fps={30} durationInFrames={1} component={Scene} />);
