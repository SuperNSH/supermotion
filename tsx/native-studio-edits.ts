import {
  baseValue,
  clamp,
  CLAMPED_PROPS,
  COLOR_PROPS,
  CORNER_KEYFRAME_PROPS,
  DEFAULT_FILTERS,
  DEFAULT_MASK,
  DEFAULT_MOTION,
  DEFAULT_TRANSITION,
  FILTER_NAMES,
  finite,
  isAlign,
  isBlend,
  isCueStyle,
  isDecoration,
  isEasing,
  isFit,
  isFontStyle,
  isGradient,
  isLabel,
  isMotionKind,
  isMotionUnit,
  isPrintableText,
  isRecord,
  isShape,
  isSourceFor,
  isTextTransform,
  isTransitionKind,
  isVerticalAlign,
  isVisual,
  KEYFRAME_PROPS,
  keyframeFits,
  keyframeRange,
  MASK_SHAPES,
  MAX_ANCHOR,
  MAX_BLUR,
  MAX_COORDINATE,
  MAX_CUTOFF,
  MAX_FEATHER,
  MAX_FILTER,
  MAX_FONT_FAMILY_LENGTH,
  MAX_FONT_SIZE,
  MAX_FRAMES,
  MAX_FRAMING_ZOOM,
  MAX_HEAD_ANGLE,
  MAX_HEAD_LENGTH,
  MAX_HUE,
  MAX_KEYFRAMES,
  MAX_LETTER_SPACING,
  MAX_MASK_FRACTION,
  MAX_MOTION_DURATION,
  MAX_MOTION_STAGGER,
  MAX_PADDING,
  MAX_RADIUS,
  MAX_RATE,
  MAX_SHADOW_BLUR,
  MAX_SHADOWS,
  MAX_STAR_INNER,
  MAX_STAR_POINTS,
  MAX_STROKE_WIDTH,
  MAX_TEXT_LENGTH,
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
  namedCorners,
  normalizeColor,
  orderedFilters,
  rounds,
  sameData,
  takesColorKeyframes,
  takesFraming,
  takesKeyframes,
  takesShadow,
  TONE_MAPPINGS,
  withBaseColor,
  withBaseValue,
  type ColorProp,
  type FilterName,
  type Keyframe,
  type KeyframeProp,
  type StudioBoxStyle,
  type StudioCaption,
  type StudioColorKeyframes,
  type StudioComp,
  type StudioCorners,
  type StudioEasing,
  type StudioFill,
  type StudioFilters,
  type StudioFraming,
  type StudioKeyframes,
  type StudioLayer,
  type StudioLayerPatch,
  type StudioMask,
  type StudioKind,
  type StudioMedia,
  type StudioPoint,
  type StudioShadow,
  type StudioShape,
  type StudioTextAnimation,
  type StudioTextMotion,
  type StudioTextStyle,
  type StudioTransition,
  type TransitionKind,
} from "./native-studio-model";
import {
  ancestorsOf,
  anchoredAt,
  applyAffine,
  applyTransition,
  evalLayerAtFrame,
  fadeFactor,
  invert,
  matrixBounds,
  multiply,
  originOf,
  parentMatrix,
  placedMatrix,
  propAt,
  rotatedBounds,
  sample,
  sampleColor,
  samplePlaced,
  sampleValues,
  transitionProgress,
  transitionSpan,
  type Affine,
  type LayerBounds,
  type PlacedLayer,
  type SampledValues,
  type StageSize,
} from "./native-studio-eval";
import { gradientFrom, parseCueList } from "./native-studio-sidecar";
import { cueSpans, type Cue } from "./text-motion";

// why: the sidecar refuses a scale keyframe below 0.01, and the frames a spring pop dips under it are already at opacity 0.
const BAKED_SCALE_FLOOR = MIN_SCALE;
const SMALLEST_BAKED = 0.001;
const ROUNDED_PROPS: readonly KeyframeProp[] = ["radius", ...CORNER_KEYFRAME_PROPS];
const PLACE_PROPS = ["x", "y", "scale", "rotation", "opacity", "width", "height", "scaleX", "scaleY", "blur"] as const;

type Track<V> = { frame: number; value: V; easing: StudioEasing };
type Sampler<V> = (list: readonly Track<V>[], frame: number) => V;
export type EditSpace = StageSize & { fps: number };

const numberAtFrame: Sampler<number> = (list, frame) => sample(list, frame, 0);

export function upsertKeyframe<V>(list: Track<V>[], frame: number, value: V, easing: StudioEasing): Track<V>[] | null {
  const others = list.filter((keyframe) => keyframe.frame !== frame);
  if (others.length >= MAX_KEYFRAMES) return null;
  const current = list.find((keyframe) => keyframe.frame === frame);
  if (current !== undefined && current.value === value && current.easing === easing) return list;
  const entry: Track<V> = { frame, value, easing };
  const index = others.findIndex((keyframe) => keyframe.frame > frame);
  return index < 0 ? [...others, entry] : [...others.slice(0, index), entry, ...others.slice(index)];
}

function boundedValue(layer: StudioLayer, prop: KeyframeProp, value: number): number {
  const [min, max] = keyframeRange(layer.kind, prop);
  return clamp(value, min, max);
}

function fittingValue(layer: StudioLayer, prop: KeyframeProp, value: number): number {
  const bounded = boundedValue(layer, prop, value);
  return keyframeFits(layer.kind, prop, bounded) ? bounded : SMALLEST_BAKED;
}

export function setAnimated(layer: StudioLayer, prop: KeyframeProp, value: number, localFrame: number): StudioLayer {
  const bounded = boundedValue(layer, prop, value);
  if (!takesKeyframes(layer, prop) || !keyframeFits(layer.kind, prop, bounded)) return layer;
  const list = layer.keyframes[prop];
  if (list === undefined || list.length === 0) return withBaseValue(layer, prop, bounded);
  // why: a keyframe on the clip's last frame is the farthest the sidecar accepts, so a playhead past the end lands there.
  const frame = clamp(Math.round(localFrame), 0, layer.duration - 1);
  const merged = upsertKeyframe(list, frame, bounded, list.find((keyframe) => keyframe.frame === frame)?.easing ?? "linear");
  if (merged === null) return layer;
  const based = withBaseValue(layer, prop, bounded);
  return merged === list ? based : { ...based, keyframes: { ...layer.keyframes, [prop]: merged } };
}

export function setAnimatedColor(layer: StudioLayer, prop: ColorProp, value: string, localFrame: number): StudioLayer {
  const list = layer.colorKeyframes[prop];
  if (list === undefined || list.length === 0) return withBaseColor(layer, prop, value);
  const frame = clamp(Math.round(localFrame), 0, layer.duration - 1);
  const merged = upsertKeyframe(list, frame, value, list.find((keyframe) => keyframe.frame === frame)?.easing ?? "linear");
  if (merged === null || merged === list) return layer;
  return { ...withBaseColor(layer, prop, value), colorKeyframes: { ...layer.colorKeyframes, [prop]: merged } };
}

export function mapAnimated(layer: StudioLayer, prop: KeyframeProp, map: (value: number) => number): StudioLayer {
  if (!takesKeyframes(layer, prop)) return layer;
  const list = layer.keyframes[prop];
  const based = withBaseValue(layer, prop, boundedValue(layer, prop, map(baseValue(layer, prop))));
  if (list === undefined || list.length === 0) return based;
  return { ...based, keyframes: { ...based.keyframes, [prop]: list.map((keyframe) => ({ ...keyframe, value: boundedValue(layer, prop, map(keyframe.value)) })) } };
}

export function withLayer<L extends object>(layer: L, changes: Partial<L>): L {
  const keys = Object.keys(changes) as (keyof L)[];
  return keys.some((key) => changes[key] !== undefined && !Object.is(layer[key], changes[key])) ? { ...layer, ...changes } : layer;
}

function normalizeTrack<V>(raw: unknown, read: (value: unknown) => V | null): Track<V>[] {
  if (!Array.isArray(raw)) return [];
  const byFrame = new Map<number, Track<V>>();
  for (const entry of raw) {
    if (!isRecord(entry) || !Number.isInteger(entry.frame) || (entry.frame as number) < 0) continue;
    const value = read(entry.value);
    const frame = entry.frame as number;
    if (value !== null) byFrame.set(frame, { frame, value, easing: isEasing(entry.easing) ? entry.easing : "linear" });
  }
  return [...byFrame.values()].sort((a, b) => a.frame - b.frame).slice(0, MAX_KEYFRAMES);
}

function normalizeKeyframes(input: Record<string, unknown>, layer: StudioLayer): StudioKeyframes {
  const out: StudioKeyframes = {};
  for (const prop of KEYFRAME_PROPS) {
    if (!takesKeyframes(layer, prop)) continue;
    const list = normalizeTrack(input[prop], (value) => {
      if (!finite(value)) return null;
      const held = CLAMPED_PROPS.includes(prop) ? boundedValue(layer, prop, value) : value;
      return keyframeFits(layer.kind, prop, held) ? held : null;
    });
    if (list.length > 0) out[prop] = list;
  }
  return out;
}

function normalizeColorKeyframes(input: Record<string, unknown>, layer: StudioLayer): StudioColorKeyframes {
  const out: StudioColorKeyframes = {};
  for (const prop of COLOR_PROPS) {
    const list = takesColorKeyframes(layer.kind, prop) ? normalizeTrack(input[prop], (value) => (typeof value === "string" ? normalizeColor(value) : null)) : [];
    if (list.length > 0) out[prop] = list;
  }
  return out;
}

export function normalizeTransition(input: unknown): StudioTransition | null | undefined {
  if (input === null) return null;
  if (!isRecord(input) || !isTransitionKind(input.kind) || (input.duration !== undefined && !finite(input.duration))) return undefined;
  return {
    kind: input.kind,
    duration: clamp(Math.round(input.duration ?? DEFAULT_TRANSITION), 1, MAX_TRANSITION),
    easing: isEasing(input.easing) ? input.easing : "easeOut",
    delay: Math.round(ranged(input.delay, 0, MAX_TRANSITION, 0)),
  };
}

function ranged(value: unknown, min: number, max: number, fallback: number): number {
  return finite(value) ? clamp(value, min, max) : fallback;
}

function mergeFilters(base: StudioFilters | null, patch: Partial<StudioFilters>): StudioFilters | null {
  const from = base ?? DEFAULT_FILTERS;
  const next: StudioFilters = {
    brightness: ranged(patch.brightness, 0, MAX_FILTER, from.brightness),
    contrast: ranged(patch.contrast, 0, MAX_FILTER, from.contrast),
    saturate: ranged(patch.saturate, 0, MAX_FILTER, from.saturate),
    hue: ranged(patch.hue, -MAX_HUE, MAX_HUE, from.hue),
    grayscale: ranged(patch.grayscale, 0, 1, from.grayscale),
    sepia: ranged(patch.sepia, 0, 1, from.sepia),
    invert: ranged(patch.invert, 0, 1, from.invert),
  };
  return sameData(next, DEFAULT_FILTERS) ? null : next;
}

function mergeMask(base: StudioMask | null, patch: Partial<StudioMask>): StudioMask {
  const from = base ?? DEFAULT_MASK;
  const size = (value: unknown, fallback: number): number => (finite(value) && value > 0 ? Math.min(value, MAX_MASK_FRACTION) : fallback);
  return {
    shape: patch.shape !== undefined && MASK_SHAPES.includes(patch.shape) ? patch.shape : from.shape,
    x: ranged(patch.x, -MAX_MASK_FRACTION, MAX_MASK_FRACTION, from.x),
    y: ranged(patch.y, -MAX_MASK_FRACTION, MAX_MASK_FRACTION, from.y),
    width: size(patch.width, from.width),
    height: size(patch.height, from.height),
    radius: ranged(patch.radius, 0, MAX_RADIUS, from.radius),
    feather: ranged(patch.feather, 0, MAX_FEATHER, from.feather),
    invert: typeof patch.invert === "boolean" ? patch.invert : from.invert,
  };
}

function mergeMotion(base: StudioTextMotion | null, patch: Partial<StudioTextMotion>): StudioTextMotion {
  const from = base ?? DEFAULT_MOTION;
  return {
    kind: isMotionKind(patch.kind) ? patch.kind : from.kind,
    unit: isMotionUnit(patch.unit) ? patch.unit : from.unit,
    duration: Math.round(ranged(patch.duration, 1, MAX_MOTION_DURATION, from.duration)),
    stagger: Math.round(ranged(patch.stagger, 0, MAX_MOTION_STAGGER, from.stagger)),
    easing: isEasing(patch.easing) ? patch.easing : from.easing,
  };
}

function mergeAnimation(base: StudioTextAnimation | null, patch: Record<string, unknown>): StudioTextAnimation | null {
  const edge = (key: "in" | "out"): StudioTextMotion | null => {
    const current = base?.[key] ?? null;
    const next = patch[key];
    return next === null ? null : isRecord(next) ? mergeMotion(current, next as Partial<StudioTextMotion>) : current;
  };
  const next = { in: edge("in"), out: edge("out") };
  return next.in === null && next.out === null ? null : next;
}

function mergeAnchor(base: StudioPoint, patch: Partial<StudioPoint>): StudioPoint {
  return { x: ranged(patch.x, -MAX_ANCHOR, MAX_ANCHOR, base.x), y: ranged(patch.y, -MAX_ANCHOR, MAX_ANCHOR, base.y) };
}

function mergeFraming(base: StudioFraming, patch: Partial<StudioFraming>): StudioFraming {
  return { x: ranged(patch.x, 0, 1, base.x), y: ranged(patch.y, 0, 1, base.y), zoom: ranged(patch.zoom, MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM, base.zoom) };
}

function mergeCorners(base: StudioCorners | null, patch: StudioCorners): StudioCorners | null {
  const given = Object.fromEntries(Object.entries(patch).filter(([, value]) => finite(value)).map(([name, value]) => [name, clamp(value, 0, MAX_RADIUS)]));
  return namedCorners({ ...base, ...given });
}

function isFilterOrder(value: unknown): value is readonly FilterName[] {
  return Array.isArray(value) && new Set(value).size === value.length && value.every((name) => FILTER_NAMES.includes(name));
}

function readShadow(value: unknown): StudioShadow | null {
  const color = isRecord(value) && typeof value.color === "string" ? normalizeColor(value.color) : null;
  if (!isRecord(value) || color === null) return null;
  const offset = (axis: unknown): number => ranged(axis, -MAX_COORDINATE, MAX_COORDINATE, 0);
  return { color, x: offset(value.x), y: offset(value.y), blur: ranged(value.blur, 0, MAX_SHADOW_BLUR, 0), inset: value.inset === true };
}

function cutoff(value: unknown, fallback: number | null): number | null {
  return value === null ? null : finite(value) ? clamp(value, MIN_CUTOFF, MAX_CUTOFF) : fallback;
}

export function mergeMedia(kind: StudioKind, base: StudioMedia, patch: Partial<StudioMedia>): StudioMedia {
  const pictured = kind === "video";
  return {
    lowpass: cutoff(patch.lowpass, base.lowpass),
    highpass: cutoff(patch.highpass, base.highpass),
    reverse: pictured && typeof patch.reverse === "boolean" ? patch.reverse : base.reverse,
    toneMapping: pictured && patch.toneMapping !== undefined && TONE_MAPPINGS.includes(patch.toneMapping) ? patch.toneMapping : base.toneMapping,
    trim: ranged(patch.trim, 0, MAX_TRIM, base.trim),
    rate: ranged(patch.rate, MIN_RATE, MAX_RATE, base.rate),
    loop: typeof patch.loop === "boolean" ? patch.loop : base.loop,
    volume: ranged(patch.volume, 0, MAX_VOLUME, base.volume),
    muted: typeof patch.muted === "boolean" ? patch.muted : base.muted,
    fadeIn: Math.round(ranged(patch.fadeIn, 0, MAX_FRAMES, base.fadeIn)),
    fadeOut: Math.round(ranged(patch.fadeOut, 0, MAX_FRAMES, base.fadeOut)),
    pan: ranged(patch.pan, -1, 1, base.pan),
  };
}

function mergeCaption(base: StudioCaption, patch: Partial<StudioCaption>): StudioCaption {
  return {
    cues: (patch.cues === undefined ? null : parseCueList(patch.cues)) ?? base.cues,
    style: isCueStyle(patch.style) ? patch.style : base.style,
    activeColor: (typeof patch.activeColor === "string" ? normalizeColor(patch.activeColor) : null) ?? base.activeColor,
  };
}

function richChanges(layer: StudioLayer, patch: StudioLayerPatch): Partial<StudioLayer> {
  const next: Partial<StudioLayer> = {};
  if (patch.label === null || isLabel(patch.label)) next.label = patch.label;
  if (isVisual(layer.kind)) {
    if (patch.filters === null) next.filters = null;
    else if (isRecord(patch.filters)) next.filters = mergeFilters(layer.filters, patch.filters);
    if (isFilterOrder(patch.filterOrder)) next.filterOrder = orderedFilters(patch.filterOrder);
    if (patch.mask === null) next.mask = null;
    else if (isRecord(patch.mask)) next.mask = mergeMask(layer.mask, patch.mask);
  }
  if (takesFraming(layer.kind) && isRecord(patch.framing)) next.framing = mergeFraming(layer.framing, patch.framing);
  if (layer.kind === "text") {
    if (patch.textAnimation === null) next.textAnimation = null;
    else if (isRecord(patch.textAnimation)) next.textAnimation = mergeAnimation(layer.textAnimation, patch.textAnimation);
  }
  if (layer.media !== null && isRecord(patch.media)) next.media = mergeMedia(layer.kind, layer.media, patch.media);
  if (layer.caption !== null && isRecord(patch.caption)) next.caption = mergeCaption(layer.caption, patch.caption);
  return Object.fromEntries(Object.entries(next).filter(([key, value]) => !sameData(layer[key as keyof StudioLayer], value)));
}

function mergeText(layer: StudioLayer, patch: Partial<StudioTextStyle>): StudioTextStyle | null {
  const base = layer.text;
  if (base === null) return null;
  const next: StudioTextStyle = { ...base };
  if (layer.kind !== "caption" && typeof patch.text === "string" && patch.text.length > 0) next.text = [...patch.text].slice(0, MAX_TEXT_LENGTH).join("");
  if (typeof patch.fontFamily === "string") {
    const family = [...patch.fontFamily];
    if (family.length >= 1 && family.length <= MAX_FONT_FAMILY_LENGTH && isPrintableText(patch.fontFamily)) next.fontFamily = patch.fontFamily;
  }
  if (finite(patch.fontSize)) next.fontSize = clamp(patch.fontSize, 1, MAX_FONT_SIZE);
  if (finite(patch.fontWeight)) next.fontWeight = clamp(Math.round(patch.fontWeight / 100) * 100, 100, 900);
  if (finite(patch.letterSpacing)) next.letterSpacing = clamp(patch.letterSpacing, MIN_LETTER_SPACING, MAX_LETTER_SPACING);
  if (finite(patch.lineHeight)) next.lineHeight = clamp(patch.lineHeight, 0.5, 3);
  if (isAlign(patch.align)) next.align = patch.align;
  if (typeof patch.color === "string") {
    const color = normalizeColor(patch.color);
    if (color !== null) next.color = color;
  }
  if (isFontStyle(patch.fontStyle)) next.fontStyle = patch.fontStyle;
  if (isTextTransform(patch.textTransform)) next.textTransform = patch.textTransform;
  if (isDecoration(patch.textDecoration)) next.textDecoration = patch.textDecoration;
  if (patch.maxWidth === null) next.maxWidth = null;
  else if (finite(patch.maxWidth)) next.maxWidth = clamp(patch.maxWidth, 1, MAX_TEXT_WIDTH);
  if (patch.stroke === null) next.stroke = null;
  else if (typeof patch.stroke === "string") next.stroke = normalizeColor(patch.stroke) ?? next.stroke;
  if (finite(patch.strokeWidth)) next.strokeWidth = clamp(patch.strokeWidth, 0, MAX_TEXT_STROKE);
  if (layer.kind !== "badge" && isVerticalAlign(patch.verticalAlign)) next.verticalAlign = patch.verticalAlign;
  return sameData(base, next) ? base : next;
}

// why: the sidecar reads a fill on a shape or badge only, and a gradient on a rect or badge only, so anything else keeps what it had.
function mergeFill(current: StudioFill, patch: StudioFill | undefined, fills: boolean, rounds: boolean): StudioFill {
  if (patch === undefined || !fills) return current;
  if (patch === null) return null;
  if (typeof patch === "string") return normalizeColor(patch) ?? current;
  if (!rounds) return current;
  const gradient = gradientFrom(patch);
  return gradient === null || sameData(current, gradient) ? current : gradient;
}

function mergeBox(base: StudioBoxStyle, patch: Partial<StudioBoxStyle>, fills: boolean, rounds: boolean): StudioBoxStyle {
  const next: StudioBoxStyle = { ...base, fill: mergeFill(base.fill, patch.fill, fills, rounds) };
  if (patch.stroke === null) next.stroke = null;
  else if (typeof patch.stroke === "string") {
    const color = normalizeColor(patch.stroke);
    if (color !== null) next.stroke = color;
  }
  if (finite(patch.strokeWidth)) next.strokeWidth = clamp(patch.strokeWidth, 0, MAX_STROKE_WIDTH);
  if (finite(patch.radius)) next.radius = clamp(patch.radius, 0, MAX_RADIUS);
  if (patch.corners === null) next.corners = null;
  else if (isRecord(patch.corners)) next.corners = mergeCorners(base.corners, patch.corners);
  return sameData(base, next) ? base : next;
}

function withoutTracks(layer: StudioLayer, props: readonly KeyframeProp[]): StudioLayer {
  if (!isKeyed(layer, props)) return layer;
  return { ...layer, keyframes: Object.fromEntries(Object.entries(layer.keyframes).filter(([prop]) => !props.includes(prop as KeyframeProp))) };
}

function anchored(layer: StudioLayer, anchor: StudioPoint, local: number): StudioLayer {
  if (sameData(anchor, layer.anchor)) return layer;
  const placed = samplePlaced(layer, layer.from + local);
  const { left, top } = anchoredAt(placed, anchor);
  const moved = mapAnimated(mapAnimated(layer, "x", (x) => x + left - placed.left), "y", (y) => y + top - placed.top);
  return { ...moved, anchor };
}

export function applyPatch(layer: StudioLayer, patch: StudioLayerPatch, total: number, frame: number, comp: StudioComp | null): StudioLayer {
  if (layer.locked) return layer;
  const changes: Record<string, unknown> = {};
  if (typeof patch.name === "string" && patch.name.length > 0) changes.name = [...patch.name].slice(0, 80).join("");
  if (typeof patch.visible === "boolean") changes.visible = patch.visible;
  let duration = layer.duration;
  let base = layer;
  if ((patch.from !== undefined || patch.duration !== undefined) && total >= 1) {
    const from = finite(patch.from) ? clamp(Math.round(patch.from), 0, total - 1) : layer.from;
    duration = clamp(finite(patch.duration) ? Math.round(patch.duration) : layer.duration, 1, Math.max(1, total - from));
    if (duration !== layer.duration && comp !== null) {
      const inWindow = transitionReach(layer.transitionIn, layer.duration);
      base = pieceOf(layer, 0, duration, { from, duration, transitionIn: inWindow > duration ? null : layer.transitionIn, transitionOut: duration < layer.duration ? null : layer.transitionOut }, comp, { in: "keep", out: "keep" });
    }
    changes.from = from;
    changes.duration = duration;
  }
  const local = frame - base.from;
  let edited: StudioLayer = isRecord(patch.keyframes) ? { ...base, keyframes: normalizeKeyframes(patch.keyframes, layer) } : base;
  if (isRecord(patch.colorKeyframes)) edited = { ...edited, colorKeyframes: normalizeColorKeyframes(patch.colorKeyframes, layer) };
  for (const key of ["x", "y", "rotation"] as const) if (finite(patch[key])) edited = setAnimated(edited, key, patch[key], local);
  if (finite(patch.opacity)) edited = setAnimated(edited, "opacity", patch.opacity, local);
  if (finite(patch.scale) && patch.scale >= MIN_SCALE) edited = setAnimated(edited, "scale", patch.scale, local);
  for (const key of ["width", "height"] as const) if (finite(patch[key])) edited = setAnimated(edited, key, Math.max(1, patch[key]), local);
  if (isVisual(layer.kind)) for (const key of ["scaleX", "scaleY"] as const) if (finite(patch[key]) && patch[key] !== 0) edited = setAnimated(edited, key, patch[key], local);
  if (finite(patch.blur)) edited = setAnimated(edited, "blur", patch.blur, local);
  if (isVisual(layer.kind) && isRecord(patch.anchor)) edited = anchored(edited, mergeAnchor(layer.anchor, patch.anchor), local);
  if (patch.box?.corners === null) edited = withoutTracks(edited, CORNER_KEYFRAME_PROPS);
  for (const key of [...PLACE_PROPS, "anchor"] as const) if (edited[key] !== base[key]) changes[key] = edited[key];
  if (isRecord(patch.text) && layer.text !== null) {
    const text = mergeText(layer, patch.text as Partial<StudioTextStyle>);
    if (text !== layer.text) changes.text = text;
  }
  const shape = layer.kind === "shape" ? (isShape(patch.shape) ? patch.shape : (layer.shape ?? "rect")) : null;
  if (shape !== null && shape !== layer.shape) changes.shape = shape;
  if (isVisual(layer.kind) && isBlend(patch.blend)) changes.blend = patch.blend;
  if (finite(patch.backdropBlur)) changes.backdropBlur = clamp(patch.backdropBlur, 0, MAX_BLUR);
  if (layer.kind !== "badge" && shape !== "rect" && (changes.backdropBlur !== undefined || layer.backdropBlur !== 0)) changes.backdropBlur = 0;
  if (typeof patch.src === "string" && isSourceFor(layer.kind, patch.src)) changes.src = patch.src;
  if ((layer.kind === "image" || layer.kind === "video") && isFit(patch.fit)) changes.fit = patch.fit;
  Object.assign(changes, richChanges(layer, patch));
  if (layer.kind === "shape") {
    if (finite(patch.starPoints)) changes.starPoints = clamp(Math.round(patch.starPoints), MIN_STAR_POINTS, MAX_STAR_POINTS);
    if (finite(patch.starInner)) changes.starInner = clamp(patch.starInner, MIN_STAR_INNER, MAX_STAR_INNER);
    if (finite(patch.headLength)) changes.headLength = clamp(patch.headLength, MIN_HEAD_LENGTH, MAX_HEAD_LENGTH);
    if (finite(patch.headAngle)) changes.headAngle = clamp(patch.headAngle, MIN_HEAD_ANGLE, MAX_HEAD_ANGLE);
  }
  const roundsAs = (next: StudioShape | null): boolean => rounds({ kind: layer.kind, shape: next });
  let box = layer.box;
  if (isRecord(patch.box) && box !== null) box = mergeBox(box, patch.box as Partial<StudioBoxStyle>, layer.kind === "shape" || layer.kind === "badge", roundsAs(shape));
  if (box !== null && !roundsAs(shape) && (box.radius !== null || box.corners !== null)) box = { ...box, radius: null, corners: null };
  if (box !== null && shape !== "rect" && layer.kind === "shape" && isGradient(box.fill)) box = { ...box, fill: null };
  if (box !== null && roundsAs(shape) && box.radius === null) box = { ...box, radius: 0 };
  if (box !== layer.box && !sameData(box, layer.box)) changes.box = box;
  if (finite(patch.padding) && layer.padding !== null) changes.padding = clamp(patch.padding, 0, MAX_PADDING);
  const wanted = Array.isArray(patch.shadows) ? patch.shadows.map(readShadow).filter((shadow) => shadow !== null) : layer.shadows;
  const shadows = isVisual(layer.kind) ? wanted.filter((shadow) => takesShadow({ kind: layer.kind, shape }, shadow)).slice(0, MAX_SHADOWS) : layer.shadows;
  if (!sameData(shadows, layer.shadows)) changes.shadows = shadows;
  if (base !== layer) {
    for (const key of ["keyframes", "colorKeyframes", "caption"] as const) if (!sameData(layer[key], base[key])) changes[key] = base[key];
    if (base.transitionIn !== layer.transitionIn) changes.transitionIn = base.transitionIn;
    if (base.transitionOut !== layer.transitionOut) changes.transitionOut = base.transitionOut;
  }
  if (edited !== base) {
    const clipped = clipTracks(edited, 0, duration);
    for (const key of ["keyframes", "colorKeyframes"] as const) if (!sameData(base[key], clipped[key])) changes[key] = clipped[key];
  }
  if (!roundsAs(shape)) {
    const tracks = withoutTracks({ ...layer, keyframes: (changes.keyframes as StudioKeyframes | undefined) ?? layer.keyframes }, ROUNDED_PROPS).keyframes;
    if (!sameData(tracks, layer.keyframes)) changes.keyframes = tracks;
  }
  if (isVisual(layer.kind)) for (const edge of ["transitionIn", "transitionOut"] as const) {
    const transition = normalizeTransition(patch[edge]);
    if (transition === undefined) continue;
    if (!sameData(layer[edge], transition)) changes[edge] = transition;
  }
  return withLayer(layer, changes as Partial<StudioLayer>);
}

function bakeTrack<V>(list: readonly Track<V>[], lo: number, hi: number, at: Sampler<V>): Track<V>[] {
  const kept = list.filter((keyframe) => keyframe.frame >= lo && keyframe.frame <= hi);
  const first = kept[0];
  const last = kept[kept.length - 1];
  const atLo = at(list, lo);
  const atHi = at(list, hi);
  const out: Track<V>[] = [];
  if (list.some((keyframe) => keyframe.frame < lo) && first?.frame !== lo && (first === undefined || atLo !== first.value)) {
    out.push({ frame: lo, value: atLo, easing: segmentEasing(list, lo) });
  }
  out.push(...kept);
  if (list.some((keyframe) => keyframe.frame > hi) && last?.frame !== hi && (last === undefined || atHi !== last.value)) {
    out.push({ frame: hi, value: atHi, easing: "linear" });
  }
  return out;
}

// why: hi is the piece's end, so no keyframe lands on it: the sidecar refuses a keyframe on or past a clip's duration.
function clipTrack<V>(list: readonly Track<V>[], lo: number, hi: number, at: Sampler<V>): Track<V>[] {
  const kept = list.filter((keyframe) => keyframe.frame >= lo && keyframe.frame < hi);
  const before = list.some((keyframe) => keyframe.frame < lo);
  const after = list.some((keyframe) => keyframe.frame >= hi);
  if (kept.length === 0 && !(before && after)) return [{ frame: 0, value: at(list, lo), easing: "linear" }];
  const leadEnd = kept[0]?.frame ?? hi;
  const tailStart = (kept[kept.length - 1]?.frame ?? hi - 1) + 1;
  const lead = before ? leadEnd - lo : 0;
  const tail = after ? hi - tailStart : 0;
  if (kept.length + lead + tail > MAX_KEYFRAMES) return shifted(bakeTrack(list, lo, hi - 1, at), lo);
  const resampled = (from: number, count: number): Track<V>[] => Array.from({ length: count }, (_, index) => ({ frame: from + index, value: at(list, from + index), easing: "linear" }));
  return shifted([...resampled(lo, lead), ...kept, ...resampled(tailStart, tail)], lo);
}

function shifted<V>(list: Track<V>[], by: number): Track<V>[] {
  return by === 0 ? list : list.map((keyframe) => ({ ...keyframe, frame: keyframe.frame - by }));
}

function segmentEasing(list: readonly Track<unknown>[], frame: number): StudioEasing {
  let easing = list[0].easing;
  for (const keyframe of list) {
    if (keyframe.frame > frame) break;
    easing = keyframe.easing;
  }
  return easing;
}

function clipTracks(layer: StudioLayer, lo: number, hi: number): Pick<StudioLayer, "keyframes" | "colorKeyframes"> {
  const keyframes: StudioKeyframes = {};
  for (const prop of KEYFRAME_PROPS) {
    const list = layer.keyframes[prop];
    if (list !== undefined && list.length > 0) keyframes[prop] = clipTrack(list, lo, hi, (track, frame) => fittingValue(layer, prop, numberAtFrame(track, frame)));
  }
  const colorKeyframes: StudioColorKeyframes = {};
  for (const prop of COLOR_PROPS) {
    const list = layer.colorKeyframes[prop];
    if (list !== undefined && list.length > 0) colorKeyframes[prop] = clipTrack<string>(list, lo, hi, sampleColor);
  }
  return { keyframes, colorKeyframes };
}

type BakeableProp = "x" | "y" | "scale" | "opacity";

const BAKEABLE: Partial<Record<TransitionKind, BakeableProp[]>> = {
  fade: ["opacity"],
  slideUp: ["y", "opacity"],
  slideDown: ["y", "opacity"],
  slideLeft: ["x", "opacity"],
  slideRight: ["x", "opacity"],
  scalePop: ["scale", "opacity"],
};

function transitionReach(transition: StudioTransition | null, duration: number): number {
  if (transition === null) return 0;
  const { start, length } = transitionSpan(transition, duration, false);
  return start + length;
}

function bakeTransition(layer: StudioLayer, edge: "in" | "out", from: number, to: number, end: number, comp: StageSize): Partial<Record<KeyframeProp, Keyframe[]>> | null {
  const transition = edge === "in" ? layer.transitionIn : layer.transitionOut;
  if (transition === null || !(to > from)) return null;
  const props = BAKEABLE[transition.kind];
  if (props === undefined) return null;
  // why: the piece ends at end, and a keyframe there would sit on its duration, so the bake stops one frame short.
  const last = Math.min(to, end - 1);
  const stride = Math.max(1, Math.ceil((last - from + 1) / MAX_KEYFRAMES));
  const frames: number[] = [];
  for (let local = from; local < last; local += stride) frames.push(local);
  frames.push(last);
  const out: Partial<Record<KeyframeProp, Keyframe[]>> = {};
  for (const prop of props as BakeableProp[]) out[prop] = [];
  for (const local of frames) {
    // why: at the window's last frame the progress is past 1 and reads as null, but the piece must still settle there.
    const p = transitionProgress(transition, local, layer.duration, edge === "out") ?? (local === last ? 1 : null);
    if (p === null) continue;
    const values = applyTransition(transition.kind, p, sampleValues(layer, local), comp);
    for (const prop of props) out[prop]?.push({ frame: local, value: bakedValue(prop, values), easing: "linear" });
  }
  return out;
}

function bakedValue(prop: BakeableProp, values: SampledValues): number {
  if (prop === "opacity") return clamp(values.opacity, 0, 1);
  // why: the sidecar refuses scale keyframes at or below 0, and the frames a spring pop goes negative are already at opacity 0.
  return prop === "scale" ? Math.max(values.scale, BAKED_SCALE_FLOOR) : values[prop];
}

function thinned(list: Keyframe[]): Keyframe[] {
  if (list.length <= MAX_KEYFRAMES) return list;
  return Array.from({ length: MAX_KEYFRAMES }, (_, index) => list[Math.round((index * (list.length - 1)) / (MAX_KEYFRAMES - 1))]);
}

function mergeBaked(keyframes: StudioKeyframes, baked: Partial<Record<KeyframeProp, Keyframe[]>>, from: number, to: number, shift: number): StudioKeyframes {
  const out: StudioKeyframes = { ...keyframes };
  for (const prop of KEYFRAME_PROPS) {
    const list = baked[prop];
    if (list === undefined || list.length === 0) continue;
    const kept = (out[prop] ?? []).filter((keyframe) => keyframe.frame < from - shift || keyframe.frame > to - shift);
    out[prop] = thinned([...kept, ...list.map((keyframe) => ({ ...keyframe, frame: keyframe.frame - shift }))].sort((a, b) => a.frame - b.frame));
  }
  return out;
}

function clipCues(cues: readonly Cue[], lo: number, hi: number): Cue[] {
  const held = (frame: number): number => clamp(frame, lo, hi) - lo;
  const out: Cue[] = [];
  for (const cue of cues) {
    if (cue.to <= lo || cue.from >= hi) continue;
    const next: Cue = { from: held(cue.from), to: held(cue.to), text: cue.text };
    const cut = cue.from < lo || cue.to > hi;
    // why: a word's frames are whole numbers in the file, and rounding a shared-out time up changes no frame it is lit on.
    if (cue.words !== undefined || cut) next.words = cueSpans(cue).map((word) => ({ from: held(Math.ceil(word.from)), to: held(Math.ceil(word.to)), text: word.text }));
    out.push(next);
  }
  return out;
}

function clipMedia({ media, duration }: StudioLayer, lo: number, hi: number, fps: number): StudioMedia | null {
  if (media === null || media.loop) return media;
  const dropped = media.reverse ? duration - hi : lo;
  return dropped === 0 ? media : { ...media, trim: clamp(media.trim + (dropped * media.rate) / fps, 0, MAX_TRIM) };
}

export function pieceOf(layer: StudioLayer, lo: number, hi: number, changes: Partial<StudioLayer>, comp: EditSpace, unbakeable: { in: "keep" | "drop"; out: "keep" | "drop" }): StudioLayer {
  let out: StudioLayer = {
    ...layer,
    ...changes,
    ...clipTracks(layer, lo, hi),
    media: clipMedia(layer, lo, hi, comp.fps),
    caption: layer.caption === null ? null : { ...layer.caption, cues: clipCues(layer.caption.cues, lo, hi) },
  };
  if (changes.transitionIn === null && layer.transitionIn !== null) {
    const to = Math.min(hi, transitionReach(layer.transitionIn, layer.duration));
    const baked = bakeTransition(layer, "in", lo, to, hi, comp);
    if (baked !== null) out = { ...out, keyframes: mergeBaked(out.keyframes, baked, lo, to, lo) };
    else if (unbakeable.in === "keep" && to > lo) out = { ...out, transitionIn: layer.transitionIn };
  }
  if (changes.transitionOut === null && layer.transitionOut !== null) {
    const start = Math.max(lo, layer.duration - transitionReach(layer.transitionOut, layer.duration));
    const baked = bakeTransition(layer, "out", start, hi, hi, comp);
    if (baked !== null) out = { ...out, keyframes: mergeBaked(out.keyframes, baked, start, hi, lo) };
    else if (unbakeable.out === "keep" && start < hi) out = { ...out, transitionOut: layer.transitionOut };
  }
  return out;
}

export function cutTo(layer: StudioLayer, duration: number, comp: EditSpace | null): Partial<StudioLayer> {
  if (duration >= layer.duration) return {};
  if (comp === null) {
    const fits = (transition: StudioTransition | null): StudioTransition | null => (transitionReach(transition, layer.duration) <= duration ? transition : null);
    return { ...clipTracks(layer, 0, duration), transitionIn: fits(layer.transitionIn), transitionOut: fits(layer.transitionOut) };
  }
  const inWindow = transitionReach(layer.transitionIn, layer.duration);
  return pieceOf(layer, 0, duration, { duration, transitionIn: inWindow > duration ? null : layer.transitionIn, transitionOut: null }, comp, { in: "keep", out: "keep" });
}

function bakeFade(piece: StudioLayer, layer: StudioLayer, lo: number, edge: "fadeIn" | "fadeOut"): StudioLayer {
  if (layer.media === null || piece.media === null || layer.media[edge] === 0) return piece;
  const fade = layer.media[edge];
  const factor = (local: number): number => fadeFactor(edge === "fadeIn" ? local : layer.duration - 1 - local, fade);
  const silenced = { ...piece, media: { ...piece.media, [edge]: 0 } };
  const crosses = edge === "fadeIn" ? lo < fade : lo + piece.duration > layer.duration - fade;
  if (!crosses) return silenced;
  const stride = Math.max(1, Math.ceil(piece.duration / (MAX_KEYFRAMES - 1)));
  const volume: Keyframe[] = [];
  const key = (local: number): void => {
    volume.push({ frame: local, value: propAt(layer, "volume", lo + local) * factor(lo + local), easing: "linear" });
  };
  for (let local = 0; local < piece.duration - 1; local += stride) key(local);
  key(piece.duration - 1);
  return { ...silenced, keyframes: { ...silenced.keyframes, volume } };
}

function splitOne(layer: StudioLayer, cut: number, right: { id: string; name: string }, comp: EditSpace): [StudioLayer, StudioLayer] {
  const inWindow = transitionReach(layer.transitionIn, layer.duration);
  const outWindow = transitionReach(layer.transitionOut, layer.duration);
  const rest = layer.duration - cut;
  const left = pieceOf(layer, 0, cut, { duration: cut, transitionIn: inWindow > cut ? null : layer.transitionIn, transitionOut: null }, comp, { in: "keep", out: "drop" });
  const tail = pieceOf(layer, cut, layer.duration, { ...right, from: layer.from + cut, duration: rest, transitionIn: null, transitionOut: outWindow > rest ? null : layer.transitionOut }, comp, { in: "drop", out: "keep" });
  const animation = layer.textAnimation;
  const only = (edges: Partial<StudioTextAnimation>): StudioTextAnimation | null => {
    const kept = { in: null, out: null, ...edges };
    return kept.in === null && kept.out === null ? null : kept;
  };
  return [
    bakeFade(animation === null ? left : { ...left, textAnimation: only({ in: animation.in }) }, layer, 0, "fadeOut"),
    bakeFade(animation === null ? tail : { ...tail, textAnimation: only({ out: animation.out }) }, layer, cut, "fadeIn"),
  ];
}

export function childBlocks(block: readonly StudioLayer[]): StudioLayer[][] {
  const root = block[block.length - 1];
  const out: StudioLayer[][] = [];
  let open: StudioLayer[] = [];
  for (const layer of block.slice(0, -1)) {
    open.push(layer);
    if (layer.parent !== root.id) continue;
    out.push(open);
    open = [];
  }
  return out;
}

export function withRoot(block: readonly StudioLayer[], changes: Partial<StudioLayer>): StudioLayer[] {
  return block.map((layer, index) => (index === block.length - 1 ? { ...layer, ...changes } : layer));
}

export function splitBlock(block: readonly StudioLayer[], cut: number, name: (layer: StudioLayer) => { id: string; name: string }, comp: EditSpace): [StudioLayer[], StudioLayer[]] {
  const root = block[block.length - 1];
  const [left, right] = splitOne(root, cut, name(root), comp);
  const before: StudioLayer[] = [];
  const after: StudioLayer[] = [];
  for (const child of childBlocks(block)) {
    const { from, duration } = child[child.length - 1];
    if (from + duration <= cut) before.push(...child);
    else if (from >= cut) after.push(...withRoot(child, { parent: right.id, from: from - cut }));
    else {
      const [head, tail] = splitBlock(child, cut - from, name, comp);
      before.push(...head);
      after.push(...withRoot(tail, { parent: right.id, from: 0 }));
    }
  }
  return [[...before, left], [...after, right]];
}

export function canSplit(block: readonly StudioLayer[], cut: number): boolean {
  const root = block[block.length - 1];
  if (root.locked || root.media?.loop === true) return false;
  return childBlocks(block).every((child) => {
    const { from, duration } = child[child.length - 1];
    return from + duration <= cut || from >= cut ? !child.some((layer) => layer.locked) : canSplit(child, cut - from);
  });
}

export function trimBlockStart(block: readonly StudioLayer[], lo: number, comp: EditSpace): StudioLayer[] {
  const root = block[block.length - 1];
  const duration = root.duration - lo;
  const outWindow = transitionReach(root.transitionOut, root.duration);
  const next = pieceOf(root, lo, root.duration, { from: root.from + lo, duration, transitionIn: null, transitionOut: outWindow > duration ? null : root.transitionOut }, comp, { in: "keep", out: "keep" });
  const children = childBlocks(block).flatMap((child) => {
    const { from, duration: length } = child[child.length - 1];
    if (from >= lo) return withRoot(child, { from: from - lo });
    return from + length <= lo ? [] : withRoot(trimBlockStart(child, lo - from, comp), { from: 0 });
  });
  return [...children, next];
}

export function trimEnd(layer: StudioLayer, kept: number, comp: EditSpace): StudioLayer {
  const inWindow = transitionReach(layer.transitionIn, layer.duration);
  return pieceOf(layer, 0, kept, { duration: kept, transitionIn: inWindow > kept ? null : layer.transitionIn, transitionOut: kept < layer.duration ? null : layer.transitionOut }, comp, { in: "keep", out: "keep" });
}

export function drawnBounds(layers: readonly StudioLayer[], layer: StudioLayer, frame: number): LayerBounds {
  const placed = samplePlaced(layer, frame);
  if (layer.parent === null) return rotatedBounds(placed);
  let local = frame;
  for (const group of ancestorsOf(layers, layer)) local -= group.from;
  return matrixBounds(multiply(parentMatrix(layers, layer, frame), placedMatrix(samplePlaced(layer, local))), placed.width, placed.height);
}

export function movedBy(layers: readonly StudioLayer[], layer: StudioLayer, dx: number, dy: number, frame: number): StudioLayer {
  let [byX, byY] = [dx, dy];
  let local = frame - layer.from;
  if (layer.parent !== null) {
    const back = invert(parentMatrix(layers, layer, frame));
    if (back === null) return layer;
    [byX, byY] = [back[0] * dx + back[2] * dy, back[1] * dx + back[3] * dy];
    local -= originOf(layers, layer);
  }
  const at = clamp(Math.round(local), 0, layer.duration - 1);
  const moved = byX === 0 ? layer : setAnimated(layer, "x", propAt(layer, "x", at) + byX, local);
  return byY === 0 ? moved : setAnimated(moved, "y", propAt(layer, "y", at) + byY, local);
}

type Decomposed = { x: number; y: number; rotation: number; scaleX: number; scaleY: number };

function decomposed(matrix: Affine, placed: PlacedLayer, near: number): Decomposed {
  const sign = placed.scale * placed.scaleX < 0 ? -1 : 1;
  const across = sign * Math.hypot(matrix[0], matrix[1]);
  const down = (matrix[0] * matrix[3] - matrix[1] * matrix[2]) / across;
  const turn = (Math.atan2(matrix[1] * sign, matrix[0] * sign) * 180) / Math.PI;
  const [ax, ay] = [placed.width * placed.anchor.x, placed.height * placed.anchor.y];
  const anchor = applyAffine(matrix, ax, ay);
  return { x: anchor.x - ax, y: anchor.y - ay, rotation: turn + 360 * Math.round((near - turn) / 360), scaleX: across / placed.scale, scaleY: down / placed.scale };
}

export function flattened(matrix: Affine, placed: PlacedLayer): PlacedLayer {
  const { x, y, rotation, scaleX, scaleY } = decomposed(matrix, placed, placed.rotation);
  return { ...placed, left: x, top: y, rotation, scaleX, scaleY };
}

function bakeFrames(duration: number): number[] {
  const stride = Math.max(1, Math.ceil(duration / (MAX_KEYFRAMES - 1)));
  const frames: number[] = [];
  for (let local = 0; local < duration - 1; local += stride) frames.push(local);
  frames.push(duration - 1);
  return frames;
}

function withTrack(layer: StudioLayer, prop: KeyframeProp, frames: readonly number[], values: readonly number[], at: number): StudioLayer {
  const { [prop]: _replaced, ...rest } = layer.keyframes;
  const held = values.map((value) => fittingValue(layer, prop, value));
  if (held.every((value) => Math.abs(value - held[0]) < 1e-9)) return { ...withBaseValue(layer, prop, held[0]), keyframes: rest };
  const nearest = frames.reduce((best, frame, index) => (Math.abs(frame - at) < Math.abs(frames[best] - at) ? index : best), 0);
  return { ...withBaseValue(layer, prop, held[nearest]), keyframes: { ...rest, [prop]: frames.map((frame, index) => ({ frame, value: held[index], easing: "linear" as const })) } };
}

const isKeyed = (layer: StudioLayer, props: readonly KeyframeProp[]): boolean => props.some((prop) => (layer.keyframes[prop]?.length ?? 0) > 0);

export function mappedOnce(layer: StudioLayer, map: Affine, local: number): StudioLayer {
  if (!isVisual(layer.kind)) return layer;
  const [a, b, c, d, e, f] = map;
  const straight = b === 0 && c === 0;
  if (straight && a === 1 && d === 1) return mapAnimated(mapAnimated(layer, "x", (x) => x + e), "y", (y) => y + f);
  const at = clamp(Math.round(local), 0, layer.duration - 1);
  const placed = samplePlaced(layer, layer.from + at);
  const next = decomposed(multiply(map, placedMatrix(placed)), placed, placed.rotation);
  const mirrored = a * d - b * c < 0 ? -1 : 1;
  const turn = next.rotation - mirrored * placed.rotation;
  let out = mapAnimated(layer, "rotation", (rotation) => mirrored * rotation + turn);
  out = mapAnimated(out, "scaleX", (scale) => (scale * next.scaleX) / placed.scaleX);
  out = mapAnimated(out, "scaleY", (scale) => (scale * next.scaleY) / placed.scaleY);
  if (!isKeyed(layer, ["x", "y", "width", "height"])) return { ...out, x: boundedValue(layer, "x", next.x), y: boundedValue(layer, "y", next.y) };
  if (straight && !isKeyed(layer, ["width", "height"])) {
    const [ax, ay] = [layer.width * layer.anchor.x, layer.height * layer.anchor.y];
    out = mapAnimated(out, "x", (x) => a * (x + ax) + e - ax);
    return mapAnimated(out, "y", (y) => d * (y + ay) + f - ay);
  }
  const frames = bakeFrames(layer.duration);
  const places = frames.map((frame) => {
    const ax = propAt(layer, "width", frame) * layer.anchor.x;
    const ay = propAt(layer, "height", frame) * layer.anchor.y;
    const anchor = applyAffine(map, propAt(layer, "x", frame) + ax, propAt(layer, "y", frame) + ay);
    return { x: anchor.x - ax, y: anchor.y - ay };
  });
  out = withTrack(out, "x", frames, places.map((place) => place.x), at);
  return withTrack(out, "y", frames, places.map((place) => place.y), at);
}

function movesOverTime(group: StudioLayer): boolean {
  const moving = [group.transitionIn, group.transitionOut].some((transition) => transition !== null && BAKEABLE[transition.kind] !== undefined);
  return moving || isKeyed(group, ["x", "y", "scale", "rotation", "opacity", "width", "height", "scaleX", "scaleY"]);
}

export function liftedOut(child: StudioLayer, group: StudioLayer, groupLocal: number, comp: StageSize): StudioLayer {
  if (!isVisual(child.kind)) return child;
  if (!movesOverTime(group)) {
    const mapped = mappedOnce(child, placedMatrix(samplePlaced(group, group.from + groupLocal)), groupLocal - child.from);
    return group.opacity === 1 ? mapped : mapAnimated(mapped, "opacity", (opacity) => opacity * group.opacity);
  }
  const frames = bakeFrames(child.duration);
  const shown = { ...group, visible: true };
  const at = clamp(groupLocal - child.from, 0, child.duration - 1);
  let near = child.rotation;
  const states = frames.map((frame) => {
    const time = group.from + child.from + frame;
    const drawn = evalLayerAtFrame(shown, time, comp);
    const placed = samplePlaced(child, child.from + frame);
    const next = decomposed(multiply(placedMatrix(drawn ?? samplePlaced(group, time)), placedMatrix(placed)), placed, near);
    near = next.rotation;
    return { ...next, opacity: propAt(child, "opacity", frame) * (drawn?.opacity ?? 0) };
  });
  return (["x", "y", "rotation", "scaleX", "scaleY", "opacity"] as const).reduce((layer, prop) => withTrack(layer, prop, frames, states.map((state) => state[prop]), at), child);
}
