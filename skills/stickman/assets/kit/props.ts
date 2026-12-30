import { fixed, group, hash, place, radians, type Pen, type Point } from "./pen";

const METAL = "#4D4760";
const METAL_LIGHT = "#A9A3BD";
export const GUN_GRIP: Point = [218, 54];

export function flash(p: Pen, size: number, seed: number) {
  if (size <= 0) return "";
  const points = Array.from({ length: 18 }, (_, i) => {
    const r = (i % 2 ? 48 : 112 + 60 * hash(seed, i)) * size;
    const a = (i / 18) * Math.PI * 2;
    return `${fixed(Math.cos(a) * r)} ${fixed(Math.sin(a) * r)}`;
  });
  return p.shape(`M${points.join("L")}Z`, p.style.flash, 9) + p.circle(0, 0, 44 * size, "#FFFFFF");
}

export function gun(p: Pen, flashSize = 0, seed = 1) {
  const { shape, line } = p;
  return (
    shape("M232 -20L306 -30L312 34L286 38L262 12L232 16Z", METAL, 9) +
    shape("M198 22L228 22L240 78L208 82Z", METAL, 9) +
    shape("M128 24L166 24Q170 66 146 98L112 90Q132 60 128 24Z", METAL_LIGHT, 9) +
    shape("M84 -27H232V26H84Z", METAL, 9) +
    shape("M0 -11H86V12H0Z", METAL_LIGHT, 9) + shape("M50 -16H86V17H50Z", METAL, 8) +
    line("M8 -13V-26M138 -34V-27M182 -34V-27", 8) + shape("M124 -52H196V-34H124Z", METAL_LIGHT, 8) +
    line("M104 -8H180", 6, METAL_LIGHT) + line("M170 30q8 20 26 8", 7) +
    group("translate(-12 0)", flash(p, flashSize, seed))
  );
}

export type Aim = { target: Point; angle: number; standoff?: number; sinceShot?: number; untilShot?: number; seed?: number };
export function aimedGun(p: Pen, aim: Aim) {
  const since = aim.sinceShot ?? -1;
  const fired = since >= 0;
  const recoil = fired ? 74 * Math.exp(-since / 4.5) : 0;
  const climb = fired ? 17 * Math.exp(-since / 5) : 0;
  const until = aim.untilShot ?? Infinity;
  const squeeze = until > 0 && until < 7 ? (1 - until / 7) * 14 : 0;
  const mirrored = Math.cos(radians(aim.angle)) < 0;
  const side = mirrored ? -1 : 1;
  const distance = (aim.standoff ?? 178) + recoil - squeeze;
  const a = radians(aim.angle);
  const muzzle: Point = [aim.target[0] + Math.cos(a) * distance, aim.target[1] + Math.sin(a) * distance];
  const tilt = aim.angle - side * climb;
  const t = radians(tilt);
  const hand: Point = [
    muzzle[0] + Math.cos(t) * GUN_GRIP[0] - Math.sin(t) * GUN_GRIP[1] * side,
    muzzle[1] + Math.sin(t) * GUN_GRIP[0] + Math.cos(t) * GUN_GRIP[1] * side,
  ];
  const flashSize = fired ? ([1, 1.25, 0.8, 0.4][Math.floor(since)] ?? 0) : 0;
  return { drawing: group(place(muzzle[0], muzzle[1], tilt, 1, side), gun(p, flashSize, aim.seed)) + p.fist(hand, 20), hand, muzzle };
}

export function lollipop(p: Pen) {
  const swirl = p.style.candy.map((color, i) => {
    const arm = Array.from({ length: 9 }, (_, k) => {
      const a = radians(i * 72 + (k + 1) * 25);
      return `L${fixed(Math.cos(a) * (k + 1) * 4.8)} ${fixed(Math.sin(a) * (k + 1) * 4.8)}`;
    }).join("");
    return p.line("M0 0" + arm, 13, color);
  }).join("");
  return p.line("M0 0V104", 15) + p.line("M0 0V104", 5, "#FFFFFF") + p.circle(0, 0, 53, "#FFFFFF", 8) + group(`rotate(${p.frame * 2})`, swirl);
}

export function shatteredLollipop(p: Pen, since: number) {
  const spread = 1 - Math.exp(-since / 5);
  const air = Math.sin(Math.min(1, since / 14) * Math.PI);
  const pieces = [...p.style.candy, "#FFFFFF"].map((color, i) =>
    group(place((i - 2.5) * 34 * spread, (i % 2) * 34 * spread - air * (50 + 20 * i), i * 67 + spread * 120), p.shape("M-20 -14L22 -8L4 22Z", color, 7))).join("");
  return group(place(30, 6, 76), p.line("M0 0V104", 15) + p.line("M0 0V104", 5, "#FFFFFF")) + pieces;
}

export function notepad(p: Pen) {
  const scribble = Math.sin(p.frame * 1.3) * 12;
  return group("rotate(-7)", p.shape("M-52 -38H52V46H-52Z", "#FFFFFF", 8) + p.line(`M-34 -18H30M-34 0H${fixed(10 + scribble)}M-34 18H${fixed(scribble)}`, 6, "#17121F"));
}

export function bigButton(p: Pen, pressed: number) {
  const y = -96 + pressed * 26;
  return p.shape("M-92 0L-78 -76H78L92 0Z", METAL_LIGHT, 11) + p.shape(`M-54 -76V${fixed(y)}Q0 ${fixed(y - 44)} 54 ${fixed(y)}V-76Z`, p.style.accent, 10);
}
