import type { TextStyle, ViewStyle } from "nsh";

import type { TextMotionStep, TextOutline } from "./motion-text";
import type { PathPaint } from "./shapes";
import {
  CSS_BLUR_RADIUS_PER_SIGMA,
  DEFAULT_FILTERS,
  ease,
  gradientCss,
  solidFill,
  transitionProgress,
  type PlacedLayer,
  type StudioBoxStyle,
  type StudioFill,
  type StudioLayer,
  type StudioTextMotion,
  type StudioTextStyle,
} from "./native-studio-state";

const LINE_WIDTH = 4;

function fixed(value: number): string {
  return value.toFixed(2);
}

export function trianglePath(width: number, height: number): string {
  return `M ${width / 2} 0 L ${width} ${height} L 0 ${height} Z`;
}

export function starPath(width: number, height: number, points: number, inner: number): string {
  const cx = width / 2;
  const cy = height / 2;
  const outer = Math.min(cx, cy);
  const parts: string[] = [];
  for (let index = 0; index < points * 2; index++) {
    const radius = (index % 2 === 0 ? 1 : inner) * outer;
    const angle = -Math.PI / 2 + (index * Math.PI) / points;
    parts.push(`${index === 0 ? "M" : "L"} ${fixed(cx + Math.cos(angle) * radius)} ${fixed(cy + Math.sin(angle) * radius)}`);
  }
  return `${parts.join(" ")} Z`;
}

export function clipOf(placed: PlacedLayer): string | undefined {
  if (placed.wipe !== null) return `inset(0 ${fixed((1 - placed.wipe) * 100)}% 0 0)`;
  if (placed.iris !== null) {
    const plain = (value: number): string => String(Number(value.toFixed(2)));
    const [halfW, halfH] = [placed.width / 2, placed.height / 2];
    const r = Math.max(0, placed.iris);
    const m = Math.min(halfW, halfH);
    const full = Math.hypot(halfW, halfH);
    const round = r <= m ? r : Math.max(0, (m * (full - r)) / (full - m));
    const vertical = plain(halfH - Math.min(halfH, r));
    const horizontal = plain(halfW - Math.min(halfW, r));
    return `inset(${vertical}px ${horizontal}px ${vertical}px ${horizontal}px round ${plain(round)}px)`;
  }
  return undefined;
}

const FULL_BOX_CLIP: Record<"wipe" | "circleIris", string> = { wipe: "inset(0 0% 0 0)", circleIris: "inset(0px 0px 0px 0px round 0px)" };

export function edgeClip(layer: StudioLayer, placed: PlacedLayer, edge: "in" | "out"): string | undefined {
  const transition = edge === "in" ? layer.transitionIn : layer.transitionOut;
  if (transition === null || (transition.kind !== "wipe" && transition.kind !== "circleIris")) return undefined;
  const p = transitionProgress(transition, placed.local, layer.duration, edge === "out");
  // why: the export's clamped interpolate keeps the clipPath on every frame of the clip, so the MP4 cuts a stroke's round caps flush with the box outside the window.
  if (p === null) return FULL_BOX_CLIP[transition.kind];
  return clipOf({ ...placed, wipe: transition.kind === "wipe" ? p : null, iris: transition.kind === "circleIris" ? p * Math.hypot(placed.width / 2, placed.height / 2) : null });
}

export function shadowCss(shadow: StudioLayer["shadow"]): string | undefined {
  return shadow === null ? undefined : `${shadow.x}px ${shadow.y}px ${shadow.blur}px ${shadow.color}`;
}

export function radiusOf(layer: StudioLayer): number {
  const radius = layer.box?.radius;
  return radius === null || radius === undefined ? 0 : Math.min(radius, layer.width / 2, layer.height / 2);
}

export function lineStyle(box: StudioBoxStyle): { color: string; width: number } {
  const stroked = box.stroke !== null && box.strokeWidth > 0;
  return { color: box.stroke ?? solidFill(box.fill) ?? "#ffffff", width: stroked ? box.strokeWidth : LINE_WIDTH };
}

export function lineBarStyle(layer: StudioLayer): ViewStyle {
  const line = lineStyle(layer.box as StudioBoxStyle);
  return {
    position: "absolute",
    left: -line.width / 2,
    right: -line.width / 2,
    top: layer.height / 2 - line.width / 2,
    height: line.width,
    borderRadius: line.width / 2,
    backgroundColor: line.color,
    filter: layer.shadow === null ? undefined : `drop-shadow(${shadowCss(layer.shadow)})`,
  };
}

export function paintOf(box: StudioBoxStyle): PathPaint {
  return { fill: solidFill(box.fill) ?? "none", stroke: box.stroke ?? "none", strokeWidth: box.stroke !== null && box.strokeWidth > 0 ? box.strokeWidth : 0 };
}

export function shapeKey(layer: StudioLayer): string {
  const box = layer.box as StudioBoxStyle;
  const color = (value: StudioFill | null): string => (value === null ? "none" : typeof value === "string" ? value.replace("#", "") : gradientCss(value));
  return [layer.id, layer.shape, layer.starPoints, layer.starInner, color(box.fill), color(box.stroke), Math.round(box.strokeWidth * 100), Math.round(layer.width * 100), Math.round(layer.height * 100)].join("-");
}

export function textStyle(text: StudioTextStyle, shadow: string | undefined, align: StudioTextStyle["align"]): TextStyle {
  // why: nsh reads a numeric lineHeight as points (nsh-core's line_height_numbers_are_points), not as a multiple of the font size.
  return {
    color: text.color,
    fontSize: text.fontSize,
    fontFamily: text.fontFamily,
    fontWeight: text.fontWeight,
    fontStyle: text.fontStyle,
    textTransform: text.textTransform,
    textDecorationLine: text.textDecoration === "none" ? undefined : text.textDecoration,
    letterSpacing: text.letterSpacing,
    lineHeight: text.fontSize * text.lineHeight,
    textAlign: align,
    textShadow: shadow,
  };
}

function blurPx(sigma: number): string {
  return String(Number((sigma * CSS_BLUR_RADIUS_PER_SIGMA).toFixed(2)));
}

function filterCss(layer: StudioLayer, blur: number): string | undefined {
  const { brightness, contrast, saturate, hue, grayscale, sepia, invert } = layer.filters ?? DEFAULT_FILTERS;
  const colors = [
    ...(brightness === 1 ? [] : [`brightness(${brightness})`]),
    ...(contrast === 1 ? [] : [`contrast(${contrast})`]),
    ...(saturate === 1 ? [] : [`saturate(${saturate})`]),
    ...(hue === 0 ? [] : [`hue-rotate(${hue}deg)`]),
    ...(grayscale === 0 ? [] : [`grayscale(${grayscale})`]),
    ...(sepia === 0 ? [] : [`sepia(${sepia})`]),
    ...(invert === 0 ? [] : [`invert(${invert})`]),
  ];
  const parts = [
    ...(layer.kind === "group" && layer.shadow !== null ? [`drop-shadow(${shadowCss(layer.shadow)})`] : []),
    ...colors,
    ...(blur > 0 ? [`blur(${blurPx(blur)}px)`] : []),
  ];
  return parts.length === 0 ? undefined : parts.join(" ");
}

export function filterStyle(layer: StudioLayer, blur: number): ViewStyle {
  const filter = filterCss(layer, blur);
  return filter === undefined ? {} : { filter };
}

export function blurStyle(blur: number): ViewStyle {
  return { filter: `blur(${blurPx(blur)}px)` };
}

export function blendStyle(layer: StudioLayer): ViewStyle {
  return layer.blend === "normal" ? {} : { mixBlendMode: layer.blend };
}

export function boxEffects(layer: StudioLayer): ViewStyle {
  return layer.backdropBlur > 0 ? { backdropFilter: `blur(${blurPx(layer.backdropBlur)}px)` } : {};
}

export function imageBoxStyle(layer: StudioLayer): ViewStyle {
  return { width: "100%", height: "100%", overflow: "hidden", borderRadius: radiusOf(layer), ...outlineOf(boxOf(layer)), boxShadow: shadowCss(layer.shadow) };
}

export function imageItemStyle(layer: StudioLayer): ViewStyle {
  const stroke = outlineOf(boxOf(layer)).borderWidth ?? 0;
  return { width: "100%", height: "100%", objectFit: layer.fit, borderRadius: Math.max(radiusOf(layer) - stroke, 0) };
}

function boxOf(layer: StudioLayer): StudioBoxStyle {
  return layer.box as StudioBoxStyle;
}

export function fillStyle(box: StudioBoxStyle): ViewStyle {
  if (box.fill === null) return {};
  return typeof box.fill === "string" ? { backgroundColor: box.fill } : { backgroundImage: gradientCss(box.fill) };
}

export function badgeItemAlign(align: StudioTextStyle["align"]): ViewStyle["alignItems"] {
  return align === "left" ? "flex-start" : align === "right" ? "flex-end" : "center";
}

export function outlineOf(box: StudioBoxStyle): ViewStyle {
  if (box.stroke === null || box.strokeWidth <= 0) return {};
  return { borderWidth: box.strokeWidth, borderColor: box.stroke };
}

export function outlineOfText(layer: StudioLayer): TextOutline | undefined {
  const { stroke, strokeWidth } = layer.text as StudioTextStyle;
  return stroke === null || strokeWidth === 0 ? undefined : { color: stroke, width: strokeWidth };
}

export function stepOf(motion: StudioTextMotion | null | undefined): TextMotionStep | undefined {
  return motion === null || motion === undefined ? undefined : { ...motion, easing: (p) => ease(motion.easing, p) };
}

export const VERTICAL: Record<StudioTextStyle["verticalAlign"], ViewStyle["justifyContent"]> = { top: "flex-start", middle: "center", bottom: "flex-end" };

export function overlayTransform({ rotation, scale, scaleX, scaleY }: PlacedLayer): string | undefined {
  if (scaleX !== 1 || scaleY !== 1) return `rotate(${rotation}deg) scale(${scale * scaleX}, ${scale * scaleY})`;
  return rotation === 0 && scale === 1 ? undefined : `rotate(${rotation}deg) scale(${scale})`;
}

export function arrowPath(width: number, height: number, headLength: number, headAngle: number): string {
  const tipY = height / 2;
  const angle = (headAngle * Math.PI) / 180;
  const wingX = width - headLength * Math.cos(angle);
  const wingY = headLength * Math.sin(angle);
  return `M 0 ${fixed(tipY)} L ${fixed(width)} ${fixed(tipY)} M ${fixed(wingX)} ${fixed(tipY - wingY)} L ${fixed(width)} ${fixed(tipY)} L ${fixed(wingX)} ${fixed(tipY + wingY)}`;
}

export function shapePath(layer: Pick<StudioLayer, "shape" | "width" | "height" | "starPoints" | "starInner">): string {
  return layer.shape === "triangle" ? trianglePath(layer.width, layer.height) : starPath(layer.width, layer.height, layer.starPoints, layer.starInner);
}
