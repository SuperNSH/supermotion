import { mount } from "nsh";
import {
  AbsoluteFill,
  cancelRender,
  Composition,
  HatchFill,
  hatchPath,
  makeRect,
  parsePath,
  pathBounds,
  roughenPath,
  stampsAlong,
  type PathData,
} from "supermotion";

const CUP = "M 0 0 H 30 V 60 H 70 V 0 H 100 V 100 H 0 Z";

function check(ok: boolean, label: string): void {
  if (!ok) cancelRender(label);
}

function throws(action: () => unknown, message: string): void {
  try {
    action();
  } catch (error) {
    check(String(error).includes(message), `the error ${String(error)} does not mention ${message}`);
    return;
  }
  cancelRender(`nothing refused: ${message}`);
}

function ends(path: PathData): number[][] {
  return path.map((sub) => [sub.x, sub.y, sub.curves[sub.curves.length - 1][4], sub.curves[sub.curves.length - 1][5]]);
}

function insideCup(x: number, y: number): boolean {
  const slack = 1e-6;
  const inBox = x >= -slack && x <= 100 + slack && y >= -slack && y <= 100 + slack;
  return inBox && !(x > 30 + slack && x < 70 - slack && y < 60 - slack);
}

function checks(): void {
  const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  const options = { angle: 30, spacing: 8, seed: 1 };
  const hatch = hatchPath(CUP, options);
  check(hatch.length > 10, `the hatch has ${hatch.length} lines`);
  check(same(hatch, hatchPath(parsePath(CUP), { ...options })), "the same seed gives the same hatch");
  check(!same(hatch, hatchPath(CUP, { ...options, seed: 2 })), "another seed gives another hatch");
  for (const [x0, y0, x1, y1] of ends(hatch)) {
    for (let step = 0; step <= 50; step++) {
      const x = x0 + ((x1 - x0) * step) / 50;
      const y = y0 + ((y1 - y0) * step) / 50;
      check(insideCup(x, y), `the hatch leaves the shape at ${x}, ${y}`);
    }
  }
  const level = ends(hatchPath(CUP, { angle: 0, spacing: 20 }));
  check(level.length === 8, `5 rows, 3 of them cut in two, make 8 lines, got ${level.length}`);
  check(Math.abs(level[1][1] - level[0][1]) < 1e-9 && level[0][2] === 30 && level[1][0] === 70, "the notch splits a row");

  const stamps = stampsAlong("M 0 0 L 100 0 L 100 50", { spacing: 30 });
  check(stamps.length === 6, `6 stamps on 150 px, got ${stamps.length}`);
  check(Math.abs(stamps[4].x - 100) < 1e-6 && Math.abs(stamps[4].y - 20) < 1e-6, "a stamp turns the corner");
  check(Math.abs(stamps[4].angle - 90) < 1e-6, `a stamp takes the tangent, got ${stamps[4].angle}`);
  check(stampsAlong(makeRect({ x: 0, y: 0, width: 20, height: 20 }), { spacing: 20 }).length === 4, "a closed path is not stamped twice at its start");

  const zigzag = "M 0 0" + Array.from({ length: 200 }, (_, i) => ` L ${(i + 1) * 60} ${((i + 1) % 2) * 80}`).join("");
  check(stampsAlong(zigzag, { spacing: 5 }).length === 4001, "a long contour is stamped all the way");

  const square = makeRect({ x: 0, y: 0, width: 100, height: 100 });
  const rough = roughenPath(square, { amount: 3, seed: 2 });
  check(same(rough, roughenPath(square, { amount: 3, seed: 2 })), "the same seed gives the same outline");
  check(!same(rough, roughenPath(square, { amount: 3, seed: 3 })), "another seed gives another outline");
  check(rough.length === 1 && rough[0].closed, "a closed path stays closed");
  const last = rough[0].curves[rough[0].curves.length - 1];
  check(last[4] === rough[0].x && last[5] === rough[0].y, "the roughened loop meets itself");
  const bounds = pathBounds(rough);
  check(bounds.x >= -3 && bounds.y >= -3 && bounds.width <= 106 && bounds.height <= 106, "no point moves past amount");
  check(!same(pathBounds(roughenPath(square, { amount: 3, seed: 2 })), pathBounds(square)), "the outline does move");

  throws(() => hatchPath(CUP, { spacing: 0 }), "hatchPath: spacing must be above 0, got 0");
  throws(() => hatchPath(CUP, { seed: -1 }), "hatchPath: seed must be an integer");
  throws(() => hatchPath(CUP, { spacing: 0.01 }), "hatchPath: spacing 0.01 makes more than 5000 lines");
  throws(() => stampsAlong(CUP, { spacing: Number.NaN }), "stampsAlong: spacing must be above 0, got NaN");
  throws(() => roughenPath(CUP, { amount: -1 }), "roughenPath: amount must be at least 0, got -1");
}

function Scene() {
  checks();
  return (
    <AbsoluteFill>
      <HatchFill d={CUP} angle={0} spacing={10} stroke="#ff0000" />
      <HatchFill d={() => "M 120 0 H 140 V 10 H 120 Z"} angle={0} spacing={10} stroke="#ff0000" />
      <HatchFill d="M 120 20 H 130 V 30 H 120 Z" spacing={400} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="hatch" width={140} height={100} fps={30} durationInFrames={1} component={Scene} />);
