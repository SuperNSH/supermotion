import { computed, Text, View, type JSX, type TextStyle, type ViewStyle } from "nsh";

import { parseColor } from "./color-parse";
import { ConfigContext, isAudioPass } from "./host";
import { RuntimeShader, type RuntimeShaderUniforms } from "./runtime-shader";
import { measureTextUnits, type TextFont } from "./text";
import { ONE_TEXT } from "./text-layout";
import { useTheme } from "./styles";
import { styleOf, type StyleProp } from "./style";

export const jellyShapeKinds = [
  "circle",
  "roundedBox",
  "squircle",
  "ring",
  "pin",
  "sparkle",
  "capsule",
  "heart",
  "bag",
  "doc",
  "envelope",
  "letterG",
  "plane",
  "sheets",
  "drive",
  "calendar",
  "bananas",
  "gmail",
] as const;

export type JellyShapeKind = (typeof jellyShapeKinds)[number];

export type JellyColorMode = "solid" | "gradient" | "polar" | "iridescent" | "brand";

export type JellyFinish = "jelly" | "luminous";

export type GooeyMorphStyle = "gooey" | "marble";

export type JellyPrimitive = {
  kind: JellyShapeKind;
  x?: number;
  y?: number;
  size?: number | readonly [number, number];
};

export type JellyShape = JellyShapeKind | { readonly kind: JellyShapeKind; readonly shapes?: readonly JellyPrimitive[] };

const MAX_PRIMITIVES = 4;
const MAX_COLORS = 4;
const COLOR_MODES: readonly JellyColorMode[] = ["solid", "gradient", "polar", "iridescent", "brand"];
const FINISHES: readonly JellyFinish[] = ["jelly", "luminous"];
const MORPH_STYLES: readonly GooeyMorphStyle[] = ["gooey", "marble"];
const RADIANS = Math.PI / 180;

const DEFAULT_SIZES: Record<JellyShapeKind, readonly [number, number]> = {
  circle: [0.78, 0.78],
  roundedBox: [0.8, 0.62],
  squircle: [0.78, 0.78],
  ring: [0.74, 0.74],
  pin: [0.62, 0.82],
  sparkle: [0.8, 0.8],
  capsule: [0.88, 0.34],
  heart: [0.5, 0.5],
  bag: [0.64, 0.76],
  doc: [0.54, 0.74],
  envelope: [0.84, 0.58],
  letterG: [0.76, 0.76],
  plane: [0.76, 0.76],
  sheets: [0.74, 0.6],
  drive: [0.76, 0.72],
  calendar: [0.64, 0.68],
  bananas: [0.68, 0.8],
  gmail: [0.78, 0.66],
};

const DEFAULT_JELLY_COLORS: readonly string[] = ["#9ff0ff", "#38bdf8", "#4f46e5"];

function read<T>(value: T | (() => T)): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

function finite(who: string, label: string, value: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${who}: ${label} must be a finite number, got ${String(value)}`);
  }
  return value;
}

function ranged(who: string, label: string, value: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < min || value > max) {
    throw new Error(`${who}: ${label} must be a number from ${min} to ${max}, got ${String(value)}`);
  }
  return value;
}

function fraction(who: string, label: string, value: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${who}: ${label} must be a finite number, got ${String(value)}`);
  }
  return Math.min(1, Math.max(0, value));
}

function kindOf(who: string, kind: unknown): JellyShapeKind {
  if (typeof kind !== "string" || !(jellyShapeKinds as readonly string[]).includes(kind)) {
    throw new Error(`${who}: kind must be one of ${jellyShapeKinds.join(", ")}, got ${JSON.stringify(kind)}`);
  }
  return kind as JellyShapeKind;
}

function modeOf(who: string, mode: unknown): JellyColorMode {
  if (typeof mode !== "string" || !(COLOR_MODES as readonly string[]).includes(mode)) {
    throw new Error(`${who}: colorMode must be one of ${COLOR_MODES.join(", ")}, got ${JSON.stringify(mode)}`);
  }
  return mode as JellyColorMode;
}

function finishOf(who: string, finish: unknown): JellyFinish {
  if (typeof finish !== "string" || !(FINISHES as readonly string[]).includes(finish)) {
    throw new Error(`${who}: finish must be one of ${FINISHES.join(", ")}, got ${JSON.stringify(finish)}`);
  }
  return finish as JellyFinish;
}

function morphStyleOf(who: string, style: unknown): GooeyMorphStyle {
  if (typeof style !== "string" || !(MORPH_STYLES as readonly string[]).includes(style)) {
    throw new Error(`${who}: morphStyle must be one of ${MORPH_STYLES.join(", ")}, got ${JSON.stringify(style)}`);
  }
  return style as GooeyMorphStyle;
}

function rgbOf(who: string, label: string, text: string): readonly [number, number, number] {
  const [r, g, b] = parseColor(text, `${who}: ${label}`);
  return [r / 255, g / 255, b / 255];
}

function paletteOf(
  who: string,
  label: string,
  colors: readonly string[] | undefined,
): readonly (readonly [number, number, number])[] {
  const input = colors === undefined || colors.length === 0 ? DEFAULT_JELLY_COLORS : colors;
  if (!Array.isArray(input)) {
    throw new Error(`${who}: ${label} must be a list of colors, got ${String(input)}`);
  }
  if (input.length > MAX_COLORS) {
    throw new Error(`${who}: ${label} takes at most ${MAX_COLORS} colors, got ${input.length}`);
  }
  const out: (readonly [number, number, number])[] = input.map((color) => rgbOf(who, label, color));
  while (out.length < MAX_COLORS) out.push(out[out.length - 1]);
  return out;
}

type Slot = { readonly kind: number; readonly off: readonly [number, number]; readonly size: readonly [number, number] };

const EMPTY_SLOT: Slot = { kind: -1, off: [0, 0], size: [0, 0] };

function sizeOf(who: string, primitive: JellyPrimitive, kind: JellyShapeKind): readonly [number, number] {
  const raw = primitive.size;
  if (raw === undefined) return DEFAULT_SIZES[kind];
  const pair: readonly number[] = typeof raw === "number" ? [raw, raw] : raw;
  if (!Array.isArray(pair) || pair.length !== 2 || !pair.every((value) => typeof value === "number" && value > 0)) {
    throw new Error(`${who}: shape size must be a positive number or a pair of positive numbers, got ${String(raw)}`);
  }
  return [pair[0], pair[1]];
}

function slotOf(who: string, primitive: JellyPrimitive): Slot {
  if (primitive === null || typeof primitive !== "object") {
    throw new Error(`${who}: every shape must be { kind, x?, y?, size? }, got ${String(primitive)}`);
  }
  const kind = kindOf(who, primitive.kind);
  return {
    kind: jellyShapeKinds.indexOf(kind),
    off: [finite(who, "shape x", primitive.x ?? 0), finite(who, "shape y", primitive.y ?? 0)],
    size: sizeOf(who, primitive, kind),
  };
}

function slotsOf(who: string, shape: JellyShape): readonly Slot[] {
  if (typeof shape === "string") return [slotOf(who, { kind: shape })];
  if (shape === null || typeof shape !== "object") {
    throw new Error(`${who}: shape must be a kind name or { kind, shapes? }, got ${String(shape)}`);
  }
  const kind = kindOf(who, shape.kind);
  const shapes = shape.shapes;
  if (shapes === undefined || shapes.length === 0) return [slotOf(who, { kind })];
  if (!Array.isArray(shapes)) {
    throw new Error(`${who}: shapes must be a list of primitives, got ${String(shapes)}`);
  }
  if (shapes.length > MAX_PRIMITIVES) {
    throw new Error(`${who}: takes at most ${MAX_PRIMITIVES} shapes, got ${shapes.length}`);
  }
  return shapes.map((primitive) => slotOf(who, primitive));
}

function slotDeclarations(side: "A" | "B"): string {
  const lines: string[] = [];
  for (let i = 0; i < MAX_PRIMITIVES; i++) {
    lines.push(`uniform float uKind${side}${i}; uniform vec2 uOff${side}${i}; uniform vec2 uSize${side}${i};`);
  }
  return lines.join("\n");
}

function slotSet(side: "A" | "B"): string {
  const lines = [`float set${side}(vec2 p) {`, `  float d = shapeSdf(p, uKind${side}0, uOff${side}0, uSize${side}0);`];
  for (let i = 1; i < MAX_PRIMITIVES; i++) {
    lines.push(`  d = smin(d, shapeSdf(p, uKind${side}${i}, uOff${side}${i}, uSize${side}${i}), uSmin);`);
  }
  lines.push("  return d;", "}");
  return lines.join("\n");
}

function detailSet(): string {
  const lines = ["float detailAt(vec2 p) {", "  float d = 1000.0;"];
  for (const side of ["A", "B"] as const) {
    for (let i = 0; i < MAX_PRIMITIVES; i++) {
      lines.push(`  d = min(d, detailSdf(p, uKind${side}${i}, uOff${side}${i}, uSize${side}${i}));`);
    }
  }
  lines.push("  return d;", "}");
  return lines.join("\n");
}

const SHADER_HEADER = `uniform vec2 uRes;
uniform float uScale;
uniform vec2 uStretch;
uniform float uRot;
uniform float uSpinY;
uniform float uBevel;
uniform float uGloss;
uniform float uRim;
uniform float uGlow;
uniform float uOpacity;
uniform float uDetail;
uniform float uSmin;
uniform float uMorph;
uniform float uGoo;
uniform float uMorphStyle;
uniform float uFinish;
uniform float uColorAngle;
uniform float uModeA;
uniform float uStopsA;
uniform vec3 uA0;
uniform vec3 uA1;
uniform vec3 uA2;
uniform vec3 uA3;
uniform float uModeB;
uniform float uStopsB;
uniform vec3 uB0;
uniform vec3 uB1;
uniform vec3 uB2;
uniform vec3 uB3;`;

const SHADER_FUNCTIONS = `float dot2(vec2 v) { return dot(v, v); }

float angleOf(vec2 p) {
  if (abs(p.x) < 0.000001) { return p.y >= 0.0 ? 1.5707963 : -1.5707963; }
  float a = atan(p.y / p.x);
  if (p.x < 0.0) { a += p.y >= 0.0 ? 3.1415927 : -3.1415927; }
  return a;
}

vec2 rot2(vec2 p, float a) {
  float c = cos(a);
  float s = sin(a);
  return vec2(c * p.x - s * p.y, s * p.x + c * p.y);
}

float smin(float a, float b, float k) {
  if (k <= 0.0001) { return min(a, b); }
  float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
  return mix(b, a, h) - k * h * (1.0 - h);
}

float smax(float a, float b, float k) {
  return -smin(-a, -b, k);
}

float sdRoundBox(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + vec2(r);
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

float sdSegment(vec2 p, vec2 a, vec2 b) {
  vec2 pa = p - a;
  vec2 ba = b - a;
  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.000001), 0.0, 1.0);
  return length(pa - ba * h);
}

float sdUnevenCapsule(vec2 p, vec2 pa, vec2 pb, float ra, float rb) {
  vec2 ba = pb - pa;
  float l = sqrt(max(dot(ba, ba), 0.000001));
  vec2 d = ba / l;
  vec2 q = p - pa;
  float y = dot(q, d);
  float x = abs(dot(q, vec2(-d.y, d.x)));
  float b = clamp((ra - rb) / l, -0.999, 0.999);
  float a = sqrt(max(1.0 - b * b, 0.000001));
  float k = dot(vec2(x, y), vec2(-b, a));
  if (k < 0.0) { return length(vec2(x, y)) - ra; }
  if (k > a * l) { return length(vec2(x, y - l)) - rb; }
  return dot(vec2(x, y), vec2(a, b)) - ra;
}

float sdArcSym(vec2 p, float halfAngle, float ra, float rb) {
  vec2 sc = vec2(sin(halfAngle), cos(halfAngle));
  p.x = abs(p.x);
  if (sc.y * p.x > sc.x * p.y) { return length(p - sc * ra) - rb; }
  return abs(length(p) - ra) - rb;
}

float sdTriUp(vec2 p, float r) {
  const float k = 1.7320508;
  p.y = -p.y;
  p.x = abs(p.x) - r;
  p.y = p.y + r / k;
  if (p.x + k * p.y > 0.0) { p = vec2(p.x - k * p.y, -k * p.x - p.y) * 0.5; }
  p.x -= clamp(p.x, -2.0 * r, 0.0);
  return -length(p) * sign(p.y);
}

float sdStar4(vec2 q, vec2 mag, float concavity) {
  float m = min(mag.x, mag.y);
  vec2 a = abs(q) / mag;
  float dArc = concavity - length(a - vec2(0.955, 0.955));
  float dTip = (a.x + a.y - 1.0) * 0.7071068;
  float dLim = max(a.x, a.y) - 0.985;
  return smax(smax(dArc, dTip, 0.095), dLim, 0.04) * m;
}

float sdBananaCurve(vec2 q, vec2 p0, vec2 p1, vec2 p2, float r0, float r1, float r2) {
  vec2 b0 = p0;
  vec2 b1 = 0.5625 * p0 + 0.375 * p1 + 0.0625 * p2;
  vec2 b2 = 0.25 * p0 + 0.5 * p1 + 0.25 * p2;
  vec2 b3 = 0.0625 * p0 + 0.375 * p1 + 0.5625 * p2;
  vec2 b4 = p2;
  float d = sdUnevenCapsule(q, b0, b1, r0, mix(r0, r1, 0.78));
  d = min(d, sdUnevenCapsule(q, b1, b2, mix(r0, r1, 0.78), r1));
  d = min(d, sdUnevenCapsule(q, b2, b3, r1, mix(r1, r2, 0.52)));
  d = min(d, sdUnevenCapsule(q, b3, b4, mix(r1, r2, 0.52), r2));
  return d;
}

float sdHeart(vec2 p) {
  p.x = abs(p.x);
  if (p.y + p.x > 1.0) { return sqrt(dot2(p - vec2(0.25, 0.75))) - 0.3535534; }
  return sqrt(min(dot2(p - vec2(0.0, 1.0)), dot2(p - 0.5 * max(p.x + p.y, 0.0)))) * sign(p.x - p.y);
}

float sdDigits31(vec2 q, vec2 mag) {
  float m = min(mag.x, mag.y);
  float stroke = m * 0.105;
  vec2 p3 = q - vec2(-mag.x * 0.23, mag.y * 0.06);
  vec2 t3 = rot2(p3 - vec2(0.0, -mag.y * 0.19), 1.54);
  float topLoop = sdArcSym(t3, 1.98, m * 0.195, stroke);
  vec2 b3 = rot2(p3 - vec2(0.0, mag.y * 0.19), 1.60);
  float botLoop = sdArcSym(b3, 2.02, m * 0.215, stroke);
  float d3 = min(topLoop, botLoop);

  vec2 p1 = q - vec2(mag.x * 0.30, mag.y * 0.06);
  float stem = sdSegment(p1, vec2(0.0, -mag.y * 0.38), vec2(0.0, mag.y * 0.39)) - stroke;
  float serif = sdSegment(p1, vec2(-mag.x * 0.18, -mag.y * 0.22), vec2(0.0, -mag.y * 0.38)) - stroke * 0.92;
  float d1 = min(stem, serif);
  return min(d3, d1);
}

float shapeSdf(vec2 p, float k, vec2 off, vec2 size) {
  if (k < 0.0) { return 1000.0; }
  vec2 q = p - off;
  vec2 mag = max(size, vec2(0.0001));
  float m = min(mag.x, mag.y);
  if (k < 0.5) {
    return length(q) - mag.x;
  }
  if (k < 1.5) {
    return sdRoundBox(q, mag, m * 0.30);
  }
  if (k < 2.5) {
    vec2 n = abs(q) / mag;
    return (pow(pow(n.x, 3.2) + pow(n.y, 3.2), 0.3125) - 1.0) * m;
  }
  if (k < 3.5) {
    return abs(length(q) - mag.x * 0.68) - mag.x * 0.20;
  }
  if (k < 4.5) {
    vec2 head = vec2(0.0, -mag.y * 0.24);
    vec2 tip = vec2(0.0, mag.y * 0.88);
    float rHead = mag.x * 0.96;
    float outer = sdUnevenCapsule(q, head, tip, rHead, mag.x * 0.11);
    float hole = length(q - head) - rHead * 0.53;
    return smax(outer, -hole, m * 0.016);
  }
  if (k < 5.5) {
    return sdStar4(q, mag, 0.785);
  }
  if (k < 6.5) {
    return sdRoundBox(q, mag, m);
  }
  if (k < 7.5) {
    vec2 n = vec2(q.x / mag.x, -q.y / mag.y);
    return sdHeart(n) * m;
  }
  if (k < 8.5) {
    float ty = clamp((q.y - mag.y * 0.18) / (mag.y * 0.68), -1.0, 1.0);
    float bodyOuter = sdRoundBox(
      vec2(q.x * (1.0 + 0.12 * ty), q.y - mag.y * 0.18),
      vec2(mag.x * 0.92, mag.y * 0.68),
      m * 0.16
    );
    vec2 sc = rot2(q - vec2(0.0, mag.y * 0.18), 0.7853982);
    float starHole = sdStar4(sc, vec2(m * 0.60, m * 0.60), 0.72);
    float body = smax(bodyOuter, -starHole, m * 0.015);
    vec2 hp = q - vec2(0.0, -mag.y * 0.58);
    float handle = sdArcSym(vec2(hp.x, -hp.y), 1.46, mag.x * 0.34, mag.x * 0.068);
    return min(body, handle);
  }
  if (k < 9.5) {
    float body = sdRoundBox(q, mag, m * 0.24);
    float fold = (q.x - q.y - (mag.x + mag.y * 0.34)) * 0.7071068;
    return smax(body, fold, m * 0.035);
  }
  if (k < 10.5) {
    return sdRoundBox(q, mag, m * 0.16);
  }
  if (k < 11.5) {
    float rMid = m * 0.74;
    float hw = m * 0.22;
    vec2 rq = rot2(q, -1.24);
    float cArc = sdArcSym(rq, 2.66, rMid, hw);
    float bar = sdRoundBox(q - vec2(m * 0.48, m * 0.09), vec2(m * 0.44, m * 0.185), m * 0.05);
    float rightClip = length(q) - (rMid + hw);
    float clippedBar = smax(bar, rightClip, m * 0.025);
    return smin(cArc, clippedBar, m * 0.025);
  }
  if (k < 12.5) {
    float fy = dot(q, vec2(0.7071068, -0.7071068));
    float fx = abs(dot(q, vec2(0.7071068, 0.7071068)));
    vec2 pq = vec2(fx, fy);
    float fuse = sdUnevenCapsule(pq, vec2(0.0, -m * 0.72), vec2(0.0, m * 0.88), m * 0.16, m * 0.215);
    float wing = sdUnevenCapsule(pq, vec2(m * 0.06, m * 0.26), vec2(m * 0.88, -m * 0.20), m * 0.265, m * 0.14);
    float tail = sdUnevenCapsule(pq, vec2(m * 0.04, -m * 0.52), vec2(m * 0.50, -m * 0.78), m * 0.185, m * 0.12);
    return smin(smin(fuse, wing, m * 0.09), tail, m * 0.08);
  }
  if (k < 13.5) {
    float card = sdRoundBox(q - vec2(-mag.x * 0.08, 0.0), vec2(mag.x * 0.84, mag.y * 0.94), m * 0.22);
    float tab = sdRoundBox(q - vec2(mag.x * 0.16, 0.0), vec2(mag.x * 0.78, mag.y * 0.74), m * 0.20);
    return min(card, tab);
  }
  if (k < 14.5) {
    float outerTri = sdTriUp(q - vec2(0.0, m * 0.14), m * 0.64) - m * 0.30;
    vec2 iq = q - vec2(0.0, m * 0.14);
    float innerTri = sdTriUp(vec2(iq.x, -iq.y), m * 0.225) - m * 0.02;
    return smax(outerTri, -innerTri, m * 0.015);
  }
  if (k < 15.5) {
    float cy = (q.y - mag.y * 0.04) / (mag.y * 0.30);
    float cinch = 1.0 + 0.06 * exp(-cy * cy);
    float page = sdRoundBox(vec2(q.x * cinch, q.y - mag.y * 0.06), vec2(mag.x * 0.94, mag.y * 0.88), m * 0.24);
    float topLip = sdRoundBox(q - vec2(0.0, -mag.y * 0.19), vec2(mag.x * 0.78, mag.y * 0.78), m * 0.20);
    return min(page, topLip);
  }
  if (k < 16.5) {
    float b3 = sdBananaCurve(
      q,
      vec2(m * 0.08, -m * 0.48),
      vec2(-m * 0.24, m * 0.08),
      vec2(-m * 0.76, m * 0.40),
      m * 0.16,
      m * 0.30,
      m * 0.12
    );
    float b2 = sdBananaCurve(
      q,
      vec2(m * 0.14, -m * 0.48),
      vec2(m * 0.12, m * 0.24),
      vec2(-m * 0.42, m * 0.74),
      m * 0.18,
      m * 0.34,
      m * 0.125
    );
    float b1 = sdBananaCurve(
      q,
      vec2(m * 0.22, -m * 0.46),
      vec2(m * 0.64, m * 0.30),
      vec2(m * 0.02, m * 0.96),
      m * 0.21,
      m * 0.40,
      m * 0.14
    );
    float stem = sdUnevenCapsule(q, vec2(m * 0.15, -m * 1.00), vec2(m * 0.15, -m * 0.44), m * 0.12, m * 0.16);
    return smin(min(min(b1, b2), b3), stem, m * 0.035);
  }
  float leftLeg = sdRoundBox(q - vec2(-mag.x * 0.71, mag.y * 0.08), vec2(mag.x * 0.245, mag.y * 0.82), m * 0.12);
  float rightLeg = sdRoundBox(q - vec2(mag.x * 0.71, mag.y * 0.08), vec2(mag.x * 0.245, mag.y * 0.82), m * 0.12);
  float leftDiag = sdSegment(q, vec2(-mag.x * 0.71, -mag.y * 0.60), vec2(0.0, mag.y * 0.16)) - m * 0.245;
  float rightDiag = sdSegment(q, vec2(mag.x * 0.71, -mag.y * 0.60), vec2(0.0, mag.y * 0.16)) - m * 0.245;
  return smin(min(leftLeg, rightLeg), smin(leftDiag, rightDiag, m * 0.035), m * 0.025);
}

float detailSdf(vec2 p, float k, vec2 off, vec2 size) {
  vec2 q = p - off;
  vec2 mag = max(size, vec2(0.0001));
  if (k > 8.5 && k < 9.5) {
    if (uFinish > 0.5) { return 1000.0; }
    float crease = abs(q.x - q.y - (mag.x + mag.y * 0.55) + 0.15) * 0.7071068;
    float mask = smoothstep(0.0, 0.08, q.x) * smoothstep(0.0, 0.08, -q.y);
    return mix(1000.0, crease, mask);
  }
  if (k > 9.5 && k < 10.5) {
    float left = sdSegment(q, vec2(-mag.x * 0.88, -mag.y * 0.92), vec2(0.0, mag.y * 0.02));
    float right = sdSegment(q, vec2(mag.x * 0.88, -mag.y * 0.92), vec2(0.0, mag.y * 0.02));
    return min(left, right);
  }
  return 1000.0;
}

vec3 brandColor(vec2 p, float k, vec2 off, vec2 size, vec3 fallback) {
  vec2 q = p - off;
  vec2 mag = max(size, vec2(0.0001));
  float m = min(mag.x, mag.y);
  if (k > 3.5 && k < 4.5) {
    vec2 c = vec2(0.0, -mag.y * 0.24);
    vec2 v = q - c;
    vec3 red = vec3(1.0, 0.27, 0.24);
    vec3 yel = vec3(1.0, 0.82, 0.08);
    vec3 grn = vec3(0.05, 0.77, 0.33);
    vec3 blu = vec3(0.22, 0.56, 1.0);
    vec3 col = blu;
    float wRed = smoothstep(0.78, 0.0, length(v / m - vec2(-0.62, -0.44)));
    float wYel = smoothstep(0.68, 0.0, length(v / m - vec2(-0.56, 0.46)));
    float wGrn = smoothstep(1.18, 0.0, length(v / m - vec2(0.18, 0.88)));
    float wTop = smoothstep(0.78, 0.0, length(v / m - vec2(0.32, -0.58)));
    col = mix(col, red, clamp(wRed * 1.3, 0.0, 1.0));
    col = mix(col, yel, clamp(wYel * 1.25, 0.0, 1.0));
    col = mix(col, grn, clamp(wGrn * 1.3, 0.0, 1.0));
    col = mix(col, vec3(0.30, 0.62, 1.0), clamp(wTop * 0.88, 0.0, 1.0));
    float cy = smoothstep(0.14, 0.60, v.y / m);
    col = mix(col, grn, cy * smoothstep(-0.35, 0.14, v.x / m));
    return col;
  }
  if (k > 4.5 && k < 5.5) {
    vec3 blu = mix(vec3(0.07, 0.42, 1.0), vec3(0.20, 0.55, 1.0), clamp(0.5 + q.x / m * 0.55, 0.0, 1.0));
    vec3 red = vec3(0.98, 0.29, 0.37);
    vec3 yel = vec3(1.0, 0.84, 0.10);
    vec3 grn = vec3(0.08, 0.79, 0.47);
    float wTop = exp(-dot2((q - vec2(0.0, -mag.y * 0.86)) / (m * 0.45)));
    float wLeft = exp(-dot2((q - vec2(-mag.x * 0.86, 0.0)) / (m * 0.44)));
    float wBot = exp(-dot2((q - vec2(0.0, mag.y * 0.86)) / (m * 0.42)));
    vec3 col = blu;
    col = mix(col, grn, clamp(wBot * 1.15, 0.0, 1.0));
    col = mix(col, yel, clamp(wLeft * 1.2, 0.0, 1.0));
    col = mix(col, red, clamp(wTop * 1.2, 0.0, 1.0));
    return col;
  }
  if (k > 7.5 && k < 8.5) {
    if (q.y < -mag.y * 0.45) { return vec3(0.34, 0.62, 1.0); }
    vec2 u = (q - vec2(0.0, mag.y * 0.18)) / m;
    vec3 yel = vec3(1.0, 0.80, 0.10);
    vec3 grn = vec3(0.10, 0.70, 0.32);
    vec3 red = vec3(0.96, 0.18, 0.14);
    vec3 blu = vec3(0.21, 0.51, 1.0);
    float r = length(u);
    float a = angleOf(u) + 0.42 * smoothstep(0.30, 0.92, r);
    if (a > 3.1415927) { a -= 6.2831853; }
    if (a < -3.1415927) { a += 6.2831853; }
    float e = 0.028;
    vec3 col = blu;
    col = mix(col, yel, smoothstep(-2.12 - e, -2.12 + e, a) * (1.0 - smoothstep(-0.55 - e, -0.55 + e, a)));
    col = mix(col, grn, smoothstep(-0.55 - e, -0.55 + e, a) * (1.0 - smoothstep(1.02 - e, 1.02 + e, a)));
    col = mix(col, red, smoothstep(1.02 - e, 1.02 + e, a) * (1.0 - smoothstep(2.59 - e, 2.59 + e, a)));
    return col;
  }
  if (k > 8.5 && k < 9.5) {
    float ty = clamp((q.y / mag.y) * 0.5 + 0.5, 0.0, 1.0);
    vec3 col = mix(vec3(0.10, 0.54, 1.0), vec3(0.45, 0.59, 1.0), smoothstep(0.54, 1.0, ty));
    float foldBox = sdRoundBox(q - vec2(mag.x * 0.64, -mag.y * 0.64), vec2(mag.x * 0.44, mag.y * 0.44), m * 0.15);
    float inFold = 1.0 - smoothstep(-0.008, 0.008, foldBox);
    col = mix(col, vec3(0.53, 0.81, 1.0), inFold);
    float l1 = sdSegment(q, vec2(-mag.x * 0.42, mag.y * 0.22), vec2(mag.x * 0.42, mag.y * 0.22)) - mag.x * 0.105;
    float l2 = sdSegment(q, vec2(-mag.x * 0.42, mag.y * 0.50), vec2(mag.x * 0.16, mag.y * 0.50)) - mag.x * 0.105;
    float lines = 1.0 - smoothstep(-0.007, 0.007, min(l1, l2));
    return mix(col, vec3(0.99, 0.995, 1.0), lines);
  }
  if (k > 10.5 && k < 11.5) {
    float a = angleOf(q);
    vec3 red = vec3(1.0, 0.28, 0.30);
    vec3 yel = vec3(1.0, 0.84, 0.10);
    vec3 grn = vec3(0.06, 0.77, 0.34);
    vec3 blu = vec3(0.18, 0.56, 1.0);
    vec3 col = blu;
    float wTop = smoothstep(1.25, 0.0, abs(a + 1.50));
    float wLeft = smoothstep(1.15, 0.0, min(abs(a - 3.1415927), abs(a + 3.1415927)));
    float wBot = smoothstep(1.15, 0.0, abs(a - 1.62));
    col = mix(col, grn, clamp(wBot * 1.25, 0.0, 1.0));
    col = mix(col, yel, clamp(wLeft * 1.3, 0.0, 1.0));
    col = mix(col, red, clamp(wTop * 1.3, 0.0, 1.0));
    float inBar = smoothstep(0.0, 0.15, q.x / m) * smoothstep(0.45, 0.15, abs(q.y / m - 0.10));
    col = mix(col, vec3(0.19, 0.57, 1.0), inBar);
    return col;
  }
  if (k > 11.5 && k < 12.5) {
    float fy = dot(q, vec2(0.7071068, -0.7071068)) / m;
    float fx = abs(dot(q, vec2(0.7071068, 0.7071068))) / m;
    vec3 tailCol = vec3(0.08, 0.27, 1.0);
    vec3 bodyCol = vec3(0.11, 0.46, 1.0);
    vec3 tipCol = vec3(0.20, 0.72, 1.0);
    vec3 col = mix(tailCol, bodyCol, smoothstep(-0.72, 0.35, fy));
    col = mix(col, tipCol, smoothstep(0.32, 0.84, fx));
    col = mix(col, tipCol, smoothstep(0.45, 0.88, fy) * 0.65);
    return col;
  }
  if (k > 12.5 && k < 13.5) {
    float card = sdRoundBox(q - vec2(-mag.x * 0.08, 0.0), vec2(mag.x * 0.84, mag.y * 0.94), m * 0.22);
    if (card > 0.004) { return vec3(0.20, 0.70, 0.40); }
    float tx = clamp((q.x / mag.x + 0.88) / 1.68, 0.0, 1.0);
    vec3 col = mix(vec3(0.08, 0.77, 0.34), vec3(0.08, 0.79, 0.62), smoothstep(0.15, 0.62, tx));
    col = mix(col, vec3(0.34, 0.82, 0.93), smoothstep(0.55, 1.0, tx));
    float hBar = sdSegment(q, vec2(-mag.x * 0.68, -mag.y * 0.26), vec2(mag.x * 0.26, -mag.y * 0.26)) - mag.y * 0.088;
    float vBar = sdSegment(q, vec2(-mag.x * 0.46, -mag.y * 0.56), vec2(-mag.x * 0.46, mag.y * 0.48)) - mag.y * 0.088;
    float crossMask = 1.0 - smoothstep(-0.007, 0.007, min(hBar, vBar));
    return mix(col, vec3(0.99, 0.995, 1.0), crossMask);
  }
  if (k > 13.5 && k < 14.5) {
    vec2 u = q / m;
    float seamLeft = smoothstep(-0.01, 0.01, u.y - 0.02);
    float seamTopRight = smoothstep(-0.01, 0.01, 0.866 * (u.x - 0.22) + 0.5 * (u.y - 0.02));
    float seamBotRight = smoothstep(-0.01, 0.01, 0.866 * (u.x - 0.01) - 0.5 * (u.y - 0.36));
    vec3 grn = mix(vec3(0.10, 0.78, 0.38), vec3(0.38, 0.82, 0.90), smoothstep(0.05, -0.45, u.x) * smoothstep(-0.22, 0.04, u.y));
    vec3 blu = mix(vec3(0.11, 0.50, 1.0), vec3(0.45, 0.61, 1.0), smoothstep(-0.18, 0.16, u.x) * smoothstep(0.24, 0.68, u.y));
    vec3 yel = vec3(1.0, 0.85, 0.06);
    vec3 col = mix(grn, blu, seamLeft);
    col = mix(col, yel, clamp(seamTopRight * seamBotRight, 0.0, 1.0));
    return col;
  }
  if (k > 14.5 && k < 15.5) {
    float cy = (q.y - mag.y * 0.04) / (mag.y * 0.30);
    float cinch = 1.0 + 0.06 * exp(-cy * cy);
    float page = sdRoundBox(vec2(q.x * cinch, q.y - mag.y * 0.06), vec2(mag.x * 0.94, mag.y * 0.88), m * 0.24);
    if (page > 0.004) { return vec3(0.80, 0.94, 1.0); }
    float ty = clamp((q.y / mag.y) * 0.5 + 0.5, 0.0, 1.0);
    vec3 col = mix(vec3(0.56, 0.69, 1.0), vec3(0.15, 0.56, 1.0), smoothstep(0.0, 0.55, ty));
    col = mix(col, vec3(0.16, 0.58, 1.0), smoothstep(0.55, 1.0, ty));
    float foldStep = smoothstep(-0.02, 0.02, q.y - mag.y * 0.04);
    col *= mix(1.03, 0.96, foldStep);
    float digits = 1.0 - smoothstep(-0.007, 0.007, sdDigits31(q, mag));
    return mix(col, vec3(0.99, 0.995, 1.0), digits);
  }
  if (k > 15.5 && k < 16.5) {
    float b3 = sdBananaCurve(q, vec2(m * 0.08, -m * 0.48), vec2(-m * 0.24, m * 0.08), vec2(-m * 0.76, m * 0.40), m * 0.16, m * 0.30, m * 0.12);
    float b2 = sdBananaCurve(q, vec2(m * 0.14, -m * 0.48), vec2(m * 0.12, m * 0.24), vec2(-m * 0.42, m * 0.74), m * 0.18, m * 0.34, m * 0.125);
    float b1 = sdBananaCurve(q, vec2(m * 0.22, -m * 0.46), vec2(m * 0.64, m * 0.30), vec2(m * 0.02, m * 0.96), m * 0.21, m * 0.40, m * 0.14);
    float stem = sdUnevenCapsule(q, vec2(m * 0.15, -m * 1.00), vec2(m * 0.15, -m * 0.44), m * 0.12, m * 0.16);
    vec3 yelBright = vec3(1.0, 0.89, 0.20);
    vec3 yelRich = vec3(1.0, 0.78, 0.09);
    vec3 yelShadow = vec3(0.93, 0.60, 0.06);
    vec3 col = yelRich;
    if (b3 < b2 && b3 < b1) {
      col = mix(yelShadow, yelRich, smoothstep(-0.04, 0.14, b2));
    } else if (b2 < b1) {
      col = mix(yelShadow, yelBright, smoothstep(-0.04, 0.16, b1));
    } else {
      col = mix(yelRich, yelBright, smoothstep(-0.18, 0.42, q.x / m));
    }
    float tip1 = 1.0 - smoothstep(m * 0.07, m * 0.16, length(q - vec2(-m * 0.04, m * 0.98)));
    float tip2 = 1.0 - smoothstep(m * 0.06, m * 0.14, length(q - vec2(-m * 0.48, m * 0.76)));
    float tip3 = 1.0 - smoothstep(m * 0.06, m * 0.13, length(q - vec2(-m * 0.82, m * 0.42)));
    float tips = clamp(tip1 + tip2 + tip3, 0.0, 1.0);
    col = mix(col, vec3(0.46, 0.27, 0.15), tips * 0.86);
    float stemMask = smoothstep(m * 0.05, -m * 0.05, q.y + m * 0.46);
    vec3 stemCol = mix(vec3(0.32, 0.78, 0.36), vec3(0.54, 0.90, 0.44), smoothstep(-0.98, -0.46, q.y / m));
    col = mix(col, stemCol, stemMask * smoothstep(0.08, -0.02, stem));
    return col;
  }
  if (k > 16.5) {
    vec2 u = q / mag;
    vec3 red = vec3(1.0, 0.18, 0.20);
    vec3 pink = vec3(1.0, 0.36, 0.57);
    vec3 org = vec3(1.0, 0.50, 0.16);
    vec3 yel = vec3(1.0, 0.76, 0.12);
    vec3 grn = vec3(0.11, 0.77, 0.48);
    vec3 blu = vec3(0.17, 0.58, 1.0);
    vec3 col = red;
    float topLeft = smoothstep(-0.18, 0.08, -(u.y + 0.45) - (u.x + 0.58) * 0.65);
    col = mix(col, pink, topLeft * smoothstep(0.1, -0.4, u.x));
    float rightDiag = smoothstep(0.05, 0.78, u.x);
    col = mix(col, org, rightDiag * smoothstep(0.35, -0.35, u.y));
    float topRight = smoothstep(0.35, 0.75, u.x) * smoothstep(-0.12, -0.58, u.y);
    col = mix(col, yel, topRight);
    float midRight = smoothstep(0.42, 0.62, u.x) * smoothstep(-0.36, -0.08, u.y);
    col = mix(col, grn, midRight);
    float botRight = smoothstep(0.42, 0.62, u.x) * smoothstep(0.14, 0.66, u.y);
    col = mix(col, blu, botRight);
    return col;
  }
  return fallback;
}`;

const SHADER_BODY = `float marbleFactor() {
  if (uMorphStyle < 0.5) { return 0.0; }
  float m = clamp(uMorph, 0.0, 1.0);
  float s = sin(3.1415927 * m);
  return pow(max(s, 0.0), 1.35);
}

float mixSdf(vec2 p) {
  if (uMorphStyle > 0.5) {
    float m = clamp(uMorph, 0.0, 1.0);
    if (m <= 0.0) { return setA(p); }
    if (m >= 1.0) { return setB(p); }
    float dOrb = length(p) - 0.56;
    if (m < 0.5) {
      float dA = setA(p);
      float aOut = smoothstep(0.0, 0.46, m);
      float k = 0.24 * sin(3.1415927 * aOut);
      float blended = mix(dA, dOrb, aOut);
      return mix(blended, smin(dA, dOrb, 0.16), k);
    }
    float dB = setB(p);
    float bIn = smoothstep(0.54, 1.0, m);
    float k = 0.24 * sin(3.1415927 * bIn);
    float blended = mix(dOrb, dB, bIn);
    return mix(blended, smin(dOrb, dB, 0.16), k);
  }
  if (uMorph <= 0.0) { return setA(p); }
  if (uMorph >= 1.0) { return setB(p); }
  float dA = setA(p);
  float dB = setB(p);
  float goo = 4.0 * uMorph * (1.0 - uMorph) * clamp(uGoo, 0.0, 1.0);
  float dBlob = smin(dA, dB, 0.04 + 0.30 * goo);
  float d = mix(mix(dA, dB, uMorph), dBlob, goo);
  return d - goo * 0.008 * sin(angleOf(p) * 5.0 + 1.3);
}

float colorCoord(vec2 p, float mode, float nz) {
  if (mode < 0.5) { return 0.0; }
  if (mode < 1.5) {
    vec2 dir = vec2(cos(uColorAngle), sin(uColorAngle));
    return clamp(0.5 + dot(p, dir) * 0.62, 0.0, 1.0);
  }
  float radial = smoothstep(0.0, 0.40, length(p));
  float turn = angleOf(p) / 6.2831853 + uColorAngle / 6.2831853;
  float wave = 0.5 - 0.5 * cos(6.2831853 * turn);
  return mix(0.5, wave, radial);
}

vec3 iridescentTint(vec2 p, float nz) {
  float radial = smoothstep(0.0, 0.40, length(p));
  float turn = angleOf(p) / 6.2831853 + uColorAngle / 6.2831853;
  float shift = 2.0 * mix(0.5, turn, radial) + (1.0 - clamp(nz, 0.0, 1.0)) * 0.65;
  return 0.5 + 0.5 * cos(6.2831853 * (shift + vec3(0.0, 0.33, 0.67)));
}

vec3 paletteAt(float t, vec3 c0, vec3 c1, vec3 c2, vec3 c3, float stops) {
  float x = clamp(t, 0.0, 1.0) * max(stops - 1.0, 0.0);
  vec3 c = c0;
  c = mix(c, c1, clamp(x, 0.0, 1.0));
  c = mix(c, c2, clamp(x - 1.0, 0.0, 1.0));
  c = mix(c, c3, clamp(x - 2.0, 0.0, 1.0));
  return c;
}

vec3 sideColor(
  vec2 p,
  float nz,
  float mode,
  float stops,
  vec3 c0,
  vec3 c1,
  vec3 c2,
  vec3 c3,
  float kind0,
  vec2 off0,
  vec2 size0
) {
  vec3 base = paletteAt(colorCoord(p, mode, nz), c0, c1, c2, c3, stops);
  if (mode > 3.5) {
    return brandColor(p, kind0, off0, size0, base);
  }
  if (mode < 2.5) { return base; }
  return mix(base, base * 0.35 + iridescentTint(p, nz) * 0.85, 0.62);
}

vec3 bodyColor(vec2 p, float nz, float mid, float marble) {
  vec2 cp = marble > 0.01 ? rot2(p, marble * 0.7) * mix(1.0, 0.78, marble) : p;
  float blendT = uMorphStyle > 0.5 ? smoothstep(0.24, 0.76, uMorph) : uMorph;
  vec3 mixed;
  if (blendT <= 0.0) {
    mixed = sideColor(cp, nz, uModeA, uStopsA, uA0, uA1, uA2, uA3, uKindA0, uOffA0, uSizeA0);
  } else if (blendT >= 1.0) {
    mixed = sideColor(cp, nz, uModeB, uStopsB, uB0, uB1, uB2, uB3, uKindB0, uOffB0, uSizeB0);
  } else {
    vec3 a = sideColor(cp, nz, uModeA, uStopsA, uA0, uA1, uA2, uA3, uKindA0, uOffA0, uSizeA0);
    vec3 b = sideColor(cp, nz, uModeB, uStopsB, uB0, uB1, uB2, uB3, uKindB0, uOffB0, uSizeB0);
    mixed = mix(a, b, blendT);
  }
  if (marble > 0.01) {
    vec3 orbGrad = mix(
      mix(vec3(1.0, 0.42, 0.32), vec3(0.16, 0.56, 1.0), smoothstep(-0.45, 0.35, p.x - p.y * 0.5)),
      vec3(0.14, 0.82, 0.52),
      smoothstep(0.15, 0.60, p.y - p.x * 0.3) * 0.65
    );
    mixed = mix(mixed, mix(mixed, orbGrad, 0.52), marble);
  }
  float grey = dot(mixed, vec3(0.2126, 0.7152, 0.0722));
  return clamp(mix(vec3(grey), mixed, 1.0 + 0.30 * mid), 0.0, 1.0);
}

vec4 main(vec2 fragCoord) {
  if (uOpacity <= 0.0) { return vec4(0.0); }
  float unitPx = max(min(uRes.x, uRes.y) * 0.5, 1.0);
  vec2 p = (fragCoord - uRes * 0.5) / unitPx;
  float c = cos(-uRot);
  float s = sin(-uRot);
  p = vec2(c * p.x - s * p.y, s * p.x + c * p.y);

  float spinCos = cos(uSpinY);
  float spinAbs = max(abs(spinCos), 0.14);
  float spinEdge = abs(sin(uSpinY));

  vec2 stretch = max(uStretch, vec2(0.05));
  float zoom = max(uScale, 0.05);
  float goo = 4.0 * uMorph * (1.0 - uMorph) * clamp(uGoo, 0.0, 1.0);
  p = p / stretch / zoom;
  p.x = p.x / spinAbs;
  if (uMorphStyle < 0.5) {
    p = vec2(p.x / (1.0 + 0.03 * goo), p.y * (1.0 + 0.06 * goo));
  }
  float aa = max(1.35 / (unitPx * zoom * min(stretch.x * spinAbs, stretch.y)), 0.0018);

  float d = mixSdf(p);
  float e = max(aa * 1.5, 0.0035);
  vec2 grad = vec2(mixSdf(p + vec2(e, 0.0)) - d, mixSdf(p + vec2(0.0, e)) - d) / e;
  float glen = max(length(grad), 0.0001);
  float dn = d / glen;
  vec2 gdir = grad / glen;

  float inside = 1.0 - smoothstep(-aa, aa, dn);
  float haloFalloff = uFinish > 0.5 ? 3.2 : 5.4;
  float haloLimit = uFinish > 0.5 ? 1.38 : 1.02;
  float glow = clamp(uGlow, 0.0, 4.0);
  float halo = (inside < 1.0 && glow > 0.0)
    ? exp(-max(dn, 0.0) * haloFalloff) * glow * (1.0 - smoothstep(0.62, haloLimit, length(p * vec2(spinAbs, 1.0))))
    : 0.0;
  if (inside <= 0.0 && halo <= 0.0) { return vec4(0.0); }

  float marble = marbleFactor();
  float bevel = max(uBevel, 0.02) * (1.0 + 0.22 * goo + 1.4 * marble);
  float u = clamp(-dn / bevel, 0.0, 1.0);
  float dome = sqrt(max(u * (2.0 - u), 0.0));
  float rr = clamp(length(p) / 1.02, 0.0, 1.0);
  float crown = sqrt(max(1.0 - rr * rr, 0.0));
  float ring = 0.58 + 0.42 * crown;
  float slope = ((1.0 - u) / max(dome, 0.30)) * ring / bevel;
  vec2 dh = -gdir * slope - p * (0.42 * dome / (1.0404 * max(crown, 0.10)));
  vec3 n = normalize(vec3(-dh.x, -dh.y, 1.0));

  vec3 base = bodyColor(p, n.z, goo, marble);
  vec3 lit = vec3(0.0);
  if (inside > 0.0) {
    if (uFinish > 0.5) {
      vec3 L1 = vec3(0.4497078, -0.6795584, 0.5796234);
      float wrap1 = clamp(dot(n, L1) * 0.5 + 0.5, 0.0, 1.0);
      float faceShade = mix(0.92 + 0.09 * wrap1, 0.56 + 0.48 * wrap1, marble);
      lit = base * faceShade;

      float ru = (u - 0.13) / 0.065;
      float ridgePos = exp(-ru * ru);
      float sdot = dot(gdir, vec2(0.6816037, -0.7317216));
      float s2 = sdot * sdot;
      float s4 = s2 * s2;
      float s10 = s4 * s4 * s2;
      float streak = s10 * ridgePos * (sdot >= 0.0 ? 0.95 : 0.80) * (1.0 - marble * 0.85);
      lit += vec3(1.0) * streak * uGloss * 0.92;

      float orbSpec = pow(max(dot(n, vec3(-0.3399830, -0.5399730, 0.7699615)), 0.0), 22.0);
      float orbRim = pow(1.0 - clamp(n.z, 0.0, 1.0), 2.6);
      lit += vec3(1.0) * orbSpec * marble * 0.92 * uGloss;
      lit += mix(base, vec3(1.0), 0.72) * orbRim * marble * 0.65 * uRim;
      lit += vec3(0.92, 0.97, 1.0) * spinEdge * 0.28 * (1.0 - u * 0.65);
    } else {
      vec3 L1 = vec3(-0.4471291, -0.6609734, 0.6026522);
      vec3 L2 = vec3(0.6592094, 0.5793053, 0.4794250);
      float wrap1 = clamp(dot(n, L1) * 0.5 + 0.5, 0.0, 1.0);
      float wrap2 = clamp(dot(n, L2) * 0.5 + 0.5, 0.0, 1.0);
      lit = base * (0.22 + 0.62 * wrap1 * wrap1 + 0.24 * wrap2);
      float key = pow(max(dot(n, vec3(-0.2497458, -0.3691895, 0.8951682)), 0.0), 110.0);
      float fill = pow(max(dot(n, vec3(0.3832321, 0.3367798, 0.8600654)), 0.0), 52.0);
      lit += vec3(1.0, 0.985, 0.96) * key * uGloss * 1.35;
      lit += mix(base, vec3(1.0), 0.55) * fill * uGloss * 0.26;
      float f0 = 1.0 - clamp(n.z, 0.0, 1.0);
      float fres = f0 * f0 * f0;
      lit += mix(base, vec3(1.0), 0.55) * fres * uRim * 1.05;
      float thin = 1.0 - u;
      lit += base * thin * thin * 0.24 * uRim;
      float ny = clamp(n.y, 0.0, 1.0);
      lit += vec3(1.0, 0.96, 0.92) * (ny * ny) * 0.06;
      lit *= mix(0.62, 1.0, smoothstep(0.0, 0.05, -dn));

      if (uDetail > 0.0) {
        float dt = detailAt(p) / max(aa * 2.0, 0.008);
        float crease = exp(-dt * dt) * uDetail;
        lit *= 1.0 - 0.36 * crease * inside;
      }
    }
  }

  vec3 haloCol = uFinish > 0.5 ? base * 0.85 : mix(base, vec3(1.0), 0.18);
  float haloStrength = uFinish > 0.5 ? 0.30 : 0.85;
  float alpha = inside + halo * haloStrength * (1.0 - inside);
  vec3 rgb = min(lit, vec3(1.0)) * inside + haloCol * halo * haloStrength * (1.0 - inside);
  return vec4(rgb, alpha) * uOpacity;
}`;

const JELLY_SKSL = [
  SHADER_HEADER,
  slotDeclarations("A"),
  slotDeclarations("B"),
  SHADER_FUNCTIONS,
  slotSet("A"),
  slotSet("B"),
  detailSet(),
  SHADER_BODY,
].join("\n\n");

type JellyUniformBlock = {
  readonly width: number;
  readonly height: number;
  readonly scale: number;
  readonly stretch: readonly [number, number];
  readonly rotation: number;
  readonly spinY: number;
  readonly bevel: number;
  readonly gloss: number;
  readonly rim: number;
  readonly glow: number;
  readonly opacity: number;
  readonly detail: number;
  readonly smoothness: number;
  readonly morph: number;
  readonly gooiness: number;
  readonly morphStyle: GooeyMorphStyle;
  readonly finish: JellyFinish;
  readonly colorAngle: number;
  readonly colorsA: readonly (readonly [number, number, number])[];
  readonly modeA: JellyColorMode;
  readonly colorsB: readonly (readonly [number, number, number])[];
  readonly modeB: JellyColorMode;
  readonly slotsA: readonly Slot[];
  readonly slotsB: readonly Slot[];
};

function slotUniforms(side: "A" | "B", slots: readonly Slot[]): Record<string, number | readonly number[]> {
  const out: Record<string, number | readonly number[]> = {};
  for (let i = 0; i < MAX_PRIMITIVES; i++) {
    const slot = slots[i] ?? EMPTY_SLOT;
    out[`uKind${side}${i}`] = slot.kind;
    out[`uOff${side}${i}`] = slot.off;
    out[`uSize${side}${i}`] = slot.size;
  }
  return out;
}

function paletteUniforms(
  side: "A" | "B",
  colors: readonly (readonly [number, number, number])[],
  mode: JellyColorMode,
): Record<string, number | readonly number[]> {
  return {
    [`uMode${side}`]: COLOR_MODES.indexOf(mode),
    [`uStops${side}`]: colors.length,
    [`u${side}0`]: colors[0],
    [`u${side}1`]: colors[1],
    [`u${side}2`]: colors[2],
    [`u${side}3`]: colors[3],
  };
}

function jellyUniforms(block: JellyUniformBlock): RuntimeShaderUniforms {
  return {
    uRes: [block.width, block.height],
    uScale: block.scale,
    uStretch: block.stretch,
    uRot: block.rotation * RADIANS,
    uSpinY: block.spinY * RADIANS,
    uBevel: block.bevel,
    uGloss: block.gloss,
    uRim: block.rim,
    uGlow: block.glow,
    uOpacity: block.opacity,
    uDetail: block.detail,
    uSmin: block.smoothness,
    uMorph: block.morph,
    uGoo: block.gooiness,
    uMorphStyle: MORPH_STYLES.indexOf(block.morphStyle),
    uFinish: FINISHES.indexOf(block.finish),
    uColorAngle: block.colorAngle,
    ...paletteUniforms("A", block.colorsA, block.modeA),
    ...paletteUniforms("B", block.colorsB, block.modeB),
    ...slotUniforms("A", block.slotsA),
    ...slotUniforms("B", block.slotsB),
  };
}

function JellyCanvas(props: {
  readonly width: number;
  readonly height: number;
  readonly build: () => JellyUniformBlock;
  readonly style?: StyleProp;
}): JSX.Element {
  return (
    <RuntimeShader
      source={JELLY_SKSL}
      width={props.width}
      height={props.height}
      uniforms={() => jellyUniforms(props.build())}
      style={props.style}
    />
  );
}

function squashOf(who: string, value: readonly [number, number] | undefined): readonly [number, number] {
  const pair = value ?? ([1, 1] as readonly [number, number]);
  const ok = Array.isArray(pair) && pair.length === 2 && pair.every((v) => typeof v === "number" && Number.isFinite(v));
  if (!ok) {
    throw new Error(`${who}: squash must be a pair of finite numbers, got ${String(value)}`);
  }
  return [ranged(who, "squash x", pair[0], 0.05, 20), ranged(who, "squash y", pair[1], 0.05, 20)];
}

export type GlossyJellyProps = {
  kind?: JellyShapeKind;
  shapes?: readonly JellyPrimitive[];
  colors?: readonly string[];
  colorMode?: JellyColorMode;
  colorAngle?: number | (() => number);
  finish?: JellyFinish;
  squash?: readonly [number, number] | (() => readonly [number, number]);
  rotation?: number | (() => number);
  spinY?: number | (() => number);
  scale?: number | (() => number);
  bevel?: number;
  gloss?: number;
  rim?: number;
  glow?: number | (() => number);
  smoothness?: number;
  opacity?: number | (() => number);
  width?: number;
  height?: number;
  style?: StyleProp;
};

export function GlossyJelly(props: GlossyJellyProps): JSX.Element | null {
  const config = ConfigContext();
  const who = "<GlossyJelly>";
  const width = ranged(who, "width", props.width ?? config.width, 1, 100000);
  const height = ranged(who, "height", props.height ?? config.height, 1, 100000);
  const slots = slotsOf(who, { kind: kindOf(who, props.kind ?? "circle"), shapes: props.shapes });
  const colors = paletteOf(who, "colors", props.colors);
  const mode = modeOf(who, props.colorMode ?? "gradient");
  const finish = finishOf(who, props.finish ?? "jelly");
  const defaultBevel = finish === "luminous" ? 0.14 : 0.34;
  const build = (): JellyUniformBlock => ({
    width,
    height,
    scale: ranged(who, "scale", read(props.scale ?? 1), 0.05, 20),
    stretch: squashOf(who, read(props.squash)),
    rotation: finite(who, "rotation", read(props.rotation ?? 0)),
    spinY: finite(who, "spinY", read(props.spinY ?? 0)),
    bevel: ranged(who, "bevel", props.bevel ?? defaultBevel, 0.03, 2),
    gloss: ranged(who, "gloss", props.gloss ?? 1, 0, 4),
    rim: ranged(who, "rim", props.rim ?? 1, 0, 4),
    glow: ranged(who, "glow", read(props.glow ?? 0.45), 0, 4),
    opacity: fraction(who, "opacity", read(props.opacity ?? 1)),
    detail: 1,
    smoothness: ranged(who, "smoothness", props.smoothness ?? 0.18, 0, 2),
    morph: 0,
    gooiness: 0,
    morphStyle: "gooey",
    finish,
    colorAngle: finite(who, "colorAngle", read(props.colorAngle ?? 0)) * RADIANS,
    colorsA: colors,
    modeA: mode,
    colorsB: colors,
    modeB: mode,
    slotsA: slots,
    slotsB: slots,
  });
  if (isAudioPass()) return null;
  return <JellyCanvas width={width} height={height} build={build} style={props.style} />;
}

export type GooeyMorphProps = {
  from: JellyShape | (() => JellyShape);
  to: JellyShape | (() => JellyShape);
  progress: number | (() => number);
  gooiness?: number;
  morphStyle?: GooeyMorphStyle;
  finish?: JellyFinish;
  fromColors?: readonly string[] | (() => readonly string[]);
  toColors?: readonly string[] | (() => readonly string[]);
  fromColorMode?: JellyColorMode | (() => JellyColorMode);
  toColorMode?: JellyColorMode | (() => JellyColorMode);
  colorAngle?: number | (() => number);
  squash?: readonly [number, number] | (() => readonly [number, number]);
  rotation?: number | (() => number);
  spinY?: number | (() => number);
  scale?: number | (() => number);
  bevel?: number;
  gloss?: number;
  rim?: number;
  glow?: number | (() => number);
  smoothness?: number;
  opacity?: number | (() => number);
  width?: number;
  height?: number;
  style?: StyleProp;
};

export function GooeyMorph(props: GooeyMorphProps): JSX.Element | null {
  const config = ConfigContext();
  const who = "<GooeyMorph>";
  const width = ranged(who, "width", props.width ?? config.width, 1, 100000);
  const height = ranged(who, "height", props.height ?? config.height, 1, 100000);
  const finish = finishOf(who, props.finish ?? "jelly");
  const morphStyle = morphStyleOf(who, props.morphStyle ?? "gooey");
  const defaultBevel = finish === "luminous" ? 0.14 : 0.36;
  const staticColorsA = typeof props.fromColors === "function" ? undefined : paletteOf(who, "fromColors", props.fromColors);
  const staticColorsB = typeof props.toColors === "function" ? undefined : paletteOf(who, "toColors", props.toColors);
  const staticSlotsA = typeof props.from === "function" ? undefined : slotsOf(who, props.from);
  const staticSlotsB = typeof props.to === "function" ? undefined : slotsOf(who, props.to);
  const build = (): JellyUniformBlock => ({
    width,
    height,
    scale: ranged(who, "scale", read(props.scale ?? 1), 0.05, 20),
    stretch: squashOf(who, read(props.squash)),
    rotation: finite(who, "rotation", read(props.rotation ?? 0)),
    spinY: finite(who, "spinY", read(props.spinY ?? 0)),
    bevel: ranged(who, "bevel", props.bevel ?? defaultBevel, 0.03, 2),
    gloss: ranged(who, "gloss", props.gloss ?? 1, 0, 4),
    rim: ranged(who, "rim", props.rim ?? 1, 0, 4),
    glow: ranged(who, "glow", read(props.glow ?? 0.5), 0, 4),
    opacity: fraction(who, "opacity", read(props.opacity ?? 1)),
    detail: 1,
    smoothness: ranged(who, "smoothness", props.smoothness ?? 0.14, 0, 2),
    morph: fraction(who, "progress", read(props.progress)),
    gooiness: ranged(who, "gooiness", props.gooiness ?? 1, 0, 1),
    morphStyle,
    finish,
    colorAngle: finite(who, "colorAngle", read(props.colorAngle ?? 0)) * RADIANS,
    colorsA: staticColorsA ?? paletteOf(who, "fromColors", read(props.fromColors)),
    modeA: modeOf(who, read(props.fromColorMode ?? "gradient")),
    colorsB: staticColorsB ?? paletteOf(who, "toColors", read(props.toColors)),
    modeB: modeOf(who, read(props.toColorMode ?? "gradient")),
    slotsA: staticSlotsA ?? slotsOf(who, read(props.from)),
    slotsB: staticSlotsB ?? slotsOf(who, read(props.to)),
  });
  if (isAudioPass()) return null;
  return <JellyCanvas width={width} height={height} build={build} style={props.style} />;
}

const PILL_HEIGHT = 84;

function luminanceOf(hex: string): number {
  const value = hex.trim();
  if (value.length !== 7 || value[0] !== "#") return 0;
  const r = Number.parseInt(value.slice(1, 3), 16);
  const g = Number.parseInt(value.slice(3, 5), 16);
  const b = Number.parseInt(value.slice(5, 7), 16);
  if (!Number.isFinite(r) || !Number.isFinite(g) || !Number.isFinite(b)) return 0;
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
}

function numberOr(who: string, label: string, value: number | (() => number) | undefined, fallback: number): number {
  return ranged(who, label, read(value ?? fallback), -100000, 100000);
}

export type GlassPillProps = {
  theme?: "dark" | "light" | "auto";
  tint?: string;
  edge?: string;
  blur?: number;
  radius?: number | (() => number);
  width?: number | (() => number);
  height?: number | (() => number);
  paddingX?: number | (() => number);
  gap?: number;
  rimColor?: string | (() => string);
  rimColors?: readonly string[] | (() => readonly string[]);
  rimIntensity?: number | (() => number);
  shadow?: number;
  style?: StyleProp;
  children?: JSX.Element;
};

type PillLook = {
  readonly light: boolean;
  readonly tint: string;
  readonly edge: string;
  readonly sheen: string;
  readonly hairline: string;
};

function pillLook(who: string, props: GlassPillProps): PillLook {
  const theme = props.theme ?? "auto";
  if (theme !== "dark" && theme !== "light" && theme !== "auto") {
    throw new Error(`${who}: theme must be "dark", "light" or "auto", got ${JSON.stringify(theme)}`);
  }
  const light = theme === "auto" ? luminanceOf(useTheme().palette.ground) > 0.55 : theme === "light";
  return {
    light,
    tint: props.tint ?? (light ? "rgba(255, 255, 255, 0.74)" : "rgba(22, 23, 26, 0.78)"),
    edge: props.edge ?? (light ? "rgba(15, 23, 42, 0.12)" : "rgba(255, 255, 255, 0.085)"),
    sheen: light
      ? "linear-gradient(180deg, rgba(255, 255, 255, 0.92) 0%, rgba(255, 255, 255, 0.30) 38%, rgba(255, 255, 255, 0) 100%)"
      : "linear-gradient(180deg, rgba(255, 255, 255, 0.05) 0%, rgba(255, 255, 255, 0.01) 34%, rgba(255, 255, 255, 0) 100%)",
    hairline: light ? "rgba(255, 255, 255, 0.95)" : "rgba(255, 255, 255, 0.55)",
  };
}

function rimGradientOf(colors: readonly string[] | undefined, fallback: string): string {
  if (colors !== undefined && colors.length >= 3) {
    return `linear-gradient(90deg, rgba(255,255,255,0) 0%, ${colors[0]} 26%, ${colors[1]} 50%, ${colors[2]} 74%, rgba(255,255,255,0) 100%)`;
  }
  if (colors !== undefined && colors.length === 2) {
    return `linear-gradient(90deg, rgba(255,255,255,0) 0%, ${colors[0]} 35%, ${colors[1]} 65%, rgba(255,255,255,0) 100%)`;
  }
  return `linear-gradient(90deg, rgba(255,255,255,0) 0%, ${fallback} 50%, rgba(255,255,255,0) 100%)`;
}

export function GlassPill(props: GlassPillProps): JSX.Element {
  const who = "<GlassPill>";
  const look = pillLook(who, props);
  const blur = ranged(who, "blur", props.blur ?? 22, 0, 200);
  const shadow = ranged(who, "shadow", props.shadow ?? 1, 0, 4);
  const height = (): number => {
    const value = numberOr(who, "height", props.height, PILL_HEIGHT);
    if (!(value > 0)) throw new Error(`${who}: height must be a positive number, got ${value}`);
    return value;
  };
  const radius = (): number =>
    props.radius === undefined ? height() / 2 : numberOr(who, "radius", props.radius, height() / 2);
  const bleed = (): number => Math.min(height() * 0.34, 62);
  const shell = (): ViewStyle => ({
    width: props.width === undefined ? undefined : numberOr(who, "width", props.width, 0),
    height: height(),
    borderRadius: radius(),
    borderWidth: 2,
    borderColor: look.edge,
    backgroundColor: look.tint,
    backdropFilter: `blur(${blur}px) saturate(1.35)`,
    boxShadow: look.light
      ? `inset 0 1px 0 rgba(255, 255, 255, 0.9), 0 ${8 * shadow}px ${24 * shadow}px rgba(15, 23, 42, ${0.12 * shadow})`
      : `inset 0 0 16px rgba(255, 255, 255, 0.035), 0 ${10 * shadow}px ${30 * shadow}px rgba(0, 0, 0, ${0.34 * shadow})`,
    overflow: "hidden",
    position: "relative",
    ...styleOf(props.style),
  });
  const content = (): ViewStyle => ({
    height: "100%",
    paddingHorizontal: numberOr(who, "paddingX", props.paddingX, Math.max(14, height() * 0.34)),
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: props.gap ?? 12,
  });
  const bleedStyle = (): ViewStyle => {
    const rimColor = props.rimColor === undefined ? "rgba(255, 255, 255, 0.55)" : read(props.rimColor);
    const rimIntensity = ranged(who, "rimIntensity", read(props.rimIntensity ?? 0.8), 0, 4);
    return {
      position: "absolute",
      left: "16%",
      right: "16%",
      top: -12,
      height: bleed(),
      opacity: rimIntensity * 0.72,
      backgroundImage: `radial-gradient(ellipse at 50% 0%, ${rimColor} 0%, rgba(255, 255, 255, 0) 74%)`,
      filter: "blur(18px)",
    };
  };
  const sheenStyle = (): ViewStyle => ({
    position: "absolute",
    left: 1,
    right: 1,
    top: 1,
    height: bleed(),
    backgroundImage: look.sheen,
  });
  const hairlineStyle = (): ViewStyle => {
    const rimColors = props.rimColors === undefined ? undefined : read(props.rimColors);
    const rimColor = props.rimColor === undefined ? look.hairline : read(props.rimColor);
    const rimIntensity = ranged(who, "rimIntensity", read(props.rimIntensity ?? 0.8), 0, 4);
    const inset = Math.max(radius() * 0.55, 16);
    return {
      position: "absolute",
      top: 0,
      left: inset,
      right: inset,
      height: 2.5,
      backgroundImage: rimGradientOf(rimColors, rimColor),
      opacity: Math.min(1, rimIntensity * 0.88),
      filter: "blur(0.5px)",
    };
  };
  if (isAudioPass()) {
    return <View style={shell()}>{props.children === undefined ? null : <View style={content()}>{props.children}</View>}</View>;
  }
  return (
    <View style={shell()}>
      <View style={bleedStyle()} />
      <View style={sheenStyle()} />
      <View style={hairlineStyle()} />
      <View style={content()}>{props.children}</View>
    </View>
  );
}

export type BlurRevealTextProps = {
  text: string;
  progress: number | (() => number);
  mode?: "word" | "char";
  maxBlur?: number;
  driftX?: number;
  driftY?: number;
  spread?: number;
  style?: StyleProp<TextStyle>;
};

function fontWeightOf(value: unknown, fallback: number): number {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (value === "bold") return 700;
  if (value === "normal") return 400;
  if (typeof value === "string" && value.trim() !== "") {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return fallback;
}

function fontSizeOf(value: unknown, fallback: number): number {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) return value;
  return fallback;
}

function textFontOf(style: TextStyle): TextFont {
  const textAlign = style.textAlign;
  return {
    fontFamily: typeof style.fontFamily === "string" ? style.fontFamily : undefined,
    fontSize: fontSizeOf(style.fontSize, 56),
    fontWeight: fontWeightOf(style.fontWeight, 600),
    fontStyle: style.fontStyle === "italic" ? "italic" : "normal",
    fontVariant: style.fontVariant,
    letterSpacing: typeof style.letterSpacing === "number" && Number.isFinite(style.letterSpacing) ? style.letterSpacing : 0,
    lineHeight: typeof style.lineHeight === "number" && Number.isFinite(style.lineHeight) ? style.lineHeight : 0,
    textAlign:
      textAlign === "center" || textAlign === "right" || textAlign === "justify" || textAlign === "left"
        ? textAlign
        : "left",
    color: typeof style.color === "string" ? style.color : undefined,
  };
}

export function BlurRevealText(props: BlurRevealTextProps): JSX.Element {
  const who = "<BlurRevealText>";
  if (typeof props.text !== "string") {
    throw new Error(`${who}: text must be a string, got ${String(props.text)}`);
  }
  const mode = props.mode ?? "word";
  if (mode !== "word" && mode !== "char") {
    throw new Error(`${who}: mode must be "word" or "char", got ${JSON.stringify(mode)}`);
  }
  const maxBlur = ranged(who, "maxBlur", props.maxBlur ?? 10, 0, 400);
  const driftX = finite(who, "driftX", props.driftX ?? 0);
  const driftY = finite(who, "driftY", props.driftY ?? 6);
  const spread = ranged(who, "spread", props.spread ?? 0.55, 0, 0.95);
  const style = styleOf(props.style);
  if (isAudioPass()) return <Text style={style}>{props.text}</Text>;

  const font = textFontOf(style);
  const measured = measureTextUnits(who, font, props.text, mode);
  const inked = computed(() => measured().units.filter((unit) => unit.text.trim() !== ""));
  const progress = computed(() => fraction(who, "progress", read(props.progress)));
  const span = Math.max(1 - spread, 0.05);
  const stepOf = (count: number): number => (count > 1 ? spread / (count - 1) : 0);
  const containerStyle = (): ViewStyle => ({
    position: "relative",
    width: measured().width,
    height: measured().height,
    ...style,
  });
  const poseOf = (index: number): TextStyle => {
    const units = inked();
    const unit = units[index];
    const local = Math.min(1, Math.max(0, (progress() - index * stepOf(units.length)) / span));
    const eased = local * local * (3 - 2 * local);
    const pose: TextStyle = {
      ...style,
      position: "absolute",
      left: unit?.x ?? 0,
      top: unit?.y ?? 0,
      width: (unit?.width ?? 0) + (font.fontSize ?? 56),
      height: unit?.height ?? 0,
      numberOfLines: 1,
      textAlign: "left",
      opacity: eased,
      translate: [driftX * (1 - eased), driftY * (1 - eased)],
    };
    const blur = maxBlur * (1 - eased);
    if (blur > 0.04) pose.filter = `blur(${blur}px)`;
    return pose;
  };
  const labels = inked().map((unit) => unit.text);
  return (
    <View nativeID={ONE_TEXT} style={containerStyle()}>
      {labels.map((label, index) => (
        <Text style={poseOf(index)}>{label}</Text>
      ))}
    </View>
  );
}
