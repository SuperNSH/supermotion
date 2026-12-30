import { fixed, group, hash, lerp, radians, smooth, type Pen, type Point } from "./pen";
import type { Ground } from "./styles";

export type CameraKey = { frame: number; x: number; y: number; zoom: number };
export type View = { x: number; y: number; zoom: number; roll: number };

export function cameraAt(keys: CameraKey[], frame: number, hits: number[] = [], strength = 26): View {
  let i = 0;
  while (i < keys.length - 2 && frame >= keys[i + 1].frame) i++;
  const from = keys[i];
  const to = keys[i + 1] ?? from;
  const t = smooth((frame - from.frame) / Math.max(1, to.frame - from.frame));
  const view: View = { x: lerp(from.x, to.x, t), y: lerp(from.y, to.y, t), zoom: lerp(from.zoom, to.zoom, t), roll: 0 };
  for (const at of hits) {
    const since = frame - at;
    if (since < 0 || since > 14) continue;
    const force = Math.exp(-since / 4) * strength;
    view.x += (hash(at, since) - 0.5) * 2 * force;
    view.y += (hash(at + 7, since) - 0.5) * 2 * force;
    view.roll += (hash(at + 13, since) - 0.5) * force * 0.09;
  }
  return view;
}

export const filmed = (view: View, body: string) =>
  group(`translate(540 960) scale(${view.zoom.toFixed(3)}) rotate(${view.roll.toFixed(2)}) translate(${fixed(-view.x)} ${fixed(-view.y)})`, body);

export const distant = (view: View): View => ({ x: 540 + (view.x - 540) * 0.4, y: 960 + (view.y - 960) * 0.4, zoom: 1.06 + (view.zoom - 1) * 0.6, roll: view.roll });

const full = (color: string) => `<rect x="-600" y="-600" width="2280" height="3120" fill="${color}"/>`;

function rays(p: Pen, ground: Ground, [cx, cy]: Point) {
  let d = "";
  for (let i = 0; i < 14; i++) {
    const a = radians((i * 360) / 14 + p.frame * 0.22);
    const b = a + radians(12.9);
    d += `M${cx} ${cy}L${fixed(cx + Math.cos(a) * 1900)} ${fixed(cy + Math.sin(a) * 1900)}L${fixed(cx + Math.cos(b) * 1900)} ${fixed(cy + Math.sin(b) * 1900)}Z`;
  }
  return `<path d="${d}" fill="${ground.tint}"/>`;
}

function ruledLines(ground: Ground) {
  let d = "";
  for (let y = 60; y < 2000; y += 78) d += `M-200 ${y}H1280`;
  return `<path d="${d}" stroke="${ground.tint}" stroke-width="4" fill="none"/><path d="M128 -200V2100" stroke="#F2A6A6" stroke-width="5"/>`;
}

function chalkDust(p: Pen, ground: Ground) {
  return Array.from({ length: 16 }, (_, i) =>
    group(`translate(${fixed(hash(i, 1) * 1080)} ${fixed(hash(i, 2) * 1920)}) rotate(${fixed(-24 + hash(i, 3) * 20)})`, p.oval(0, 0, 260 + 200 * hash(i, 4), 34 + 40 * hash(i, 5), ground.tint, 0, 0.35))).join("");
}

function halftone(p: Pen, ground: Ground, horizon: number, rows: number, color: string) {
  let out = "";
  for (let row = 0; row < rows; row++) for (let col = 0; col < 20; col++) out += p.circle(col * 62 + (row % 2 ? 31 : 0) - 40, horizon - 50 - row * 46, (1 - row / rows) * 14, color, 0, 0.5);
  return out;
}

export function backdrop(p: Pen, ground: Ground, center: Point = [540, 790], horizon = 1240) {
  const paint = full(ground.base);
  switch (p.style.paper) {
    case "rays": return paint + rays(p, ground, center) + halftone(p, ground, horizon, 7, ground.floor);
    case "ruled": return paint + ruledLines(ground);
    case "chalk": return paint + chalkDust(p, ground);
    case "dots": return paint + halftone(p, ground, horizon, 18, ground.tint);
    case "plain": return paint;
  }
}

export function floor(p: Pen, ground: Ground, horizon = 1240) {
  const y = (i: number) => fixed(horizon + p.wobble(700 + i));
  const slab = p.style.paper === "ruled" ? "" : `<path d="M-600 ${horizon}H1700V2700H-600Z" fill="${ground.floor}"/>`;
  return slab + p.line(`M-600 ${horizon}L-60 ${y(1)}L340 ${y(2)}L760 ${y(3)}L1140 ${y(4)}L1700 ${horizon}`, p.style.line * 0.93);
}

export function spotlight(p: Pen, x: number, feet: number, night = "#2B1B4D", beam = "#46307A", pool = "#FFE9A8") {
  return full(night) + `<path d="M${x - 200} -40H${x + 200}L${x + 390} ${feet}H${x - 390}Z" fill="${beam}"/>` + p.circle(x, feet - 530, 372, pool) + p.oval(540, feet + 40, 660, 190, pool);
}
