export type Rgba = [number, number, number, number];

export type Triple = [number, number, number];

const HEX_COLOR = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/;
const FUNCTION_COLOR = /^rgba?\((.*)\)$/;
const NUMBER_TEXT = /^[+-]?(\d+\.?\d*|\.\d+)$/;

export function parseColor(text: string, component: string): Rgba {
  const value = text.trim().toLowerCase();
  if (value === "transparent") return [0, 0, 0, 0];
  const hex = HEX_COLOR.exec(value);
  if (hex) {
    const digits = hex[1].length <= 4 ? [...hex[1]].map((digit) => digit + digit).join("") : hex[1];
    const byte = (at: number) => parseInt(digits.slice(at, at + 2), 16);
    return [byte(0), byte(2), byte(4), digits.length === 8 ? byte(6) / 255 : 1];
  }
  const functional = FUNCTION_COLOR.exec(value);
  if (functional) {
    const parts = functional[1].split(",").map((part) => part.trim());
    if ((parts.length === 3 || parts.length === 4) && parts.every((part) => NUMBER_TEXT.test(part))) {
      const [r, g, b] = parts.slice(0, 3).map(Number);
      const a = parts.length === 4 ? Number(parts[3]) : 1;
      if ([r, g, b].every((channel) => channel >= 0 && channel <= 255) && a >= 0 && a <= 1) return [r, g, b, a];
    }
  }
  throw new Error(
    `${component}: unknown color "${text}"; supported: #rgb, #rgba, #rrggbb, #rrggbbaa, rgb(r, g, b), rgba(r, g, b, a), transparent`,
  );
}

function linearize(channel: number): number {
  const value = channel / 255;
  return value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4);
}

export function toOklab(color: Rgba): Triple {
  const r = linearize(color[0]);
  const g = linearize(color[1]);
  const b = linearize(color[2]);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

export function fadedColor(color: string, opacity: number): string {
  return opacity >= 1 ? color : `color-mix(in srgb, ${color} ${opacity * 100}%, transparent)`;
}
