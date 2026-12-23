import {
  ALIGNMENTS,
  CORNER_NAMES,
  BASE_EASINGS,
  BASE_KEYFRAME_PROPS,
  BASE_KINDS,
  BLEND_MODES,
  CENTRE,
  COLOR_PROPS,
  DECORATIONS,
  DEFAULT_ACTIVE_COLOR,
  DEFAULT_FILTERS,
  DEFAULT_FRAMING,
  DEFAULT_MASK,
  DEFAULT_MEDIA,
  DEFAULT_MOTION,
  DEFAULT_TRANSITION,
  defaultLayer,
  defaultVerticalAlign,
  EMPTY_DOCUMENT,
  FILTER_NAMES,
  FITS,
  FONT_STYLES,
  hexColor,
  isBaseEasing,
  isColorProp,
  isEasing,
  isGradient,
  isIdText,
  isKeyframeProp,
  isKind,
  isPrintableText,
  isProjectAudioPath,
  isProjectImagePath,
  isProjectVideoPath,
  isRecord,
  isVisual,
  KEYFRAME_PROPS,
  keyframeFits,
  keyframeRange,
  LABEL_COLORS,
  MASK_SHAPES,
  MAX_ANCHOR,
  MAX_AXIS_SCALE,
  MAX_BLUR,
  MAX_COORDINATE,
  MAX_CUES,
  MAX_CUTOFF,
  MAX_DOCUMENT_BYTES,
  MAX_FEATHER,
  MAX_FILTER,
  MAX_FONT_FAMILY_LENGTH,
  MAX_FONT_SIZE,
  MAX_FRAMES,
  MAX_FRAMING_ZOOM,
  MAX_GROUP_DEPTH,
  MAX_GUIDES,
  MAX_HEAD_ANGLE,
  MAX_HEAD_LENGTH,
  MAX_HUE,
  MAX_IMAGE_SRC,
  MAX_KEYFRAMES,
  MAX_LAYERS,
  MAX_LETTER_SPACING,
  MAX_MARKER_LABEL,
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
  orderedFilters,
  parseColor,
  plainNumber,
  rounds,
  sameData,
  SHAPES,
  takesBox,
  takesColorKeyframes,
  takesFraming,
  takesKeyframes,
  takesMedia,
  takesText,
  TEXT_TRANSFORMS,
  TONE_MAPPINGS,
  TRANSITION_KINDS,
  VERTICAL_ALIGNS,
  type ColorKeyframe,
  type FilterName,
  type Keyframe,
  type KeyframeProp,
  type StudioBoxStyle,
  type StudioCaption,
  type StudioColorKeyframes,
  type StudioComp,
  type StudioCorners,
  type StudioDocument,
  type StudioDocuments,
  type StudioEasing,
  type StudioFill,
  type StudioFilters,
  type StudioFraming,
  type StudioGradient,
  type StudioGradientStop,
  type StudioGuides,
  type StudioKeyframes,
  type StudioKind,
  type StudioLayer,
  type StudioMarker,
  type StudioMask,
  type StudioMedia,
  type StudioPoint,
  type StudioShadow,
  type StudioTextAnimation,
  type StudioTextMotion,
  type StudioTextStyle,
  type StudioTransition,
} from "./native-studio-model";
import { CUE_STYLES, TEXT_MOTION_KINDS, TEXT_MOTION_UNITS, type Cue, type CueWord } from "./text-motion";

export const SIDECAR_FORMAT = 1;
export const RICH_SIDECAR_FORMAT = 2;

export type SerializedLayer = Record<string, unknown>;
export type SerializedDocument = { layers: SerializedLayer[]; markers?: Record<string, unknown>[]; guides?: StudioGuides; props?: Record<string, unknown> };
export type StudioSidecar = { format: number; compositions: Record<string, SerializedDocument> };

type ReadOptions = { fps: number; format: number };

const NEW_FIELDS: Record<string, (kind: StudioKind) => boolean> = {
  parent: () => true,
  label: () => true,
  scaleX: isVisual,
  scaleY: isVisual,
  anchor: isVisual,
  corners: takesBox,
  shadows: isVisual,
  framing: takesFraming,
  filters: isVisual,
  filterOrder: isVisual,
  mask: isVisual,
  colorKeyframes: (kind) => takesText(kind) || takesBox(kind),
  textStroke: takesText,
  textStrokeWidth: takesText,
  verticalAlign: (kind) => kind === "text" || kind === "caption",
  textAnimation: (kind) => kind === "text",
  trim: takesMedia,
  rate: takesMedia,
  loop: takesMedia,
  volume: takesMedia,
  muted: takesMedia,
  fadeIn: takesMedia,
  fadeOut: takesMedia,
  pan: takesMedia,
  lowpass: takesMedia,
  highpass: takesMedia,
  reverse: (kind) => kind === "video",
  toneMapping: (kind) => kind === "video",
  cues: (kind) => kind === "caption",
  captionStyle: (kind) => kind === "caption",
  activeColor: (kind) => kind === "caption",
};

function storedColor(color: string): string {
  const parsed = parseColor(color);
  return parsed === null ? color : hexColor(parsed);
}

function storedFill(fill: StudioFill): unknown {
  if (fill === null) return null;
  if (typeof fill === "string") return storedColor(fill);
  return { angle: plainNumber(fill.angle), stops: fill.stops.map((stop) => ({ at: plainNumber(stop.at), color: storedColor(stop.color) })) };
}

function serializeTracks<K extends string, V extends { frame: number; value: number | string; easing: StudioEasing }>(tracks: Partial<Record<K, V[]>>, props: readonly K[]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const prop of props) {
    const list = tracks[prop];
    if (list === undefined || list.length === 0) continue;
    out[prop] = list.map((keyframe) => ({ frame: keyframe.frame, value: typeof keyframe.value === "number" ? plainNumber(keyframe.value) : storedColor(keyframe.value), easing: keyframe.easing }));
  }
  return out;
}

function without<T extends object>(value: T, defaults: T): Partial<T> {
  return Object.fromEntries(Object.entries(value).flatMap(([key, item]) => (sameData(item, defaults[key as keyof T]) ? [] : [[key, typeof item === "number" ? plainNumber(item) : item]]))) as Partial<T>;
}

function serializeMask(mask: StudioMask): Record<string, unknown> {
  const { shape, x, y, width, height, ...rest } = mask;
  const { shape: _shape, x: _x, y: _y, width: _width, height: _height, ...defaults } = DEFAULT_MASK;
  return { shape, x: plainNumber(x), y: plainNumber(y), width: plainNumber(width), height: plainNumber(height), ...without(rest, defaults) };
}

function serializeAnimation(animation: StudioTextAnimation): Record<string, unknown> | null {
  const out: Record<string, unknown> = {};
  if (animation.in !== null) out.in = animation.in;
  if (animation.out !== null) out.out = animation.out;
  return Object.keys(out).length === 0 ? null : out;
}

function serializeShadow(shadow: StudioShadow): Record<string, unknown> {
  const { color, x, y, blur, inset } = shadow;
  return { color: storedColor(color), x: plainNumber(x), y: plainNumber(y), blur: plainNumber(blur), ...(inset ? { inset } : {}) };
}

function singleShadow(layer: StudioLayer): StudioShadow | null {
  const [shadow] = layer.shadows;
  return layer.shadows.length === 1 && !shadow.inset ? shadow : null;
}

function serializeTransition(transition: StudioTransition | null): Record<string, unknown> | null {
  if (transition === null) return null;
  const { kind, duration, easing, delay } = transition;
  return { kind, duration, easing, ...(delay === 0 ? {} : { delay }) };
}

function serializeNewFields(layer: StudioLayer): SerializedLayer {
  const out: SerializedLayer = {};
  if (layer.parent !== null) out.parent = layer.parent;
  if (layer.label !== null) out.label = layer.label;
  if (layer.scaleX !== 1) out.scaleX = plainNumber(layer.scaleX);
  if (layer.scaleY !== 1) out.scaleY = plainNumber(layer.scaleY);
  const anchor = without(layer.anchor, CENTRE);
  if (Object.keys(anchor).length > 0) out.anchor = anchor;
  if (layer.shadows.length > 0 && singleShadow(layer) === null) out.shadows = layer.shadows.map(serializeShadow);
  const corners = layer.box?.corners ?? null;
  if (corners !== null) out.corners = without(corners, {});
  const framing = without(layer.framing, DEFAULT_FRAMING);
  if (Object.keys(framing).length > 0) out.framing = framing;
  const filters = layer.filters === null ? {} : without(layer.filters, DEFAULT_FILTERS);
  if (Object.keys(filters).length > 0) out.filters = filters;
  if (!sameData(layer.filterOrder, FILTER_NAMES)) out.filterOrder = layer.filterOrder;
  if (layer.mask !== null) out.mask = serializeMask(layer.mask);
  if (layer.text !== null) {
    if (layer.text.stroke !== null) out.textStroke = storedColor(layer.text.stroke);
    if (layer.text.strokeWidth > 0) out.textStrokeWidth = plainNumber(layer.text.strokeWidth);
    if (layer.text.verticalAlign !== defaultVerticalAlign(layer.kind)) out.verticalAlign = layer.text.verticalAlign;
  }
  const animation = layer.textAnimation === null ? null : serializeAnimation(layer.textAnimation);
  if (animation !== null) out.textAnimation = animation;
  const colors = serializeTracks(layer.colorKeyframes, COLOR_PROPS);
  if (Object.keys(colors).length > 0) out.colorKeyframes = colors;
  if (layer.media !== null) Object.assign(out, without(layer.media, DEFAULT_MEDIA));
  if (layer.caption !== null) {
    out.cues = layer.caption.cues;
    if (layer.caption.style !== "plain") out.captionStyle = layer.caption.style;
    if (layer.caption.activeColor !== DEFAULT_ACTIVE_COLOR) out.activeColor = storedColor(layer.caption.activeColor);
  }
  return out;
}

function serializeAudio(layer: StudioLayer): SerializedLayer {
  const { id, kind, name, visible, locked, from, duration } = layer;
  return { id, kind, name, visible, locked, from, duration, keyframes: serializeTracks(layer.keyframes, KEYFRAME_PROPS), src: layer.src, ...serializeNewFields(layer) };
}

export function serializeLayer(layer: StudioLayer): SerializedLayer {
  if (layer.kind === "audio") return serializeAudio(layer);
  const single = singleShadow(layer);
  const out: Record<string, unknown> = {
    id: layer.id,
    kind: layer.kind,
    name: layer.name,
    visible: layer.visible,
    locked: layer.locked,
    from: layer.from,
    duration: layer.duration,
    x: plainNumber(layer.x),
    y: plainNumber(layer.y),
    width: plainNumber(layer.width),
    height: plainNumber(layer.height),
    rotation: plainNumber(layer.rotation),
    opacity: plainNumber(layer.opacity),
    scale: plainNumber(layer.scale),
    shadow: single === null ? null : serializeShadow(single),
    keyframes: serializeTracks(layer.keyframes, KEYFRAME_PROPS),
    transitionIn: serializeTransition(layer.transitionIn),
    transitionOut: serializeTransition(layer.transitionOut),
  };
  if (layer.blend !== "normal") out.blend = layer.blend;
  if (layer.blur > 0) out.blur = plainNumber(layer.blur);
  if (layer.backdropBlur > 0) out.backdropBlur = plainNumber(layer.backdropBlur);
  if (layer.text !== null) {
    if (layer.kind !== "caption") out.text = layer.text.text;
    out.fontFamily = layer.text.fontFamily;
    out.fontSize = plainNumber(layer.text.fontSize);
    out.fontWeight = layer.text.fontWeight;
    out.letterSpacing = plainNumber(layer.text.letterSpacing);
    out.lineHeight = plainNumber(layer.text.lineHeight);
    out.align = layer.text.align;
    out.color = storedColor(layer.text.color);
    if (layer.text.fontStyle !== "normal") out.fontStyle = layer.text.fontStyle;
    if (layer.text.textTransform !== "none") out.textTransform = layer.text.textTransform;
    if (layer.text.textDecoration !== "none") out.textDecoration = layer.text.textDecoration;
    if (layer.text.maxWidth !== null) out.maxWidth = plainNumber(layer.text.maxWidth);
  }
  if (layer.box !== null) {
    if (layer.kind !== "video") out.fill = storedFill(layer.box.fill);
    out.stroke = layer.box.stroke === null ? null : storedColor(layer.box.stroke);
    out.strokeWidth = plainNumber(layer.box.strokeWidth);
    const radius = layer.box.radius ?? (rounds(layer) ? 0 : null);
    if (radius !== null) out.radius = plainNumber(radius);
  }
  if (layer.shape !== null) {
    out.shape = layer.shape;
    if (layer.shape === "star") {
      out.starPoints = layer.starPoints;
      out.starInner = plainNumber(layer.starInner);
    } else if (layer.shape === "arrow") {
      out.headLength = plainNumber(layer.headLength);
      out.headAngle = plainNumber(layer.headAngle);
    }
  }
  if (layer.padding !== null) out.padding = plainNumber(layer.padding);
  if (layer.src !== null) {
    out.src = layer.src;
    out.fit = layer.fit;
  }
  return { ...out, ...serializeNewFields(layer) };
}

function easesPlainly(tracks: StudioKeyframes): boolean {
  return Object.values(tracks).every((list) => list.every((keyframe) => isBaseEasing(keyframe.easing)));
}

function isPlainLayer(layer: StudioLayer): boolean {
  return (
    BASE_KINDS.includes(layer.kind) &&
    KEYFRAME_PROPS.every((prop) => isBaseProp(prop) || (layer.keyframes[prop]?.length ?? 0) === 0) &&
    easesPlainly(layer.keyframes) &&
    [layer.transitionIn, layer.transitionOut].every((transition) => transition === null || (isBaseEasing(transition.easing) && transition.delay === 0)) &&
    Object.keys(serializeNewFields(layer)).length === 0
  );
}

function hasGuides(guides: StudioGuides | undefined): guides is StudioGuides {
  return guides !== undefined && guides.x.length + guides.y.length > 0;
}

function isPlainDocument(document: StudioDocument): boolean {
  return !hasGuides(document.guides) && document.props === undefined && document.markers.every((marker) => marker.color === undefined) && document.layers.every(isPlainLayer);
}

export function serializeDocument(document: StudioDocument): SerializedDocument {
  const out: SerializedDocument = { layers: document.layers.map(serializeLayer) };
  if (document.markers.length > 0) out.markers = document.markers.map((marker) => ({ frame: marker.frame, label: marker.label, ...(marker.color === undefined ? {} : { color: marker.color }) }));
  if (hasGuides(document.guides)) out.guides = { x: document.guides.x.map(plainNumber), y: document.guides.y.map(plainNumber) };
  if (document.props !== undefined) out.props = document.props;
  return out;
}

export function unlistedDocuments(comps: readonly StudioComp[], documents: StudioDocuments): string[] {
  const listed = new Set(comps.map((comp) => comp.id));
  return Object.keys(documents).filter((id) => !listed.has(id) && !sameData(documents[id], EMPTY_DOCUMENT));
}

export function serializeStudioSidecar(state: { comps: readonly StudioComp[]; documents: StudioDocuments }, compIds?: readonly string[]): StudioSidecar {
  const ids = [...new Set(compIds ?? [...state.comps.map((comp) => comp.id), ...unlistedDocuments(state.comps, state.documents)])].sort();
  const compositions: Record<string, SerializedDocument> = {};
  for (const id of ids) compositions[id] = serializeDocument(state.documents[id] ?? EMPTY_DOCUMENT);
  const plain = ids.every((id) => isPlainDocument(state.documents[id] ?? EMPTY_DOCUMENT));
  return { format: plain ? SIDECAR_FORMAT : RICH_SIDECAR_FORMAT, compositions };
}

export function sidecarText(sidecar: StudioSidecar): string {
  return `${JSON.stringify(sidecar, null, 2)}\n`;
}

function utf8Length(text: string): number {
  let bytes = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
  }
  return bytes;
}

// why: the document is posted and read as UTF-8 while NSH's JS has no TextEncoder, so bytes are summed per code point, iterated like the codec's other length limits.
function documentTooLarge(subject: string, document: unknown): string | null {
  const bytes = utf8Length(JSON.stringify(document));
  return bytes > MAX_DOCUMENT_BYTES ? `${subject} is ${bytes} bytes; the limit is ${MAX_DOCUMENT_BYTES}` : null;
}

// why: nsh stops a JS call that runs 2000 ms, and parsing or UTF-8-counting several 2 MiB compositions in one call runs past that on a loaded machine, so each long step gets its own macrotask.
const breathe = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));
const CHUNK_LAYERS = 64;
const CHUNK_MS = 250;

// why: the browser Studio's 2 MiB is the body limit of POST /api/edits, whose body is one composition's document (50-edits.js editPayload), so it is counted per composition and never on the file.
export async function sidecarTooLarge(sidecar: StudioSidecar): Promise<string | null> {
  for (const [id, document] of Object.entries(sidecar.compositions)) {
    await breathe();
    const tooLarge = documentTooLarge(`composition ${id}`, document);
    if (tooLarge !== null) return tooLarge;
  }
  return null;
}

class SidecarError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SidecarError";
  }
}

export function fail(message: string): never {
  throw new SidecarError(message);
}

function quoted(text: string): string {
  return JSON.stringify(text);
}

function objectAt(value: unknown, at: string): Record<string, unknown> {
  if (!isRecord(value)) fail(`${at} must be a JSON object`);
  return value;
}

function noUnknown(fields: Record<string, unknown>, allowed: readonly string[], at: string): void {
  for (const key of Object.keys(fields)) {
    if (!allowed.includes(key)) fail(`${at}.${key} is not a studio document field`);
  }
}

function numberAt(value: unknown, at: string): number {
  if (typeof value !== "number") fail(`${at} must be a number`);
  if (!Number.isFinite(value) || !Number.isFinite(Math.fround(value))) fail(`${at} must be a finite number`);
  return value;
}

function rangedAt(value: unknown, at: string, min: number, max: number): number {
  const number = numberAt(value, at);
  if (number < min || number > max) fail(`${at} must be between ${min} and ${max}, got ${plainNumber(number)}`);
  return number;
}

function positiveAt(value: unknown, at: string): number {
  const number = numberAt(value, at);
  if (number <= 0) fail(`${at} must be above 0, got ${plainNumber(number)}`);
  return number;
}

function unsignedAt(value: unknown, at: string): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 0xffffffff) fail(`${at} must be a whole number`);
  return value;
}

function booleanAt(value: unknown, at: string): boolean {
  if (typeof value !== "boolean") fail(`${at} must be true or false`);
  return value;
}

function textAt(value: unknown, at: string, min: number, max: number): string {
  if (typeof value !== "string") fail(`${at} must be a string`);
  const length = [...value].length;
  if (length < min || length > max) fail(`${at} must be ${min} to ${max} characters, got ${length}`);
  return value;
}

function colorAt(value: unknown, at: string): number {
  if (typeof value !== "string") fail(`${at} must be a color`);
  const parsed = parseColor(value);
  if (parsed === null) fail(`${at} must be #RRGGBB or #RRGGBBAA, got ${quoted(value)}`);
  return parsed;
}

function optionalColorAt(value: unknown, at: string): string | null {
  return value === null ? null : hexColor(colorAt(value, at));
}

const BASE_EASING_NAMES = "linear, easeIn, easeOut, easeInOut or spring";
const ALL_EASING_NAMES = "linear, easeIn, easeOut, easeInOut, spring, hold, bounceOut, elasticOut or cubic-bezier(x1, y1, x2, y2)";
const LABEL_NAMES = "red, orange, yellow, green, teal, blue, violet or pink";
const TRANSITION_NAMES = "fade, slideUp, slideDown, slideLeft, slideRight, scalePop, blur, wipe or circleIris";
const SHAPE_NAMES = "rect, ellipse, triangle, star, line or arrow";

function enumAt<T extends string>(value: unknown, at: string, options: readonly T[], names: string): T {
  if (typeof value !== "string") fail(`${at} must be one of ${names}`);
  if (!(options as readonly string[]).includes(value)) fail(`${at} must be one of ${names}, got ${quoted(value)}`);
  return value as T;
}

function framesAt(value: unknown, at: string): number {
  const frames = unsignedAt(value, at);
  if (frames > MAX_FRAMES) fail(`${at} must be at most ${MAX_FRAMES}, got ${frames}`);
  return frames;
}

function printableAt(value: unknown, at: string, min: number, max: number): string {
  const text = textAt(value, at, min, max);
  if (!isPrintableText(text)) fail(`${at} must hold printable characters only`);
  return text;
}

function easingAt(value: unknown, at: string, format: number, fallback: StudioEasing): StudioEasing {
  if (value === undefined || value === null) return fallback;
  if (format === 1) return enumAt(value, at, BASE_EASINGS, BASE_EASING_NAMES);
  if (typeof value !== "string") fail(`${at} must be one of ${ALL_EASING_NAMES}`);
  if (!isEasing(value)) fail(`${at} must be one of ${ALL_EASING_NAMES}, got ${quoted(value)}`);
  return value;
}

function isBaseProp(prop: KeyframeProp): boolean {
  return (BASE_KEYFRAME_PROPS as readonly KeyframeProp[]).includes(prop);
}

function kindName(kind: StudioKind): string {
  return `${kind === "image" || kind === "audio" ? "an" : "a"} ${kind} layer`;
}

const SOURCES: Partial<Record<StudioKind, { names: string; accepts: (path: string) => boolean }>> = {
  image: { names: "png, jpg, jpeg, webp, gif or bmp", accepts: isProjectImagePath },
  video: { names: "mp4, mov, m4v, webm or mkv", accepts: isProjectVideoPath },
  audio: { names: "wav, mp3, m4a, aac, flac, ogg or opus", accepts: isProjectAudioPath },
};

function sourceAt(value: unknown, at: string, kind: StudioKind): string {
  const path = printableAt(value, at, 1, MAX_IMAGE_SRC);
  const source = SOURCES[kind];
  if (source !== undefined && !source.accepts(path)) fail(`${at} must be a project-relative POSIX path to a ${source.names} file, got ${quoted(path)}`);
  return path;
}

function parseGradientAt(value: unknown, at: string): StudioGradient {
  const fields = objectAt(value, at);
  noUnknown(fields, ["angle", "stops"], at);
  if (fields.angle === undefined) fail(`${at}.angle is required`);
  const angle = rangedAt(fields.angle, `${at}.angle`, 0, 360);
  const stops = fields.stops;
  if (!Array.isArray(stops)) fail(`${at}.stops must be an array of 2 to 8 stops`);
  if (stops.length < 2 || stops.length > 8) fail(`${at}.stops must hold 2 to 8 stops, got ${stops.length}`);
  const parsed: StudioGradientStop[] = [];
  stops.forEach((stop, index) => {
    const here = `${at}.stops[${index}]`;
    const item = objectAt(stop, here);
    noUnknown(item, ["at", "color"], here);
    if (item.at === undefined) fail(`${here}.at is required`);
    if (item.color === undefined) fail(`${here}.color is required`);
    parsed.push({ at: rangedAt(item.at, `${here}.at`, 0, 1), color: hexColor(colorAt(item.color, `${here}.color`)) });
  });
  if (parsed[0].at !== 0 || parsed[parsed.length - 1].at !== 1) fail(`${at}.stops must start at 0 and end at 1`);
  if (parsed.some((stop, index) => index > 0 && parsed[index - 1].at >= stop.at)) fail(`${at}.stops must increase from 0 to 1`);
  return { angle, stops: parsed };
}

export function gradientFrom(value: unknown): StudioGradient | null {
  if (!isGradient(value)) return null;
  try {
    return parseGradientAt(value, "fill");
  } catch (error) {
    if (error instanceof SidecarError) return null;
    throw error;
  }
}

function parseShadow(value: unknown, at: string, listed: boolean): StudioShadow {
  const fields = objectAt(value, at);
  noUnknown(fields, listed ? ["color", "x", "y", "blur", "inset"] : ["color", "x", "y", "blur"], at);
  const coordinate = (name: string): number => {
    const item = fields[name];
    return item === undefined || item === null ? 0 : rangedAt(item, `${at}.${name}`, -MAX_COORDINATE, MAX_COORDINATE);
  };
  const color = fields.color;
  if (color === undefined) fail(`${at}.color is required`);
  const shadow: StudioShadow = { color: hexColor(colorAt(color, `${at}.color`)), x: coordinate("x"), y: coordinate("y"), blur: coordinate("blur"), inset: fields.inset === undefined ? false : booleanAt(fields.inset, `${at}.inset`) };
  if (shadow.blur < 0 || shadow.blur > MAX_SHADOW_BLUR) fail(`${at}.blur must be between 0 and ${MAX_SHADOW_BLUR}, got ${plainNumber(shadow.blur)}`);
  return shadow;
}

function parseShadows(value: unknown, at: string): StudioShadow[] {
  if (!Array.isArray(value)) fail(`${at} must be an array of shadows`);
  if (value.length < 1 || value.length > MAX_SHADOWS) fail(`${at} must hold 1 to ${MAX_SHADOWS} shadows, got ${value.length}`);
  return value.map((entry, index) => parseShadow(entry, `${at}[${index}]`, true));
}

function parseAnchor(value: unknown, at: string): StudioPoint {
  const fields = objectAt(value, at);
  noUnknown(fields, ["x", "y"], at);
  const axis = (key: "x" | "y"): number => (fields[key] === undefined ? CENTRE[key] : rangedAt(fields[key], `${at}.${key}`, -MAX_ANCHOR, MAX_ANCHOR));
  return { x: axis("x"), y: axis("y") };
}

function parseFraming(value: unknown, at: string): StudioFraming {
  const fields = objectAt(value, at);
  noUnknown(fields, ["x", "y", "zoom"], at);
  const amount = (key: keyof StudioFraming, min: number, max: number): number => (fields[key] === undefined ? DEFAULT_FRAMING[key] : rangedAt(fields[key], `${at}.${key}`, min, max));
  return { x: amount("x", 0, 1), y: amount("y", 0, 1), zoom: amount("zoom", MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM) };
}

function parseCorners(value: unknown, at: string): StudioCorners | null {
  const fields = objectAt(value, at);
  noUnknown(fields, CORNER_NAMES, at);
  return namedCorners(Object.fromEntries(Object.entries(fields).map(([key, item]) => [key, rangedAt(item, `${at}.${key}`, 0, MAX_RADIUS)])));
}

function parseFilterOrder(value: unknown, at: string): readonly FilterName[] {
  if (!Array.isArray(value)) fail(`${at} must be an array of filter names`);
  const names: FilterName[] = [];
  value.forEach((entry, index) => {
    const name = enumAt(entry, `${at}[${index}]`, FILTER_NAMES, "brightness, contrast, saturate, hue, grayscale, sepia or invert");
    if (names.includes(name)) fail(`${at}[${index}] names ${name} a second time`);
    names.push(name);
  });
  return orderedFilters(names);
}

function axisScaleAt(value: unknown, at: string): number {
  const scale = rangedAt(value, at, -MAX_AXIS_SCALE, MAX_AXIS_SCALE);
  if (scale === 0) fail(`${at} must not be 0`);
  return scale;
}

function parseFilters(value: unknown, at: string): StudioFilters {
  const fields = objectAt(value, at);
  noUnknown(fields, Object.keys(DEFAULT_FILTERS), at);
  const amount = (key: keyof StudioFilters, min: number, max: number): number => (fields[key] === undefined ? DEFAULT_FILTERS[key] : rangedAt(fields[key], `${at}.${key}`, min, max));
  return {
    brightness: amount("brightness", 0, MAX_FILTER),
    contrast: amount("contrast", 0, MAX_FILTER),
    saturate: amount("saturate", 0, MAX_FILTER),
    hue: amount("hue", -MAX_HUE, MAX_HUE),
    grayscale: amount("grayscale", 0, 1),
    sepia: amount("sepia", 0, 1),
    invert: amount("invert", 0, 1),
  };
}

function parseMask(value: unknown, at: string): StudioMask {
  const fields = objectAt(value, at);
  noUnknown(fields, Object.keys(DEFAULT_MASK), at);
  const fraction = (key: "x" | "y" | "width" | "height"): number => (fields[key] === undefined ? DEFAULT_MASK[key] : rangedAt(fields[key], `${at}.${key}`, -MAX_MASK_FRACTION, MAX_MASK_FRACTION));
  const size = (key: "width" | "height"): number => positiveAt(fraction(key), `${at}.${key}`);
  if (fields.shape === undefined) fail(`${at}.shape is required`);
  return {
    shape: enumAt(fields.shape, `${at}.shape`, MASK_SHAPES, "rect or ellipse"),
    x: fraction("x"),
    y: fraction("y"),
    width: size("width"),
    height: size("height"),
    radius: fields.radius === undefined ? 0 : rangedAt(fields.radius, `${at}.radius`, 0, MAX_RADIUS),
    feather: fields.feather === undefined ? 0 : rangedAt(fields.feather, `${at}.feather`, 0, MAX_FEATHER),
    invert: fields.invert === undefined ? false : booleanAt(fields.invert, `${at}.invert`),
  };
}

function parseMotion(value: unknown, at: string): StudioTextMotion {
  const fields = objectAt(value, at);
  noUnknown(fields, ["kind", "unit", "duration", "stagger", "easing"], at);
  if (fields.kind === undefined) fail(`${at}.kind is required`);
  const frames = (key: "duration" | "stagger", min: number, max: number): number => {
    if (fields[key] === undefined) return DEFAULT_MOTION[key];
    const count = unsignedAt(fields[key], `${at}.${key}`);
    if (count < min || count > max) fail(`${at}.${key} must be ${min} to ${max} frames, got ${count}`);
    return count;
  };
  return {
    kind: enumAt(fields.kind, `${at}.kind`, TEXT_MOTION_KINDS, "typewriter, fade, rise, drop, pop or blur"),
    unit: fields.unit === undefined ? DEFAULT_MOTION.unit : enumAt(fields.unit, `${at}.unit`, TEXT_MOTION_UNITS, "character, word or line"),
    duration: frames("duration", 1, MAX_MOTION_DURATION),
    stagger: frames("stagger", 0, MAX_MOTION_STAGGER),
    easing: easingAt(fields.easing, `${at}.easing`, 2, "easeOut"),
  };
}

function parseTextAnimation(value: unknown, at: string): StudioTextAnimation | null {
  const fields = objectAt(value, at);
  noUnknown(fields, ["in", "out"], at);
  const edge = (key: "in" | "out"): StudioTextMotion | null => (fields[key] === undefined ? null : parseMotion(fields[key], `${at}.${key}`));
  const animation = { in: edge("in"), out: edge("out") };
  return animation.in === null && animation.out === null ? null : animation;
}

function parseMediaField(key: keyof StudioMedia, value: unknown, at: string): StudioMedia[keyof StudioMedia] {
  switch (key) {
    case "lowpass":
    case "highpass":
      return rangedAt(value, at, MIN_CUTOFF, MAX_CUTOFF);
    case "toneMapping":
      return enumAt(value, at, TONE_MAPPINGS, "auto or none");
    case "trim":
      return rangedAt(value, at, 0, MAX_TRIM);
    case "rate":
      return rangedAt(value, at, MIN_RATE, MAX_RATE);
    case "volume":
      return rangedAt(value, at, 0, MAX_VOLUME);
    case "pan":
      return rangedAt(value, at, -1, 1);
    case "fadeIn":
    case "fadeOut":
      return framesAt(value, at);
    case "loop":
    case "muted":
    case "reverse":
      return booleanAt(value, at);
  }
}

function spanAt(fields: Record<string, unknown>, at: string, least: 0 | 1): { from: number; to: number } {
  if (fields.from === undefined) fail(`${at}.from is required`);
  if (fields.to === undefined) fail(`${at}.to is required`);
  const from = framesAt(fields.from, `${at}.from`);
  const to = framesAt(fields.to, `${at}.to`);
  if (to < from + least) fail(`${at}.to must be at least ${from + least}, got ${to}`);
  return { from, to };
}

function parseWords(value: unknown, at: string, cue: Cue): CueWord[] {
  if (!Array.isArray(value)) fail(`${at} must be an array of words`);
  let reached = 0;
  return value.map((entry, index) => {
    const here = `${at}[${index}]`;
    const fields = objectAt(entry, here);
    noUnknown(fields, ["from", "to", "text"], here);
    const { from, to } = spanAt(fields, here, 0);
    if (from < cue.from || to > cue.to) fail(`${here} is outside its cue`);
    const previous = index === 0 ? undefined : (value[index - 1] as CueWord);
    if (previous !== undefined && from < previous.to) fail(`${here} starts before the word before it ends`);
    const text = textAt(fields.text, `${here}.text`, 1, MAX_TEXT_LENGTH);
    const found = cue.text.indexOf(text, reached);
    if (found < 0) fail(`${here}.text ${quoted(text)} is not in the cue's text after the word before it`);
    reached = found + text.length;
    return { from, to, text };
  });
}

function parseCues(value: unknown, at: string): Cue[] {
  if (!Array.isArray(value)) fail(`${at} must be an array of cues`);
  if (value.length > MAX_CUES) fail(`${at} holds more than ${MAX_CUES} cues`);
  const cues: Cue[] = [];
  value.forEach((entry, index) => {
    const here = `${at}[${index}]`;
    const fields = objectAt(entry, here);
    noUnknown(fields, ["from", "to", "text", "words"], here);
    const { from, to } = spanAt(fields, here, 1);
    if (index > 0 && from < cues[index - 1].to) fail(`${here} starts before the cue before it ends`);
    const cue: Cue = { from, to, text: textAt(fields.text, `${here}.text`, 0, MAX_TEXT_LENGTH) };
    if (fields.words !== undefined) cue.words = parseWords(fields.words, `${here}.words`, cue);
    cues.push(cue);
  });
  return cues;
}

export function parseCueList(value: unknown): Cue[] | null {
  try {
    return parseCues(value, "cues");
  } catch (error) {
    if (error instanceof SidecarError) return null;
    throw error;
  }
}

function parseTrack<V>(raw: unknown, field: string, format: number, valueAt: (value: unknown, at: string) => V): { frame: number; value: V; easing: StudioEasing }[] {
  if (!Array.isArray(raw)) fail(`${field} must be an array of keyframes`);
  if (raw.length < 1 || raw.length > MAX_KEYFRAMES) fail(`${field} must hold 1 to ${MAX_KEYFRAMES} keyframes, got ${raw.length}`);
  const list = raw.map((entry, index) => {
    const here = `${field}[${index}]`;
    const item = objectAt(entry, here);
    noUnknown(item, ["frame", "value", "easing"], here);
    if (item.frame === undefined) fail(`${here}.frame is required`);
    if (item.value === undefined) fail(`${here}.value is required`);
    return { frame: framesAt(item.frame, `${here}.frame`), value: valueAt(item.value, `${here}.value`), easing: easingAt(item.easing, `${here}.easing`, format, "linear") };
  });
  list.sort((a, b) => a.frame - b.frame);
  if (list.some((keyframe, index) => index > 0 && list[index - 1].frame === keyframe.frame)) fail(`${field} holds two keyframes at one frame`);
  return list;
}

function checkRange(list: readonly Keyframe[], field: string, kind: StudioKind, prop: KeyframeProp): void {
  if (list.every((keyframe) => keyframeFits(kind, prop, keyframe.value))) return;
  if (prop === "width" || prop === "height") fail(`${field} values must be above 0`);
  const [min, max] = keyframeRange(kind, prop);
  fail(`${field} values must be between ${min} and ${max}${prop === "scaleX" || prop === "scaleY" ? ", and not 0" : ""}`);
}

function parseKeyframes(value: unknown, at: string, kind: StudioKind, format: number): StudioKeyframes {
  const fields = objectAt(value, at);
  const out: StudioKeyframes = {};
  for (const key of Object.keys(fields)) {
    const field = `${at}.${key}`;
    if (!isKeyframeProp(key) || (format === 1 && !isBaseProp(key))) fail(`${field} is not a keyframed property`);
    if (!isBaseProp(key) && !takesKeyframes({ kind, shape: "rect" }, key)) fail(`${field} is not keyframed on ${kindName(kind)}`);
    const list = parseTrack(fields[key], field, format, numberAt);
    if (key === "opacity" && list.some((keyframe) => keyframe.value < 0 || keyframe.value > 1)) fail(`${field} values must be between 0 and 1`);
    if (key === "scale" && list.some((keyframe) => keyframe.value < MIN_SCALE || keyframe.value > MAX_SCALE)) fail(`${field} values must be between ${MIN_SCALE} and ${MAX_SCALE}`);
    if (!isBaseProp(key)) checkRange(list, field, kind, key);
    if (takesKeyframes({ kind, shape: "rect" }, key)) out[key] = list;
  }
  return out;
}

function parseColorKeyframes(value: unknown, at: string, kind: StudioKind): StudioColorKeyframes {
  const fields = objectAt(value, at);
  const out: StudioColorKeyframes = {};
  for (const key of Object.keys(fields)) {
    const field = `${at}.${key}`;
    if (!isColorProp(key)) fail(`${field} is not a keyframed color`);
    if (!takesColorKeyframes(kind, key)) fail(`${field} is not keyframed on ${kindName(kind)}`);
    const list: ColorKeyframe[] = parseTrack(fields[key], field, 2, (item, here) => hexColor(colorAt(item, here)));
    out[key] = list;
  }
  return out;
}

function parseTransition(value: unknown, at: string, format: number): StudioTransition | null {
  if (value === null) return null;
  const fields = objectAt(value, at);
  noUnknown(fields, format === 1 ? ["kind", "duration", "easing"] : ["kind", "duration", "easing", "delay"], at);
  const kind = fields.kind;
  if (kind === undefined) fail(`${at}.kind is required`);
  let duration = DEFAULT_TRANSITION;
  if (fields.duration !== undefined && fields.duration !== null) {
    duration = unsignedAt(fields.duration, `${at}.duration`);
    if (duration < 1 || duration > MAX_TRANSITION) fail(`${at}.duration must be 1 to ${MAX_TRANSITION} frames, got ${duration}`);
  }
  const delay = fields.delay === undefined ? 0 : unsignedAt(fields.delay, `${at}.delay`);
  if (delay > MAX_TRANSITION) fail(`${at}.delay must be 0 to ${MAX_TRANSITION} frames, got ${delay}`);
  const easing = easingAt(fields.easing, `${at}.easing`, format, "easeOut");
  return { kind: enumAt(kind, `${at}.kind`, TRANSITION_KINDS, TRANSITION_NAMES), duration, easing, delay };
}

function parseLayer(value: unknown, at: string, { fps, format }: ReadOptions): StudioLayer {
  const fields = objectAt(value, at);
  const kindValue = fields.kind;
  const kinds = format === 1 ? "text, shape, badge or image" : "text, shape, badge, image, video, audio, group or caption";
  if (typeof kindValue !== "string") fail(`${at}.kind must be ${kinds}`);
  if (!isKind(kindValue) || (format === 1 && !BASE_KINDS.includes(kindValue))) fail(`${at}.kind must be ${kinds}, got ${quoted(kindValue)}`);
  const kind = kindValue;
  const layer = defaultLayer(kind, "rect", fps);
  const styled = takesText(kind);
  const boxed = kind === "shape" || kind === "badge";
  const hasBox = takesBox(kind);
  const text = layer.text as StudioTextStyle | null;
  const box = layer.box as StudioBoxStyle | null;
  let keyframes: StudioKeyframes | null = null;
  let transitionIn: StudioTransition | null = null;
  let transitionOut: StudioTransition | null = null;
  let radius: number | undefined;
  let fill: StudioFill | undefined;
  let id = "";
  let corners: StudioCorners | null = null;
  const media: Record<string, StudioMedia[keyof StudioMedia]> = {};
  const caption: Partial<StudioCaption> = {};
  for (const key of Object.keys(fields)) {
    const value = fields[key];
    const field = `${at}.${key}`;
    if (Object.hasOwn(NEW_FIELDS, key)) {
      if (format === 1) fail(`${field} is not a layer field`);
      if (!NEW_FIELDS[key](kind)) fail(`${field} is not a field of ${kindName(kind)}`);
    }
    switch (key) {
      case "kind":
        break;
      case "id":
        id = textAt(value, field, 1, 64);
        if (!isIdText(id)) fail(`${field} may use letters, digits, _ and - only, got ${quoted(id)}`);
        break;
      case "name":
        layer.name = textAt(value, field, 1, 80);
        break;
      case "visible":
        layer.visible = booleanAt(value, field);
        break;
      case "locked":
        layer.locked = booleanAt(value, field);
        break;
      case "from":
        layer.from = framesAt(value, field);
        break;
      case "duration":
        layer.duration = framesAt(value, field);
        if (layer.duration < 1) fail(`${field} must be at least 1`);
        break;
      case "x":
        layer.x = rangedAt(value, field, -MAX_COORDINATE, MAX_COORDINATE);
        break;
      case "y":
        layer.y = rangedAt(value, field, -MAX_COORDINATE, MAX_COORDINATE);
        break;
      case "width":
        layer.width = positiveAt(value, field);
        break;
      case "height":
        layer.height = positiveAt(value, field);
        break;
      case "rotation":
        layer.rotation = rangedAt(value, field, -MAX_ROTATION, MAX_ROTATION);
        break;
      case "opacity":
        layer.opacity = rangedAt(value, field, 0, 1);
        break;
      case "scale":
        layer.scale = rangedAt(value, field, MIN_SCALE, MAX_SCALE);
        break;
      case "blend":
        layer.blend = enumAt(value, field, BLEND_MODES, "a CSS mix-blend-mode name");
        break;
      case "blur":
        layer.blur = rangedAt(value, field, 0, MAX_BLUR);
        break;
      case "backdropBlur":
        if (boxed) layer.backdropBlur = rangedAt(value, field, 0, MAX_BLUR);
        break;
      case "src":
        if (kind === "image" || takesMedia(kind)) layer.src = sourceAt(value, field, kind);
        break;
      case "fit":
        if (kind === "image" || kind === "video") layer.fit = enumAt(value, field, FITS, "fill, cover, contain, none or scale-down");
        break;
      case "starPoints": {
        if (kind !== "shape") break;
        const points = unsignedAt(value, field);
        if (points < MIN_STAR_POINTS || points > MAX_STAR_POINTS) fail(`${field} must be ${MIN_STAR_POINTS} to ${MAX_STAR_POINTS}, got ${points}`);
        layer.starPoints = points;
        break;
      }
      case "starInner":
        if (kind === "shape") layer.starInner = rangedAt(value, field, MIN_STAR_INNER, MAX_STAR_INNER);
        break;
      case "headLength":
        if (kind === "shape") layer.headLength = rangedAt(value, field, MIN_HEAD_LENGTH, MAX_HEAD_LENGTH);
        break;
      case "headAngle":
        if (kind === "shape") layer.headAngle = rangedAt(value, field, MIN_HEAD_ANGLE, MAX_HEAD_ANGLE);
        break;
      case "text":
        if (kind === "text" || kind === "badge") (text as StudioTextStyle).text = textAt(value, field, 0, MAX_TEXT_LENGTH);
        break;
      case "fontFamily":
        if (styled) (text as StudioTextStyle).fontFamily = printableAt(value, field, 1, MAX_FONT_FAMILY_LENGTH);
        break;
      case "fontStyle":
        if (styled) (text as StudioTextStyle).fontStyle = enumAt(value, field, FONT_STYLES, "normal or italic");
        break;
      case "textTransform":
        if (styled) (text as StudioTextStyle).textTransform = enumAt(value, field, TEXT_TRANSFORMS, "none, uppercase, lowercase or capitalize");
        break;
      case "textDecoration":
        if (styled) (text as StudioTextStyle).textDecoration = enumAt(value, field, DECORATIONS, "none, underline or line-through");
        break;
      case "maxWidth":
        if (styled) (text as StudioTextStyle).maxWidth = rangedAt(value, field, 1, MAX_TEXT_WIDTH);
        break;
      case "fontSize":
        if (styled) (text as StudioTextStyle).fontSize = rangedAt(value, field, 1, MAX_FONT_SIZE);
        break;
      case "fontWeight": {
        if (!styled) break;
        const weight = unsignedAt(value, field);
        if (weight < 100 || weight > 900 || weight % 100 !== 0) fail(`${field} must be 100 to 900 in steps of 100, got ${weight}`);
        (text as StudioTextStyle).fontWeight = weight;
        break;
      }
      case "letterSpacing":
        if (styled) (text as StudioTextStyle).letterSpacing = rangedAt(value, field, MIN_LETTER_SPACING, MAX_LETTER_SPACING);
        break;
      case "lineHeight":
        if (styled) (text as StudioTextStyle).lineHeight = rangedAt(value, field, 0.5, 3);
        break;
      case "align":
        if (styled) (text as StudioTextStyle).align = enumAt(value, field, ALIGNMENTS, "left, center or right");
        break;
      case "color":
        if (styled) (text as StudioTextStyle).color = hexColor(colorAt(value, field));
        break;
      case "fill":
        if (boxed) fill = value === null ? null : typeof value === "string" ? hexColor(colorAt(value, field)) : parseGradientAt(value, field);
        break;
      case "stroke":
        if (hasBox) (box as StudioBoxStyle).stroke = optionalColorAt(value, field);
        break;
      case "strokeWidth":
        if (hasBox) (box as StudioBoxStyle).strokeWidth = rangedAt(value, field, 0, MAX_STROKE_WIDTH);
        break;
      case "radius":
        if (hasBox) radius = value === null ? 0 : rangedAt(value, field, 0, MAX_RADIUS);
        break;
      case "shape":
        if (kind === "shape") layer.shape = enumAt(value, field, SHAPES, SHAPE_NAMES);
        break;
      case "padding":
        if (kind === "badge") layer.padding = value === null ? 0 : rangedAt(value, field, 0, MAX_PADDING);
        break;
      case "shadow":
        if (value !== null) layer.shadows = [parseShadow(value, field, false)];
        break;
      case "keyframes":
        keyframes = parseKeyframes(value, field, kind, format);
        break;
      case "transitionIn":
        transitionIn = parseTransition(value, field, format);
        break;
      case "transitionOut":
        transitionOut = parseTransition(value, field, format);
        break;
      case "shadows":
        layer.shadows = parseShadows(value, field);
        if ((fields.shadow ?? null) !== null) fail(`${at}.shadow and ${field} cannot both be set`);
        break;
      case "anchor":
        layer.anchor = parseAnchor(value, field);
        break;
      case "framing":
        layer.framing = parseFraming(value, field);
        break;
      case "corners":
        corners = parseCorners(value, field);
        break;
      case "filterOrder":
        layer.filterOrder = parseFilterOrder(value, field);
        break;
      case "parent":
        layer.parent = textAt(value, field, 1, 64);
        break;
      case "label":
        layer.label = enumAt(value, field, LABEL_COLORS, LABEL_NAMES);
        break;
      case "scaleX":
      case "scaleY":
        layer[key] = axisScaleAt(value, field);
        break;
      case "filters":
        layer.filters = parseFilters(value, field);
        break;
      case "mask":
        layer.mask = parseMask(value, field);
        break;
      case "textStroke":
        (text as StudioTextStyle).stroke = hexColor(colorAt(value, field));
        break;
      case "textStrokeWidth":
        (text as StudioTextStyle).strokeWidth = rangedAt(value, field, 0, MAX_TEXT_STROKE);
        break;
      case "verticalAlign":
        (text as StudioTextStyle).verticalAlign = enumAt(value, field, VERTICAL_ALIGNS, "top, middle or bottom");
        break;
      case "textAnimation":
        layer.textAnimation = parseTextAnimation(value, field);
        break;
      case "colorKeyframes":
        layer.colorKeyframes = parseColorKeyframes(value, field, kind);
        break;
      case "trim":
      case "rate":
      case "loop":
      case "volume":
      case "muted":
      case "fadeIn":
      case "fadeOut":
      case "pan":
      case "lowpass":
      case "highpass":
      case "reverse":
      case "toneMapping":
        media[key] = parseMediaField(key, value, field);
        break;
      case "cues":
        caption.cues = parseCues(value, field);
        break;
      case "captionStyle":
        caption.style = enumAt(value, field, CUE_STYLES, "plain, karaoke, word or pop");
        break;
      case "activeColor":
        caption.activeColor = hexColor(colorAt(value, field));
        break;
      default:
        fail(`${field} is not a layer field`);
    }
  }
  if (id.length === 0) fail(`${at}.id is required`);
  if ((kind === "image" || takesMedia(kind)) && layer.src === null) fail(`${at}.src is required on ${kindName(kind)}`);
  if (layer.media !== null) layer.media = { ...layer.media, ...media };
  if (layer.caption !== null) layer.caption = { ...layer.caption, ...caption };
  layer.id = id;
  layer.keyframes = keyframes ?? {};
  layer.transitionIn = transitionIn;
  layer.transitionOut = transitionOut;
  for (const prop of KEYFRAME_PROPS) {
    const list = layer.keyframes[prop];
    const index = list?.findIndex((keyframe) => keyframe.frame >= layer.duration) ?? -1;
    if (index >= 0) fail(`${at}.keyframes.${prop}[${index}].frame is beyond the layer's duration`);
  }
  for (const prop of COLOR_PROPS) {
    const index = layer.colorKeyframes[prop]?.findIndex((keyframe) => keyframe.frame >= layer.duration) ?? -1;
    if (index >= 0) fail(`${at}.colorKeyframes.${prop}[${index}].frame is beyond the layer's duration`);
  }
  const rounded = rounds(layer);
  const misplaced = KEYFRAME_PROPS.find((prop) => layer.keyframes[prop] !== undefined && !takesKeyframes(layer, prop));
  if (misplaced !== undefined) fail(`${at}.keyframes.${misplaced} is for rect, badge, image and video layers`);
  if (fill !== undefined && isGradient(fill) && !rounded) fail(`${at}.fill gradients are for rect and badge`);
  if (box !== null) {
    if (fill !== undefined) box.fill = fill;
    box.radius = rounded ? (radius ?? box.radius) : null;
    if (corners !== null && !rounded) fail(`${at}.corners is for rect, badge, image and video layers`);
    box.corners = corners;
  }
  const inset = rounded ? -1 : layer.shadows.findIndex((shadow) => shadow.inset);
  if (inset >= 0) fail(`${at}.shadows[${inset}].inset is for rect, badge, image and video layers`);
  if (!rounded) layer.backdropBlur = 0;
  return layer;
}

function checkTree(layers: readonly StudioLayer[]): void {
  const open: string[] = [];
  for (let index = layers.length - 1; index >= 0; index--) {
    const { id, kind, parent } = layers[index];
    while (open.length > 0 && open[open.length - 1] !== parent) open.pop();
    if (parent !== null && open.length === 0) {
      const at = `layers[${index}].parent ${quoted(parent)}`;
      const target = layers.findIndex((layer) => layer.id === parent);
      if (target < 0 || layers[target].kind !== "group") fail(`${at} is not a group`);
      fail(`${at} must come directly after its layers`);
    }
    if (open.length > MAX_GROUP_DEPTH) fail(`layers[${index}] is more than ${MAX_GROUP_DEPTH} groups deep`);
    if (kind === "group") open.push(id);
  }
}

function parseMarker(value: unknown, at: string, format: number): StudioMarker {
  const fields = objectAt(value, at);
  noUnknown(fields, format === 1 ? ["frame", "label"] : ["frame", "label", "color"], at);
  if (fields.frame === undefined) fail(`${at}.frame is required`);
  const { label } = fields;
  let text = "";
  if (label !== undefined && label !== null) {
    text = textAt(label, `${at}.label`, 0, MAX_MARKER_LABEL);
    if (!isPrintableText(text)) fail(`${at}.label must hold no control characters`);
  }
  const marker: StudioMarker = { frame: framesAt(fields.frame, `${at}.frame`), label: text };
  if (fields.color !== undefined) marker.color = enumAt(fields.color, `${at}.color`, LABEL_COLORS, LABEL_NAMES);
  return marker;
}

function parseMarkers(value: unknown, at: string, format: number): StudioMarker[] {
  if (!Array.isArray(value)) fail(`${at} must be an array of markers`);
  if (value.length > MAX_LAYERS) fail(`${at} holds more than ${MAX_LAYERS} markers`);
  const markers = value.map((entry, index) => parseMarker(entry, `${at}[${index}]`, format));
  markers.sort((a, b) => a.frame - b.frame);
  const pair = markers.findIndex((marker, index) => index > 0 && markers[index - 1].frame === marker.frame);
  if (pair >= 0) fail(`${at}[${pair}] is on the frame of ${at}[${pair - 1}]`);
  return markers;
}

function parseGuides(value: unknown, at: string): StudioGuides {
  const fields = objectAt(value, at);
  noUnknown(fields, ["x", "y"], at);
  const axis = (key: "x" | "y"): number[] => {
    const list = fields[key];
    if (list === undefined) return [];
    if (!Array.isArray(list)) fail(`${at}.${key} must be an array of numbers`);
    if (list.length > MAX_GUIDES) fail(`${at}.${key} holds more than ${MAX_GUIDES} guides`);
    return list.map((item, index) => rangedAt(item, `${at}.${key}[${index}]`, -MAX_COORDINATE, MAX_COORDINATE));
  };
  return { x: axis("x"), y: axis("y") };
}

// why: the yields are the checkpoints parseStudioSidecarText hops at; the synchronous codec drains them without hopping, so both paths parse and fail the same.
function* documentSteps(value: unknown, options: ReadOptions): Generator<void, StudioDocument, void> {
  const fields = objectAt(value, "document");
  const { format } = options;
  noUnknown(fields, format === 1 ? ["layers", "markers"] : ["layers", "markers", "guides", "props"], "document");
  const raw = fields.layers;
  const layers = raw === undefined || raw === null ? [] : raw;
  if (!Array.isArray(layers)) fail("document.layers must be an array");
  if (layers.length > MAX_LAYERS) fail(`document.layers holds more than ${MAX_LAYERS} layers`);
  const ids = new Set<string>();
  const parsed: StudioLayer[] = [];
  for (let index = 0; index < layers.length; index += 1) {
    const layer = parseLayer(layers[index], `layers[${index}]`, options);
    if (ids.has(layer.id)) fail(`layers[${index}].id ${quoted(layer.id)} is used by an earlier layer`);
    ids.add(layer.id);
    parsed.push(layer);
    yield;
  }
  checkTree(parsed);
  const rawMarkers = fields.markers;
  const markers = rawMarkers === undefined || rawMarkers === null ? [] : parseMarkers(rawMarkers, "document.markers", format);
  const document: StudioDocument = { layers: parsed, markers };
  if (fields.guides !== undefined) document.guides = parseGuides(fields.guides, "document.guides");
  if (fields.props !== undefined) document.props = objectAt(fields.props, "document.props");
  return document;
}

function formatAt(value: unknown): number {
  if (value !== SIDECAR_FORMAT && value !== RICH_SIDECAR_FORMAT) fail(`the sidecar's format must be ${SIDECAR_FORMAT} or ${RICH_SIDECAR_FORMAT}`);
  return value;
}

function* sidecarSteps(json: unknown, fpsOf: (id: string) => number): Generator<"composition" | void, { format: number; documents: StudioDocuments }, void> {
  const value = typeof json === "string" ? parseJson(json, "the sidecar is not JSON") : json;
  const fields = objectAt(value, "sidecar");
  const format = formatAt(fields.format);
  const compositions = fields.compositions;
  if (!isRecord(compositions)) fail("the sidecar names no compositions");
  const documents: StudioDocuments = {};
  for (const id of Object.keys(compositions)) {
    yield "composition";
    try {
      const tooLarge = documentTooLarge("the document", compositions[id]);
      if (tooLarge !== null) fail(tooLarge);
      documents[id] = yield* documentSteps(compositions[id], { fps: fpsOf(id), format });
    } catch (error) {
      if (error instanceof SidecarError) fail(`${id}: ${error.message}`);
      throw error;
    }
  }
  return { format, documents };
}

function drained<T>(steps: Generator<unknown, T, void>): T {
  let next = steps.next();
  while (!next.done) next = steps.next();
  return next.value;
}

export function parseStudioSidecar(json: unknown, fpsOf: (id: string) => number): StudioDocuments {
  return drained(sidecarSteps(json, fpsOf)).documents;
}

export async function parseStudioSidecarText(json: unknown, fpsOf: (id: string) => number): Promise<{ format: number; documents: StudioDocuments }> {
  const steps = sidecarSteps(json, fpsOf);
  let next = steps.next();
  let layers = 0;
  let resumedAt = Date.now();
  while (!next.done) {
    if (next.value === "composition" || layers >= CHUNK_LAYERS || Date.now() - resumedAt >= CHUNK_MS) {
      await breathe();
      layers = 0;
      resumedAt = Date.now();
    } else {
      layers += 1;
    }
    next = steps.next();
  }
  return next.value;
}

function parseJson(text: string, message: string): unknown {
  try {
    return JSON.parse(text);
  } catch (error) {
    fail(`${message}: ${error instanceof Error ? error.message : String(error)}`);
  }
}
