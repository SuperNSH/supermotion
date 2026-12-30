import type { StickStyle } from "./styles";

export type Point = [x: number, y: number];

export const clamp = (value: number, low = 0, high = 1) => Math.min(high, Math.max(low, value));
export const lerp = (from: number, to: number, t: number) => from + (to - from) * t;
export const smooth = (t: number) => {
  const c = clamp(t);
  return c * c * (3 - 2 * c);
};
export const overshoot = (t: number) => {
  const c = clamp(t) - 1;
  return 1 + 2.7 * c * c * c + 1.7 * c * c;
};
export const radians = (degrees: number) => (degrees * Math.PI) / 180;
export const fixed = (value: number) => value.toFixed(1);

export function hash(a: number, b = 0) {
  let h = Math.imul(a | 0, 374761393) ^ Math.imul(b | 0, 668265263);
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

export const place = (x: number, y: number, rotation = 0, scaleX = 1, scaleY = scaleX) =>
  `translate(${fixed(x)} ${fixed(y)}) rotate(${fixed(rotation)}) scale(${scaleX.toFixed(3)} ${scaleY.toFixed(3)})`;

export const group = (transform: string, body: string, opacity = 1) =>
  `<g transform="${transform}"${opacity < 1 ? ` opacity="${opacity.toFixed(2)}"` : ""}>${body}</g>`;

export function pen(style: StickStyle, frame: number) {
  const wobble = (seed: number, amplitude = style.wobble) => (hash(seed, Math.floor(frame / style.framesPerWobble)) - 0.5) * 2 * amplitude;
  const line = (d: string, width = style.line, color = style.ink) =>
    `<path d="${d}" fill="none" stroke="${color}" stroke-width="${fixed(width)}" stroke-linecap="round" stroke-linejoin="round"/>`;
  const shape = (d: string, fill: string, width = style.line * 0.65, color = style.ink) =>
    `<path d="${d}" fill="${fill}" stroke="${color}" stroke-width="${fixed(width)}" stroke-linecap="round" stroke-linejoin="round"/>`;
  const oval = (x: number, y: number, rx: number, ry: number, fill: string, width = 0, opacity = 1) =>
    `<ellipse cx="${fixed(x)}" cy="${fixed(y)}" rx="${fixed(Math.max(0, rx))}" ry="${fixed(Math.max(0, ry))}" fill="${fill}" opacity="${opacity.toFixed(2)}"${width ? ` stroke="${style.ink}" stroke-width="${fixed(width)}"` : ""}/>`;
  const circle = (x: number, y: number, r: number, fill: string, width = 0, opacity = 1) => oval(x, y, r, r, fill, width, opacity);
  const limb = (from: Point, to: Point, bend: number, seed: number, width = style.line) => {
    const dx = to[0] - from[0];
    const dy = to[1] - from[1];
    const length = Math.hypot(dx, dy) || 1;
    const mx = (from[0] + to[0]) / 2 - (dy / length) * bend + wobble(seed);
    const my = (from[1] + to[1]) / 2 + (dx / length) * bend + wobble(seed + 1);
    return line(`M${fixed(from[0])} ${fixed(from[1])}Q${fixed(mx)} ${fixed(my)} ${fixed(to[0])} ${fixed(to[1])}`, width);
  };
  const fist = (at: Point, r = style.line * 1.1) => circle(at[0], at[1], r, style.skin, style.line * 0.58);
  return { style, frame, wobble, line, shape, oval, circle, limb, fist };
}

export type Pen = ReturnType<typeof pen>;
