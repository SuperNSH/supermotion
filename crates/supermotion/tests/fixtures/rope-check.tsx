import { mount, Text } from "nsh";
import { AbsoluteFill, catenary, Composition, parsePath, ropePath } from "supermotion";

const failures: string[] = [];
const ok = (name: string, value: boolean) => {
  if (!value) failures.push(name);
};
const close = (name: string, actual: number, expected: number, tolerance = 1e-9) =>
  ok(`${name}: ${actual} != ${expected}`, Math.abs(actual - expected) <= tolerance);
const message = (run: () => unknown): string => {
  try {
    run();
    return "accepted";
  } catch (error) {
    return (error as Error).message;
  }
};
const length = (points: number[][]) =>
  points.slice(1).reduce((sum, p, i) => sum + Math.hypot(...p.map((value, axis) => value - points[i][axis])), 0);
const same = (name: string, actual: unknown, expected: unknown) =>
  ok(`${name}: ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`, JSON.stringify(actual) === JSON.stringify(expected));

const spans: { name: string; a: [number, number, number]; b: [number, number, number]; length: number }[] = [
  { name: "level", a: [-2, 3, 0], b: [2, 3, 0], length: 5 },
  { name: "sloped", a: [0, 1, 1], b: [3, 4, -1], length: 6 },
  { name: "steep", a: [0, 0, 0], b: [0.5, 4, 0], length: 4.5 },
  { name: "vertical", a: [1, 5, 2], b: [1, 2, 2], length: 4 },
  { name: "nearly taut", a: [0, 0, 0], b: [4, 0, 0], length: 4.000001 },
];
for (const span of spans) {
  const points = catenary(span.a, span.b, { length: span.length, segments: 2000 });
  same(`${span.name} count`, points.length, 2001);
  same(`${span.name} first`, points[0], span.a);
  same(`${span.name} last`, points[2000], span.b);
  close(`${span.name} length`, length(points), span.length, 1e-4);
}

const level = catenary([-2, 3, 0], [2, 3, 0], { length: 5, segments: 20 });
ok("3d hangs toward -y", level[10][1] < 3 - 1);
close("level middle x", level[10][0], 0);
close("level symmetric", level[5][1], level[15][1]);
const screen = catenary([100, 100], [500, 100], { length: 500, segments: 20 });
ok("2d hangs down the screen", screen[10].length === 2 && screen[10][1] > 200);
const low = catenary([1, 5, 2], [1, 2, 2], { length: 4, segments: 8 });
close("vertical lowest", Math.min(...low.map((p) => p[1])), 1.5);

same("too short is straight", catenary([0, 0, 0], [4, 2, 0], { length: 1, segments: 4 }), [
  [0, 0, 0],
  [1, 0.5, 0],
  [2, 1, 0],
  [3, 1.5, 0],
  [4, 2, 0],
]);

const swung = (time: number) =>
  catenary([-2, 3, 0], [2, 3, 0], { length: 5, segments: 20, swing: { amplitude: 0.5, frequency: 1, decay: 1, time } });
same("swing starts at rest", swung(0), level);
same("swing before zero rests", swung(-3), level);
close("swing sways across the span", swung(0.25)[10][2], 0.5 * Math.exp(-0.25));
close("swing keeps height", swung(0.25)[10][1], level[10][1]);
same("swing keeps the ends", [swung(0.25)[0], swung(0.25)[20]], [level[0], level[20]]);
const flat = catenary([0, 0], [100, 0], { length: 130, segments: 2, swing: { amplitude: 10, frequency: 1, time: 0.25 } });
close("2d swing is sideways", flat[1][0], 60);

same("path text", ropePath([[0, 0], [10.5, 4], [20, 0]]), "M 0 0 L 10.5 4 L 20 0");
ok("path parses", parsePath(ropePath(screen)).length === 1);

same("length error", message(() => catenary([0, 0], [1, 0], { length: -1, segments: 4 })), "catenary: length must be above 0, got -1");
same("segments error", message(() => catenary([0, 0], [1, 0], { length: 2, segments: 0 })), "catenary: segments must be a whole number from 1 to 10000, got 0");
same("end error", message(() => catenary([0, NaN], [1, 0], { length: 2, segments: 4 })), "catenary: a must be 2 or 3 finite numbers, got [0, NaN]");
same("mixed error", message(() => catenary([0, 0], [1, 0, 0] as never, { length: 2, segments: 4 })), "catenary: a has 2 numbers and b has 3");
same("swing error", message(() => catenary([0, 0], [1, 0], { length: 2, segments: 4, swing: { amplitude: 1, frequency: 1, time: Infinity } })), "catenary: swing.time must be a finite number, got Infinity");
same("path error", message(() => ropePath([[0, 0]])), "ropePath: needs 2 or more points, got 1");

mount(() => (
  <Composition id="rope" width={320} height={180} fps={30} durationInFrames={2} component={() => (
    <AbsoluteFill>
      <Text>{failures.length === 0 ? "ok" : failures.join("\n")}</Text>
    </AbsoluteFill>
  )} />
));
