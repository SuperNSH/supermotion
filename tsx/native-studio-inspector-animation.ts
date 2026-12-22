import type { LayerEdit } from "./native-studio-inspector-fields";
import { hasTrack, trackPatch, type AnyKeyframe, type CopiedAnimation, type InspectorSession, type LayerStyle } from "./native-studio-inspector-session";
import { clamp, COLOR_PROPS, CORNER_KEYFRAME_PROPS, CORNER_NAMES, FILTER_KEYFRAME_PROPS, KEYFRAME_PROPS, keyframeRange, layerById, MAX_KEYFRAMES, propAt, trackOf, type KeyframeProp, type StudioBoxStyle, type StudioCorners, type StudioEasing, type StudioLayer, type StudioLayerPatch, type TrackProp } from "./native-studio-state";

export type LoopKind = "pulse" | "float" | "swing" | "blink" | "shake" | "spin";
export type LoopPreset = { value: LoopKind; label: string; prop: KeyframeProp; period: number; amount: number; unit: string; max: number };
export type LoopSettings = { kind: LoopKind; period: number; amount: number; delay: number; easing: StudioEasing };

export const LOOPS: readonly LoopPreset[] = [
  { value: "pulse", label: "Pulse", prop: "scale", period: 30, amount: 8, unit: "%", max: 100 },
  { value: "float", label: "Float", prop: "y", period: 60, amount: 12, unit: "px", max: 1000 },
  { value: "swing", label: "Swing", prop: "rotation", period: 48, amount: 6, unit: "°", max: 180 },
  { value: "blink", label: "Blink", prop: "opacity", period: 24, amount: 100, unit: "%", max: 100 },
  { value: "shake", label: "Shake", prop: "x", period: 6, amount: 6, unit: "px", max: 1000 },
  { value: "spin", label: "Spin", prop: "rotation", period: 60, amount: 360, unit: "°", max: 3600 },
];

export function loopOf(kind: LoopKind): LoopPreset {
  return LOOPS.find((loop) => loop.value === kind) ?? LOOPS[0];
}

function peaksOf(kind: LoopKind, base: number, amount: number): readonly [rest: number, away: number] {
  switch (kind) {
    case "pulse":
      return [base, base * (1 + amount / 100)];
    case "blink":
      return [base, base * (1 - amount / 100)];
    case "float":
      return [base, base - amount];
    default:
      return [base - amount, base + amount];
  }
}

export function loopTrack(layer: StudioLayer, { kind, period, amount, delay, easing }: LoopSettings, base: number): AnyKeyframe[] {
  const { prop } = loopOf(kind);
  const last = layer.duration - 1;
  const start = Math.min(delay, last);
  const [min, max] = keyframeRange(layer.kind, prop);
  const at = (frame: number, value: number, by: StudioEasing): AnyKeyframe => ({ frame, value: clamp(value, min, max), easing: by });
  if (kind === "spin") return start === last ? [] : [at(start, base, "linear"), at(last, base + (amount * (last - start)) / period, "linear")];
  const [rest, away] = peaksOf(kind, base, amount);
  const half = Math.max(1, period / 2);
  const track: AnyKeyframe[] = [];
  for (let beat = 0; track.length < MAX_KEYFRAMES; beat += 1) {
    const frame = start + Math.round(beat * half);
    if (frame > last) break;
    track.push(at(frame, beat % 2 === 0 ? rest : away, easing));
  }
  return track;
}

export function loopEdit(layer: StudioLayer, settings: LoopSettings, local: number): LayerEdit {
  const { prop } = loopOf(settings.kind);
  return { patch: trackPatch(layer, prop, loopTrack(layer, settings, propAt(layer, prop, local))) };
}

export function animationOf(layer: StudioLayer): CopiedAnimation {
  const { keyframes, colorKeyframes, transitionIn, transitionOut, textAnimation } = layer;
  return { keyframes, colorKeyframes, transitionIn, transitionOut, textAnimation };
}

export function isAnimated(layer: StudioLayer): boolean {
  return layer.transitionIn !== null || layer.transitionOut !== null || layer.textAnimation !== null || [...KEYFRAME_PROPS, ...COLOR_PROPS].some((prop) => hasTrack(layer, prop));
}

export function pastedAnimation(animation: CopiedAnimation, layer: StudioLayer, local: number): StudioLayerPatch {
  const keyframes = { ...animation.keyframes };
  for (const prop of ["x", "y"] as const) {
    const track = keyframes[prop];
    const end = track?.[track.length - 1];
    if (track === undefined || end === undefined) continue;
    const by = propAt(layer, prop, local) - end.value;
    keyframes[prop] = track.map((key) => ({ ...key, value: key.value + by }));
  }
  return {
    keyframes,
    colorKeyframes: animation.colorKeyframes,
    transitionIn: animation.transitionIn,
    transitionOut: animation.transitionOut,
    ...(layer.kind === "text" ? { textAnimation: animation.textAnimation } : {}),
  };
}

export function clearedAnimation(layer: StudioLayer): StudioLayerPatch {
  return { keyframes: {}, colorKeyframes: {}, transitionIn: null, transitionOut: null, ...(layer.kind === "text" ? { textAnimation: null } : {}) };
}

export function staggered(layers: readonly StudioLayer[], order: readonly StudioLayer[], step: number, space: number): Map<string, number> {
  const chosen = new Set(order.map((layer) => layer.id));
  const roots = order.filter((layer) => layer.parent === null || !chosen.has(layer.parent));
  const first = Math.min(...roots.map((layer) => layer.from));
  return new Map(
    roots.map((layer, index) => {
      const room = layerById(layers, layer.parent)?.duration ?? space;
      return [layer.id, clamp(first + index * Math.round(step), 0, Math.max(0, room - layer.duration))];
    }),
  );
}

const LOOK_TRACKS: readonly TrackProp[] = ["radius", ...CORNER_KEYFRAME_PROPS, "strokeWidth", "fontSize", "letterSpacing", ...FILTER_KEYFRAME_PROPS, ...COLOR_PROPS];

function everyCorner({ corners, radius }: StudioBoxStyle): StudioCorners | null {
  return corners === null ? null : Object.fromEntries(CORNER_NAMES.map((name) => [name, corners[name] ?? radius ?? 0]));
}

export function styleOf(layer: StudioLayer): LayerStyle {
  const { opacity, blend, blur, backdropBlur, box, shadows, filters, filterOrder, padding } = layer;
  const { text: _words, maxWidth: _width, ...look } = layer.text ?? { text: "", maxWidth: null };
  return {
    opacity,
    blend,
    blur,
    backdropBlur,
    shadows,
    filters,
    filterOrder,
    ...(box === null ? {} : { box: { fill: box.fill, stroke: box.stroke, strokeWidth: box.strokeWidth, ...(box.radius === null ? {} : { radius: box.radius, corners: everyCorner(box) }) } }),
    ...(padding === null ? {} : { padding }),
    ...(layer.text === null ? {} : { text: look }),
    ...(layer.caption === null ? {} : { caption: { style: layer.caption.style, activeColor: layer.caption.activeColor } }),
  };
}

export function styledPatch(style: LayerStyle, layer: StudioLayer): StudioLayerPatch {
  const { opacity, blur, ...look } = style;
  const kept = LOOK_TRACKS.reduce<StudioLayerPatch>((patch, prop) => (trackOf(layer, prop).length === 0 ? patch : { ...patch, ...trackPatch({ ...layer, ...patch } as StudioLayer, prop, []) }), {});
  return { ...look, ...kept, ...(hasTrack(layer, "opacity") ? {} : { opacity }), ...(hasTrack(layer, "blur") ? {} : { blur }) };
}

export function applyStyle(session: InspectorSession, style: LayerStyle, label: string): void {
  session.once(label, () => session.patch((layer) => styledPatch(style, layer)));
}
