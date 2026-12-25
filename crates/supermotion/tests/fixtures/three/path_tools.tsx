import { mount, View } from "nsh";
import { composeMatrix, Composition, pathInstances, pointOnPath3, type Vec3 } from "supermotion";

const failures: string[] = [];

function check(what: string, got: number[], want: number[]) {
  if (got.length !== want.length || got.some((v, i) => !(Math.abs(v - want[i]) < 1e-9))) failures.push(`${what}: ${JSON.stringify(got)}`);
}

function fails(what: string, run: () => unknown) {
  try {
    run();
    failures.push(`${what}: no error`);
  } catch (error) {
    const message = (error as Error).message;
    if (!message.startsWith(what)) failures.push(`${what}: ${message}`);
  }
}

const position = (m: number[]) => m.slice(12, 15);
const along = (m: number[]) => m.slice(0, 3);
const up = (m: number[]) => m.slice(4, 7);
const dot = (a: number[], b: number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

function smooth(what: string, path: Vec3[], closed = false) {
  const ups = pathInstances(path, { count: 400, closed }).matrices.map(up);
  if (closed) ups.push(ups[0]);
  const worst = Math.min(...ups.slice(1).map((v, i) => dot(v, ups[i])));
  if (!(worst > 0.99)) failures.push(`${what}: up turns at once, dot ${worst}`);
}

function Checks() {
  const uneven = pathInstances([[0, 0, 0], [0.5, 0, 0], [4, 0, 0]], { count: 5 }).matrices;
  check("even arc spacing", uneven.flatMap(position), [0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0, 0]);
  check("a path along x turns nothing", uneven[3].slice(0, 12), [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]);

  const step: Vec3[] = [[0, 0, 0], [2, 0, 0], [2, 2, 0], [4, 2, 0]];
  const [, rising, level] = pathInstances(step, { count: 4, offset: 1 / 12 }).matrices;
  check("x follows the rising part", along(rising), [0, 1, 0]);
  check("up on the rising part", up(rising), [-1, 0, 0]);
  check("up after the rise", up(level), [0, 1, 0]);
  smooth("a nearly vertical wiggle", [[0, 0, 0], [0.001, 1, 0], [0, 2, 0], [-0.001, 3, 0]]);
  check("straight up", up(pathInstances([[0, 0, 0], [0, 3, 0]], { count: 1 }).matrices[0]), [-1, 0, 0]);
  const skew: Vec3[] = [];
  for (let i = 0; i < 200; i++) {
    const a = (i / 200) * Math.PI * 2;
    skew.push([Math.cos(a) * 3, Math.sin(a * 2) * 1.5, Math.sin(a) * 3]);
  }
  smooth("no jump where a closed path joins", skew, true);

  for (const t of [0, 0.25, 0.5, 0.9, 1]) {
    const bent: Vec3[] = [[0, 0, 0], [1, 1, 1], [-1, 2, 0], [0, 2, -2]];
    const place = pointOnPath3(bent, t);
    const [made] = pathInstances(bent, { count: 1, offset: t }).matrices;
    check(`rotation matches position and axes at ${t}`, composeMatrix(place), made);
  }
  check("t is a fraction of length", pointOnPath3(step, 0.5).position, [2, 1, 0]);
  check("straight down", along(composeMatrix(pointOnPath3([[0, 3, 0], [0, 0, 0]], 0.5))), [0, -1, 0]);
  check("t is held to the path", pointOnPath3(step, 2).position, [4, 2, 0]);

  const square: Vec3[] = [[0, 0, 0], [4, 0, 0], [4, 0, 4], [0, 0, 4]];
  check("closed counts the last side", pathInstances(square, { count: 4, closed: true }).matrices.flatMap(position), square.flat());
  check("spacing is a distance", pathInstances(step, { count: 3, spacing: 1.5 }).matrices.flatMap(position), [0, 0, 0, 1.5, 0, 0, 2, 1, 0]);
  check("places past the end come round", pathInstances(step, { count: 2, spacing: 7 }).matrices.flatMap(position), [0, 0, 0, 1, 0, 0]);
  check("offset wraps", position(pathInstances(step, { count: 1, offset: -0.25 }).matrices[0]), [2.5, 2, 0]);
  check("scale", pathInstances(step, { count: 1, scale: [2, 3, 4] }).matrices[0].filter((_, i) => i % 5 === 0), [2, 3, 4, 1]);

  fails("pointOnPath3: path", () => pointOnPath3([[1, 1, 1], [1, 1, 1]], 0));
  fails("pointOnPath3: t", () => pointOnPath3(step, NaN));
  fails("pathInstances: count", () => pathInstances(step, { count: 0 }));
  fails("pathInstances: spacing", () => pathInstances(step, { count: 2, spacing: 0 }));

  if (failures.length > 0) throw new Error(failures.join("\n"));
  return <View style={{ width: 16, height: 16 }} />;
}

mount(() => <Composition id="paths" width={16} height={16} fps={30} durationInFrames={1} component={Checks} />);
