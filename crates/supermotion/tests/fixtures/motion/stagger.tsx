import { mount, View } from "nsh";
import {
  AbsoluteFill,
  Animate,
  Composition,
  Ease,
  Path,
  Stagger,
  falloff,
  fieldOf,
  gridPlaces,
  staggerDelays,
  streamline,
} from "supermotion";

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion stagger: ${what}`);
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

function same(found: readonly number[], want: readonly number[], what: string): void {
  const close = found.length === want.length && found.every((value, i) => Math.abs(value - want[i]) < 1e-9);
  check(close, `${what}: got ${found.join(" ")}`);
}

const ROW = [{ x: 0, y: 0 }, { x: 10, y: 0 }, { x: 20, y: 0 }, { x: 30, y: 0 }, { x: 40, y: 0 }];

function delays(): void {
  same(staggerDelays(4, { each: 2 }), [0, 2, 4, 6], "first");
  same(staggerDelays(4, { each: 2, from: "last" }), [6, 4, 2, 0], "last");
  same(staggerDelays(5, { total: 8, from: "center" }), [8, 4, 0, 4, 8], "centre");
  same(staggerDelays(4, { total: 8, from: "center" }), [8, 0, 0, 8], "even centre");
  same(staggerDelays(5, { total: 8, from: "edges" }), [0, 4, 8, 4, 0], "edges");
  same(staggerDelays(ROW, { total: 8, from: "edges" }), [0, 4, 8, 4, 0], "edges of a row");
  same(staggerDelays(5, { total: 6, from: 1 }), [2, 0, 2, 4, 6], "from an index");
  same(staggerDelays(ROW, { total: 8, from: { x: -10, y: 0 } }), [0, 2, 4, 6, 8], "from a point");
  const square = gridPlaces(2, 2, { width: 20, height: 20 });
  same(staggerDelays(square, { total: 5, axis: "y" }), [0, 0, 5, 5], "along y");
  same(staggerDelays(square, { total: 5, axis: "x" }), [0, 5, 0, 5], "along x");
  same(staggerDelays(3, { total: 8, ease: Ease.quart }), [0, 0.5, 8], "eased");
  same(staggerDelays(1, { each: 3 }), [0], "one item");
  same(staggerDelays([], { each: 3 }), [], "no items");
  const mixed = staggerDelays(9, { each: 1, from: "random", seed: "a" });
  same([...mixed].sort((a, b) => a - b), [0, 1, 2, 3, 4, 5, 6, 7, 8], "random is an order");
  same(staggerDelays(9, { each: 1, from: "random", seed: "a" }), mixed, "random repeats");
  check(staggerDelays(9, { each: 1, from: "random", seed: "b" }).join() !== mixed.join(), "random follows its seed");
  const shaken = staggerDelays(9, { each: 4, jitter: 2, seed: "a" });
  check(shaken.every((value, i) => value >= 4 * i && value < 4 * i + 2), `jitter adds up to 2, got ${shaken.join(" ")}`);
  check(shaken.some((value, i) => value !== 4 * i), "jitter moves");
}

function refusals(): void {
  refuses(() => staggerDelays(3, {}), "staggerDelays: exactly one of each and total must be given");
  refuses(() => staggerDelays(3, { each: 1, total: 2 }), "staggerDelays: exactly one of each and total must be given");
  refuses(() => staggerDelays(-1, { each: 1 }), "staggerDelays: items must be a whole number not below 0, got -1");
  refuses(() => staggerDelays(3, { each: -1 }), "staggerDelays: each must be a finite number not below 0, got -1");
  refuses(() => staggerDelays(3, { each: 1, from: 3 }), "staggerDelays: from must be an index from 0 to 2, got 3");
  refuses(() => staggerDelays(3, { each: 1, from: { x: 0, y: 0 } }), "staggerDelays: a point needs items with positions");
  refuses(() => staggerDelays(3, { each: 1, axis: "x" }), "staggerDelays: axis needs items with positions");
  refuses(() => falloff({ x: 0, y: 0 }, { x: 0, y: 0, radius: 0 }), "falloff: radius must be a positive number, got 0");
  refuses(
    () => falloff({ x: 0, y: 0 }, { x: 0, y: 0, radius: 5, inner: 6 }),
    "falloff: inner must be from 0 to the radius, got 6",
  );
  const still = fieldOf([]);
  refuses(() => streamline(still, { x: 0, y: 0 }, { steps: 0, step: 1 }), "streamline: steps must be a whole number from 1 to 5000, got 0");
  refuses(() => streamline(still, { x: 0, y: 0 }, { steps: 1, step: 0 }), "streamline: step must be a positive number, got 0");
}

function fall(): void {
  const at = (x: number) => falloff({ x, y: 0 }, { x: 0, y: 0, radius: 30, inner: 10 });
  same([at(0), at(10), at(20), at(30), at(99)], [1, 1, 0.5, 0, 0], "falloff");
  same([falloff({ x: 0, y: 5 }, { x: 0, y: 0, radius: 10, ease: Ease.quart })], [0.0625], "eased falloff");
}

const SWIRL = fieldOf([{ type: "vortex", x: 100, y: 100, strength: 50, radius: 500 }]);

function lines(): void {
  const circle = streamline(SWIRL, { x: 160, y: 100 }, { steps: 40, step: 5 });
  check(circle.length === 1 && circle[0].curves.length === 40 && !circle[0].closed, "one open line of 40 pieces");
  for (const curve of circle[0].curves) {
    check(Math.abs(Math.hypot(curve[4] - 100, curve[5] - 100) - 60) < 0.5, `left the circle at ${curve[4]}, ${curve[5]}`);
  }
  check(streamline(fieldOf([]), { x: 1, y: 2 }, { steps: 9, step: 1 })[0].curves.length === 0, "a still field stops the line");
  const later = streamline((x, y, z, time) => ({ x: time, y: 0, z: 0 }), { x: 0, y: 0 }, { steps: 2, step: 3, time: -1 });
  check(later[0].curves[1][4] === -6, "the field is read at the given time");
}

const HALF = fieldOf([{ type: "vortex", x: 50, y: 50, strength: 50, radius: 500 }]);
const DOTS = gridPlaces(5, 5, { width: 100, height: 100 });

type Kind = "wave" | "order" | "line" | "short" | "both" | "neither";

function Square(props: { x: number; y: number }) {
  return (
    <Animate in="fade" inFrames={1} style={{ position: "absolute", left: props.x - 5, top: props.y - 5 }}>
      <View style={{ width: 10, height: 10, backgroundColor: "#ffffff" }} />
    </Animate>
  );
}

function Squares() {
  return [20, 50, 80].map((x) => <Square x={x} y={50} />);
}

function Scene({ kind = "wave" }: { kind?: Kind }) {
  delays();
  refusals();
  fall();
  lines();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {kind === "wave" ? (
        <Stagger delays={staggerDelays(DOTS, { each: 2, from: "center" })}>
          {DOTS.map((dot) => (
            <Square x={dot.x} y={dot.y} />
          ))}
        </Stagger>
      ) : kind === "order" ? (
        <Stagger delays={[10, 0, 5]}>
          <Squares />
        </Stagger>
      ) : kind === "short" ? (
        <Stagger delays={[0, 0]}>
          <Squares />
        </Stagger>
      ) : kind === "both" ? (
        <Stagger each={1} delays={[0, 0, 0]}>
          <Squares />
        </Stagger>
      ) : kind === "neither" ? (
        <Stagger>
          <Squares />
        </Stagger>
      ) : (
        <Path d={streamline(HALF, { x: 80, y: 50 }, { steps: 47, step: 2 })} stroke="#ffffff" strokeWidth={4} />
      )}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="stagger" width={100} height={100} fps={30} durationInFrames={60} component={Scene} />);
