import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, shatter, type ShatterOptions, type Vec2 } from "supermotion";

const failures: string[] = [];
const ok = (name: string, value: boolean) => {
  if (!value) failures.push(name);
};
const message = (run: () => unknown): string => {
  try {
    run();
    return "accepted";
  } catch (error) {
    return (error as Error).message;
  }
};
const same = (name: string, actual: unknown, expected: unknown) =>
  ok(`${name}: ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`, JSON.stringify(actual) === JSON.stringify(expected));

const cross = (o: Vec2, a: Vec2, b: Vec2) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
const area = (ring: Vec2[]) =>
  ring.reduce((sum, p, i) => sum + p[0] * ring[(i + 1) % ring.length][1] - ring[(i + 1) % ring.length][0] * p[1], 0) / 2;
const turns = (ring: Vec2[]) =>
  ring.map((p, i) => cross(p, ring[(i + 1) % ring.length], ring[(i + 2) % ring.length]));
const inside = (ring: Vec2[], point: Vec2) => {
  const sides = ring.map((p, i) => cross(p, ring[(i + 1) % ring.length], point));
  return sides.every((side) => side > 0) || sides.every((side) => side < 0);
};

const cases: ShatterOptions[] = [
  { width: 640, height: 360, pieces: 40, seed: 1 },
  { width: 4, height: 2.5, pieces: 24, seed: "pane", impact: [1, 0.5] },
  { width: 100, height: 100, pieces: 300, seed: 7, impact: [0, 100] },
  { width: 8, height: 1, pieces: 1, seed: 3 },
];
for (const options of cases) {
  const { width, height } = options;
  const name = `${width}x${height}`;
  const pieces = shatter(options);
  same(`${name} count`, pieces.length, options.pieces);
  same(`${name} same seed`, shatter(options), pieces);
  const total = pieces.reduce((sum, piece) => sum + Math.abs(area(piece.points)), 0);
  ok(`${name} area ${total}`, Math.abs(total - width * height) < width * height * 1e-9);
  for (const [index, piece] of pieces.entries()) {
    const at = `${name} piece ${index}`;
    ok(`${at} corners`, piece.points.length >= 3 && piece.outline.length === piece.points.length);
    ok(`${at} convex`, turns(piece.outline).every((turn) => turn > 0));
    ok(
      `${at} within the card`,
      piece.points.every(([x, y]) => x >= -1e-9 && y >= -1e-9 && x <= width + 1e-9 && y <= height + 1e-9),
    );
    ok(`${at} centre inside`, inside(piece.points, piece.center));
    ok(
      `${at} outline`,
      piece.outline.every(([x, y]) =>
        piece.points.some(([px, py]) => Math.abs(piece.center[0] + x - px) < 1e-9 && Math.abs(piece.center[1] - y - py) < 1e-9),
      ),
    );
    same(`${at} clip path`, piece.clipPath, `polygon(${piece.points.map(([x, y]) => `${+x.toFixed(4)}px ${+y.toFixed(4)}px`).join(", ")})`);
  }
  let covered = 0;
  for (let step = 0; step < 900; step++) {
    const point: Vec2 = [(((step % 30) + 0.4713) / 30) * width, ((Math.floor(step / 30) + 0.5291) / 30) * height];
    covered += pieces.filter((piece) => inside(piece.points, point)).length === 1 ? 1 : 0;
  }
  same(`${name} covered once`, covered, 900);
}

const seeded = (seed: number) => shatter({ width: 10, height: 10, pieces: 12, seed });
ok("another seed differs", JSON.stringify(seeded(1)) !== JSON.stringify(seeded(2)));

const near = (impact: Vec2 | undefined) =>
  shatter({ width: 100, height: 100, pieces: 80, seed: 5, impact }).filter(
    ({ center }) => Math.hypot(center[0] - 20, center[1] - 30) < 20,
  ).length;
ok("pieces crowd the impact", near([20, 30]) > near(undefined) * 2);

const valid = { width: 10, height: 10, pieces: 4, seed: 1 };
same(
  "refusals",
  [
    { width: 0 },
    { height: Infinity },
    { pieces: 0 },
    { pieces: 1001 },
    { pieces: 2.5 },
    { impact: [11, 0] as Vec2 },
  ].map((bad) => message(() => shatter({ ...valid, ...bad }))),
  [
    "shatter: width must be above 0, got 0",
    "shatter: height must be above 0, got Infinity",
    "shatter: pieces must be a whole number from 1 to 1000, got 0",
    "shatter: pieces must be a whole number from 1 to 1000, got 1001",
    "shatter: pieces must be a whole number from 1 to 1000, got 2.5",
    "shatter: impact must be a point on the card, got [11, 0]",
  ],
);

mount(() => (
  <Composition id="main" width={320} height={180} fps={30} durationInFrames={2} component={() => (
    <AbsoluteFill>
      <Text>{failures.length === 0 ? "ok" : failures.slice(0, 20).join("\n")}</Text>
    </AbsoluteFill>
  )} />
));
