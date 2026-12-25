export type Rgba = [number, number, number, number];
export type Triple = [number, number, number];
export type PerceptualSpace = "oklab" | "oklch" | "hsl";

type MixSpace = PerceptualSpace | "srgb" | "srgb-linear";
type HueMethod = "shorter" | "longer" | "increasing" | "decreasing";

const HEX_COLOR = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/;
const FUNCTION_COLOR = /^([a-z-]+)\s*\((.*)\)$/s;
const NUMBER_TEXT = /^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/;
const HUE_TEXT = /^(.*?)(deg|grad|rad|turn)?$/;
const DEGREES: Record<string, number> = { deg: 1, grad: 0.9, rad: 180 / Math.PI, turn: 360 };
const OKLAB_FULL_AXIS = 0.4;
const ACHROMATIC_CHROMA = 0.0001;
const NAMED_COLORS = new Map<string, number>(Object.entries({
  aliceblue: 0xf0f8ff, antiquewhite: 0xfaebd7, aqua: 0x00ffff, aquamarine: 0x7fffd4, azure: 0xf0ffff, beige: 0xf5f5dc,
  bisque: 0xffe4c4, black: 0x000000, blanchedalmond: 0xffebcd, blue: 0x0000ff, blueviolet: 0x8a2be2, brown: 0xa52a2a,
  burlywood: 0xdeb887, cadetblue: 0x5f9ea0, chartreuse: 0x7fff00, chocolate: 0xd2691e, coral: 0xff7f50,
  cornflowerblue: 0x6495ed, cornsilk: 0xfff8dc, crimson: 0xdc143c, cyan: 0x00ffff, darkblue: 0x00008b,
  darkcyan: 0x008b8b, darkgoldenrod: 0xb8860b, darkgray: 0xa9a9a9, darkgreen: 0x006400, darkgrey: 0xa9a9a9,
  darkkhaki: 0xbdb76b, darkmagenta: 0x8b008b, darkolivegreen: 0x556b2f, darkorange: 0xff8c00, darkorchid: 0x9932cc,
  darkred: 0x8b0000, darksalmon: 0xe9967a, darkseagreen: 0x8fbc8f, darkslateblue: 0x483d8b, darkslategray: 0x2f4f4f,
  darkslategrey: 0x2f4f4f, darkturquoise: 0x00ced1, darkviolet: 0x9400d3, deeppink: 0xff1493, deepskyblue: 0x00bfff,
  dimgray: 0x696969, dimgrey: 0x696969, dodgerblue: 0x1e90ff, firebrick: 0xb22222, floralwhite: 0xfffaf0,
  forestgreen: 0x228b22, fuchsia: 0xff00ff, gainsboro: 0xdcdcdc, ghostwhite: 0xf8f8ff, gold: 0xffd700,
  goldenrod: 0xdaa520, gray: 0x808080, green: 0x008000, greenyellow: 0xadff2f, grey: 0x808080, honeydew: 0xf0fff0,
  hotpink: 0xff69b4, indianred: 0xcd5c5c, indigo: 0x4b0082, ivory: 0xfffff0, khaki: 0xf0e68c, lavender: 0xe6e6fa,
  lavenderblush: 0xfff0f5, lawngreen: 0x7cfc00, lemonchiffon: 0xfffacd, lightblue: 0xadd8e6, lightcoral: 0xf08080,
  lightcyan: 0xe0ffff, lightgoldenrodyellow: 0xfafad2, lightgray: 0xd3d3d3, lightgreen: 0x90ee90, lightgrey: 0xd3d3d3,
  lightpink: 0xffb6c1, lightsalmon: 0xffa07a, lightseagreen: 0x20b2aa, lightskyblue: 0x87cefa, lightslategray: 0x778899,
  lightslategrey: 0x778899, lightsteelblue: 0xb0c4de, lightyellow: 0xffffe0, lime: 0x00ff00, limegreen: 0x32cd32,
  linen: 0xfaf0e6, magenta: 0xff00ff, maroon: 0x800000, mediumaquamarine: 0x66cdaa, mediumblue: 0x0000cd,
  mediumorchid: 0xba55d3, mediumpurple: 0x9370db, mediumseagreen: 0x3cb371, mediumslateblue: 0x7b68ee,
  mediumspringgreen: 0x00fa9a, mediumturquoise: 0x48d1cc, mediumvioletred: 0xc71585, midnightblue: 0x191970,
  mintcream: 0xf5fffa, mistyrose: 0xffe4e1, moccasin: 0xffe4b5, navajowhite: 0xffdead, navy: 0x000080, oldlace: 0xfdf5e6,
  olive: 0x808000, olivedrab: 0x6b8e23, orange: 0xffa500, orangered: 0xff4500, orchid: 0xda70d6, palegoldenrod: 0xeee8aa,
  palegreen: 0x98fb98, paleturquoise: 0xafeeee, palevioletred: 0xdb7093, papayawhip: 0xffefd5, peachpuff: 0xffdab9,
  peru: 0xcd853f, pink: 0xffc0cb, plum: 0xdda0dd, powderblue: 0xb0e0e6, purple: 0x800080, rebeccapurple: 0x663399,
  red: 0xff0000, rosybrown: 0xbc8f8f, royalblue: 0x4169e1, saddlebrown: 0x8b4513, salmon: 0xfa8072, sandybrown: 0xf4a460,
  seagreen: 0x2e8b57, seashell: 0xfff5ee, sienna: 0xa0522d, silver: 0xc0c0c0, skyblue: 0x87ceeb, slateblue: 0x6a5acd,
  slategray: 0x708090, slategrey: 0x708090, snow: 0xfffafa, springgreen: 0x00ff7f, steelblue: 0x4682b4, tan: 0xd2b48c,
  teal: 0x008080, thistle: 0xd8bfd8, tomato: 0xff6347, turquoise: 0x40e0d0, violet: 0xee82ee, wheat: 0xf5deb3,
  white: 0xffffff, whitesmoke: 0xf5f5f5, yellow: 0xffff00, yellowgreen: 0x9acd32,
}));

// why: xyz is a linear transform of linear sRGB, so a mix in it gives the same color.
const MIX_SPACES = new Map<string, MixSpace>([
  ["srgb", "srgb"],
  ["srgb-linear", "srgb-linear"],
  ["xyz", "srgb-linear"],
  ["xyz-d65", "srgb-linear"],
  ["xyz-d50", "srgb-linear"],
  ["oklab", "oklab"],
  ["oklch", "oklch"],
  ["hsl", "hsl"],
]);
const HUE_INDEX: Partial<Record<MixSpace, number>> = { hsl: 0, oklch: 2 };
const HUE_SWEEPS: Record<HueMethod, (sweep: number) => number> = {
  shorter: (sweep) => (sweep > 180 ? sweep - 360 : sweep < -180 ? sweep + 360 : sweep),
  longer: (sweep) => (sweep > 0 && sweep < 180 ? sweep - 360 : sweep > -180 && sweep <= 0 ? sweep + 360 : sweep),
  increasing: (sweep) => (sweep < 0 ? sweep + 360 : sweep),
  decreasing: (sweep) => (sweep > 0 ? sweep - 360 : sweep),
};

export function clamp01(value: number): number {
  return value <= 0 ? 0 : value >= 1 ? 1 : value;
}

function linearize(channel: number): number {
  const value = channel / 255;
  return value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4);
}

function encode(linear: number): number {
  const value = linear <= 0.0031308 ? 12.92 * linear : 1.055 * Math.pow(linear, 1 / 2.4) - 0.055;
  return clamp01(value);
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

function oklabToSrgb([lightness, a, b]: Triple): Triple {
  const l = Math.pow(lightness + 0.3963377774 * a + 0.2158037573 * b, 3);
  const m = Math.pow(lightness - 0.1055613458 * a - 0.0638541728 * b, 3);
  const s = Math.pow(lightness - 0.0894841775 * a - 1.291485548 * b, 3);
  return [
    encode(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    encode(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    encode(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
  ];
}

function rgbToHsl(color: Rgba): Triple {
  const r = color[0] / 255;
  const g = color[1] / 255;
  const b = color[2] / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const lightness = (max + min) / 2;
  const chroma = max - min;
  if (chroma === 0) return [Number.NaN, 0, lightness];
  const saturation = chroma / (1 - Math.abs(2 * lightness - 1));
  const sector =
    max === r ? ((g - b) / chroma + 6) % 6 : max === g ? (b - r) / chroma + 2 : (r - g) / chroma + 4;
  return [sector * 60, saturation, lightness];
}

function hslToSrgb([hue, saturation, lightness]: Triple): Triple {
  const chroma = (1 - Math.abs(2 * lightness - 1)) * saturation;
  const sector = ((((hue % 360) + 360) % 360) / 60);
  const x = chroma * (1 - Math.abs((sector % 2) - 1));
  const [r, g, b] =
    sector < 1
      ? [chroma, x, 0]
      : sector < 2
        ? [x, chroma, 0]
        : sector < 3
          ? [0, chroma, x]
          : sector < 4
            ? [0, x, chroma]
            : sector < 5
              ? [x, 0, chroma]
              : [chroma, 0, x];
  const offset = lightness - chroma / 2;
  return [clamp01(r + offset), clamp01(g + offset), clamp01(b + offset)];
}

export function toSpace(color: Rgba, space: PerceptualSpace): Triple {
  if (space === "hsl") return rgbToHsl(color);
  const lab = toOklab(color);
  if (space === "oklab") return lab;
  const chroma = Math.hypot(lab[1], lab[2]);
  const hue = chroma < ACHROMATIC_CHROMA ? Number.NaN : (Math.atan2(lab[2], lab[1]) * 180) / Math.PI;
  return [lab[0], chroma, hue];
}

export function fromSpace(values: Triple, space: PerceptualSpace): Triple {
  if (space === "hsl") return hslToSrgb(values);
  if (space === "oklab") return oklabToSrgb(values);
  const radians = (values[2] * Math.PI) / 180;
  return oklabToSrgb([values[0], values[1] * Math.cos(radians), values[1] * Math.sin(radians)]);
}

function numberOf(text: string): number | undefined {
  const value = NUMBER_TEXT.test(text) ? Number(text) : Infinity;
  return Number.isFinite(value) ? value : undefined;
}

function amountOf(text: string, full: number): number | undefined {
  if (!text.endsWith("%")) return numberOf(text);
  const percent = numberOf(text.slice(0, -1));
  return percent === undefined ? undefined : (percent / 100) * full;
}

function shareOf(text: string): number | undefined {
  const share = amountOf(text.endsWith("%") ? text : `${text}%`, 1);
  return share === undefined ? undefined : clamp01(share);
}

function hueOf(text: string): number | undefined {
  const [, amount, unit = "deg"] = HUE_TEXT.exec(text) ?? ["", text];
  const value = numberOf(amount);
  return value === undefined ? undefined : value * DEGREES[unit];
}

function channelsOf(args: string): { parts: string[]; alpha: number } | undefined {
  const [main, ...slashed] = args.split("/");
  const listed = main.includes(",") ? main.split(",") : main.trim().split(/\s+/);
  const isWhole = slashed.length === 0 ? listed.length === 3 || listed.length === 4 : slashed.length === 1 && listed.length === 3;
  if (!isWhole) return undefined;
  const parts = [...listed, ...slashed].map((part) => part.trim());
  const alpha = parts.length === 4 ? amountOf(parts[3], 1) : 1;
  return alpha === undefined ? undefined : { parts, alpha: clamp01(alpha) };
}

function functionColor(name: string, args: string): Rgba | undefined {
  if (name === "color-mix") return mixOf(args);
  const channels = channelsOf(args);
  if (channels === undefined) return undefined;
  const { parts, alpha } = channels;
  const opaque = opaqueColor(name, parts);
  return opaque === undefined ? undefined : [...opaque, alpha];
}

function opaqueColor(name: string, [first, second, third]: string[]): Triple | undefined {
  if (name === "rgb" || name === "rgba") {
    const [r, g, b] = [first, second, third].map((part) => amountOf(part, 255));
    if (r === undefined || g === undefined || b === undefined) return undefined;
    return [r, g, b].map((channel) => Math.min(255, Math.max(0, channel))) as Triple;
  }
  if (name === "hsl" || name === "hsla") {
    const [hue, saturation, lightness] = [hueOf(first), shareOf(second), shareOf(third)];
    if (hue === undefined || saturation === undefined || lightness === undefined) return undefined;
    return bytesOf(fromSpace([hue, saturation, lightness], "hsl"));
  }
  if (name === "oklab" || name === "oklch") {
    const lightness = amountOf(first, 1);
    const across = amountOf(second, OKLAB_FULL_AXIS);
    const last = name === "oklch" ? hueOf(third) : amountOf(third, OKLAB_FULL_AXIS);
    if (lightness === undefined || across === undefined || last === undefined) return undefined;
    return bytesOf(fromSpace([clamp01(lightness), name === "oklch" ? Math.max(0, across) : across, last], name));
  }
  return undefined;
}

function bytesOf([r, g, b]: Triple): Triple {
  return [r * 255, g * 255, b * 255];
}

function splitOutside(text: string, separator: RegExp): string[] {
  const parts = [""];
  let depth = 0;
  for (const character of text) {
    if (character === "(") depth++;
    if (character === ")") depth--;
    if (depth === 0 && separator.test(character)) parts.push("");
    else parts[parts.length - 1] += character;
  }
  return parts.map((part) => part.trim());
}

function mixPart(text: string): { color: Rgba; share: number | undefined } | undefined {
  const words = splitOutside(text, /\s/).filter((word) => word !== "");
  const percents = words.filter((word) => word.endsWith("%"));
  const [name] = words.filter((word) => !word.endsWith("%"));
  if (name === undefined || words.length !== percents.length + 1 || percents.length > 1) return undefined;
  const color = colorOf(name);
  if (color === undefined) return undefined;
  if (percents.length === 0) return { color, share: undefined };
  const share = amountOf(percents[0], 1);
  return share === undefined || share < 0 || share > 1 ? undefined : { color, share };
}

function mixOf(args: string): Rgba | undefined {
  const [method, ...colors] = splitOutside(args, /,/);
  const [start, spaceName, hueMethod, ...hueWords] = method.split(/\s+/);
  const space = MIX_SPACES.get(spaceName);
  if (start !== "in" || space === undefined || colors.length !== 2) return undefined;
  if (hueMethod !== undefined && !(HUE_INDEX[space] !== undefined && hueMethod in HUE_SWEEPS && hueWords.join(" ") === "hue")) {
    return undefined;
  }
  const [first, second] = colors.map(mixPart);
  if (first === undefined || second === undefined) return undefined;
  const firstShare = first.share ?? 1 - (second.share ?? 0.5);
  const secondShare = second.share ?? 1 - firstShare;
  const total = firstShare + secondShare;
  if (total <= 0) return undefined;
  const mixed = mixIn(space, (hueMethod ?? "shorter") as HueMethod, first.color, second.color, firstShare / total);
  return [mixed[0], mixed[1], mixed[2], mixed[3] * Math.min(1, total)];
}

function mixIn(space: MixSpace, method: HueMethod, first: Rgba, second: Rgba, share: number): Rgba {
  const from = toMixSpace(first, space);
  const to = toMixSpace(second, space);
  const alpha = first[3] * share + second[3] * (1 - share);
  const weight = alpha === 0 ? share : (first[3] * share) / alpha;
  const values = from.map((value, index) => {
    if (index !== HUE_INDEX[space]) return value * weight + to[index] * (1 - weight);
    const start = Number.isNaN(value) ? to[index] : value;
    if (Number.isNaN(start)) return 0;
    const end = Number.isNaN(to[index]) ? start : to[index];
    return start + HUE_SWEEPS[method](end - start) * (1 - share);
  }) as Triple;
  return [...bytesOf(fromMixSpace(values, space)), alpha];
}

function toMixSpace(color: Rgba, space: MixSpace): Triple {
  if (space === "srgb") return [color[0] / 255, color[1] / 255, color[2] / 255];
  if (space === "srgb-linear") return [linearize(color[0]), linearize(color[1]), linearize(color[2])];
  return toSpace(color, space);
}

function fromMixSpace(values: Triple, space: MixSpace): Triple {
  if (space === "srgb") return values;
  if (space === "srgb-linear") return [encode(values[0]), encode(values[1]), encode(values[2])];
  return fromSpace(values, space);
}

function colorOf(text: string): Rgba | undefined {
  const value = text.trim().toLowerCase();
  if (value === "transparent") return [0, 0, 0, 0];
  const hex = HEX_COLOR.exec(value);
  if (hex) {
    const digits = hex[1].length <= 4 ? [...hex[1]].map((digit) => digit + digit).join("") : hex[1];
    const byte = (at: number) => parseInt(digits.slice(at, at + 2), 16);
    return [byte(0), byte(2), byte(4), digits.length === 8 ? byte(6) / 255 : 1];
  }
  const named = NAMED_COLORS.get(value);
  if (named !== undefined) return [named >> 16, (named >> 8) & 0xff, named & 0xff, 1];
  const functional = FUNCTION_COLOR.exec(value);
  return functional === null ? undefined : functionColor(functional[1], functional[2]);
}

export function isColor(text: string): boolean {
  return colorOf(text) !== undefined;
}

export function parseColor(text: string, component: string): Rgba {
  const color = colorOf(text);
  if (color !== undefined) return color;
  throw new Error(
    `${component}: unknown color "${text}"; supported: a CSS name, #rgb, #rgba, #rrggbb, #rrggbbaa, rgb(), hsl(), oklab(), oklch(), color-mix()`,
  );
}

export function fadedColor(color: string, opacity: number): string {
  return opacity >= 1 ? color : `color-mix(in srgb, ${color} ${opacity * 100}%, transparent)`;
}
