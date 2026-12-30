import { clamp, fixed, group, hash, lerp, overshoot, place, radians, smooth, type Pen, type Point } from "./pen";

const HOLD_FRAMES = 3;
export const hit = (since: number) =>
  since < 0 ? 0 : since < HOLD_FRAMES ? 1 : Math.exp(-(since - HOLD_FRAMES) / 5) * Math.cos((since - HOLD_FRAMES) * 0.55);

export function splatter(p: Pen, since: number, awayFrom: number, seed: number, life = 30) {
  if (since < 0 || since > life) return "";
  const grow = 1 - Math.exp(-(since + 1) / 2.2);
  const fade = smooth((since - life * 0.55) / (life * 0.45));
  const fall = since * since * 0.12;
  let out = "";
  for (let i = 0; i < 15; i++) {
    const angle = radians(awayFrom + 180 + (hash(seed, i) - 0.5) * 92);
    const blot = i % 4 === 0;
    const near = 165 + hash(seed, i + 40) * 60;
    const far = near + (blot ? 70 + 50 * hash(seed, i + 80) : 90 + 230 * hash(seed, i + 80));
    const from = lerp(near, far, fade) + grow * 14;
    const to = lerp(near, far, grow) + since * 1.2;
    if (to - from < 4) continue;
    const [c, s] = [Math.cos(angle), Math.sin(angle)];
    const at = (r: number, side = 0) => `${fixed(c * r - s * side)} ${fixed(s * r + c * side + fall)}`;
    const color = p.style.splat[i % 5 === 2 ? 1 : 0];
    out += blot
      ? p.line(`M${at(from)}L${at(lerp(from, to, 0.5), 16)}L${at(lerp(from, to, 0.45), -16)}L${at(to)}`, 26 * (1 - fade * 0.7), color)
      : p.line(`M${at(from)}L${at(to)}`, 9 * (1 - fade * 0.6), color);
  }
  return out;
}

export function smoke(p: Pen, since: number, at: Point, seed: number, size = 1) {
  if (since < 3 || since > 42) return "";
  const t = (since - 3) / 39;
  const puffs = Array.from({ length: 4 }, (_, i) =>
    p.circle((hash(seed, i) - 0.5) * 90 * (0.4 + t) + Math.sin(since / 6 + i) * 9, -150 * t - i * 22, (24 + 16 * hash(seed, i + 9)) * Math.sin(Math.PI * clamp(t + 0.08)), "#F4EFF9", 6)).join("");
  return group(place(at[0], at[1], 0, size), puffs, 0.9);
}

export function shockRing(p: Pen, since: number, at: Point) {
  if (since < 0 || since >= 12) return "";
  return `<circle cx="${at[0]}" cy="${at[1]}" r="${190 + since * 26}" fill="none" stroke="${p.style.ink}" stroke-width="${fixed(12 - since)}" stroke-dasharray="40 34"/>`;
}

export function impactFrame(p: Pen, center: Point) {
  const [cx, cy] = center;
  let d = "";
  for (let i = 0; i < 46; i++) {
    const a = radians(i * 7.83 + hash(i, p.frame) * 5);
    const inner = 330 + hash(i, p.frame + 9) * 190;
    const w = radians(1 + hash(i, 4) * 1.6);
    const edge = (angle: number, r: number) => `${fixed(cx + Math.cos(angle) * r)} ${fixed(cy + Math.sin(angle) * r)}`;
    d += `M${edge(a, inner)}L${edge(a - w, 2200)}L${edge(a + w, 2200)}Z`;
  }
  return `<rect width="1080" height="1920" fill="${p.style.card}"/><path d="${d}" fill="${p.style.cardInk}"/>`;
}

export function questionMarks(p: Pen, since: number, at: Point) {
  return [0, 1, 2].filter((i) => since >= i * 4).map((i) =>
    group(place(at[0] + i * 40, at[1] + Math.sin(p.frame / 5 + i) * 5 - i * 6, -8 + i * 8, overshoot((since - i * 4) / 7)),
      p.line("M-15 -22Q-12 -42 5 -40Q24 -36 17 -17Q12 -7 0 -2V9", 11) + p.circle(0, 27, 7.5, p.style.ink))).join("");
}

export function sweat(p: Pen, at: Point) {
  const t = (p.frame % 26) / 26;
  return group(place(at[0], at[1] + t * 46), p.shape("M0 -20Q17 4 0 12Q-17 4 0 -20Z", "#4DB7F5", 6), 1 - t * t);
}

export function dust(p: Pen, since: number, at: Point, width = 540) {
  if (since < 0 || since >= 16) return "";
  return Array.from({ length: 8 }, (_, i) => p.circle(at[0] + (i - 3.5) * (width / 8 + since * 4), at[1] - since * 2, (1 - since / 16) * 30, "#FFFFFF", 6)).join("");
}

export function sceneWipe(p: Pen, cut: number, color: string) {
  const t = (p.frame - cut + 7) / 14;
  if (t <= 0 || t >= 1) return "";
  const lead = lerp(-500, 2600, smooth(t));
  const edge = (x: number, jag: number) => Array.from({ length: 11 }, (_, i) => `${fixed(x - i * 26 + (i % 2 ? jag : -jag / 2))} ${i * 200 - 40}`);
  return p.shape(`M${[...edge(lead, 60), ...edge(lead - 1560, -60).reverse()].join("L")}Z`, color, 14);
}
