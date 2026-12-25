import type { CanvasRenderingContext2D, TextStyle, ViewStyle } from "nsh";

import { fontVariantOf } from "./style";

export type TextBy = "char" | "word" | "line";

export type TextFont = {
  fontFamily?: string;
  fontSize?: number;
  fontWeight?: number;
  fontStyle?: "normal" | "italic";
  fontVariant?: TextStyle["fontVariant"];
  letterSpacing?: number;
  lineHeight?: number;
  textAlign?: "left" | "center" | "right" | "justify";
  color?: string;
};

export type TextUnit = {
  text: string;
  line: number;
  x: number;
  y: number;
  width: number;
  height: number;
};

export type TextLayout = {
  by: TextBy;
  width: number;
  height: number;
  ascent: number;
  descent: number;
  units: TextUnit[];
};

export type Font = {
  fontFamily: string | null;
  fontSize: number;
  fontWeight: number;
  fontStyle: "normal" | "italic";
  fontVariant: string;
  letterSpacing: number;
  lineHeight: number;
  align: "left" | "center" | "right" | "justify";
  color: string | undefined;
  fontVariationSettings?: string;
};

export const DEFAULT_FONT_SIZE = 48;

export const ONE_TEXT = "supermotion:text";

export function fail(component: string, message: string): never {
  throw new Error(`${component}: ${message}`);
}

export function finite(component: string, name: string, value: number): number {
  if (!Number.isFinite(value)) fail(component, `${name} must be a finite number, not ${value}`);
  return value;
}

export function atLeast(component: string, name: string, value: number, least: number): number {
  if (!Number.isFinite(value) || value < least) fail(component, `${name} must be a number from ${least}, not ${value}`);
  return value;
}

export function positive(component: string, name: string, value: number): number {
  if (!Number.isFinite(value) || value <= 0) fail(component, `${name} must be a positive number, not ${value}`);
  return value;
}

export function resolveFont(component: string, font: TextFont, defaultVariant = ""): Font {
  const fontWeight = atLeast(component, "fontWeight", font.fontWeight ?? 400, 1);
  if (fontWeight > 1000) fail(component, `fontWeight must be at most 1000, not ${fontWeight}`);
  return {
    fontFamily: font.fontFamily ?? null,
    fontSize: positive(component, "fontSize", font.fontSize ?? DEFAULT_FONT_SIZE),
    fontWeight,
    fontStyle: font.fontStyle ?? "normal",
    fontVariant: fontVariantOf(component, font.fontVariant, defaultVariant),
    letterSpacing: finite(component, "letterSpacing", font.letterSpacing ?? 0),
    lineHeight: atLeast(component, "lineHeight", font.lineHeight ?? 0, 0),
    align: font.textAlign ?? "left",
    color: font.color,
  };
}

export function textStyle(font: Font): TextStyle {
  const style: TextStyle = {
    fontSize: font.fontSize,
    fontWeight: font.fontWeight,
    fontStyle: font.fontStyle,
    letterSpacing: font.letterSpacing,
    textAlign: font.align,
  };
  if (font.fontFamily !== null) style.fontFamily = font.fontFamily;
  if (font.fontVariant !== "") style.fontVariant = font.fontVariant;
  if (font.lineHeight > 0) style.lineHeight = font.lineHeight;
  if (font.color !== undefined) style.color = font.color;
  if (font.fontVariationSettings !== undefined) style.fontVariationSettings = font.fontVariationSettings;
  return style;
}

export function kitArgs(
  font: Font,
  text: string,
  extra: { by?: TextBy; maxWidth?: number; maxLines?: number; balance?: boolean },
): Record<string, unknown> {
  return {
    text,
    fontFamily: font.fontFamily,
    fontSize: font.fontSize,
    fontWeight: font.fontWeight,
    fontStyle: font.fontStyle,
    fontVariant: font.fontVariant,
    letterSpacing: font.letterSpacing,
    lineHeight: font.lineHeight,
    align: font.align,
    by: extra.by ?? "char",
    maxWidth: extra.maxWidth ?? null,
    maxLines: extra.maxLines ?? 0,
    balance: extra.balance === true,
    ...(font.fontVariationSettings === undefined ? {} : { fontVariationSettings: font.fontVariationSettings }),
  };
}

function canvasFamily(family: string): string {
  return family
    .split(",")
    .map((part) => {
      const trimmed = part.trim();
      return trimmed.includes(" ") && !/^["'].*["']$/.test(trimmed) ? JSON.stringify(trimmed) : trimmed;
    })
    .join(", ");
}

export function setCanvasFont(context: CanvasRenderingContext2D, font: Font): void {
  const variants = font.fontVariant.split(" ");
  const italic = font.fontStyle === "italic" ? "italic " : "";
  const caps = variants.includes("small-caps") ? "small-caps " : "";
  context.font = `${italic}${caps}${font.fontWeight} ${font.fontSize}px ${canvasFamily(font.fontFamily ?? "Inter")}`;
  const numeric = variants.filter((name) => name !== "small-caps").join(" ");
  context.fontVariantNumeric = numeric === "" ? "normal" : numeric;
}

export type Placed = { unit: TextUnit; index: number };

export function content(component: string, value: unknown, name = "children"): string {
  if (typeof value !== "string") fail(component, `${name} must be a string, not ${String(value)}`);
  return value;
}

export function textBy(component: string, value: string): TextBy {
  if (value === "char" || value === "word" || value === "line") return value;
  return fail(component, `by must be char, word or line, not "${value}"`);
}

export function placedStyle(unit: TextUnit, font: Font): TextStyle {
  return {
    ...textStyle(font),
    position: "absolute",
    left: unit.x,
    top: unit.y,
    width: unit.width + font.fontSize,
    height: unit.height,
    numberOfLines: 1,
    textAlign: "left",
  };
}

export function containerStyle(value: TextLayout | null): ViewStyle {
  if (value === null) return { position: "relative" };
  return { position: "relative", width: value.width, height: value.height };
}

export function inked(value: TextLayout | null): Placed[] {
  if (value === null) return [];
  return value.units.flatMap((unit, index) => (unit.text.trim() === "" ? [] : [{ unit, index }]));
}
