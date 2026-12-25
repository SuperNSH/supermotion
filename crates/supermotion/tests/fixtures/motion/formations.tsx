import { mount } from "nsh";
import { AbsoluteFill, Composition, bounceEase, easeFromPath, formation, inertia, pathPlaces } from "supermotion";

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion formations: ${what}`);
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

function flights(): void {
  const shuffled = [5, 0, 7, 2, 4, 1, 6, 3];
  const from = shuffled.map((i) => ({ x: i * 40, y: 0 }));
  const to = [...shuffled].reverse().map((i) => ({ x: 30 + i * 40, y: 100 }));
  const who = formation(from, to);
  check([...who].sort((a, b) => a - b).join() === "0,1,2,3,4,5,6,7", `a permutation, got ${who}`);
  check(from.every((point, i) => to[who[i]].x === point.x + 30), `shifted rows do not cross, got ${who}`);
  const dots = pathPlaces("M 0 0 L 90 0 L 90 90", 40);
  const self = formation(dots, dots);
  check(self.every((target, i) => target === i), "a shape flies to itself without moving");
  const same = [{ x: 1, y: 1 }, { x: 1, y: 1 }, { x: 1, y: 1 }];
  check(formation(same, same).join() === "0,1,2", "ties go by index");
  check(formation([], []).length === 0, "nothing to move");
  refuses(() => formation(from, []), "formation: from and to must have the same length, got 8 and 0");
  refuses(() => formation([{ x: 0, y: NaN }], same.slice(0, 1)), "formation: from[0].y must be a finite number, got NaN");
}

function eases(): void {
  const diagonal = easeFromPath("M 0 0 L 1 1");
  check(diagonal(0) === 0 && diagonal(1) === 1 && near(diagonal(0.25), 0.25), "a straight path is linear");
  const screen = easeFromPath("M 0 100 L 50 20 L 100 0");
  check(screen(0) === 0 && screen(1) === 1 && near(screen(0.5), 0.8, 1e-3), "screen coordinates are flipped by the ends");
  check(screen(-1) === 0 && screen(2) === 1, "outside 0..1 holds the ends");
  const over = easeFromPath("M 0 0 C 0.2 1.6 0.6 1 1 1");
  check(over(0) === 0 && over(1) === 1 && over(0.4) > 1, "a path may overshoot");
  refuses(() => easeFromPath("M 0 0 L 1 1 L 0.5 2"), "easeFromPath: d must not go back in x");
  refuses(() => easeFromPath("M 0 0 L 1 0"), "easeFromPath: d must end right of its start and at another height");
  refuses(() => easeFromPath("M 0 0 L 1 1 M 2 2 L 3 3"), "easeFromPath: d must be one unbroken line, got 2");
  const bounce = bounceEase();
  check(bounce(0) === 0 && bounce(1) === 1, "a bounce starts at 0 and ends at 1");
  const samples = Array.from({ length: 1001 }, (_, i) => bounce(i / 1000));
  check(samples.every((v) => v >= 0 && v <= 1), "a bounce never passes the floor");
  const hops = samples.filter((v, i) => i > 0 && i < 1000 && v < samples[i - 1] && v <= samples[i + 1]).length;
  check(hops === 3, `three hops by default, got ${hops}`);
  const none = bounceEase({ bounces: 0 });
  check(near(none(0.5), 0.25), "with no bounces it only falls");
  const half = bounceEase({ bounces: 1, decay: 0.25 });
  check(near(half(0.5), 1) && near(half(0.75), 0.75), "one bounce keeps a quarter of the height");
  refuses(() => bounceEase({ decay: 1 }), "bounceEase: decay must be above 0 and below 1, got 1");
  refuses(() => bounceEase({ bounces: 1.5 }), "bounceEase: bounces must be a whole number from 0 to 20, got 1.5");
}

function flicks(): void {
  const flick = { fps: 30, from: 10, velocity: 300, friction: 3 };
  check(inertia({ ...flick, frame: 0 }) === 10 && inertia({ ...flick, frame: -5 }) === 10, "rests at from until frame 0");
  check(near(inertia({ ...flick, frame: 30 }), 10 + 100 * (1 - Math.exp(-3))), "slows down");
  check(near(inertia({ ...flick, frame: 900 }), 110), "stops velocity / friction further");
  check(near(inertia({ frame: 30, fps: 30, velocity: -60, friction: 0 }), -60), "no friction keeps the speed");
  refuses(() => inertia({ frame: 0, fps: 0, velocity: 1 }), "inertia: fps must be a positive number, got 0");
}

flights();
eases();
flicks();

mount(() => <Composition id="Formations" width={64} height={64} fps={30} durationInFrames={1} component={AbsoluteFill} />);
