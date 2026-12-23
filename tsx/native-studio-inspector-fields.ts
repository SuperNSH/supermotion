import type { JSX } from "nsh";

import type { IconName } from "./native-studio-icons";
import {
  baseColor,
  CORNER_KEYFRAME_PROPS,
  CORNER_NAMES,
  cornerRadii,
  DEFAULT_ACTIVE_COLOR,
  DEFAULT_FILTERS,
  DEFAULT_MASK,
  DEFAULT_MEDIA,
  DEFAULT_MOTION,
  DEFAULT_TRANSITION,
  defaultVerticalAlign,
  FITS,
  FONT_STYLES,
  isVisual,
  MASK_SHAPES,
  MAX_ANCHOR,
  MAX_AXIS_SCALE,
  MAX_BLUR,
  MAX_COORDINATE,
  MAX_CUTOFF,
  MAX_FEATHER,
  MAX_FILTER,
  MAX_FONT_SIZE,
  MAX_FRAMING_ZOOM,
  MAX_HEAD_ANGLE,
  MAX_HEAD_LENGTH,
  MAX_HUE,
  MAX_LETTER_SPACING,
  MAX_MASK_FRACTION,
  MAX_MOTION_DURATION,
  MAX_MOTION_STAGGER,
  MAX_PADDING,
  MAX_RADIUS,
  MAX_RATE,
  MAX_ROTATION,
  MAX_SCALE,
  MAX_SHADOW_BLUR,
  MAX_SHADOWS,
  MAX_STAR_INNER,
  MAX_STAR_POINTS,
  MAX_STROKE_WIDTH,
  MAX_TEXT_STROKE,
  MAX_TEXT_WIDTH,
  MAX_TRANSITION,
  MAX_TRIM,
  MAX_VOLUME,
  MIN_CUTOFF,
  MIN_FRAMING_ZOOM,
  MIN_HEAD_ANGLE,
  MIN_HEAD_LENGTH,
  MIN_LETTER_SPACING,
  MIN_RATE,
  MIN_SCALE,
  MIN_STAR_INNER,
  MIN_STAR_POINTS,
  propAt,
  rounds,
  sampleColor,
  SHAPES,
  STUDIO_FONT_FAMILIES,
  takesBox,
  takesColorKeyframes,
  takesKeyframes,
  takesMedia,
  takesText,
  TEXT_TRANSFORMS,
  TONE_MAPPINGS,
  trackOf,
  type ColorProp,
  type KeyframeProp,
  type StudioFilters,
  type StudioKind,
  type StudioLayer,
  type StudioLayerPatch,
  type StudioMask,
  type StudioMedia,
  type StudioShadow,
  type StudioShape,
  type StudioTextMotion,
  type StudioTextStyle,
  type StudioToneMapping,
  type StudioTransition,
  type TrackProp,
  type TransitionKind,
} from "./native-studio-state";
import { BLEND_CAPTIONS, CUE_STYLE_CAPTIONS, DECORATION_CAPTIONS, FIT_CAPTIONS, MOTION_CAPTIONS, SHAPE_CAPTIONS, STYLE_CAPTIONS, TONE_CAPTIONS, TRANSFORM_CAPTIONS, TRANSITION_CAPTIONS, UNIT_CAPTIONS, WEIGHT_CAPTIONS } from "./native-studio-inspector-words";
import type { TextMotionKind, TextMotionUnit } from "./text-motion";

export type Traits = {
  kind: StudioKind;
  shape: StudioShape | null;
  shadows: number;
  corners: boolean;
  mask: boolean;
  motionIn: boolean;
  motionOut: boolean;
  transitionIn: boolean;
  transitionOut: boolean;
};

export type LayerEdit = { patch?: StudioLayerPatch; values?: readonly (readonly [prop: TrackProp, value: number | string])[] };

export type Field<V> = {
  id: string;
  label: string;
  caption?: string;
  section: string;
  words?: string;
  takes: (traits: Traits) => boolean;
  read: (layer: StudioLayer, local: number) => V;
  edit: (layer: StudioLayer, value: V, local: number) => LayerEdit;
  initial?: V;
  track?: TrackProp;
  follows?: readonly KeyframeProp[];
};

export type NumberSpec = Field<number> & { type: "number"; min?: number; max?: number; step?: number; factor?: number; unit?: string; decimals?: number; slider?: boolean; origin?: number; logarithmic?: boolean; zero?: string };
export type Choice = { value: string; label: string; icon?: IconName };
export type ChoiceSpec = Field<string> & { type: "choice"; options: readonly Choice[]; segmented?: boolean };
export type SwitchSpec = Field<boolean> & { type: "switch" };
export type ColorSpec = Field<string> & { type: "color"; add?: (layer: StudioLayer, local: number) => LayerEdit };
export type AnyField = NumberSpec | ChoiceSpec | SwitchSpec | ColorSpec;
export type PairSpec = { type: "pair"; id: string; label: string; section: string; fields: readonly [NumberSpec, NumberSpec]; prefixes: readonly [string, string]; middle?: () => JSX.Element };
export type CustomSpec = { type: "custom"; id: string; label: string; section: string; words?: string; takes: (traits: Traits) => boolean; render: () => JSX.Element };
export type Rowed = AnyField | PairSpec | CustomSpec;

export const NO_COLOR = "";
export const SILENCE_DB = -60;
const FIRST_STROKE = 2;
export const DEFAULT_SHADOW: StudioShadow = { color: "#00000080", x: 0, y: 4, blur: 12, inset: false };
const LOUDEST_DB = 20 * Math.log10(MAX_VOLUME);

export function decibels(gain: number): number {
  return gain <= 0 ? SILENCE_DB : Math.max(SILENCE_DB, 20 * Math.log10(gain));
}

export function gainOf(level: number): number {
  return level <= SILENCE_DB ? 0 : Math.min(MAX_VOLUME, 10 ** (level / 20));
}

const visual = ({ kind }: Traits): boolean => isVisual(kind);
const texted = ({ kind }: Traits): boolean => takesText(kind);
const boxed = ({ kind }: Traits): boolean => takesBox(kind);
const voiced = ({ kind }: Traits): boolean => takesMedia(kind);
const captioned = ({ kind }: Traits): boolean => kind === "caption";
const shaped = (...shapes: StudioShape[]) => ({ shape }: Traits): boolean => shape !== null && shapes.includes(shape);

function optionsOf<T extends string>(captions: Record<T, string>, values: readonly T[]): Choice[] {
  return values.map((value) => ({ value, label: captions[value] }));
}

type NumberRest = Partial<Omit<NumberSpec, "type" | "read" | "edit" | "track">>;

function tracked(id: string, label: string, section: string, track: KeyframeProp, rest: NumberRest = {}): NumberSpec {
  return {
    type: "number",
    id,
    label,
    section,
    track,
    takes: ({ kind }) => takesKeyframes(kind, track),
    read: (layer, local) => propAt(layer, track, local),
    edit: (_, value) => ({ values: [[track, value]] }),
    ...rest,
  };
}

function plain(id: string, label: string, section: string, takes: Field<number>["takes"], read: (layer: StudioLayer) => number, patch: (value: number, layer: StudioLayer) => StudioLayerPatch, rest: NumberRest = {}): NumberSpec {
  return { type: "number", id, label, section, takes, read, edit: (layer, value) => ({ patch: patch(value, layer) }), ...rest };
}

function choice(id: string, label: string, section: string, takes: Field<string>["takes"], options: readonly Choice[], read: (layer: StudioLayer) => string, patch: (value: string) => StudioLayerPatch, rest: Partial<ChoiceSpec> = {}): ChoiceSpec {
  return { type: "choice", id, label, section, takes, options, read, edit: (_, value) => ({ patch: patch(value) }), ...rest };
}

function toggle(id: string, label: string, section: string, takes: Field<boolean>["takes"], read: (layer: StudioLayer) => boolean, patch: (value: boolean) => StudioLayerPatch, rest: Partial<SwitchSpec> = {}): SwitchSpec {
  return { type: "switch", id, label, section, takes, read, edit: (_, value) => ({ patch: patch(value) }), initial: false, ...rest };
}

export function colorOf(layer: StudioLayer, prop: ColorProp, local: number): string {
  const track = layer.colorKeyframes[prop];
  return track !== undefined && track.length > 0 ? sampleColor(track, local) : (baseColor(layer, prop) ?? NO_COLOR);
}

function trackedColor(id: string, label: string, section: string, prop: ColorProp, rest: Partial<ColorSpec> = {}): ColorSpec {
  return {
    type: "color",
    id,
    label,
    section,
    track: prop,
    takes: ({ kind }) => takesColorKeyframes(kind, prop),
    read: (layer, local) => colorOf(layer, prop, local),
    edit: (_, value) => ({ values: [[prop, value]] }),
    ...rest,
  };
}

const textNumber = (key: "lineHeight") => (layer: StudioLayer): number => layer.text?.[key] ?? 0;
const media = (layer: StudioLayer): StudioMedia => layer.media ?? DEFAULT_MEDIA;
const mask = (layer: StudioLayer): StudioMask => layer.mask ?? DEFAULT_MASK;
const cutoff = (value: number): number | null => (value < 1 ? null : Math.max(MIN_CUTOFF, Math.round(value)));

export const X = tracked("x", "X", "transform", "x", { min: -MAX_COORDINATE, max: MAX_COORDINATE, unit: "px", words: "position", follows: ["width"] });
export const Y = tracked("y", "Y", "transform", "y", { min: -MAX_COORDINATE, max: MAX_COORDINATE, unit: "px", words: "position", follows: ["height"] });
export const WIDTH = tracked("w", "W", "transform", "width", { min: 1, max: MAX_COORDINATE, unit: "px", words: "width size" });
export const HEIGHT = tracked("h", "H", "transform", "height", { min: 1, max: MAX_COORDINATE, unit: "px", words: "height size" });

function pair(id: string, label: string, prefixes: PairSpec["prefixes"], fields: PairSpec["fields"]): PairSpec {
  return { type: "pair", id, label, section: fields[0].section, prefixes, fields };
}

const PIVOT = { min: -MAX_ANCHOR, max: MAX_ANCHOR, step: 0.01, factor: 100, unit: "%", initial: 0.5, words: "origin pivot rotate scale center" } as const;

export const ANCHOR = pair("anchor", "Anchor", ["X", "Y"], [
  plain("anchor-x", "Anchor X", "transform", visual, (layer) => layer.anchor.x, (x, layer) => ({ anchor: { ...layer.anchor, x } }), PIVOT),
  plain("anchor-y", "Anchor Y", "transform", visual, (layer) => layer.anchor.y, (y, layer) => ({ anchor: { ...layer.anchor, y } }), PIVOT),
]);

const TRANSFORM: Rowed[] = [
  pair("position", "Position", ["X", "Y"], [X, Y]),
  pair("size", "Size", ["W", "H"], [WIDTH, HEIGHT]),
  tracked("scale", "Scale", "transform", "scale", { min: MIN_SCALE, max: MAX_SCALE, step: 0.01, factor: 100, unit: "%", initial: 1, words: "size zoom" }),
  pair("stretch", "Stretch", ["X", "Y"], [
    tracked("scale-x", "Scale X", "transform", "scaleX", { min: -MAX_AXIS_SCALE, max: MAX_AXIS_SCALE, step: 0.01, factor: 100, unit: "%", initial: 1, words: "stretch flip" }),
    tracked("scale-y", "Scale Y", "transform", "scaleY", { min: -MAX_AXIS_SCALE, max: MAX_AXIS_SCALE, step: 0.01, factor: 100, unit: "%", initial: 1, words: "stretch flip" }),
  ]),
  ANCHOR,
  tracked("rotation", "Rotation", "transform", "rotation", { min: -MAX_ROTATION, max: MAX_ROTATION, unit: "°", initial: 0, words: "rotate angle turn" }),
  tracked("opacity", "Opacity", "transform", "opacity", { min: 0, max: 1, step: 0.01, factor: 100, unit: "%", initial: 1, slider: true, words: "alpha transparent" }),
  choice("blend", "Blend", "transform", visual, Object.entries(BLEND_CAPTIONS).map(([value, label]) => ({ value, label })), (layer) => layer.blend, (blend) => ({ blend: blend as StudioLayer["blend"] }), { initial: "normal", words: "mode multiply screen" }),
];

const SHAPE: Rowed[] = [
  choice("shape", "Shape", "shape", ({ kind }) => kind === "shape", optionsOf(SHAPE_CAPTIONS, SHAPES), (layer) => layer.shape ?? "rect", (shape) => ({ shape: shape as StudioShape }), { words: SHAPES.join(" ") }),
  plain("star-points", "Points", "shape", shaped("star"), (layer) => layer.starPoints, (starPoints) => ({ starPoints }), { min: MIN_STAR_POINTS, max: MAX_STAR_POINTS, initial: 5, slider: true, words: "star" }),
  plain("star-inner", "Inner radius", "shape", shaped("star"), (layer) => layer.starInner, (starInner) => ({ starInner }), { min: MIN_STAR_INNER, max: MAX_STAR_INNER, step: 0.01, factor: 100, unit: "%", initial: 0.45, slider: true, words: "star" }),
  plain("head-length", "Head length", "shape", shaped("arrow"), (layer) => layer.headLength, (headLength) => ({ headLength }), { min: MIN_HEAD_LENGTH, max: MAX_HEAD_LENGTH, unit: "px", initial: 24, slider: true, words: "arrow" }),
  plain("head-angle", "Head angle", "shape", shaped("arrow"), (layer) => layer.headAngle, (headAngle) => ({ headAngle }), { min: MIN_HEAD_ANGLE, max: MAX_HEAD_ANGLE, unit: "°", initial: 30, slider: true, words: "arrow" }),
];

export const TEXT_COLOR = trackedColor("color", "Colour", "text", "color", { words: "text fill colour" });
export const FONT_FAMILY = choice("font-family", "Font", "text", texted, STUDIO_FONT_FAMILIES.map((family) => ({ value: family, label: family })), (layer) => layer.text?.fontFamily ?? "", (fontFamily) => ({ text: { fontFamily } }), { words: "typeface family" });
export const FONT_WEIGHT = choice("font-weight", "Weight", "text", texted, Object.entries(WEIGHT_CAPTIONS).map(([value, label]) => ({ value, label })), (layer) => String(layer.text?.fontWeight ?? 400), (weight) => ({ text: { fontWeight: Number(weight) } }), { words: "bold light" });

const TEXT: Rowed[] = [
  FONT_FAMILY,
  FONT_WEIGHT,
  tracked("font-size", "Size", "text", "fontSize", { min: 1, max: MAX_FONT_SIZE, unit: "px", words: "font size" }),
  TEXT_COLOR,
  plain("line-height", "Line height", "text", texted, textNumber("lineHeight"), (lineHeight) => ({ text: { lineHeight } }), { min: 0.5, max: 3, step: 0.01, words: "leading" }),
  tracked("letter-spacing", "Letter spacing", "text", "letterSpacing", { min: MIN_LETTER_SPACING, max: MAX_LETTER_SPACING, step: 0.1, unit: "px", initial: 0, words: "tracking kerning" }),
  choice("align", "Align", "text", texted, [
    { value: "left", label: "Align text left", icon: "textLeft" },
    { value: "center", label: "Centre text", icon: "textCenter" },
    { value: "right", label: "Align text right", icon: "textRight" },
  ], (layer) => layer.text?.align ?? "left", (align) => ({ text: { align: align as StudioTextStyle["align"] } }), { segmented: true, words: "alignment horizontal" }),
  choice("vertical-align", "Vertical", "text", ({ kind }) => kind === "text" || kind === "caption", [
    { value: "top", label: "Align text to the top", icon: "alignTop" },
    { value: "middle", label: "Align text to the middle", icon: "alignCenterY" },
    { value: "bottom", label: "Align text to the bottom", icon: "alignBottom" },
  ], (layer) => layer.text?.verticalAlign ?? defaultVerticalAlign(layer.kind), (verticalAlign) => ({ text: { verticalAlign: verticalAlign as StudioTextStyle["verticalAlign"] } }), { segmented: true, words: "alignment" }),
  choice("case", "Case", "text", texted, optionsOf(TRANSFORM_CAPTIONS, TEXT_TRANSFORMS), (layer) => layer.text?.textTransform ?? "none", (value) => ({ text: { textTransform: value as StudioTextStyle["textTransform"] } }), { initial: "none", words: "uppercase lowercase capitalize transform" }),
  choice("font-style", "Style", "text", texted, optionsOf(STYLE_CAPTIONS, FONT_STYLES), (layer) => layer.text?.fontStyle ?? "normal", (value) => ({ text: { fontStyle: value as StudioTextStyle["fontStyle"] } }), { initial: "normal", segmented: true, words: "italic" }),
  choice("decoration", "Decoration", "text", texted, Object.entries(DECORATION_CAPTIONS).map(([value, label]) => ({ value, label })), (layer) => layer.text?.textDecoration ?? "none", (value) => ({ text: { textDecoration: value as StudioTextStyle["textDecoration"] } }), { initial: "none", words: "underline strike line through" }),
  plain("max-width", "Max width", "text", texted, (layer) => layer.text?.maxWidth ?? 0, (value) => ({ text: { maxWidth: value < 1 ? null : value } }), { min: 0, zero: "Auto", max: MAX_TEXT_WIDTH, unit: "px", initial: 0, words: "wrap" }),
  plain("padding", "Padding", "text", ({ kind }) => kind === "badge", (layer) => layer.padding ?? 0, (padding) => ({ padding }), { min: 0, max: MAX_PADDING, unit: "px", words: "badge inset" }),
];

export const STROKE = trackedColor("stroke-color", "Stroke", "border", "stroke", {
  words: "border outline colour",
  add: (layer, local) => ({ values: [["stroke", "#ffffff"], ...(propAt(layer, "strokeWidth", local) > 0 ? [] : [["strokeWidth", FIRST_STROKE] as const])] }),
});

const rounded = (traits: Traits): boolean => boxed(traits) && rounds(traits);

export function hasCorners(layer: StudioLayer): boolean {
  return (layer.box?.corners ?? null) !== null || CORNER_KEYFRAME_PROPS.some((prop) => trackOf(layer, prop).length > 0);
}

function apartPatch(layer: StudioLayer, apart: boolean): StudioLayerPatch {
  if (apart === hasCorners(layer)) return {};
  const radii = cornerRadii(layer.box, layer.width, layer.height);
  if (!apart) return { box: { corners: null, radius: layer.box?.corners?.topLeft ?? layer.box?.radius ?? 0 } };
  return { box: { corners: Object.fromEntries(CORNER_NAMES.map((name, index) => [name, radii[index]])) } };
}

const corner = (index: number, id: string, label: string): NumberSpec =>
  tracked(`radius-${id}`, label, "border", CORNER_KEYFRAME_PROPS[index], { takes: (traits) => rounded(traits) && traits.corners, min: 0, max: MAX_RADIUS, unit: "px", words: "corner round" });

const BORDER: Rowed[] = [
  STROKE,
  tracked("stroke", "Stroke width", "border", "strokeWidth", { min: 0, max: MAX_STROKE_WIDTH, unit: "px", initial: 0, words: "border outline thickness" }),
  tracked("radius", "Radius", "border", "radius", { takes: (traits) => rounded(traits) && !traits.corners, min: 0, max: MAX_RADIUS, unit: "px", words: "corner round" }),
  { type: "switch", id: "corners", label: "Each corner", section: "border", words: "radius round separate independent", takes: rounded, read: hasCorners, edit: (layer, apart) => ({ patch: apartPatch(layer, apart) }), initial: false },
  pair("radius-top", "Top corners", ["L", "R"], [corner(0, "tl", "Top left radius"), corner(1, "tr", "Top right radius")]),
  pair("radius-bottom", "Bottom corners", ["L", "R"], [corner(3, "bl", "Bottom left radius"), corner(2, "br", "Bottom right radius")]),
];

const EFFECTS: Rowed[] = [
  tracked("blur", "Blur", "blur", "blur", { min: 0, max: MAX_BLUR, step: 0.5, unit: "px", initial: 0, slider: true, words: "soft gaussian" }),
  plain("backdrop-blur", "Backdrop blur", "blur", ({ kind, shape }) => kind === "badge" || shape === "rect", (layer) => layer.backdropBlur, (backdropBlur) => ({ backdropBlur }), { min: 0, max: MAX_BLUR, step: 0.5, unit: "px", initial: 0, slider: true, words: "glass frosted" }),
];

function shadowRows(index: number): Rowed[] {
  const [id, title] = index === 0 ? ["shadow", "Shadow"] : [`shadow-${index + 1}`, `Shadow ${index + 1}`];
  const has = (traits: Traits): boolean => traits.shadows > index;
  const shadow = (layer: StudioLayer): StudioShadow => layer.shadows[index] ?? DEFAULT_SHADOW;
  const patch = (key: keyof StudioShadow) => (value: number | string | boolean, layer: StudioLayer): StudioLayerPatch => ({ shadows: layer.shadows.map((item, at) => (at === index ? { ...item, [key]: value } : item)) });
  const offset = (key: "x" | "y", label: string): NumberSpec =>
    plain(`${id}-${key}`, `${title} ${label}`, "shadow", has, (layer) => shadow(layer)[key], patch(key), { min: -MAX_COORDINATE, max: MAX_COORDINATE, unit: "px", initial: DEFAULT_SHADOW[key], words: "offset" });
  return [
    { type: "color", id: `${id}-color`, label: `${title} Colour`, caption: "Colour", section: "shadow", takes: has, read: (layer) => shadow(layer).color, edit: (layer, value) => ({ patch: patch("color")(value, layer) }), initial: DEFAULT_SHADOW.color, words: "colour" },
    pair(`${id}-offset`, "Offset", ["X", "Y"], [offset("x", "X"), offset("y", "Y")]),
    plain(`${id}-blur`, `${title} Blur`, "shadow", has, (layer) => shadow(layer).blur, patch("blur"), { min: 0, max: MAX_SHADOW_BLUR, unit: "px", initial: DEFAULT_SHADOW.blur, slider: true, caption: "Blur" }),
    { type: "switch", id: `${id}-inset`, label: `${title} Inside`, caption: "Inside", section: "shadow", words: "inner inset", takes: (traits) => has(traits) && rounded(traits), read: (layer) => shadow(layer).inset, edit: (layer, value) => ({ patch: patch("inset")(value, layer) }), initial: false },
  ];
}

export const SHADOW_ROWS: readonly (readonly Rowed[])[] = Array.from({ length: MAX_SHADOWS }, (_, index) => shadowRows(index));

function filterField(id: keyof StudioFilters, label: string, rest: NumberRest): NumberSpec {
  const shared = { slider: true, initial: DEFAULT_FILTERS[id], words: "filter effect", ...rest };
  if (id !== "grayscale" && id !== "sepia" && id !== "invert") return tracked(id, label, "filters", id, shared);
  return plain(id, label, "filters", visual, (layer) => (layer.filters ?? DEFAULT_FILTERS)[id], (value) => ({ filters: { [id]: value } }), shared);
}

const SHARE = { min: 0, max: 1, step: 0.01, factor: 100, unit: "%" } as const;
const GAIN = { min: 0, max: MAX_FILTER, step: 0.01, factor: 100, unit: "%", origin: 1 } as const;

export const FILTER_FIELDS: readonly NumberSpec[] = [
  filterField("brightness", "Brightness", GAIN),
  filterField("contrast", "Contrast", GAIN),
  filterField("saturate", "Saturation", GAIN),
  filterField("hue", "Hue", { min: -MAX_HUE, max: MAX_HUE, unit: "°", origin: 0 }),
  filterField("grayscale", "Grayscale", SHARE),
  filterField("sepia", "Sepia", SHARE),
  filterField("invert", "Invert colours", SHARE),
];

const masked = (traits: Traits): boolean => traits.mask;
const maskNumber = (key: "x" | "y" | "width" | "height", label: string, rest: NumberRest = {}): NumberSpec =>
  plain(`mask-${key}`, label, "mask", masked, (layer) => mask(layer)[key], (value) => ({ mask: { [key]: value } }), { min: -MAX_MASK_FRACTION, max: MAX_MASK_FRACTION, step: 0.01, factor: 100, unit: "%", initial: DEFAULT_MASK[key], ...rest });

const MASK: Rowed[] = [
  choice("mask-shape", "Mask shape", "mask", masked, MASK_SHAPES.map((value) => ({ value, label: SHAPE_CAPTIONS[value] })), (layer) => mask(layer).shape, (shape) => ({ mask: { shape: shape as StudioMask["shape"] } }), { segmented: true }),
  pair("mask-position", "Position", ["X", "Y"], [
    maskNumber("x", "Mask X", { words: "left" }),
    maskNumber("y", "Mask Y", { words: "top" }),
  ]),
  pair("mask-size", "Size", ["W", "H"], [
    maskNumber("width", "Mask W", { min: 0.01, words: "width" }),
    maskNumber("height", "Mask H", { min: 0.01, words: "height" }),
  ]),
  plain("mask-radius", "Mask radius", "mask", masked, (layer) => mask(layer).radius, (radius) => ({ mask: { radius } }), { min: 0, max: MAX_RADIUS, unit: "px", initial: 0, words: "corner round" }),
  plain("mask-feather", "Feather", "mask", masked, (layer) => mask(layer).feather, (feather) => ({ mask: { feather } }), { min: 0, max: MAX_FEATHER, unit: "px", initial: 0, slider: true, words: "soft edge" }),
  toggle("mask-invert", "Invert mask", "mask", masked, (layer) => mask(layer).invert, (invert) => ({ mask: { invert } })),
];

const filmed = ({ kind }: Traits): boolean => kind === "video";
const drawnFrom = ({ kind }: Traits): boolean => kind === "image" || kind === "video";

export const RATE = plain("speed", "Speed", "media", voiced, (layer) => media(layer).rate, (rate) => ({ media: { rate } }), { min: MIN_RATE, max: MAX_RATE, step: 0.05, factor: 100, unit: "%", initial: 1, words: "rate slow fast" });

const MEDIA: Rowed[] = [
  choice("fit", "Fit", "media", drawnFrom, optionsOf(FIT_CAPTIONS, FITS), (layer) => layer.fit, (fit) => ({ fit: fit as StudioLayer["fit"] }), { words: "cover contain stretch crop" }),
  pair("framing", "Picture", ["X", "Y"], [
    tracked("framing-x", "Picture X", "media", "framingX", { ...SHARE, initial: 0.5, words: "object position pan crop ken burns" }),
    tracked("framing-y", "Picture Y", "media", "framingY", { ...SHARE, initial: 0.5, words: "object position pan crop ken burns" }),
  ]),
  tracked("framing-zoom", "Picture zoom", "media", "framingZoom", { min: MIN_FRAMING_ZOOM, max: MAX_FRAMING_ZOOM, step: 0.01, factor: 100, unit: "%", initial: 1, words: "scale crop ken burns" }),
  plain("trim", "Trim start", "media", voiced, (layer) => media(layer).trim, (trim) => ({ media: { trim } }), { min: 0, max: MAX_TRIM, step: 0.01, unit: "s", initial: 0, words: "in point source offset" }),
  RATE,
  toggle("media-loop", "Repeat", "media", voiced, (layer) => media(layer).loop, (loop) => ({ media: { loop } }), { words: "loop" }),
  toggle("media-reverse", "Reverse", "media", filmed, (layer) => media(layer).reverse, (reverse) => ({ media: { reverse } }), { words: "backwards rewind silent" }),
  choice("tone-mapping", "HDR", "media", filmed, optionsOf(TONE_CAPTIONS, TONE_MAPPINGS), (layer) => media(layer).toneMapping, (toneMapping) => ({ media: { toneMapping: toneMapping as StudioToneMapping } }), { initial: "auto", words: "tone mapping hlg pq sdr" }),
];

const VOLUME: NumberSpec = {
  ...tracked("volume", "Volume", "audio", "volume", { min: SILENCE_DB, max: LOUDEST_DB, step: 0.1, decimals: 1, unit: "dB", initial: 0, slider: true, origin: 0, words: "loudness gain level" }),
  read: (layer, local) => decibels(propAt(layer, "volume", local)),
  edit: (_, level) => ({ values: [["volume", gainOf(level)]] }),
};

const AUDIO: Rowed[] = [
  VOLUME,
  toggle("muted", "Mute", "audio", voiced, (layer) => media(layer).muted, (muted) => ({ media: { muted } }), { words: "silent" }),
  plain("pan", "Pan", "audio", voiced, (layer) => media(layer).pan, (pan) => ({ media: { pan } }), { min: -1, max: 1, step: 0.01, factor: 100, unit: "%", initial: 0, slider: true, origin: 0, words: "left right balance stereo" }),
  plain("lowpass", "Low-pass", "audio", voiced, (layer) => media(layer).lowpass ?? 0, (value) => ({ media: { lowpass: cutoff(value) } }), { min: 0, zero: "Off", max: MAX_CUTOFF, step: 10, unit: "Hz", initial: 0, words: "filter muffle treble cut" }),
  plain("highpass", "High-pass", "audio", voiced, (layer) => media(layer).highpass ?? 0, (value) => ({ media: { highpass: cutoff(value) } }), { min: 0, zero: "Off", max: MAX_CUTOFF, step: 10, unit: "Hz", initial: 0, words: "filter rumble bass cut" }),
  plain("fade-in", "Fade in", "audio", voiced, (layer) => media(layer).fadeIn, (fadeIn) => ({ media: { fadeIn } }), { min: 0, max: 100_000, unit: "f", initial: 0 }),
  plain("fade-out", "Fade out", "audio", voiced, (layer) => media(layer).fadeOut, (fadeOut) => ({ media: { fadeOut } }), { min: 0, max: 100_000, unit: "f", initial: 0 }),
];

const CAPTION: Rowed[] = [
  choice("cue-style", "Highlight", "caption-style", captioned, Object.entries(CUE_STYLE_CAPTIONS).map(([value, label]) => ({ value, label })), (layer) => layer.caption?.style ?? "plain", (style) => ({ caption: { style: style as NonNullable<StudioLayer["caption"]>["style"] } }), { initial: "plain", words: "karaoke word pop" }),
  { type: "color", id: "active-color", label: "Word colour", section: "caption-style", takes: captioned, read: (layer) => layer.caption?.activeColor ?? DEFAULT_ACTIVE_COLOR, edit: (_, activeColor) => ({ patch: { caption: { activeColor } } }), initial: DEFAULT_ACTIVE_COLOR, words: "active highlight colour" },
];

type EdgeName = "in" | "out";

export const NO_MOTION = "none";
export const FIRST_TRANSITION: StudioTransition = { kind: "fade", duration: DEFAULT_TRANSITION, delay: 0, easing: "easeOut" };
const EDGE_TITLES = { in: "In", out: "Out" } as const;

export function transitionOf(layer: StudioLayer, edge: EdgeName): StudioTransition | null {
  return edge === "in" ? layer.transitionIn : layer.transitionOut;
}

export function patchTransition(layer: StudioLayer, edge: EdgeName, change: Partial<StudioTransition> | null): StudioLayerPatch {
  const next = change === null ? null : { ...(transitionOf(layer, edge) ?? FIRST_TRANSITION), ...change };
  return edge === "in" ? { transitionIn: next } : { transitionOut: next };
}

function transitionRows(edge: EdgeName): Rowed[] {
  const title = EDGE_TITLES[edge];
  const has = (traits: Traits): boolean => (edge === "in" ? traits.transitionIn : traits.transitionOut);
  return [
    {
      ...choice(`${edge}-transition`, "Preset", `animate-${edge}`, visual, [{ value: NO_MOTION, label: "None" }, ...Object.entries(TRANSITION_CAPTIONS).map(([value, label]) => ({ value, label }))], (layer) => transitionOf(layer, edge)?.kind ?? NO_MOTION, () => ({}), { initial: NO_MOTION, words: "transition animation fade slide wipe" }),
      edit: (layer: StudioLayer, kind: string) => ({ patch: patchTransition(layer, edge, kind === NO_MOTION ? null : { kind: kind as TransitionKind }) }),
    },
    plain(`${edge}-duration`, `${title} duration`, `animate-${edge}`, has, (layer) => transitionOf(layer, edge)?.duration ?? DEFAULT_TRANSITION, (duration, layer) => patchTransition(layer, edge, { duration: Math.round(duration) }), { min: 1, max: MAX_TRANSITION, unit: "f", initial: DEFAULT_TRANSITION, caption: "Duration", words: "transition length" }),
    plain(`${edge}-delay`, `${title} delay`, `animate-${edge}`, has, (layer) => transitionOf(layer, edge)?.delay ?? 0, (delay, layer) => patchTransition(layer, edge, { delay: Math.round(delay) }), { min: 0, max: MAX_TRANSITION, unit: "f", initial: 0, caption: "Delay", words: "transition wait hold" }),
  ];
}

export function motionOf(layer: StudioLayer, edge: EdgeName): StudioTextMotion | null {
  return layer.textAnimation?.[edge] ?? null;
}

function motionRows(edge: EdgeName): Rowed[] {
  const title = EDGE_TITLES[edge];
  const has = (traits: Traits): boolean => (edge === "in" ? traits.motionIn : traits.motionOut);
  const section = `text-${edge}`;
  const patch = (change: Partial<StudioTextMotion> | null): StudioLayerPatch => ({ textAnimation: { [edge]: change } });
  return [
    choice(`text-${edge}`, "Preset", section, ({ kind }) => kind === "text", [{ value: NO_MOTION, label: "None" }, ...Object.entries(MOTION_CAPTIONS).map(([value, label]) => ({ value, label }))], (layer) => motionOf(layer, edge)?.kind ?? NO_MOTION, (kind) => patch(kind === NO_MOTION ? null : { kind: kind as TextMotionKind }), { initial: NO_MOTION, words: "text animation typewriter rise pop" }),
    choice(`text-${edge}-unit`, "By", section, has, Object.entries(UNIT_CAPTIONS).map(([value, label]) => ({ value, label })), (layer) => motionOf(layer, edge)?.unit ?? DEFAULT_MOTION.unit, (unit) => patch({ unit: unit as TextMotionUnit }), { words: "letters words lines unit" }),
    plain(`text-${edge}-duration`, `Text ${title.toLowerCase()} length`, section, has, (layer) => motionOf(layer, edge)?.duration ?? DEFAULT_MOTION.duration, (duration) => patch({ duration: Math.round(duration) }), { min: 1, max: MAX_MOTION_DURATION, unit: "f", initial: DEFAULT_MOTION.duration, caption: "Length", words: "duration speed" }),
    plain(`text-${edge}-stagger`, `Text ${title.toLowerCase()} stagger`, section, has, (layer) => motionOf(layer, edge)?.stagger ?? DEFAULT_MOTION.stagger, (stagger) => patch({ stagger: Math.round(stagger) }), { min: 0, max: MAX_MOTION_STAGGER, unit: "f", initial: DEFAULT_MOTION.stagger, caption: "Stagger", words: "delay between" }),
  ];
}

const MOTION: Rowed[] = [...transitionRows("in"), ...transitionRows("out"), ...motionRows("in"), ...motionRows("out")];

export const ROWS: readonly Rowed[] = [...MOTION, ...TRANSFORM, ...SHAPE, ...TEXT, ...BORDER, ...EFFECTS, ...SHADOW_ROWS.flat(), ...FILTER_FIELDS, ...MASK, ...MEDIA, ...AUDIO, ...CAPTION];

export function fieldsIn(row: Rowed): readonly AnyField[] {
  if (row.type === "custom") return [];
  return row.type === "pair" ? row.fields : [row];
}

export const FIELDS: readonly AnyField[] = ROWS.flatMap(fieldsIn);

export function rowsOf(section: string, replacements: readonly Rowed[] = []): Rowed[] {
  return ROWS.filter((row) => row.section === section).map((row) => replacements.find((other) => other.id === row.id) ?? row);
}

export function narrowed(rows: readonly Rowed[], test: (traits: Traits) => boolean): Rowed[] {
  const within = <R extends { takes: (traits: Traits) => boolean }>(row: R): R => ({ ...row, takes: (traits: Traits) => row.takes(traits) && test(traits) });
  return rows.map((row) => (row.type === "pair" ? { ...row, fields: [within(row.fields[0]), within(row.fields[1])] } : within(row)));
}

export function field(id: string): AnyField {
  const found = FIELDS.find((candidate) => candidate.id === id);
  if (found === undefined) throw new Error(`the inspector has no field "${id}"`);
  return found;
}
