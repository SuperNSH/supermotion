import { Ease } from "./easing";
import { Easing } from "./math";
import { CUE_STYLES, TEXT_MOTION_KINDS, TEXT_MOTION_UNITS, type Cue, type CueStyle, type TextMotion, type TextMotionKind, type TextMotionUnit } from "./text-motion";

export { BACK_TENSION } from "./text-motion";

import { clampFrame, clampMarks, PLAYBACK_RATES } from "./playback";
// why: every limit here is the one crates/supermotion/src/studio_edits.rs reads a sidecar with, so Save never writes a file it refuses.
export const MAX_LAYERS = 1024;
export const MAX_UNDO = 100;
export const MAX_KEYFRAMES = 512;
export const MAX_TRANSITION = 240;
export const DEFAULT_TRANSITION = 12;
export const MAX_DOCUMENT_BYTES = 2 * 1024 * 1024;
export const MAX_MARKER_LABEL = 120;
export const MAX_COORDINATE = 100_000;
export const MAX_SIZE = 3.4e38;
export const MAX_ROTATION = 36_000;
export const MAX_FRAMES = 10_000_000;
export const MAX_IMAGE_SRC = 512;
export const MAX_BLUR = 100;
export const MAX_SHADOW_BLUR = 200;
export const MAX_STROKE_WIDTH = 200;
export const MAX_PADDING = 400;
export const MAX_RADIUS = 400;
export const MAX_SHADOWS = 8;
export const MAX_ANCHOR = 10;
export const MIN_FRAMING_ZOOM = 0.1;
export const MAX_FRAMING_ZOOM = 20;
export const MIN_CUTOFF = 20;
export const MAX_CUTOFF = 20_000;
export const MAX_TEXT_LENGTH = 4000;
export const MAX_FONT_FAMILY_LENGTH = 40;
export const MAX_FONT_SIZE = 2000;
export const MIN_LETTER_SPACING = -20;
export const MAX_LETTER_SPACING = 40;
export const MAX_TEXT_WIDTH = 100_000;
export const MIN_SCALE = 0.01;
export const MAX_SCALE = 100;
export const MIN_STAR_POINTS = 3;
export const MAX_STAR_POINTS = 24;
export const MIN_STAR_INNER = 0.05;
export const MAX_STAR_INNER = 0.95;
export const MIN_HEAD_LENGTH = 4;
export const MAX_HEAD_LENGTH = 120;
export const MIN_HEAD_ANGLE = 5;
export const MAX_HEAD_ANGLE = 80;
export const BLUR_SIGMA = 24;
export const CSS_BLUR_RADIUS_PER_SIGMA = 1;
export const STAR_INNER = 0.45;
export const ARROW_HEAD = 24;
export const ARROW_ANGLE = Math.PI / 6;
export const STUDIO_FONT_FAMILIES = ["Inter", "Space Grotesk", "Newsreader", "Oswald", "JetBrains Mono"];
export const BLEND_MODES = ["normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "plus-darker", "plus-lighter"] as const;
export const FITS = ["fill", "cover", "contain", "none", "scale-down"] as const;
export const FONT_STYLES = ["normal", "italic"] as const;
export const TEXT_TRANSFORMS = ["none", "uppercase", "lowercase", "capitalize"] as const;
export const DECORATIONS = ["none", "underline", "line-through"] as const;
export const SNAP_MARGIN = 6;
export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 16;
export const NUDGE = 1;
export const NUDGE_BIG = 10;
export const DEFAULT_LAYER_DURATION = 90;
export const MAX_GROUP_DEPTH = 8;
export const MAX_GUIDES = 64;
export const MAX_AXIS_SCALE = 100;
export const MAX_FILTER = 4;
export const MAX_HUE = 360;
export const MAX_MASK_FRACTION = 4;
export const MAX_FEATHER = 400;
export const MAX_TEXT_STROKE = 100;
export const MAX_MOTION_DURATION = 240;
export const MAX_MOTION_STAGGER = 60;
export const MAX_CUES = 4096;
export const MAX_TRIM = 100_000;
export const MIN_RATE = 0.0625;
export const MAX_RATE = 16;
export const MAX_VOLUME = 4;
export const DEFAULT_ACTIVE_COLOR = "#ffd54a";
export const LABEL_COLORS = ["red", "orange", "yellow", "green", "teal", "blue", "violet", "pink"] as const;
export const MASK_SHAPES = ["rect", "ellipse"] as const;
export const VERTICAL_ALIGNS = ["top", "middle", "bottom"] as const;
export const KINDS = ["text", "shape", "badge", "image", "video", "audio", "group", "caption"] as const;
export const BASE_KINDS: readonly StudioKind[] = ["text", "shape", "badge", "image"];
export const SHAPES: readonly StudioShape[] = ["rect", "ellipse", "triangle", "star", "line", "arrow"];
export const ALIGNMENTS: readonly StudioAlign[] = ["left", "center", "right"];
export const BASE_EASINGS = ["linear", "easeIn", "easeOut", "easeInOut", "spring"] as const;
export const EASING_NAMES = [...BASE_EASINGS, "hold", "bounceOut", "elasticOut"] as const;
export const TRANSITION_KINDS: readonly TransitionKind[] = ["fade", "slideUp", "slideDown", "slideLeft", "slideRight", "scalePop", "blur", "wipe", "circleIris"];
export const BASE_KEYFRAME_PROPS = ["x", "y", "scale", "rotation", "opacity"] as const;
export const FILTER_KEYFRAME_PROPS = ["brightness", "contrast", "saturate", "hue"] as const;
export const FILTER_NAMES = [...FILTER_KEYFRAME_PROPS, "grayscale", "sepia", "invert"] as const;
export const CORNER_NAMES = ["topLeft", "topRight", "bottomRight", "bottomLeft"] as const;
export const CORNER_KEYFRAME_PROPS = ["radiusTopLeft", "radiusTopRight", "radiusBottomRight", "radiusBottomLeft"] as const;
export const FRAMING_KEYFRAME_PROPS = ["framingX", "framingY", "framingZoom"] as const;
export const TONE_MAPPINGS = ["auto", "none"] as const;
export const KEYFRAME_PROPS = [...BASE_KEYFRAME_PROPS, "width", "height", "scaleX", "scaleY", "blur", "radius", "strokeWidth", "fontSize", "letterSpacing", "volume", ...FILTER_KEYFRAME_PROPS, ...CORNER_KEYFRAME_PROPS, ...FRAMING_KEYFRAME_PROPS] as const;
export const CLAMPED_PROPS: readonly KeyframeProp[] = ["x", "y", "rotation", "opacity"];
export const COLOR_PROPS = ["fill", "stroke", "color"] as const;
export const EMPTY_DOCUMENT: StudioDocument = { layers: [], markers: [] };
export const DEFAULT_FILTERS: StudioFilters = { brightness: 1, contrast: 1, saturate: 1, hue: 0, grayscale: 0, sepia: 0, invert: 0 };
export const DEFAULT_MASK: StudioMask = { shape: "rect", x: 0, y: 0, width: 1, height: 1, radius: 0, feather: 0, invert: false };
export const DEFAULT_MEDIA: StudioMedia = { trim: 0, rate: 1, loop: false, volume: 1, muted: false, fadeIn: 0, fadeOut: 0, pan: 0, lowpass: null, highpass: null, reverse: false, toneMapping: "auto" };
export const CENTRE: StudioPoint = { x: 0.5, y: 0.5 };
export const DEFAULT_FRAMING: StudioFraming = { x: 0.5, y: 0.5, zoom: 1 };
export const DEFAULT_MOTION: StudioTextMotion = { kind: "rise", unit: "word", duration: 12, stagger: 2, easing: "easeOut" };

export type StudioTool = "select" | "text" | "shape" | "badge" | "hand" | "razor" | "slip";
export type StudioShape = "rect" | "ellipse" | "triangle" | "star" | "line" | "arrow";
export type StudioAlign = "left" | "center" | "right";
export type TransitionKind = "fade" | "slideUp" | "slideDown" | "slideLeft" | "slideRight" | "scalePop" | "blur" | "wipe" | "circleIris";
export type StudioShadow = { color: string; x: number; y: number; blur: number; inset: boolean };
export type StudioPoint = { x: number; y: number };
export type StudioFraming = StudioPoint & { zoom: number };
export type FilterName = (typeof FILTER_NAMES)[number];
export type CornerName = (typeof CORNER_NAMES)[number];
export type StudioCorners = Partial<Record<CornerName, number>>;
export type CornerRadii = [topLeft: number, topRight: number, bottomRight: number, bottomLeft: number];
export type StudioToneMapping = (typeof TONE_MAPPINGS)[number];
export type StudioBlendMode = (typeof BLEND_MODES)[number];
export type StudioFit = (typeof FITS)[number];
export type StudioFontStyle = (typeof FONT_STYLES)[number];
export type StudioTextTransform = (typeof TEXT_TRANSFORMS)[number];
export type StudioTextDecoration = (typeof DECORATIONS)[number];
export type StudioGradientStop = { at: number; color: string };
export type StudioGradient = { angle: number; stops: StudioGradientStop[] };
export type StudioFill = string | StudioGradient | null;
export type StudioKind = (typeof KINDS)[number];
export type StudioEasingName = (typeof EASING_NAMES)[number];
export type StudioEasing = StudioEasingName | `cubic-bezier(${string})`;
export type KeyframeProp = (typeof KEYFRAME_PROPS)[number];
export type ColorProp = (typeof COLOR_PROPS)[number];
export type Keyframe = { frame: number; value: number; easing: StudioEasing };
export type ColorKeyframe = { frame: number; value: string; easing: StudioEasing };
export type StudioKeyframes = Partial<Record<KeyframeProp, Keyframe[]>>;
export type StudioColorKeyframes = Partial<Record<ColorProp, ColorKeyframe[]>>;
export type StudioTransition = { kind: TransitionKind; duration: number; easing: StudioEasing; delay: number };
export type StudioLabel = (typeof LABEL_COLORS)[number];
export type StudioFilters = Record<FilterName, number>;
export type StudioMask = { shape: (typeof MASK_SHAPES)[number]; x: number; y: number; width: number; height: number; radius: number; feather: number; invert: boolean };
export type StudioVerticalAlign = (typeof VERTICAL_ALIGNS)[number];
export type StudioTextMotion = TextMotion<StudioEasing>;
export type StudioTextAnimation = { in: StudioTextMotion | null; out: StudioTextMotion | null };
export type StudioMedia = { trim: number; rate: number; loop: boolean; volume: number; muted: boolean; fadeIn: number; fadeOut: number; pan: number; lowpass: number | null; highpass: number | null; reverse: boolean; toneMapping: StudioToneMapping };
export type StudioCaption = { cues: Cue[]; style: CueStyle; activeColor: string };
export type StudioTextStyle = {
  text: string;
  fontFamily: string;
  fontSize: number;
  fontWeight: number;
  letterSpacing: number;
  lineHeight: number;
  align: StudioAlign;
  color: string;
  fontStyle: StudioFontStyle;
  textTransform: StudioTextTransform;
  textDecoration: StudioTextDecoration;
  maxWidth: number | null;
  stroke: string | null;
  strokeWidth: number;
  verticalAlign: StudioVerticalAlign;
};
export type StudioBoxStyle = { fill: StudioFill; stroke: string | null; strokeWidth: number; radius: number | null; corners: StudioCorners | null };
export type StudioLayer = {
  id: string;
  kind: StudioKind;
  name: string;
  visible: boolean;
  locked: boolean;
  from: number;
  duration: number;
  x: number;
  y: number;
  width: number;
  height: number;
  rotation: number;
  opacity: number;
  scale: number;
  scaleX: number;
  scaleY: number;
  blend: StudioBlendMode;
  blur: number;
  backdropBlur: number;
  src: string | null;
  fit: StudioFit;
  starPoints: number;
  starInner: number;
  headLength: number;
  headAngle: number;
  text: StudioTextStyle | null;
  box: StudioBoxStyle | null;
  shape: StudioShape | null;
  padding: number | null;
  anchor: StudioPoint;
  framing: StudioFraming;
  shadows: StudioShadow[];
  keyframes: StudioKeyframes;
  colorKeyframes: StudioColorKeyframes;
  transitionIn: StudioTransition | null;
  transitionOut: StudioTransition | null;
  parent: string | null;
  label: StudioLabel | null;
  filters: StudioFilters | null;
  filterOrder: readonly FilterName[];
  mask: StudioMask | null;
  textAnimation: StudioTextAnimation | null;
  media: StudioMedia | null;
  caption: StudioCaption | null;
};
export type StudioLayerPatch = {
  name?: string;
  visible?: boolean;
  from?: number;
  duration?: number;
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  rotation?: number;
  opacity?: number;
  scale?: number;
  scaleX?: number;
  scaleY?: number;
  blend?: StudioBlendMode;
  blur?: number;
  backdropBlur?: number;
  src?: string;
  fit?: StudioFit;
  starPoints?: number;
  starInner?: number;
  headLength?: number;
  headAngle?: number;
  text?: Partial<StudioTextStyle>;
  box?: Partial<StudioBoxStyle>;
  shape?: StudioShape;
  padding?: number;
  anchor?: Partial<StudioPoint>;
  framing?: Partial<StudioFraming>;
  shadows?: StudioShadow[];
  keyframes?: StudioKeyframes;
  colorKeyframes?: StudioColorKeyframes;
  transitionIn?: StudioTransition | null;
  transitionOut?: StudioTransition | null;
  label?: StudioLabel | null;
  filters?: Partial<StudioFilters> | null;
  filterOrder?: readonly FilterName[];
  mask?: Partial<StudioMask> | null;
  textAnimation?: { in?: Partial<StudioTextMotion> | null; out?: Partial<StudioTextMotion> | null } | null;
  media?: Partial<StudioMedia>;
  caption?: Partial<StudioCaption>;
};
export type StudioMarker = { frame: number; label: string; color?: StudioLabel };
export type StudioGuides = { x: number[]; y: number[] };
export type StudioProps = Record<string, unknown>;
export type StudioComp = { id: string; width: number; height: number; fps: number; duration: number };
export type StudioDocument = { layers: StudioLayer[]; markers: StudioMarker[]; guides?: StudioGuides; props?: StudioProps };
export type StudioDocuments = Record<string, StudioDocument>;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function finite(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function isShape(value: unknown): value is StudioShape {
  return SHAPES.includes(value as StudioShape);
}

export function isTransitionKind(value: unknown): value is TransitionKind {
  return TRANSITION_KINDS.includes(value as TransitionKind);
}

export function isAlign(value: unknown): value is StudioAlign {
  return ALIGNMENTS.includes(value as StudioAlign);
}

export function isBlend(value: unknown): value is StudioBlendMode {
  return BLEND_MODES.includes(value as StudioBlendMode);
}

export function isFit(value: unknown): value is StudioFit {
  return FITS.includes(value as StudioFit);
}

export function isFontStyle(value: unknown): value is StudioFontStyle {
  return FONT_STYLES.includes(value as StudioFontStyle);
}

export function isTextTransform(value: unknown): value is StudioTextTransform {
  return TEXT_TRANSFORMS.includes(value as StudioTextTransform);
}

export function isDecoration(value: unknown): value is StudioTextDecoration {
  return DECORATIONS.includes(value as StudioTextDecoration);
}

export function isGradient(value: unknown): value is StudioGradient {
  return isRecord(value) && finite(value.angle) && Array.isArray(value.stops);
}

export function isPrintableText(text: string): boolean {
  for (const char of text) {
    const code = char.charCodeAt(0);
    if (code < 32 || (code >= 127 && code <= 159)) return false;
  }
  return true;
}

export function isKind(value: unknown): value is StudioKind {
  return KINDS.includes(value as StudioKind);
}

export function isKeyframeProp(value: unknown): value is KeyframeProp {
  return KEYFRAME_PROPS.includes(value as KeyframeProp);
}

export function isColorProp(value: unknown): value is ColorProp {
  return COLOR_PROPS.includes(value as ColorProp);
}

export function isLabel(value: unknown): value is StudioLabel {
  return LABEL_COLORS.includes(value as StudioLabel);
}

export function isVerticalAlign(value: unknown): value is StudioVerticalAlign {
  return VERTICAL_ALIGNS.includes(value as StudioVerticalAlign);
}

export function isMotionKind(value: unknown): value is TextMotionKind {
  return TEXT_MOTION_KINDS.includes(value as TextMotionKind);
}

export function isMotionUnit(value: unknown): value is TextMotionUnit {
  return TEXT_MOTION_UNITS.includes(value as TextMotionUnit);
}

export function isCueStyle(value: unknown): value is CueStyle {
  return CUE_STYLES.includes(value as CueStyle);
}

const BEZIER = /^cubic-bezier\((-?\d+(?:\.\d{1,4})?), (-?\d+(?:\.\d{1,4})?), (-?\d+(?:\.\d{1,4})?), (-?\d+(?:\.\d{1,4})?)\)$/;
const MAX_BEZIER_Y = 5;
const MAX_CURVES = 256;
const curves = new Map<string, (p: number) => number>();

export type BezierPoints = [x1: number, y1: number, x2: number, y2: number];

export function parseBezier(text: string): BezierPoints | null {
  const match = BEZIER.exec(text);
  if (match === null) return null;
  const points = match.slice(1).map(Number) as BezierPoints;
  const [x1, y1, x2, y2] = points;
  const inside = x1 >= 0 && x1 <= 1 && x2 >= 0 && x2 <= 1 && Math.abs(y1) <= MAX_BEZIER_Y && Math.abs(y2) <= MAX_BEZIER_Y;
  return inside ? points : null;
}

export function isEasing(value: unknown): value is StudioEasing {
  return typeof value === "string" && (EASING_NAMES.includes(value as StudioEasingName) || parseBezier(value) !== null);
}

export function isBaseEasing(easing: StudioEasing): boolean {
  return (BASE_EASINGS as readonly string[]).includes(easing);
}

function bezierCurve(easing: string): (p: number) => number {
  const known = curves.get(easing);
  if (known !== undefined) return known;
  const points = parseBezier(easing);
  const curve = points === null ? Easing.linear : Easing.bezier(...points);
  if (curves.size >= MAX_CURVES) curves.clear();
  curves.set(easing, curve);
  return curve;
}

function elasticOut(p: number): number {
  if (p <= 0) return 0;
  return p >= 1 ? 1 : 2 ** (-10 * p) * Math.sin(((10 * p - 0.75) * 2 * Math.PI) / 3) + 1;
}

export function ease(easing: StudioEasing, p: number): number {
  switch (easing) {
    case "linear":
      return p;
    case "easeIn":
      return p * p * p;
    case "easeOut":
      return 1 - (1 - p) ** 3;
    case "easeInOut":
      return p < 0.5 ? 4 * p * p * p : 1 - (-2 * p + 2) ** 3 / 2;
    case "spring":
      return 1 - Math.exp(-6 * p) * Math.cos(2.5 * Math.PI * p);
    case "hold":
      return p < 1 ? 0 : 1;
    case "bounceOut":
      return Ease.bounce(p);
    case "elasticOut":
      return elasticOut(p);
    default:
      return bezierCurve(easing)(p);
  }
}

const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const VIDEO_EXTENSIONS = ["mp4", "mov", "m4v", "webm", "mkv"];
const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus"];

function isProjectPath(src: string, extensions: readonly string[]): boolean {
  if (src.startsWith("/") || src.includes("\\") || src.includes(":")) return false;
  const dot = src.lastIndexOf(".");
  return src.split("/").every((segment) => segment !== "" && segment !== "." && segment !== "..") && dot >= 0 && extensions.includes(src.slice(dot + 1).toLowerCase());
}

export function isProjectImagePath(src: string): boolean {
  return isProjectPath(src, IMAGE_EXTENSIONS);
}

export function isProjectVideoPath(src: string): boolean {
  return isProjectPath(src, VIDEO_EXTENSIONS);
}

export function isProjectAudioPath(src: string): boolean {
  return isProjectPath(src, AUDIO_EXTENSIONS);
}

export function isSourceFor(kind: StudioKind, src: string): boolean {
  if ([...src].length > MAX_IMAGE_SRC || !isPrintableText(src)) return false;
  return kind === "image" ? isProjectImagePath(src) : kind === "video" ? isProjectVideoPath(src) : kind === "audio" && isProjectAudioPath(src);
}

function hexDigit(code: number): number {
  if (code >= 48 && code <= 57) return code - 48;
  if (code >= 97 && code <= 102) return code - 87;
  if (code >= 65 && code <= 70) return code - 55;
  return -1;
}

export function parseColor(text: string): number | null {
  if (text.charCodeAt(0) !== 35) return null;
  const length = text.length - 1;
  if (length !== 6 && length !== 8) return null;
  let value = 0;
  for (let index = 1; index < text.length; index++) {
    const digit = hexDigit(text.charCodeAt(index));
    if (digit < 0) return null;
    value = value * 16 + digit;
  }
  return length === 6 ? value * 256 + 255 : value;
}

export function isIdText(text: string): boolean {
  if (text.length < 1 || text.length > 64) return false;
  for (let index = 0; index < text.length; index++) {
    const code = text.charCodeAt(index);
    const ok = (code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || code === 95 || code === 45;
    if (!ok) return false;
  }
  return true;
}

export function hexColor(value: number): string {
  const body = (value & 0xff) === 0xff ? (value >>> 8).toString(16).padStart(6, "0") : value.toString(16).padStart(8, "0");
  return `#${body}`;
}

export function normalizeColor(text: string): string | null {
  const value = parseColor(text);
  return value === null ? null : hexColor(value);
}

export function solidFill(fill: StudioFill | undefined): string | null {
  return typeof fill === "string" ? fill : null;
}

export function plainNumber(value: number): number {
  return Object.is(value, -0) ? 0 : value;
}

export function sameData(a: unknown, b: unknown): boolean {
  if (Object.is(a, b) || a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Array.isArray(a) || Array.isArray(b)) return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((item, index) => sameData(item, b[index]));
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  for (const key in left) if (!sameData(left[key], right[key])) return false;
  for (const key in right) if (right[key] !== undefined && left[key] === undefined) return false;
  return true;
}

export function rounds(layer: Pick<StudioLayer, "kind" | "shape">): boolean {
  return layer.kind === "badge" || layer.kind === "image" || layer.kind === "video" || layer.shape === "rect";
}

export function takesFraming(kind: StudioKind): boolean {
  return kind === "image" || kind === "video";
}

export function takesShadow(layer: Pick<StudioLayer, "kind" | "shape">, shadow: StudioShadow): boolean {
  return !shadow.inset || rounds(layer);
}

export function castsAsAWhole(layer: Pick<StudioLayer, "kind" | "shape" | "shadows">): boolean {
  return layer.shadows.length > 0 && (layer.kind === "group" || (!rounds(layer) && layer.shadows.length > 1));
}

export function ownShadow(layer: Pick<StudioLayer, "kind" | "shape" | "shadows">): StudioShadow | null {
  return rounds(layer) || castsAsAWhole(layer) ? null : (layer.shadows[0] ?? null);
}

export function isCentre(anchor: StudioPoint): boolean {
  return anchor.x === CENTRE.x && anchor.y === CENTRE.y;
}

export function orderedFilters(first: readonly FilterName[]): readonly FilterName[] {
  const order = [...first, ...FILTER_NAMES.filter((name) => !first.includes(name))];
  return order.every((name, index) => name === FILTER_NAMES[index]) ? FILTER_NAMES : order;
}

export function namedCorners(corners: StudioCorners): StudioCorners | null {
  const named = CORNER_NAMES.filter((name) => corners[name] !== undefined);
  return named.length === 0 ? null : Object.fromEntries(named.map((name) => [name, corners[name]]));
}

export function cornerOf(prop: (typeof CORNER_KEYFRAME_PROPS)[number]): CornerName {
  return CORNER_NAMES[CORNER_KEYFRAME_PROPS.indexOf(prop)];
}

export function fittedRadii(radii: CornerRadii, width: number, height: number): CornerRadii {
  const [topLeft, topRight, bottomRight, bottomLeft] = radii;
  const sides = [[topLeft + topRight, width], [topRight + bottomRight, height], [bottomRight + bottomLeft, width], [bottomLeft + topLeft, height]];
  const factor = Math.min(1, ...sides.map(([sum, side]) => (sum > side ? Math.max(0, side) / sum : 1)));
  return factor === 1 ? radii : (radii.map((radius) => radius * factor) as CornerRadii);
}

export function cornerRadii(box: Pick<StudioBoxStyle, "radius" | "corners"> | null, width: number, height: number, inset = 0): CornerRadii {
  const radius = box?.radius ?? 0;
  const corners = box?.corners ?? null;
  if (corners === null) {
    const all = Math.max(0, Math.min(radius, width / 2, height / 2) - inset);
    return [all, all, all, all];
  }
  const inner = CORNER_NAMES.map((name) => Math.max(0, (corners[name] ?? radius) - inset)) as CornerRadii;
  return fittedRadii(inner, width - 2 * inset, height - 2 * inset);
}

export function isVisual(kind: StudioKind): boolean {
  return kind !== "audio";
}

export function takesText(kind: StudioKind): boolean {
  return kind === "text" || kind === "badge" || kind === "caption";
}

export function takesMedia(kind: StudioKind): boolean {
  return kind === "video" || kind === "audio";
}

export function takesBox(kind: StudioKind): boolean {
  return kind === "shape" || kind === "badge" || kind === "image" || kind === "video";
}

export function takesKeyframes(layer: Pick<StudioLayer, "kind" | "shape">, prop: KeyframeProp): boolean {
  const { kind } = layer;
  switch (prop) {
    case "volume":
      return takesMedia(kind);
    case "fontSize":
    case "letterSpacing":
      return takesText(kind);
    case "radius":
    case "radiusTopLeft":
    case "radiusTopRight":
    case "radiusBottomRight":
    case "radiusBottomLeft":
      return rounds(layer);
    case "framingX":
    case "framingY":
    case "framingZoom":
      return takesFraming(kind);
    case "strokeWidth":
      return takesBox(kind) || takesText(kind);
    default:
      return isVisual(kind);
  }
}

export function takesColorKeyframes(kind: StudioKind, prop: ColorProp): boolean {
  if (prop === "color") return takesText(kind);
  return prop === "fill" ? kind === "shape" || kind === "badge" : takesBox(kind) || takesText(kind);
}

export function keyframeRange(kind: StudioKind, prop: KeyframeProp): [min: number, max: number] {
  switch (prop) {
    case "x":
    case "y":
      return [-MAX_COORDINATE, MAX_COORDINATE];
    case "rotation":
      return [-MAX_ROTATION, MAX_ROTATION];
    case "scale":
      return [MIN_SCALE, MAX_SCALE];
    case "opacity":
      return [0, 1];
    case "width":
    case "height":
      return [0, MAX_SIZE];
    case "scaleX":
    case "scaleY":
      return [-MAX_AXIS_SCALE, MAX_AXIS_SCALE];
    case "blur":
      return [0, MAX_BLUR];
    case "radius":
    case "radiusTopLeft":
    case "radiusTopRight":
    case "radiusBottomRight":
    case "radiusBottomLeft":
      return [0, MAX_RADIUS];
    case "framingX":
    case "framingY":
      return [0, 1];
    case "framingZoom":
      return [MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM];
    case "strokeWidth":
      return [0, takesBox(kind) ? MAX_STROKE_WIDTH : MAX_TEXT_STROKE];
    case "fontSize":
      return [1, MAX_FONT_SIZE];
    case "letterSpacing":
      return [MIN_LETTER_SPACING, MAX_LETTER_SPACING];
    case "volume":
      return [0, MAX_VOLUME];
    case "hue":
      return [-MAX_HUE, MAX_HUE];
    default:
      return [0, MAX_FILTER];
  }
}

export function keyframeFits(kind: StudioKind, prop: KeyframeProp, value: number): boolean {
  const [min, max] = keyframeRange(kind, prop);
  if (value < min || value > max) return false;
  return (prop !== "scaleX" && prop !== "scaleY" && prop !== "width" && prop !== "height") || value !== 0;
}

export function baseValue(layer: StudioLayer, prop: KeyframeProp): number {
  switch (prop) {
    case "radius":
      return layer.box?.radius ?? 0;
    case "radiusTopLeft":
    case "radiusTopRight":
    case "radiusBottomRight":
    case "radiusBottomLeft":
      return layer.box?.corners?.[cornerOf(prop)] ?? layer.box?.radius ?? 0;
    case "framingX":
      return layer.framing.x;
    case "framingY":
      return layer.framing.y;
    case "framingZoom":
      return layer.framing.zoom;
    case "strokeWidth":
      return layer.box?.strokeWidth ?? layer.text?.strokeWidth ?? 0;
    case "fontSize":
    case "letterSpacing":
      return layer.text?.[prop] ?? 0;
    case "volume":
      return layer.media?.volume ?? 1;
    case "brightness":
    case "contrast":
    case "saturate":
    case "hue":
      return (layer.filters ?? DEFAULT_FILTERS)[prop];
    default:
      return layer[prop];
  }
}

export function isCornerProp(prop: KeyframeProp): prop is (typeof CORNER_KEYFRAME_PROPS)[number] {
  return (CORNER_KEYFRAME_PROPS as readonly KeyframeProp[]).includes(prop);
}

function withCorner(layer: StudioLayer, corner: CornerName, value: number): StudioLayer {
  if (layer.box === null || !rounds(layer) || Object.is(layer.box.corners?.[corner], value)) return layer;
  return { ...layer, box: { ...layer.box, corners: namedCorners({ ...layer.box.corners, [corner]: value }) } };
}

export function withBaseValue(layer: StudioLayer, prop: KeyframeProp, value: number): StudioLayer {
  if (isCornerProp(prop)) return withCorner(layer, cornerOf(prop), value);
  if (Object.is(baseValue(layer, prop), value)) return layer;
  switch (prop) {
    case "framingX":
      return { ...layer, framing: { ...layer.framing, x: value } };
    case "framingY":
      return { ...layer, framing: { ...layer.framing, y: value } };
    case "framingZoom":
      return { ...layer, framing: { ...layer.framing, zoom: value } };
    case "radius":
      return layer.box === null || !rounds(layer) ? layer : { ...layer, box: { ...layer.box, radius: value } };
    case "strokeWidth":
      if (layer.box !== null) return { ...layer, box: { ...layer.box, strokeWidth: value } };
      return layer.text === null ? layer : { ...layer, text: { ...layer.text, strokeWidth: value } };
    case "fontSize":
    case "letterSpacing":
      return layer.text === null ? layer : { ...layer, text: { ...layer.text, [prop]: value } };
    case "volume":
      return layer.media === null ? layer : { ...layer, media: { ...layer.media, volume: value } };
    case "brightness":
    case "contrast":
    case "saturate":
    case "hue":
      return { ...layer, filters: { ...(layer.filters ?? DEFAULT_FILTERS), [prop]: value } };
    default:
      return { ...layer, [prop]: value };
  }
}

export function baseColor(layer: StudioLayer, prop: ColorProp): string | null {
  if (prop === "color") return layer.text?.color ?? null;
  if (prop === "fill") return solidFill(layer.box?.fill);
  return layer.box !== null ? layer.box.stroke : (layer.text?.stroke ?? null);
}

export function withBaseColor(layer: StudioLayer, prop: ColorProp, value: string): StudioLayer {
  if (baseColor(layer, prop) === value) return layer;
  if (prop === "color") return layer.text === null ? layer : { ...layer, text: { ...layer.text, color: value } };
  if (layer.box !== null) return { ...layer, box: { ...layer.box, [prop]: value } };
  return layer.text === null || prop === "fill" ? layer : { ...layer, text: { ...layer.text, stroke: value } };
}

export function cap(value: string): string {
  return value.charAt(0).toUpperCase() + value.slice(1);
}

export function defaultVerticalAlign(kind: StudioKind): StudioVerticalAlign {
  return kind === "caption" ? "top" : "middle";
}

const TEXT_DEFAULTS = {
  text: { text: "Text", fontSize: 48, fontWeight: 700, align: "left", color: "#ffffff" },
  badge: { text: "Badge", fontSize: 20, fontWeight: 600, align: "center", color: "#0b0d11" },
  caption: { text: "", fontSize: 48, fontWeight: 700, align: "center", color: "#ffffff" },
} as const;

const DEFAULT_SIZES: Record<StudioKind, [width: number, height: number]> = {
  text: [320, 80],
  shape: [240, 240],
  badge: [360, 56],
  image: [240, 240],
  video: [640, 360],
  audio: [1, 1],
  group: [320, 240],
  caption: [960, 160],
};

function defaultText(kind: "text" | "badge" | "caption"): StudioTextStyle {
  return {
    ...TEXT_DEFAULTS[kind],
    fontFamily: "Inter",
    letterSpacing: 0,
    lineHeight: 1.2,
    fontStyle: "normal",
    textTransform: "none",
    textDecoration: "none",
    maxWidth: null,
    stroke: null,
    strokeWidth: 0,
    verticalAlign: defaultVerticalAlign(kind),
  };
}

function defaultBox(kind: StudioKind): StudioBoxStyle {
  const fill = kind === "badge" ? "#ffffff" : kind === "shape" ? "#86aaff" : null;
  return { fill, stroke: null, strokeWidth: 0, radius: kind === "badge" ? 8 : kind === "video" ? 0 : 12, corners: null };
}

export function defaultLayer(kind: StudioKind, shape: StudioShape, fps: number): StudioLayer {
  const [width, height] = DEFAULT_SIZES[kind];
  return {
    id: "",
    kind,
    name: cap(kind),
    visible: true,
    locked: false,
    from: 0,
    duration: Math.max(1, Math.round(fps)),
    x: 0,
    y: 0,
    width,
    height,
    rotation: 0,
    opacity: 1,
    scale: 1,
    scaleX: 1,
    scaleY: 1,
    blend: "normal",
    blur: 0,
    backdropBlur: 0,
    src: null,
    fit: "fill",
    starPoints: 5,
    starInner: STAR_INNER,
    headLength: ARROW_HEAD,
    headAngle: 30,
    text: kind === "text" || kind === "badge" || kind === "caption" ? defaultText(kind) : null,
    box: takesBox(kind) ? defaultBox(kind) : null,
    shape: kind === "shape" ? shape : null,
    padding: kind === "badge" ? 16 : null,
    anchor: CENTRE,
    framing: DEFAULT_FRAMING,
    shadows: [],
    keyframes: {},
    colorKeyframes: {},
    transitionIn: null,
    transitionOut: null,
    parent: null,
    label: null,
    filters: null,
    filterOrder: FILTER_NAMES,
    mask: null,
    textAnimation: null,
    media: takesMedia(kind) ? DEFAULT_MEDIA : null,
    caption: kind === "caption" ? { cues: [], style: "plain", activeColor: DEFAULT_ACTIVE_COLOR } : null,
  };
}
