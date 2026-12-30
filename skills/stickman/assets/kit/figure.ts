import { fixed, group, place, radians, type Pen, type Point } from "./pen";

export type Eyes = "calm" | "open" | "wide" | "squeeze" | "shut" | "goofy" | "stern";
export type Mouth = "smile" | "flat" | "frown" | "wavy" | "goofy";
export type Head = "round" | "box" | "burst";
export type Wear = "none" | "propeller" | "star" | "loops";
export type Hand = { to: Point; bend?: number; inFront?: boolean; hold?: string };
export type ArmPose = "rest" | "hips" | "think" | "folded" | "flinch" | "cheer" | "shrug" | "point";
export type Arms = ArmPose | { left?: Hand; right?: Hand };
export type Legs = "stand" | { walk: number } | { run: number };
export type Face = { eyes?: Eyes; look?: Point; mouth?: Mouth; open?: number };
export type Figure = {
  x: number;
  y: number;
  scale?: number;
  flip?: boolean;
  lean?: number;
  tilt?: number;
  squash?: number;
  seed?: number;
  head?: Head;
  wear?: Wear;
  fill?: string;
  soot?: number;
  face?: Face;
  arms?: Arms;
  legs?: Legs;
};

const HIP = -125;
const SHOULDER = -266;
export const HEAD_Y: Record<Head, number> = { round: -350, box: -350, burst: -430 };
const HEAD_RADIUS = 84;

const POSES: Record<Exclude<ArmPose, "folded">, { left: Hand; right: Hand }> = {
  rest: { left: { to: [-74, -150], bend: 16 }, right: { to: [74, -150], bend: -16 } },
  hips: { left: { to: [-26, -134], bend: 74 }, right: { to: [26, -134], bend: -74 } },
  think: { left: { to: [-74, -150], bend: 16 }, right: { to: [72, -290], bend: 52, inFront: true } },
  flinch: { left: { to: [-96, -350], bend: -44, inFront: true }, right: { to: [100, -354], bend: 44, inFront: true } },
  cheer: { left: { to: [-128, -400], bend: -26 }, right: { to: [128, -400], bend: 26 } },
  shrug: { left: { to: [-128, -262], bend: 52 }, right: { to: [128, -262], bend: -52 } },
  point: { left: { to: [-74, -150], bend: 16 }, right: { to: [150, -286], bend: 10 } },
};

function eyes(p: Pen, kind: Eyes, look: Point, seed: number) {
  const { style, line, circle } = p;
  const blinking = (p.frame + seed * 37) % 97 < 4;
  const gap = 30;
  if (kind === "squeeze") return line("M-45 -13L-17 0L-45 13M45 -13L17 0L45 13", 8);
  if (blinking || kind === "shut") return line("M-45 0h30M15 0h30", 8);
  const r = kind === "wide" ? 24 : 19;
  let out = "";
  for (const side of [-1, 1]) {
    const x = side * gap;
    const [lx, ly] = kind === "goofy" ? (side < 0 ? [-0.7, 0.3] : [0.8, -0.6]) : look;
    out += circle(x, 0, r, style.eye, 6) + circle(x + lx * r * 0.5, ly * r * 0.5, kind === "wide" ? 6 : 8.5, style.pupil);
    if (kind === "calm") out += line(`M${fixed(x - r)} ${fixed(-r * 0.45)}h${r * 2}`, 8);
    if (kind === "stern") out += line(`M${fixed(x - r * 1.15)} ${fixed(-r * (side < 0 ? 1.05 : 0.15))}L${fixed(x + r * 1.15)} ${fixed(-r * (side < 0 ? 0.15 : 1.05))}`, 10);
  }
  return out;
}

function mouth(p: Pen, kind: Mouth, open: number) {
  const { line, oval } = p;
  if (open > 0.12) return oval(0, 4, 17 + 7 * (1 - open), 5 + 17 * open, "#5A1226", 7) + oval(0, 8 + 9 * open, 10, 5 * open, "#FF7D92");
  switch (kind) {
    case "smile": return line("M-24 0Q0 22 24 0", 8);
    case "frown": return line("M-20 8Q0 -10 20 8", 8);
    case "wavy": return line(`M-24 ${fixed(p.wobble(91))}q8 -12 16 0t16 0t16 0`, 7);
    case "goofy": return line("M-44 -6Q-10 26 44 -12M50 -20q4 8 -10 14", 8);
    case "flat": return line("M-18 0h36", 8);
  }
}

function propeller(p: Pen, speed = 0.55) {
  const { line, shape, oval, circle } = p;
  const colors = p.style.candy.slice(0, 4);
  const seams = [-80, -38, 2, 42, 80];
  const wedges = colors.map((color, i) =>
    shape(`M${seams[i]} 0Q${fixed(seams[i] * 0.875)} -66 0 -78Q${fixed(seams[i + 1] * 0.875)} -66 ${seams[i + 1]} 0Z`, color, 7)).join("");
  const spin = Math.cos(p.frame * speed);
  const blade = (side: number) => oval(side * 34 * spin, -110, Math.abs(34 * spin) + 5, 11, colors[1], 6);
  return wedges + shape("M-78 -6Q-128 -8 -134 20Q-90 26 -28 6Z", colors[0], 8) + line("M0 -78V-108", 9) + blade(-1) + blade(1) + circle(0, -110, 8, p.style.ink);
}

function star(p: Pen) {
  const [a, b, c] = [p.wobble(421), p.wobble(422), p.wobble(423)].map(fixed);
  return p.shape(`M${a} -112Q18 -24 104 ${b}Q18 22 0 112Q-18 22 -104 ${c}Q-18 -24 ${a} -112Z`, p.style.flash, 9);
}

function loops(p: Pen) {
  const loop = (width: number, color: string) => `<rect x="-21" y="-62" width="42" height="66" rx="21" fill="none" stroke="${color}" stroke-width="${width}"/>`;
  const petals = Array.from({ length: 6 }, (_, i) =>
    group(`rotate(${fixed(i * 60 + p.wobble(400 + i, 1))}) translate(12 0) rotate(14)`, loop(26, p.style.ink) + loop(11, p.style.skin))).join("");
  return p.circle(0, 0, 58, p.style.skin) + petals + p.circle(0, 0, 11, p.style.ink);
}

function headShape(p: Pen, kind: Head, fill: string, seed: number) {
  const outline = p.style.line * 0.86;
  if (kind === "box") {
    const c = (i: number) => p.wobble(seed + i, p.style.wobble * 1.4);
    return p.shape(`M${fixed(-88 + c(1))} ${fixed(-74 + c(2))}L${fixed(88 + c(3))} ${fixed(-78 + c(4))}L${fixed(84 + c(5))} ${fixed(76 + c(6))}L${fixed(-86 + c(7))} ${fixed(78 + c(8))}Z`, fill, outline);
  }
  if (kind === "burst") {
    let under = "";
    let over = "";
    for (let i = 0; i < 12; i++) {
      const reach = 160 + (i % 2 ? -8 : 6) + p.wobble(seed + i, 5);
      const angle = radians(i * 30 + p.wobble(seed + 20 + i, 1.2));
      const ray = `M0 0L${fixed(Math.cos(angle) * reach)} ${fixed(Math.sin(angle) * reach)}`;
      under += p.line(ray, 30 + p.style.line * 1.3);
      over += p.line(ray, 30, fill);
    }
    return under + p.circle(0, 0, 80 + p.style.line * 0.65, p.style.ink) + over + p.circle(0, 0, 80, fill);
  }
  return p.circle(0, 0, HEAD_RADIUS, fill, outline);
}

const sootPatches = (p: Pen, amount: number) =>
  Array.from({ length: 7 }, (_, i) => p.circle(Math.cos(i * 0.9 + 0.3) * 48, Math.sin(i * 0.9 + 0.3) * 44, 22 + ((i * 5) % 9), "#5B2A2A", 0, 0.42 * amount)).join("");

function footAt(phase: number, stride: number, lift: number): Point {
  return [Math.sin(phase) * stride, -Math.max(0, Math.cos(phase)) * lift];
}

function legs(p: Pen, pose: Legs, seed: number) {
  if (pose === "stand") return { drawing: leg([-42, 0], 10, -22, seed) + leg([42, 0], -10, 22, seed + 2), bob: 0, lean: 0 };
  const running = "run" in pose;
  const phase = running ? pose.run : pose.walk;
  const [stride, lift] = running ? [92, 62] : [54, 24];
  const left = footAt(phase, stride, lift);
  const right = footAt(phase + Math.PI, stride, lift);
  const bend = running ? -34 : -16;
  const bob = -Math.abs(Math.sin(phase)) * (running ? 18 : 7);
  return { drawing: leg(left, bend, 24, seed, bob) + leg(right, bend, 24, seed + 2, bob), bob, lean: running ? 34 : 8 };

  function leg(foot: Point, bendBy: number, toe: number, limbSeed: number, hipLift = 0) {
    return p.limb([0, HIP + hipLift], foot, bendBy, limbSeed) + p.line(`M${fixed(foot[0])} ${fixed(foot[1])}h${toe}`);
  }
}

function foldedArms(p: Pen, seed: number) {
  const y = SHOULDER + 62;
  const forearm = (side: number) => {
    const from: Point = [-80 * side, y + 18];
    const to: Point = [42 * side, y - 26];
    return p.line(`M${-46 * side} ${fixed(y + 5.7)}L${26 * side} ${fixed(y - 20.2)}`, p.style.line * 2.2, p.style.skin) + p.line(`M${from[0]} ${from[1]}L${to[0]} ${to[1]}`) + p.fist(to);
  };
  return p.limb([0, SHOULDER], [-80, y + 18], 12, seed) + p.limb([0, SHOULDER], [80, y + 18], -12, seed + 2) + forearm(1) + forearm(-1);
}

export function figure(p: Pen, f: Figure) {
  const seed = f.seed ?? 100;
  const kind = f.head ?? "round";
  const wear = f.wear ?? "none";
  const face = f.face ?? {};
  const step = legs(p, f.legs ?? "stand", seed);
  const lean = (f.lean ?? 0) + step.lean;
  const headY = HEAD_Y[kind];
  const neck: Point = [lean, headY + (kind === "burst" ? 60 : 76)];
  const shoulder: Point = [lean * 0.7, SHOULDER];
  const squash = f.squash ?? 1;

  let behind = p.limb(neck, [0, HIP], lean * 0.3, seed + 4);
  let front = "";
  const pose = f.arms ?? "rest";
  if (pose === "folded") behind += foldedArms(p, seed + 10);
  else {
    const hands = typeof pose === "string" ? POSES[pose] : { left: pose.left ?? POSES.rest.left, right: pose.right ?? POSES.rest.right };
    [hands.left, hands.right].forEach((hand, i) => {
      behind += p.limb(shoulder, hand.to, hand.bend ?? 0, seed + 10 + i * 2);
      const grip = (hand.hold ? group(place(hand.to[0], hand.to[1]), hand.hold) : "") + p.fist(hand.to);
      if (hand.inFront || hand.hold) front += grip;
      else behind += grip;
    });
  }

  const head =
    headShape(p, kind, f.fill ?? (kind === "burst" ? p.style.hero : p.style.skin), seed + 30) +
    (f.soot ? sootPatches(p, f.soot) : "") +
    group("translate(0 -4)", eyes(p, face.eyes ?? "open", face.look ?? [0, 0.1], seed)) +
    group("translate(0 44)", mouth(p, face.mouth ?? "smile", face.open ?? 0)) +
    (wear === "propeller" ? group("translate(2 -60) rotate(4)", propeller(p)) : "") +
    (wear === "star" ? group("translate(62 -58) scale(0.86)", star(p)) : "") +
    (wear === "loops" ? group("translate(50 -78)", loops(p)) : "");

  const body = p.oval(0, 4, 100, 14, p.style.ink, 0, 0.18) + step.drawing +
    group(`translate(0 ${fixed(step.bob)})`, behind + group(place(lean, headY, f.tilt ?? 0, squash, 2 - squash), head) + front);
  const scale = f.scale ?? 1;
  return group(place(f.x, f.y, 0, f.flip ? -scale : scale, scale), body);
}
