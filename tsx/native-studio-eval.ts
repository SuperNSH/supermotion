import {
  baseValue,
  BLUR_SIGMA,
  clamp,
  COLOR_PROPS,
  DEFAULT_MEDIA,
  ease,
  hexColor,
  isVisual,
  KEYFRAME_PROPS,
  keyframeRange,
  parseColor,
  withBaseColor,
  withBaseValue,
  type ColorKeyframe,
  type Keyframe,
  type KeyframeProp,
  type StudioEasing,
  type StudioLayer,
  type StudioMedia,
  type StudioPoint,
  type StudioTextMotion,
  type StudioTransition,
  type TransitionKind,
} from "./native-studio-model";
import {
  backOut,
  cueAt,
  cueSpans,
  edgePose,
  motionUnit,
  textUnits,
  wordLit,
  wordScale,
  type Cue,
  type CueSpan,
  type TextMotionUnit,
  type TextUnitPose,
} from "./text-motion";

export type StageSize = { width: number; height: number };
export type PlacedBox = { left: number; top: number; width: number; height: number; rotation: number; scale: number; scaleX: number; scaleY: number; anchor: StudioPoint };
export type PlacedLayer = PlacedBox & {
  local: number;
  opacity: number;
  blur: number;
  wipe: number | null;
  iris: number | null;
};
export type LayerBounds = { left: number; top: number; right: number; bottom: number };
export type Affine = readonly [a: number, b: number, c: number, d: number, e: number, f: number];
export type DrawnLayer = { layer: StudioLayer; placed: PlacedLayer; matrix: Affine; opacity: number; groups: string[] };
export type TextMotionEdge = { unit: TextMotionUnit; poses: TextUnitPose[] };
export type CaptionWordState = CueSpan & { active: boolean; color: string; scale: number };
export type CaptionState = { index: number; cue: Cue; words: CaptionWordState[] };
export type MediaState = { time: number; gain: number };

export const IDENTITY: Affine = [1, 0, 0, 1, 0, 0];

type Timed = { frame: number; easing: StudioEasing };
type Segment<K> = { from: K; to: K; eased: number };

function segmentAt<K extends Timed>(keyframes: readonly K[], frame: number): Segment<K> {
  const first = keyframes[0];
  const last = keyframes[keyframes.length - 1];
  if (frame <= first.frame) return { from: first, to: first, eased: 0 };
  if (frame >= last.frame) return { from: last, to: last, eased: 0 };
  let low = 0;
  let high = keyframes.length - 1;
  while (high - low > 1) {
    const middle = (low + high) >> 1;
    if (keyframes[middle].frame <= frame) low = middle;
    else high = middle;
  }
  const from = keyframes[low];
  const to = keyframes[high];
  return { from, to, eased: ease(from.easing, (frame - from.frame) / (to.frame - from.frame)) };
}

export function sample(keyframes: readonly Keyframe[] | undefined, frame: number, fallback: number): number {
  if (keyframes === undefined || keyframes.length === 0) return fallback;
  const { from, to, eased } = segmentAt(keyframes, frame);
  return from.value + (to.value - from.value) * eased;
}

export function mixColors(from: string, to: string, p: number): string {
  const a = parseColor(from) ?? 0;
  const b = parseColor(to) ?? 0;
  const byte = (color: number, shift: number): number => (color >>> shift) & 0xff;
  const mix = (x: number, y: number): number => x + (y - x) * p;
  const fromAlpha = byte(a, 0) / 255;
  const toAlpha = byte(b, 0) / 255;
  const alpha = clamp(mix(fromAlpha, toAlpha), 0, 1);
  if (alpha === 0) return "#00000000";
  const channel = (shift: number): number => Math.floor(clamp(mix(byte(a, shift) * fromAlpha, byte(b, shift) * toAlpha) / alpha, 0, 255) + 0.5);
  return hexColor(channel(24) * 0x1000000 + channel(16) * 0x10000 + channel(8) * 0x100 + Math.floor(alpha * 255 + 0.5));
}

export function sampleColor(keyframes: readonly ColorKeyframe[], frame: number): string {
  const { from, to, eased } = segmentAt(keyframes, frame);
  return from === to ? from.value : mixColors(from.value, to.value, eased);
}

const HELD_PROPS = KEYFRAME_PROPS.filter((prop) => !["x", "y", "scale", "rotation", "opacity"].includes(prop));
const HELD_SET = new Set<KeyframeProp>(HELD_PROPS);
const STYLE_SET = new Set<KeyframeProp>(HELD_PROPS.filter((prop) => prop !== "scaleX" && prop !== "scaleY"));

export function hasOwnKeys(record: object): boolean {
  for (const _ in record) return true;
  return false;
}

export function propAt(layer: StudioLayer, prop: KeyframeProp, local: number): number {
  const list = layer.keyframes[prop];
  const base = baseValue(layer, prop);
  if (list === undefined || list.length === 0) return base;
  const value = sample(list, local, base);
  if (!HELD_SET.has(prop)) return value;
  const [min, max] = keyframeRange(layer.kind, prop);
  return clamp(value, min, max);
}

export function layerAtFrame(layer: StudioLayer, local: number): StudioLayer {
  let out = layer;
  if (hasOwnKeys(layer.keyframes)) {
    for (const key in layer.keyframes) {
      const prop = key as KeyframeProp;
      if (STYLE_SET.has(prop) && layer.keyframes[prop] !== undefined) out = withBaseValue(out, prop, propAt(layer, prop, local));
    }
  }
  if (hasOwnKeys(layer.colorKeyframes)) {
    for (const prop of COLOR_PROPS) {
      const list = layer.colorKeyframes[prop];
      if (list !== undefined && list.length > 0) out = withBaseColor(out, prop, sampleColor(list, local));
    }
  }
  return out;
}

export type TransitionSpan = { start: number; length: number };

export function transitionSpan(transition: Pick<StudioTransition, "duration" | "delay">, duration: number, out: boolean): TransitionSpan {
  const delay = Math.min(transition.delay, Math.max(0, duration - 1));
  const length = Math.min(transition.duration, duration - delay);
  return { start: out ? duration - delay - length : delay, length };
}

export function transitionProgress(transition: StudioTransition, local: number, duration: number, out: boolean): number | null {
  const { start, length } = transitionSpan(transition, duration, out);
  if (local < start) return out ? null : 0;
  if (local - start >= length) return out && transition.delay > 0 ? 0 : null;
  const q = (local - start) / length;
  return out ? 1 - ease(transition.easing, q) : ease(transition.easing, q);
}

export type SampledValues = StageSize & { x: number; y: number; scale: number; opacity: number; blur: number; wipe: number | null; iris: number | null };

export function sampleValues(layer: StudioLayer, local: number): SampledValues {
  return {
    x: propAt(layer, "x", local),
    y: propAt(layer, "y", local),
    width: propAt(layer, "width", local),
    height: propAt(layer, "height", local),
    scale: propAt(layer, "scale", local),
    opacity: propAt(layer, "opacity", local),
    blur: 0,
    wipe: null,
    iris: null,
  };
}

export function applyTransition(kind: TransitionKind, p: number, values: SampledValues, comp: StageSize): SampledValues {
  switch (kind) {
    case "fade":
      return { ...values, opacity: values.opacity * p };
    case "slideUp":
      return { ...values, y: values.y + (1 - p) * (comp.height - values.y), opacity: values.opacity * Math.min(1, 2 * p) };
    case "slideDown":
      return { ...values, y: values.y - (1 - p) * (values.y + values.height), opacity: values.opacity * Math.min(1, 2 * p) };
    case "slideLeft":
      return { ...values, x: values.x + (1 - p) * (comp.width - values.x), opacity: values.opacity * Math.min(1, 2 * p) };
    case "slideRight":
      return { ...values, x: values.x - (1 - p) * (values.x + values.width), opacity: values.opacity * Math.min(1, 2 * p) };
    case "scalePop":
      return { ...values, scale: values.scale * backOut(p), opacity: values.opacity * Math.min(1, 2.5 * p) };
    case "blur":
      return { ...values, blur: values.blur + (1 - p) * BLUR_SIGMA, opacity: values.opacity * Math.min(1, 1.5 * p) };
    case "wipe":
      return { ...values, wipe: p };
    case "circleIris":
      return { ...values, iris: p * Math.hypot(values.width / 2, values.height / 2) };
  }
}

export function evalLayerAtFrame(layer: StudioLayer, frame: number, comp: StageSize): PlacedLayer | null {
  if (!layer.visible) return null;
  const local = frame - layer.from;
  if (!(local >= 0) || local >= layer.duration) return null;
  let values = sampleValues(layer, local);
  for (const [transition, out] of [[layer.transitionIn, false], [layer.transitionOut, true]] as const) {
    if (transition === null) continue;
    const p = transitionProgress(transition, local, layer.duration, out);
    if (p === null) continue;
    values = applyTransition(transition.kind, p, values, comp);
  }
  if (values.wipe === 0 || values.iris === 0 || values.opacity <= 0) return null;
  return {
    local,
    left: values.x,
    top: values.y,
    width: values.width,
    height: values.height,
    rotation: propAt(layer, "rotation", local),
    scale: values.scale,
    scaleX: propAt(layer, "scaleX", local),
    scaleY: propAt(layer, "scaleY", local),
    anchor: layer.anchor,
    opacity: clamp(values.opacity, 0, 1),
    blur: Math.max(0, values.blur),
    wipe: values.wipe,
    iris: values.iris,
  };
}

export function samplePlaced(layer: StudioLayer, frame: number): PlacedLayer {
  const local = clamp(Math.round(frame - layer.from), 0, layer.duration);
  return {
    local,
    left: propAt(layer, "x", local),
    top: propAt(layer, "y", local),
    width: propAt(layer, "width", local),
    height: propAt(layer, "height", local),
    rotation: propAt(layer, "rotation", local),
    scale: propAt(layer, "scale", local),
    scaleX: propAt(layer, "scaleX", local),
    scaleY: propAt(layer, "scaleY", local),
    anchor: layer.anchor,
    opacity: 1,
    blur: 0,
    wipe: null,
    iris: null,
  };
}

function drawnHalves(placed: PlacedBox): [halfWidth: number, halfHeight: number] {
  return [(placed.width * Math.abs(placed.scale * (placed.scaleX ?? 1))) / 2, (placed.height * Math.abs(placed.scale * (placed.scaleY ?? 1))) / 2];
}

function anchorShift({ width, height, rotation, scale, scaleX, scaleY, anchor }: PlacedBox): StudioPoint {
  const dx = (0.5 - anchor.x) * width;
  const dy = (0.5 - anchor.y) * height;
  if (dx === 0 && dy === 0) return { x: 0, y: 0 };
  const radians = (rotation * Math.PI) / 180;
  const across = dx * scale * scaleX;
  const down = dy * scale * scaleY;
  return { x: across * Math.cos(radians) - down * Math.sin(radians) - dx, y: across * Math.sin(radians) + down * Math.cos(radians) - dy };
}

export function anchoredAt<P extends PlacedBox>(placed: P, anchor: StudioPoint): P {
  const from = anchorShift(placed);
  const moved = { ...placed, anchor };
  const to = anchorShift(moved);
  return { ...moved, left: placed.left + from.x - to.x, top: placed.top + from.y - to.y };
}

function drawnCentre(placed: PlacedBox): StudioPoint {
  const shift = anchorShift(placed);
  return { x: placed.left + placed.width / 2 + shift.x, y: placed.top + placed.height / 2 + shift.y };
}

export function rotatedBounds(placed: PlacedBox): LayerBounds {
  const radians = (placed.rotation * Math.PI) / 180;
  const cos = Math.cos(radians);
  const sin = Math.sin(radians);
  const [halfWidth, halfHeight] = drawnHalves(placed);
  const reachX = Math.abs(halfWidth * cos) + Math.abs(halfHeight * sin);
  const reachY = Math.abs(halfWidth * sin) + Math.abs(halfHeight * cos);
  const { x: centreX, y: centreY } = drawnCentre(placed);
  return { left: centreX - reachX, top: centreY - reachY, right: centreX + reachX, bottom: centreY + reachY };
}

export function layerBounds(placed: PlacedBox): LayerBounds {
  const [halfWidth, halfHeight] = drawnHalves(placed);
  const { x: cx, y: cy } = drawnCentre(placed);
  return { left: cx - halfWidth, top: cy - halfHeight, right: cx + halfWidth, bottom: cy + halfHeight };
}

export function selectionBounds(boxes: readonly LayerBounds[]): LayerBounds | null {
  if (boxes.length === 0) return null;
  return {
    left: Math.min(...boxes.map((box) => box.left)),
    top: Math.min(...boxes.map((box) => box.top)),
    right: Math.max(...boxes.map((box) => box.right)),
    bottom: Math.max(...boxes.map((box) => box.bottom)),
  };
}

export function multiply(a: Affine, b: Affine): Affine {
  return [
    a[0] * b[0] + a[2] * b[1],
    a[1] * b[0] + a[3] * b[1],
    a[0] * b[2] + a[2] * b[3],
    a[1] * b[2] + a[3] * b[3],
    a[0] * b[4] + a[2] * b[5] + a[4],
    a[1] * b[4] + a[3] * b[5] + a[5],
  ];
}

export function invert(m: Affine): Affine | null {
  const det = m[0] * m[3] - m[1] * m[2];
  if (!Number.isFinite(1 / det)) return null;
  return [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det];
}

export function applyAffine(m: Affine, x: number, y: number): { x: number; y: number } {
  return { x: m[0] * x + m[2] * y + m[4], y: m[1] * x + m[3] * y + m[5] };
}

export function placedMatrix(placed: PlacedBox): Affine {
  const radians = (placed.rotation * Math.PI) / 180;
  const cos = Math.cos(radians);
  const sin = Math.sin(radians);
  const sx = placed.scale * placed.scaleX;
  const sy = placed.scale * placed.scaleY;
  const ax = placed.width * placed.anchor.x;
  const ay = placed.height * placed.anchor.y;
  const linear: Affine = [cos * sx, sin * sx, -sin * sy, cos * sy, placed.left + ax, placed.top + ay];
  return multiply(linear, [1, 0, 0, 1, -ax, -ay]);
}

export function matrixBounds(matrix: Affine, width: number, height: number): LayerBounds {
  const corners = [applyAffine(matrix, 0, 0), applyAffine(matrix, width, 0), applyAffine(matrix, 0, height), applyAffine(matrix, width, height)];
  const xs = corners.map((corner) => corner.x);
  const ys = corners.map((corner) => corner.y);
  return { left: Math.min(...xs), top: Math.min(...ys), right: Math.max(...xs), bottom: Math.max(...ys) };
}

const indexes = new WeakMap<readonly StudioLayer[], Map<string, StudioLayer>>();

export function layerById(layers: readonly StudioLayer[], id: string | null): StudioLayer | undefined {
  if (id === null) return undefined;
  let index = indexes.get(layers);
  if (index === undefined) {
    index = new Map(layers.map((layer) => [layer.id, layer]));
    indexes.set(layers, index);
  }
  return index.get(id);
}

export function ancestorsOf(layers: readonly StudioLayer[], layer: StudioLayer): StudioLayer[] {
  const out: StudioLayer[] = [];
  for (let parent = layerById(layers, layer.parent); parent !== undefined; parent = layerById(layers, parent.parent)) out.push(parent);
  return out;
}

export function originOf(layers: readonly StudioLayer[], layer: StudioLayer): number {
  return ancestorsOf(layers, layer).reduce((sum, group) => sum + group.from, 0);
}

export function lockedIn(layers: readonly StudioLayer[], layer: StudioLayer): boolean {
  return layer.locked || (layer.parent !== null && ancestorsOf(layers, layer).some((group) => group.locked));
}

export function blockOf(layers: readonly StudioLayer[], layer: StudioLayer): StudioLayer[] {
  if (layer.kind !== "group") return [layer];
  const end = layers.indexOf(layer);
  const inside = new Set<string | null>([layer.id]);
  let start = end;
  while (start > 0 && inside.has(layers[start - 1].parent)) {
    start -= 1;
    inside.add(layers[start].id);
  }
  return layers.slice(start, end + 1);
}

export function parentMatrix(layers: readonly StudioLayer[], layer: StudioLayer, frame: number): Affine {
  let matrix = IDENTITY;
  const chain = ancestorsOf(layers, layer).reverse();
  let local = frame;
  for (const group of chain) {
    matrix = multiply(matrix, placedMatrix(samplePlaced(group, local)));
    local -= group.from;
  }
  return matrix;
}

export function drawnLayers(layers: readonly StudioLayer[], frame: number, comp: StageSize): DrawnLayer[] {
  const groups = new Map<string, DrawnLayer>();
  const out: DrawnLayer[] = [];
  for (let index = layers.length - 1; index >= 0; index--) {
    const source = layers[index];
    if (!isVisual(source.kind)) continue;
    const parent = source.parent === null ? null : groups.get(source.parent);
    if (parent === undefined) continue;
    const placed = evalLayerAtFrame(source, parent === null ? frame : parent.placed.local, comp);
    if (placed === null) continue;
    const own = placedMatrix(placed);
    const drawn: DrawnLayer = {
      layer: layerAtFrame(source, placed.local),
      placed,
      matrix: parent === null ? own : multiply(parent.matrix, own),
      opacity: parent === null ? placed.opacity : parent.opacity * placed.opacity,
      groups: parent === null ? [] : [...parent.groups, parent.layer.id],
    };
    if (source.kind === "group") groups.set(source.id, drawn);
    out.push(drawn);
  }
  return out.reverse();
}

function edgeAt(motion: StudioTextMotion | null, edge: "in" | "out", layer: StudioLayer, local: number, lines: number | undefined): TextMotionEdge | null {
  if (motion === null || layer.text === null) return null;
  const unit = motionUnit(motion.unit, layer.text.text);
  const count = unit === "line" && lines !== undefined ? lines : textUnits(layer.text.text, unit).length;
  const { duration } = layer;
  const { fontSize } = layer.text;
  return { unit, poses: Array.from({ length: count }, (_, index) => edgePose(motion, edge, index, count, local, duration, fontSize, ease)) };
}

export function textMotionAt(layer: StudioLayer, local: number, lines?: number): { in: TextMotionEdge | null; out: TextMotionEdge | null } {
  const shown = layerAtFrame(layer, local);
  return {
    in: edgeAt(layer.textAnimation?.in ?? null, "in", shown, local, lines),
    out: edgeAt(layer.textAnimation?.out ?? null, "out", shown, local, lines),
  };
}

export function captionAt(layer: StudioLayer, local: number): CaptionState | null {
  if (layer.caption === null || layer.text === null) return null;
  const { cues, style, activeColor } = layer.caption;
  const index = cueAt(cues, local);
  if (index < 0) return null;
  const cue = cues[index];
  const color = propColorAt(layer, local);
  const words = cueSpans(cue).map((word) => {
    const lit = wordLit(word, style, local);
    return { ...word, active: local >= word.from && local < word.to, color: lit ? activeColor : color, scale: wordScale(word, style, local) };
  });
  return { index, cue, words };
}

function propColorAt(layer: StudioLayer, local: number): string {
  const list = layer.colorKeyframes.color;
  return list !== undefined && list.length > 0 ? sampleColor(list, local) : (layer.text?.color ?? "#ffffff");
}

export function isSilent(media: StudioMedia): boolean {
  return media.muted || media.reverse;
}

// why: the kit's <Video reverse> steps half a millisecond back from the end, so a frame starting there is not the one shown.
const REVERSE_INSET_SECONDS = 0.0005;

function wrapped(played: number, span: number): number {
  return Math.max(0, played - span * Math.floor(played / span + 1e-9));
}

export function mediaTimeAt(layer: StudioLayer, local: number, fps: number, seconds?: number): number {
  const { trim, rate, loop, reverse } = layer.media ?? DEFAULT_MEDIA;
  const played = (local * rate) / fps;
  if (reverse) {
    const looped = loop && seconds !== undefined && seconds > trim;
    const end = looped ? seconds : trim + (layer.duration * rate) / fps;
    return Math.max(trim, end - (looped ? wrapped(played, seconds - trim) : played) - REVERSE_INSET_SECONDS);
  }
  if (seconds === undefined || seconds <= trim) return trim + played;
  return loop ? trim + wrapped(played, seconds - trim) : Math.min(trim + played, seconds);
}

export function fadeFactor(frames: number, fade: number): number {
  return frames < fade ? 0.5 - 0.5 * Math.cos((Math.PI * frames) / fade) : 1;
}

export function gainAt(layer: StudioLayer, local: number): number {
  const { media } = layer;
  if (media === null || isSilent(media)) return 0;
  return propAt(layer, "volume", local) * fadeFactor(local, media.fadeIn) * fadeFactor(layer.duration - 1 - local, media.fadeOut);
}

export function mediaAtFrame(layers: readonly StudioLayer[], layer: StudioLayer, frame: number, fps: number, seconds?: number): MediaState | null {
  const chain = [...ancestorsOf(layers, layer).reverse(), layer];
  let local = frame;
  for (const item of chain) {
    local -= item.from;
    if (!item.visible || local < 0 || local >= item.duration) return null;
  }
  return { time: mediaTimeAt(layer, local, fps, seconds), gain: gainAt(layer, local) };
}
