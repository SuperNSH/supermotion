import type { CanvasRenderingContext2D } from "nsh";
import { graphemes } from "./graphemes";
import { kitCall } from "./kit";

export type DOMMatrixLike = {
  a: number;
  b: number;
  c: number;
  d: number;
  e: number;
  f: number;
};

export type TextBounds = {
  left: number;
  right: number;
  ascent: number;
  descent: number;
  width: number;
};

export class DOMMatrix2D {
  a: number;
  b: number;
  c: number;
  d: number;
  e: number;
  f: number;

  constructor(a: number | DOMMatrixLike = 1, b = 0, c = 0, d = 1, e = 0, f = 0) {
    if (typeof a === "object" && a !== null) {
      this.a = a.a;
      this.b = a.b;
      this.c = a.c;
      this.d = a.d;
      this.e = a.e;
      this.f = a.f;
      return;
    }
    this.a = a;
    this.b = b;
    this.c = c;
    this.d = d;
    this.e = e;
    this.f = f;
  }

  get isIdentity(): boolean {
    return this.a === 1 && this.b === 0 && this.c === 0 && this.d === 1 && this.e === 0 && this.f === 0;
  }

  clone(): DOMMatrix2D {
    return new DOMMatrix2D(this.a, this.b, this.c, this.d, this.e, this.f);
  }

  multiply(other: DOMMatrixLike): DOMMatrix2D {
    return new DOMMatrix2D(
      this.a * other.a + this.c * other.b,
      this.b * other.a + this.d * other.b,
      this.a * other.c + this.c * other.d,
      this.b * other.c + this.d * other.d,
      this.a * other.e + this.c * other.f + this.e,
      this.b * other.e + this.d * other.f + this.f,
    );
  }

  translate(tx: number, ty = 0): DOMMatrix2D {
    return this.multiply({ a: 1, b: 0, c: 0, d: 1, e: tx, f: ty });
  }

  scale(sx: number, sy = sx): DOMMatrix2D {
    return this.multiply({ a: sx, b: 0, c: 0, d: sy, e: 0, f: 0 });
  }

  rotate(angleRadians: number): DOMMatrix2D {
    const cos = Math.cos(angleRadians);
    const sin = Math.sin(angleRadians);
    return this.multiply({ a: cos, b: sin, c: -sin, d: cos, e: 0, f: 0 });
  }

  inverse(): DOMMatrix2D {
    const det = this.a * this.d - this.b * this.c;
    if (det === 0 || !Number.isFinite(det)) {
      throw new Error("DOMMatrix2D.inverse: matrix is singular and cannot be inverted");
    }
    const inv = 1 / det;
    return new DOMMatrix2D(
      this.d * inv,
      -this.b * inv,
      -this.c * inv,
      this.a * inv,
      (this.c * this.f - this.d * this.e) * inv,
      (this.b * this.e - this.a * this.f) * inv,
    );
  }

  transformPoint(point: { x: number; y: number }): { x: number; y: number } {
    return {
      x: this.a * point.x + this.c * point.y + this.e,
      y: this.b * point.x + this.d * point.y + this.f,
    };
  }

  toFloat32Array(): Float32Array {
    return new Float32Array([
      this.a, this.b, 0, 0,
      this.c, this.d, 0, 0,
      0, 0, 1, 0,
      this.e, this.f, 0, 1,
    ]);
  }
}

export async function measureTextBounds(options: {
  text: string;
  fontFamily?: string;
  fontWeight?: number;
  fontSize: number;
}): Promise<TextBounds> {
  return kitCall<TextBounds>("text-bounds", options);
}

type CompatState = {
  matrix: DOMMatrix2D;
  letterSpacing: string;
  letterSpacingPx: number;
  filter: string;
  blurPx: number;
};

const BLUR_FILTER = /^blur\(\s*(\d+(?:\.\d+)?)\s*px\s*\)$/;
const LETTER_SPACING_PX = /^(-?\d+(?:\.\d+)?)px$/;
const FONT_SIZE_PX = /(\d+(?:\.\d+)?)px/;
const OFF_CANVAS_OFFSET = 100000;

function parseLetterSpacing(value: unknown): { raw: string; px: number } {
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error(`canvasCompat: letterSpacing must be finite, got ${value}`);
    }
    return { raw: `${value}px`, px: value };
  }
  if (typeof value !== "string") {
    throw new Error(`canvasCompat: letterSpacing must be a px string, got ${JSON.stringify(value)}`);
  }
  const trimmed = value.trim();
  if (trimmed === "" || trimmed === "0" || trimmed === "normal" || trimmed === "none") {
    return { raw: "0px", px: 0 };
  }
  const match = LETTER_SPACING_PX.exec(trimmed);
  if (match === null) {
    throw new Error(`canvasCompat: unsupported letterSpacing ${JSON.stringify(value)}; use px units`);
  }
  return { raw: trimmed, px: Number(match[1]) };
}

function parseFilter(value: unknown): { raw: string; blurPx: number } {
  if (typeof value !== "string") {
    throw new Error(`canvasCompat: filter must be a string, got ${JSON.stringify(value)}; use <Layer> or <Effects>`);
  }
  const trimmed = value.trim();
  if (trimmed === "" || trimmed === "none") {
    return { raw: "none", blurPx: 0 };
  }
  const match = BLUR_FILTER.exec(trimmed);
  if (match === null) {
    throw new Error(
      `canvasCompat: unsupported filter ${JSON.stringify(value)}; only a single blur(<n>px) is supported on solid shapes — use <Layer> or <Effects>`,
    );
  }
  const blurPx = Number(match[1]);
  if (!Number.isFinite(blurPx) || blurPx < 0) {
    throw new Error(`canvasCompat: invalid blur radius in filter ${JSON.stringify(value)}`);
  }
  return { raw: trimmed, blurPx };
}

function parseFontSize(font: string | undefined): number {
  if (typeof font !== "string") return 16;
  const match = FONT_SIZE_PX.exec(font);
  return match === null ? 16 : Number(match[1]);
}

function isMatrixLike(value: unknown): value is DOMMatrixLike {
  return (
    value !== null &&
    typeof value === "object" &&
    typeof (value as DOMMatrixLike).a === "number" &&
    typeof (value as DOMMatrixLike).b === "number" &&
    typeof (value as DOMMatrixLike).c === "number" &&
    typeof (value as DOMMatrixLike).d === "number" &&
    typeof (value as DOMMatrixLike).e === "number" &&
    typeof (value as DOMMatrixLike).f === "number"
  );
}

function isCanvasElement(value: unknown): boolean {
  return (
    value !== null &&
    typeof value === "object" &&
    typeof (value as { getContext?: unknown }).getContext === "function"
  );
}

function alignStartX(x: number, totalWidth: number, textAlign: string | undefined): number {
  if (textAlign === "center") return x - totalWidth / 2;
  if (textAlign === "right" || textAlign === "end") return x - totalWidth;
  return x;
}

function drawSpacedText(
  cx: CanvasRenderingContext2D,
  text: string,
  x: number,
  y: number,
  spacingPx: number,
  stroke: boolean,
  maxWidth?: number,
): void {
  const clusters = graphemes(text);
  if (clusters.length === 0) return;

  const prefixWidths: number[] = [];
  let prefix = "";
  for (let i = 0; i < clusters.length; i += 1) {
    prefixWidths.push(i === 0 ? 0 : cx.measureText(prefix).width);
    prefix += clusters[i];
  }
  const naturalWidth = cx.measureText(prefix).width;
  const totalWidth = naturalWidth + (clusters.length - 1) * spacingPx;
  const startX = alignStartX(x, maxWidth !== undefined && totalWidth > maxWidth ? maxWidth : totalWidth, cx.textAlign);

  cx.save();
  try {
    cx.textAlign = "left";
    let originX = startX;
    if (maxWidth !== undefined && totalWidth > maxWidth && totalWidth > 0) {
      cx.translate(startX, y);
      cx.scale(maxWidth / totalWidth, 1);
      originX = 0;
      y = 0;
    }
    for (let i = 0; i < clusters.length; i += 1) {
      const gx = originX + prefixWidths[i] + i * spacingPx;
      if (stroke) cx.strokeText(clusters[i], gx, y);
      else cx.fillText(clusters[i], gx, y);
    }
  } finally {
    cx.restore();
  }
}

function drawBlurredShape(
  cx: CanvasRenderingContext2D,
  matrix: DOMMatrix2D,
  blurPx: number,
  paint: unknown,
  draw: () => void,
): void {
  if (typeof paint !== "string") {
    throw new Error(
      "canvasCompat: blur filter only supports solid color fills/strokes — use <Layer> or <Effects> for gradients or patterns",
    );
  }
  const det = matrix.a * matrix.d - matrix.b * matrix.c;
  if (det === 0 || !Number.isFinite(det)) {
    return;
  }
  // why: Canvas2D shadowOffsetX/Y are untransformed, so translate by the inverse linear part to keep the shadow aligned.
  const tx = (matrix.d * OFF_CANVAS_OFFSET) / det;
  const ty = (-matrix.b * OFF_CANVAS_OFFSET) / det;

  cx.save();
  try {
    cx.shadowBlur = blurPx * 2;
    cx.shadowColor = paint;
    cx.shadowOffsetX = -OFF_CANVAS_OFFSET;
    cx.shadowOffsetY = 0;
    cx.translate(tx, ty);
    draw();
  } finally {
    cx.restore();
  }
}

export function canvasCompat(cx: CanvasRenderingContext2D): CanvasRenderingContext2D {
  let matrix = new DOMMatrix2D();
  let letterSpacing = "0px";
  let letterSpacingPx = 0;
  let filter = "none";
  let blurPx = 0;
  const stack: CompatState[] = [];

  const drawText = (stroke: boolean, text: string, x: number, y: number, maxWidth?: number): void => {
    const emit = () => {
      if (letterSpacingPx !== 0) {
        drawSpacedText(cx, text, x, y, letterSpacingPx, stroke, maxWidth);
      } else if (stroke) {
        if (maxWidth !== undefined) cx.strokeText(text, x, y, maxWidth);
        else cx.strokeText(text, x, y);
      } else {
        if (maxWidth !== undefined) cx.fillText(text, x, y, maxWidth);
        else cx.fillText(text, x, y);
      }
    };
    if (blurPx > 0) {
      drawBlurredShape(cx, matrix, blurPx, stroke ? cx.strokeStyle : cx.fillStyle, emit);
    } else {
      emit();
    }
  };

  const proxy = new Proxy(cx as unknown as Record<PropertyKey, unknown>, {
    get(target, prop) {
      switch (prop) {
        case "letterSpacing":
          return letterSpacing;
        case "filter":
          return filter;
        case "getTransform":
          return () => matrix.clone();
        case "save":
          return () => {
            stack.push({ matrix: matrix.clone(), letterSpacing, letterSpacingPx, filter, blurPx });
            cx.save();
          };
        case "restore":
          return () => {
            const saved = stack.pop();
            if (saved !== undefined) {
              matrix = saved.matrix;
              letterSpacing = saved.letterSpacing;
              letterSpacingPx = saved.letterSpacingPx;
              filter = saved.filter;
              blurPx = saved.blurPx;
            }
            cx.restore();
          };
        case "translate":
          return (x: number, y: number) => {
            matrix = matrix.translate(x, y);
            cx.translate(x, y);
          };
        case "scale":
          return (x: number, y: number) => {
            matrix = matrix.scale(x, y);
            cx.scale(x, y);
          };
        case "rotate":
          return (angle: number) => {
            matrix = matrix.rotate(angle);
            cx.rotate(angle);
          };
        case "transform":
          return (a: number, b: number, c: number, d: number, e: number, f: number) => {
            matrix = matrix.multiply({ a, b, c, d, e, f });
            cx.transform(a, b, c, d, e, f);
          };
        case "setTransform":
          return (a?: number | DOMMatrixLike, b?: number, c?: number, d?: number, e?: number, f?: number) => {
            if (a === undefined) {
              matrix = new DOMMatrix2D();
              cx.setTransform(1, 0, 0, 1, 0, 0);
              return;
            }
            if (isMatrixLike(a)) {
              matrix = new DOMMatrix2D(a);
              cx.setTransform(a.a, a.b, a.c, a.d, a.e, a.f);
              return;
            }
            const next = new DOMMatrix2D(a, b ?? 0, c ?? 0, d ?? 1, e ?? 0, f ?? 0);
            matrix = next;
            cx.setTransform(next.a, next.b, next.c, next.d, next.e, next.f);
          };
        case "resetTransform":
          return () => {
            matrix = new DOMMatrix2D();
            if (typeof (cx as { resetTransform?: () => void }).resetTransform === "function") {
              (cx as { resetTransform: () => void }).resetTransform();
            } else {
              cx.setTransform(1, 0, 0, 1, 0, 0);
            }
          };
        case "fillText":
          return (text: string, x: number, y: number, maxWidth?: number) => drawText(false, text, x, y, maxWidth);
        case "strokeText":
          return (text: string, x: number, y: number, maxWidth?: number) => drawText(true, text, x, y, maxWidth);
        case "fill":
          return (...args: unknown[]) => {
            const emit = () => (cx.fill as (...items: unknown[]) => void)(...args);
            if (blurPx > 0) drawBlurredShape(cx, matrix, blurPx, cx.fillStyle, emit);
            else emit();
          };
        case "fillRect":
          return (x: number, y: number, w: number, h: number) => {
            const emit = () => cx.fillRect(x, y, w, h);
            if (blurPx > 0) drawBlurredShape(cx, matrix, blurPx, cx.fillStyle, emit);
            else emit();
          };
        case "stroke":
          return (...args: unknown[]) => {
            const emit = () => (cx.stroke as (...items: unknown[]) => void)(...args);
            if (blurPx > 0) drawBlurredShape(cx, matrix, blurPx, cx.strokeStyle, emit);
            else emit();
          };
        case "strokeRect":
          return (x: number, y: number, w: number, h: number) => {
            const emit = () => cx.strokeRect(x, y, w, h);
            if (blurPx > 0) drawBlurredShape(cx, matrix, blurPx, cx.strokeStyle, emit);
            else emit();
          };
        case "measureText":
          return (text: string) => {
            const metrics = cx.measureText(text) as {
              width: number;
              actualBoundingBoxLeft?: number;
              actualBoundingBoxRight?: number;
              actualBoundingBoxAscent?: number;
              actualBoundingBoxDescent?: number;
            };
            const clusters = letterSpacingPx !== 0 ? graphemes(text) : [];
            const width =
              letterSpacingPx !== 0 && clusters.length > 1
                ? metrics.width + (clusters.length - 1) * letterSpacingPx
                : metrics.width;
            const fontSize = parseFontSize(cx.font);
            const hasLeft = Number.isFinite(metrics.actualBoundingBoxLeft);
            const hasRight = Number.isFinite(metrics.actualBoundingBoxRight);
            const hasAscent = Number.isFinite(metrics.actualBoundingBoxAscent);
            const hasDescent = Number.isFinite(metrics.actualBoundingBoxDescent);
            const left = hasLeft
              ? (metrics.actualBoundingBoxLeft as number)
              : cx.textAlign === "center"
                ? width / 2
                : cx.textAlign === "right" || cx.textAlign === "end"
                  ? width
                  : 0;
            const right = hasRight ? (metrics.actualBoundingBoxRight as number) : width - left;
            const ascent = hasAscent ? (metrics.actualBoundingBoxAscent as number) : fontSize * 0.8;
            const descent = hasDescent ? (metrics.actualBoundingBoxDescent as number) : fontSize * 0.2;
            return {
              ...metrics,
              width,
              actualBoundingBoxLeft: left,
              actualBoundingBoxRight: right,
              actualBoundingBoxAscent: ascent,
              actualBoundingBoxDescent: descent,
            };
          };
        case "createPattern":
          return () => {
            throw new Error(
              "canvasCompat: createPattern is not supported; tile with drawImage inside a clip, or use RuntimeShader with a repeating image",
            );
          };
        case "getImageData":
          return () => {
            throw new Error("canvasCompat: getImageData is not supported; use usePixels instead");
          };
        case "putImageData":
          return () => {
            throw new Error("canvasCompat: putImageData is not supported; use usePixelImage instead");
          };
        case "createImageData":
          return () => {
            throw new Error("canvasCompat: createImageData is not supported; use usePixelImage instead");
          };
        case "drawImage":
          return (...args: unknown[]) => {
            if (isCanvasElement(args[0])) {
              throw new Error(
                "canvasCompat: drawImage with a canvas source is not supported; use <Layer>, <Effects>, or Fx.custom maps instead",
              );
            }
            if (blurPx > 0) {
              throw new Error(
                "canvasCompat: filter blur cannot be combined with drawImage; use <Layer> or <Effects> instead",
              );
            }
            (cx.drawImage as (...items: unknown[]) => void)(...args);
          };
        default: {
          const value = Reflect.get(target, prop);
          return typeof value === "function" ? value.bind(target) : value;
        }
      }
    },
    set(target, prop, value) {
      if (prop === "letterSpacing") {
        const parsed = parseLetterSpacing(value);
        letterSpacing = parsed.raw;
        letterSpacingPx = parsed.px;
        return true;
      }
      if (prop === "filter") {
        const parsed = parseFilter(value);
        filter = parsed.raw;
        blurPx = parsed.blurPx;
        return true;
      }
      if (prop === "imageSmoothingEnabled") {
        if (value === false) {
          throw new Error(
            "canvasCompat: imageSmoothingEnabled = false is not supported yet; remove it or render crisp pixels with usePixelImage",
          );
        }
        return Reflect.set(target, prop, value);
      }
      return Reflect.set(target, prop, value);
    },
  });

  return proxy as unknown as CanvasRenderingContext2D;
}
