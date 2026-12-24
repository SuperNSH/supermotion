import { mount } from "nsh";
import dot from "./dot.svg";
import { AbsoluteFill, Composition, Emitter, ballistic, type EmitterProps } from "supermotion";

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion emitter: ${what}`);
}

function same(found: readonly number[], want: readonly number[], what: string): void {
  check(found.every((value, i) => Math.abs(value - want[i]) < 1e-9), `${what}: got ${found.join(" ")}`);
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

function flight(): void {
  same(ballistic(0, { velocity: [3, 4, 5], from: [1, 2, 3], gravity: 9, drag: 2 }), [1, 2, 3], "at birth");
  same(ballistic(2, { velocity: [10, 20, -5], gravity: 4 }), [20, 32, -10], "no drag");
  const settle = (1 - Math.exp(-3)) / 1.5;
  same(ballistic(2, { velocity: [10, 20, 0], gravity: 6, drag: 1.5 }), [10 * settle, -8 + 24 * settle, 0], "drag");
  refuses(() => ballistic(-1, { velocity: [0, 0, 0] }), "ballistic: age must be a finite number not below 0, got -1");
  refuses(
    () => ballistic(1, { velocity: [0, 0, 0], drag: -1 }),
    "ballistic: drag must be a finite number not below 0, got -1",
  );
  refuses(() => ballistic(1, { velocity: [0, Number.NaN, 0] }), "ballistic: velocity[1] must be a finite number, got NaN");
}

const STILL: EmitterProps = { speed: 0, size: 8, opacity: 1, rate: 30, colors: ["#ffffff"] };
const ONE: EmitterProps = { ...STILL, rate: 0.1, life: 4 };
const moving = (frame: number) => ({ x: 20 + 4 * frame, y: 50 });

const KINDS: Record<string, EmitterProps> = {
  trail: { ...STILL, origin: moving, life: 2 },
  short: { ...STILL, origin: moving, life: 0.5 },
  spray: {
    origin: (frame) => ({ x: 40 + 2 * frame, y: 70 }),
    rate: 90,
    life: 1,
    speed: [20, 90],
    spread: 70,
    gravity: 60,
    drag: 1.2,
    turbulence: { scale: 0.02, strength: 30 },
    toward: { x: 180, y: 20, strength: 0.8 },
    size: [9, 1],
    colors: ["#fde68a", "#fb7185"],
    opacity: [1, 0],
    shape: "streak",
    seed: "spray",
  },
  fall: { ...ONE, origin: { x: 100, y: 40 }, gravity: 100 },
  drag: { ...ONE, origin: { x: 20, y: 100 }, speed: 100, angle: 0, spread: 0, drag: 2 },
  toward: { ...ONE, origin: { x: 40, y: 40 }, life: 2, toward: { x: 160, y: 160, strength: 0.5 } },
  swirl: { ...ONE, origin: { x: 100, y: 100 }, life: 2, turbulence: { scale: 0.021, strength: 60 } },
  streak: { ...ONE, origin: { x: 20, y: 100 }, speed: 600, angle: 0, spread: 0, shape: "streak" },
  square: { ...STILL, origin: { x: 100, y: 50 }, rate: 1, life: 9, size: 20, shape: "square" },
  image: { ...STILL, origin: { x: 100, y: 50 }, rate: 1, life: 9, size: 40, image: dot },
  crowded: { rate: 5001, life: 1 },
  dead: { life: 0 },
  shape: { shape: "star" as "circle" },
  still: { colors: [] },
  lost: { origin: () => ({ x: Number.NaN, y: 0 }) },
};

function Scene({ kind = "trail" }: { kind?: string }) {
  flight();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Emitter {...KINDS[kind]} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="emitter" width={200} height={200} fps={30} durationInFrames={60} component={Scene} />);
