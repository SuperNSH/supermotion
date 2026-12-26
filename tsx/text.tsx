import { Canvas, computed, host, Path2D, Text, View, type CanvasRenderingContext2D, type JSX, type TextStyle, type ViewStyle } from "nsh";

import { interpolateColors } from "./color";
import { parseColor, toOklab } from "./color-parse";
import { graphemes } from "./graphemes";
import { ConfigContext, FrameContext } from "./host";
import { useKit } from "./kit";
import { interpolate, random } from "./math";
import { createRandom } from "./noise";
import { parsePath, pathLength, pointAtLength, tangentAtLength, type PathData, type PathInput } from "./path";
import { lineCurve } from "./path-grammar";
import {
  atLeast,
  containerStyle,
  content,
  fail,
  finite,
  inked,
  kitArgs,
  ONE_TEXT,
  placedStyle,
  positive,
  resolveFont,
  setCanvasFont,
  textBy,
  textStyle,
  type Font,
  type Placed,
  type TextBy,
  type TextFont,
  type TextLayout,
  type TextUnit,
} from "./text-layout";

export type { TextBy, TextFont, TextUnit } from "./text-layout";

export const textPresets = ["rise", "fade", "drop", "scale", "blur", "wave", "flip", "slide", "typewriter", "bounce"] as const;

export type TextPreset = (typeof textPresets)[number];

export type TextMeasure = {
  width: number;
  height: number;
  ascent: number;
  descent: number;
  lines: { text: string; width: number }[];
};

export type MeasureOptions = TextFont & {
  text: string;
  maxWidth?: number;
  maxLines?: number;
  balance?: boolean;
  hyphenate?: "en-US";
  fontVariationSettings?: string;
};

export type BreakLinesOptions = { balance?: boolean; hyphenate?: "en-US" };

export type FitTextProps = TextFont & {
  children: string;
  within: number;
  max?: number;
  min?: number;
  lines?: number;
  balance?: boolean;
};

export type AnimatedTextProps = TextFont & {
  children: string;
  by?: TextBy;
  preset?: TextPreset;
  stagger?: number;
  duration?: number;
  delay?: number;
  maxWidth?: number;
  maxLines?: number;
};

export type TypewriterProps = TextFont & {
  children: string;
  speed?: number;
  delay?: number;
  cursor?: string | false;
  maxWidth?: number;
};

export type CounterProps = TextFont & {
  from?: number;
  to: number;
  durationInFrames?: number;
  delay?: number;
  easing?: (progress: number) => number;
  decimals?: number;
  separators?: string;
  prefix?: string;
  suffix?: string;
  format?: (value: number) => string;
};

export type NumberWheelProps = TextFont & {
  from?: number;
  to: number;
  durationInFrames?: number;
  delay?: number;
  easing?: (progress: number) => number;
  decimals?: number;
  digitWidth?: number;
  separators?: string;
};

export type ScrambleProps = TextFont & {
  children: string;
  delay?: number;
  durationInFrames?: number;
  charset?: string;
  from?: "start" | "end" | "center" | "random";
  seed?: number;
  by?: "char" | "word";
};

export type OutlineTextProps = TextFont & {
  children: string;
  strokeColor?: string;
  strokeWidth?: number;
};

export type TextStrokeLayer = { width: number; color: string };

export type TextShadowLayer = { color: string; x?: number; y?: number; blur?: number };

export type LayeredTextProps = TextFont & {
  children: string;
  strokes?: readonly TextStrokeLayer[];
  shadows?: readonly TextShadowLayer[];
  style?: ViewStyle;
};

export type GradientTextProps = TextFont & {
  children: string;
  colors?: string[];
  angle?: number;
  shift?: number;
};

export type HighlightTextProps = TextFont & {
  children: string;
  highlight?: string;
  delay?: number;
  stagger?: number;
  duration?: number;
};

export type TextBoxProps = TextFont & {
  text: string;
  maxWidth?: number;
  radius?: number;
  padding?: number;
  background?: string;
};

export type UnderlineTextProps = TextFont & {
  children: string;
  lineColor?: string;
  thickness?: number;
  offset?: number;
  delay?: number;
  stagger?: number;
  duration?: number;
};

export type RollingTextProps = TextFont & {
  from: string;
  to: string;
  delay?: number;
  stagger?: number;
  duration?: number;
};

export type TextPathProps = TextFont & {
  children: string;
  points?: [number, number][];
  d?: PathInput;
  width: number;
  height: number;
  progress?: number | (() => number);
  offset?: number;
};

type ScrambleFrom = NonNullable<ScrambleProps["from"]>;

type Pose = {
  opacity: number;
  x: number;
  y: number;
  scale: number;
  rotateX: number;
  blur: number;
};

const DEFAULT_STAGGER: Record<TextBy, number> = { char: 2, word: 5, line: 12 };
const DEFAULT_CHARSET = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%&*+?";
const SCRAMBLE_FROM = ["start", "end", "center", "random"];
const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "100%" };
const REST: Pose = { opacity: 1, x: 0, y: 0, scale: 1, rotateX: 0, blur: 0 };
const HIDDEN: Pose = { opacity: 0, x: 0, y: 0, scale: 1, rotateX: 0, blur: 0 };

function whole(component: string, name: string, value: number, least: number): number {
  if (!Number.isInteger(value) || value < least) {
    fail(component, `${name} must be a whole number from ${least}, not ${value}`);
  }
  return value;
}

function optionalPositive(component: string, name: string, value: number | undefined): number | undefined {
  return value === undefined ? undefined : positive(component, name, value);
}

function optionalWhole(component: string, name: string, value: number | undefined, least: number): number | undefined {
  return value === undefined ? undefined : whole(component, name, value, least);
}

function unitInterval(component: string, name: string, value: number): number {
  if (!(value >= 0 && value <= 1)) fail(component, `${name} must be from 0 to 1, not ${value}`);
  return value;
}

function textPreset(component: string, value: string): TextPreset {
  if ((textPresets as readonly string[]).includes(value)) return value as TextPreset;
  return fail(component, `preset must be one of ${textPresets.join(", ")}, not "${value}"`);
}

function colored(font: Font, props: TextFont): () => Font {
  let hasLast = false;
  let lastColor: string | undefined;
  let cached: Font | undefined;
  return () => {
    const color = props.color;
    if (hasLast && color === lastColor) return cached!;
    hasLast = true;
    lastColor = color;
    cached = { ...font, color };
    return cached;
  };
}

function cachedTextStyle(painted: () => Font): () => TextStyle {
  let lastFont: Font | undefined;
  let lastStyle: TextStyle | undefined;
  return () => {
    const current = painted();
    if (lastStyle !== undefined && lastFont === current) return lastStyle;
    lastFont = current;
    lastStyle = textStyle(current);
    return lastStyle;
  };
}

function estimateWidth(font: Font, line: string): number {
  let width = 0;
  for (const character of graphemes(line)) {
    width += (character.trim() === "" ? 0.28 : 0.56) * font.fontSize + font.letterSpacing;
  }
  return width;
}

function estimateLayout(font: Font, text: string, by: TextBy): TextLayout {
  const height = font.lineHeight > 0 ? font.lineHeight : font.fontSize * 1.2;
  const ascent = font.fontSize * 0.8;
  const units: TextUnit[] = [];
  if (by === "line") {
    text.split("\n").forEach((line, index) => {
      if (line.trim() !== "") {
        units.push({ text: line, line: index, x: 0, y: index * height, width: estimateWidth(font, line), height });
      }
    });
  } else {
    const pieces = by === "char" ? graphemes(text) : text.match(/\S+|\s+/g) ?? [];
    let x = 0;
    for (const piece of pieces) {
      const width = estimateWidth(font, piece);
      if (piece.trim() !== "") units.push({ text: piece, line: 0, x, y: 0, width, height });
      x += width;
    }
  }
  const width = units.reduce((widest, unit) => Math.max(widest, unit.x + unit.width), 0);
  const lines = by === "line" ? units.reduce((count, unit) => Math.max(count, unit.line + 1), 0) : 1;
  const bottom = lines * height;
  return { by, width, height: bottom, ascent, descent: bottom - ascent, units };
}

function geometry(font: Font, text: string, by: TextBy, options: { maxWidth?: number; maxLines?: number }): () => TextLayout {
  return useKit<TextLayout>("text-units", kitArgs(font, text, { by, ...options }), estimateLayout(font, text, by));
}

export function measureTextUnits(
  component: string,
  font: TextFont,
  text: string,
  by: TextBy,
  fontVariationSettings?: string,
): () => TextLayout {
  return geometry({ ...resolveFont(component, font), fontVariationSettings }, text, by, {});
}

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function easeOutCubic(progress: number): number {
  return 1 - (1 - progress) ** 3;
}

function easeOutBack(progress: number): number {
  const overshoot = 1.70158;
  return 1 + (overshoot + 1) * (progress - 1) ** 3 + overshoot * (progress - 1) ** 2;
}

function easeOutBounce(progress: number): number {
  const scale = 7.5625;
  const period = 2.75;
  if (progress < 1 / period) return scale * progress * progress;
  if (progress < 2 / period) {
    const shifted = progress - 1.5 / period;
    return scale * shifted * shifted + 0.75;
  }
  if (progress < 2.5 / period) {
    const shifted = progress - 2.25 / period;
    return scale * shifted * shifted + 0.9375;
  }
  const shifted = progress - 2.625 / period;
  return scale * shifted * shifted + 0.984375;
}

const POSES: Record<Exclude<TextPreset, "typewriter">, (progress: number, size: number) => Pose> = {
  rise: (progress, size) => ({ ...REST, opacity: progress, y: (1 - easeOutCubic(progress)) * size * 0.6 }),
  fade: (progress) => ({ ...REST, opacity: progress }),
  drop: (progress, size) => ({
    ...REST,
    opacity: Math.min(1, progress * 2),
    y: -(1 - easeOutBack(progress)) * size * 0.9,
  }),
  scale: (progress) => ({ ...REST, opacity: progress, scale: 0.3 + 0.7 * easeOutBack(progress) }),
  blur: (progress, size) => ({
    ...REST,
    opacity: progress,
    y: (1 - progress) * size * 0.2,
    blur: (1 - progress) * size * 0.35,
  }),
  wave: (progress, size) => ({ ...REST, opacity: progress, y: -Math.sin(progress * Math.PI) * size * 0.45 }),
  flip: (progress) => ({ ...REST, opacity: progress, rotateX: (1 - easeOutCubic(progress)) * 90 }),
  slide: (progress, size) => ({ ...REST, opacity: progress, x: -(1 - easeOutCubic(progress)) * size * 0.9 }),
  bounce: (progress, size) => ({
    ...REST,
    opacity: Math.min(1, progress * 3),
    y: -(1 - easeOutBounce(progress)) * size * 0.8,
  }),
};

function poseFor(preset: TextPreset, frame: number, start: number, duration: number, size: number): Pose {
  const local = frame - start;
  if (preset === "typewriter") return local >= 0 ? REST : HIDDEN;
  const progress = clamp01(local / duration);
  if (progress <= 0) return HIDDEN;
  return progress >= 1 ? REST : POSES[preset](progress, size);
}

function poseStyle(pose: Pose, size: number): ViewStyle {
  const style: ViewStyle = { opacity: pose.opacity, translate: [pose.x, pose.y] };
  const transforms: string[] = [];
  if (pose.rotateX !== 0) transforms.push(`perspective(${size * 10}px) rotateX(${pose.rotateX}deg)`);
  if (pose.scale !== 1) transforms.push(`scale(${pose.scale})`);
  if (transforms.length > 0) style.transform = transforms.join(" ");
  if (pose.blur > 0) style.filter = `blur(${pose.blur}px)`;
  return style;
}

export function useMeasureText(options: MeasureOptions): () => TextMeasure {
  const component = "useMeasureText";
  const text = content(component, options.text);
  const font = { ...resolveFont(component, options), fontVariationSettings: options.fontVariationSettings };
  const maxWidth = optionalPositive(component, "maxWidth", options.maxWidth);
  const hyphenate = options.hyphenate;
  if (hyphenate !== undefined && hyphenate !== "en-US") fail(component, `hyphenate must be "en-US", not "${hyphenate}"`);
  const fallback = estimateLayout(font, text, "line");
  const lines = text.split("\n").map((line) => ({ text: line, width: estimateWidth(font, line) }));
  return useKit<TextMeasure>(
    "measure-text",
    {
      ...kitArgs(font, text, {
        maxWidth,
        maxLines: optionalWhole(component, "maxLines", options.maxLines, 1),
        balance: options.balance,
      }),
      ...(hyphenate === undefined ? {} : { hyphenate }),
    },
    { width: fallback.width, height: fallback.height, ascent: fallback.ascent, descent: fallback.descent, lines },
  );
}

export type TextOverflow = "clip" | "ellipsis" | (string & {});

export type TextFitResult = { text: string; width: number; truncated: boolean };

export type TextFitOptions = TextFont & { text: string; maxWidth: number; overflow?: TextOverflow };

function suffixOf(overflow: TextOverflow): string {
  if (overflow === "clip") return "";
  if (overflow === "ellipsis") return "…";
  return overflow;
}

export function useTextFit(options: TextFitOptions): () => TextFitResult {
  const component = "textFit";
  const text = content(component, options.text, "text");
  const font = resolveFont(component, options);
  const width = positive(component, "maxWidth", options.maxWidth);
  const overflow = options.overflow ?? "ellipsis";
  if (typeof overflow !== "string") fail(component, `overflow must be "clip", "ellipsis" or a string, not ${String(overflow)}`);
  const estimate = estimateWidth(font, text);
  return useKit<TextFitResult>(
    "text-fit",
    { ...kitArgs(font, text, {}), width, suffix: suffixOf(overflow) },
    { text, width: estimate, truncated: estimate > width },
  );
}

export function textFit(text: string, maxWidth: number, style: TextFont = {}, overflow?: TextOverflow): () => TextFitResult {
  return useTextFit({ ...style, text, maxWidth, overflow });
}

export function breakLines(
  text: string,
  maxWidth: number,
  style: TextFont = {},
  options: BreakLinesOptions = {},
): () => string[] {
  const measured = useMeasureText({ ...style, text, maxWidth, balance: options.balance, hyphenate: options.hyphenate });
  return () => measured().lines.map((line) => line.text);
}

type FitAnswer = { fontSize: number; width?: number };

const ALIGN_SHARE = { left: 0, justify: 0, center: 0.5, right: 1 };

export function FitText(props: FitTextProps): JSX.Element {
  const component = "FitText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const within = positive(component, "within", props.within);
  const largest = positive(component, "max", props.max ?? 240);
  const smallest = positive(component, "min", props.min ?? 8);
  if (largest < smallest) fail(component, `max ${largest} is below min ${smallest}`);
  const lines = whole(component, "lines", props.lines ?? 1, 1);
  const fit = useKit<FitAnswer>(
    "fit-text",
    { ...kitArgs(font, text, { balance: props.balance }), width: within, lines, minSize: smallest, maxSize: largest },
    { fontSize: smallest },
  );
  const painted = colored(font, props);
  let lastFont: Font | undefined;
  let lastWidth = NaN;
  let lastFontSize = NaN;
  let lastStyle: TextStyle | undefined;
  const style = (): TextStyle => {
    const currentFont = painted();
    const answer = fit();
    const width = answer.width ?? within;
    const fontSize = answer.fontSize;
    if (
      lastStyle !== undefined &&
      lastFont === currentFont &&
      lastWidth === width &&
      lastFontSize === fontSize
    ) {
      return lastStyle;
    }
    lastFont = currentFont;
    lastWidth = width;
    lastFontSize = fontSize;
    const marginLeft = (within - width) * ALIGN_SHARE[font.align];
    lastStyle = {
      ...textStyle(currentFont),
      width,
      marginLeft,
      marginRight: within - width - marginLeft,
      fontSize,
    };
    return lastStyle;
  };
  return <Text style={style()}>{text}</Text>;
}

export function AnimatedText(props: AnimatedTextProps): JSX.Element {
  const component = "AnimatedText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const by = textBy(component, props.by ?? "word");
  const preset = textPreset(component, props.preset ?? "rise");
  const stagger = atLeast(component, "stagger", props.stagger ?? DEFAULT_STAGGER[by], 0);
  const duration = positive(component, "duration", props.duration ?? 18);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const frame = FrameContext().frame;
  const painted = colored(font, props);
  const fallbackStyle = cachedTextStyle(painted);
  const layout = useKit<TextLayout | null>(
    "text-units",
    kitArgs(font, text, {
      by,
      maxWidth: optionalPositive(component, "maxWidth", props.maxWidth),
      maxLines: optionalWhole(component, "maxLines", props.maxLines, 1),
    }),
    null,
  );
  const styleCache: { unit: TextUnit; font: Font; pose: Pose; style: TextStyle }[] = [];
  const styleAt = (unit: TextUnit, index: number): TextStyle => {
    const currentFont = painted();
    const pose = poseFor(preset, frame(), delay + index * stagger, duration, font.fontSize);
    const cached = styleCache[index];
    if (
      cached !== undefined &&
      cached.unit === unit &&
      cached.font === currentFont &&
      cached.pose.opacity === pose.opacity &&
      cached.pose.x === pose.x &&
      cached.pose.y === pose.y &&
      cached.pose.scale === pose.scale &&
      cached.pose.rotateX === pose.rotateX &&
      cached.pose.blur === pose.blur
    ) {
      return cached.style;
    }
    const next: TextStyle = {
      ...placedStyle(unit, currentFont),
      ...poseStyle(pose, font.fontSize),
    };
    styleCache[index] = { unit, font: currentFont, pose, style: next };
    return next;
  };
  return (
    <View nativeID={ONE_TEXT} style={containerStyle(layout())}>
      <If when={layout() === null}>{() => <Text style={fallbackStyle()}>{text}</Text>}</If>
      <If when={layout() !== null}>
        {() => (
          <View style={FILL}>
            {inked(layout()).map(({ unit, index }) => (
              <Text style={styleAt(unit, index)}>{unit.text}</Text>
            ))}
          </View>
        )}
      </If>
    </View>
  );
}

function typedCount(units: TextUnit[], frame: number, delay: number, perCharacter: number): number {
  if (frame < delay) return 0;
  return Math.min(units.length, Math.floor((frame - delay) / perCharacter) + 1);
}

function cursorStyle(
  value: TextLayout | null,
  frame: number,
  delay: number,
  perCharacter: number,
  blink: number,
  font: Font,
): TextStyle {
  const units = value?.units ?? [];
  const typed = typedCount(units, frame, delay, perCharacter);
  const anchor = units[Math.max(0, typed - 1)];
  const left = anchor === undefined ? 0 : typed === 0 ? anchor.x : anchor.x + anchor.width;
  return {
    ...textStyle(font),
    position: "absolute",
    left,
    top: anchor?.y ?? 0,
    width: font.fontSize,
    height: anchor?.height ?? font.fontSize * 1.2,
    numberOfLines: 1,
    textAlign: "left",
    opacity: Math.floor(frame / blink) % 2 === 0 ? 1 : 0,
  };
}

export function Typewriter(props: TypewriterProps): JSX.Element {
  const component = "Typewriter";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const speed = positive(component, "speed", props.speed ?? 24);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const cursor = props.cursor ?? "|";
  const fps = ConfigContext().fps;
  const perCharacter = fps / speed;
  const blink = Math.max(1, Math.round(fps / 2));
  const frame = FrameContext().frame;
  const painted = colored(font, props);
  const fallbackStyle = cachedTextStyle(painted);
  const layout = useKit<TextLayout | null>(
    "text-units",
    kitArgs(font, text, { by: "char", maxWidth: optionalPositive(component, "maxWidth", props.maxWidth) }),
    null,
  );
  const charCache: { unit: TextUnit; font: Font; opacity: number; style: TextStyle }[] = [];
  const charStyleAt = (unit: TextUnit, index: number): TextStyle => {
    const currentFont = painted();
    const opacity = frame() >= delay + index * perCharacter ? 1 : 0;
    const cached = charCache[index];
    if (cached !== undefined && cached.unit === unit && cached.font === currentFont && cached.opacity === opacity) {
      return cached.style;
    }
    const next: TextStyle = { ...placedStyle(unit, currentFont), opacity };
    charCache[index] = { unit, font: currentFont, opacity, style: next };
    return next;
  };
  let lastCursorFont: Font | undefined;
  let lastCursorLayout: TextLayout | null | undefined;
  let lastCursorTyped = -1;
  let lastCursorOpacity = -1;
  let lastCursorStyle: TextStyle | undefined;
  const cachedCursorStyle = (): TextStyle => {
    const currentFont = painted();
    const currentLayout = layout();
    const now = frame();
    const typed = typedCount(currentLayout?.units ?? [], now, delay, perCharacter);
    const opacity = Math.floor(now / blink) % 2 === 0 ? 1 : 0;
    if (
      lastCursorStyle !== undefined &&
      lastCursorFont === currentFont &&
      lastCursorLayout === currentLayout &&
      lastCursorTyped === typed &&
      lastCursorOpacity === opacity
    ) {
      return lastCursorStyle;
    }
    lastCursorFont = currentFont;
    lastCursorLayout = currentLayout;
    lastCursorTyped = typed;
    lastCursorOpacity = opacity;
    lastCursorStyle = cursorStyle(currentLayout, now, delay, perCharacter, blink, currentFont);
    return lastCursorStyle;
  };
  return (
    <View nativeID={ONE_TEXT} style={containerStyle(layout())}>
      <If when={layout() === null}>{() => <Text style={fallbackStyle()}>{text}</Text>}</If>
      <If when={layout() !== null}>
        {() => (
          <View style={FILL}>
            {inked(layout()).map(({ unit, index }) => (
              <Text style={charStyleAt(unit, index)}>{unit.text}</Text>
            ))}
            {cursor === false ? null : <Text style={cachedCursorStyle()}>{cursor}</Text>}
          </View>
        )}
      </If>
    </View>
  );
}

function formatCount(value: number, decimals: number, separators: string, prefix: string, suffix: string): string {
  const fixed = Math.abs(value).toFixed(decimals);
  const [whole, fraction] = fixed.split(".");
  const negative = value < 0 && Number(fixed) !== 0 ? "-" : "";
  const digits = whole.replace(/\B(?=(\d{3})+(?!\d))/g, () => separators);
  return `${prefix}${negative}${digits}${fraction === undefined ? "" : `.${fraction}`}${suffix}`;
}

export function Counter(props: CounterProps): JSX.Element {
  const component = "Counter";
  const font = resolveFont(component, props, "tabular-nums");
  const styled = cachedTextStyle(colored(font, props));
  const from = (): number => finite(component, "from", props.from ?? 0);
  const to = (): number => finite(component, "to", props.to);
  const duration = positive(component, "durationInFrames", props.durationInFrames ?? 60);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const decimals = whole(component, "decimals", props.decimals ?? 0, 0);
  if (decimals > 20) fail(component, `decimals must be at most 20, not ${decimals}`);
  const separators = props.separators ?? ",";
  const prefix = props.prefix ?? "";
  const suffix = props.suffix ?? "";
  const easing = props.easing ?? easeOutCubic;
  const frame = FrameContext().frame;
  const show = props.format ?? ((value: number) => formatCount(value, decimals, separators, prefix, suffix));
  return (
    <Text style={styled()}>
      {show(interpolate(frame(), [delay, delay + duration], [from(), to()], { easing, extrapolateLeft: "clamp", extrapolateRight: "clamp" }))}
    </Text>
  );
}

function wrapBy(value: number, period: number): number {
  return ((value % period) + period) % period;
}

function wheelPosition(scaled: number, place: number): number {
  const unit = 10 ** place;
  return Math.floor(scaled / unit) + clamp01((scaled % unit) - (unit - 1));
}

export function NumberWheel(props: NumberWheelProps): JSX.Element {
  const component = "NumberWheel";
  const font = resolveFont(component, props, "tabular-nums");
  const painted = colored(font, props);
  const paintedSeparator = colored(resolveFont(component, props), props);
  const duration = positive(component, "durationInFrames", props.durationInFrames ?? 60);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const decimals = whole(component, "decimals", props.decimals ?? 0, 0);
  if (decimals > 20) fail(component, `decimals must be at most 20, not ${decimals}`);
  const rawDigitWidth = props.digitWidth ?? 0.62;
  if (!Number.isFinite(rawDigitWidth) || rawDigitWidth <= 0 || rawDigitWidth > 4) {
    fail(
      component,
      `digitWidth must be an em-multiplier between 0 and 4 (default 0.62, not pixels), not ${rawDigitWidth}`,
    );
  }
  const digitWidth = rawDigitWidth * font.fontSize;
  const separators = props.separators ?? ",";
  const lineHeight = font.lineHeight > 0 ? font.lineHeight : font.fontSize * 1.2;
  const easing = props.easing ?? easeOutCubic;
  const scale = 10 ** decimals;
  const scaledRange = (): [number, number] => {
    const from = atLeast(component, "from", props.from ?? 0, 0);
    const to = atLeast(component, "to", props.to, 0);
    if (Math.max(from, to) * scale > Number.MAX_SAFE_INTEGER) {
      fail(component, `from ${from} and to ${to} with ${decimals} decimals need more digits than a number keeps`);
    }
    return [Math.round(from * scale), Math.round(to * scale)];
  };
  const top = Math.max(Math.floor(Math.log10(Math.max(...scaledRange(), 1))), decimals);
  const frame = FrameContext().frame;
  const scaledAt = (): number => {
    const range = scaledRange();
    if (Math.max(...range) >= 10 ** (top + 1)) {
      fail(component, `from and to must fit the ${top + 1} wheels made at mount`);
    }
    return interpolate(frame(), [delay, delay + duration], range, {
      easing,
      extrapolateLeft: "clamp",
      extrapolateRight: "clamp",
    });
  };
  let lastDigitFont: Font | undefined;
  let lastDigitStyle: TextStyle | undefined;
  const digitStyle = (): TextStyle => {
    const currentFont = painted();
    if (lastDigitStyle !== undefined && lastDigitFont === currentFont) return lastDigitStyle;
    lastDigitFont = currentFont;
    lastDigitStyle = {
      ...textStyle(currentFont),
      width: digitWidth,
      height: lineHeight,
      lineHeight,
      textAlign: "center",
    };
    return lastDigitStyle;
  };
  let lastSepFont: Font | undefined;
  let lastSepStyle: TextStyle | undefined;
  const sepStyle = (): TextStyle => {
    const currentFont = paintedSeparator();
    if (lastSepStyle !== undefined && lastSepFont === currentFont) return lastSepStyle;
    lastSepFont = currentFont;
    lastSepStyle = { ...textStyle(currentFont), width: font.fontSize * 0.3 };
    return lastSepStyle;
  };
  const digits = Array.from({ length: 11 }, (_, index) => index % 10);
  const column = (place: number): JSX.Element => {
    let lastY = NaN;
    let lastStripStyle: ViewStyle | undefined;
    const stripStyle = (): ViewStyle => {
      const y = -wrapBy(wheelPosition(scaledAt(), place), 10) * lineHeight;
      if (lastStripStyle !== undefined && lastY === y) return lastStripStyle;
      lastY = y;
      lastStripStyle = { width: digitWidth, translate: [0, y] };
      return lastStripStyle;
    };
    return (
      <View style={{ width: digitWidth, height: lineHeight, overflow: "hidden" }}>
        <View style={stripStyle()}>
          {digits.map((digit) => (
            <Text style={digitStyle()}>{String(digit)}</Text>
          ))}
        </View>
      </View>
    );
  };
  const cells: JSX.Element[] = [];
  for (let place = top; place >= 0; place--) {
    const exponent = place - decimals;
    if (exponent === -1) cells.push(<Text style={sepStyle()}>.</Text>);
    if (exponent >= 0 && exponent % 3 === 2 && place < top && separators !== "") {
      cells.push(<Text style={sepStyle()}>{separators}</Text>);
    }
    cells.push(column(place));
  }
  return <View style={{ flexDirection: "row", alignItems: "center" }}>{cells}</View>;
}

function scrambleUnits(characters: string[], by: "char" | "word"): number[] {
  if (by === "char") return characters.map((_, index) => index);
  let word = -1;
  return characters.map((character, index) => {
    if (character.trim() !== "" && (index === 0 || characters[index - 1].trim() === "")) word++;
    return Math.max(word, 0);
  });
}

function settleRanks(total: number, from: ScrambleFrom, seed: number): number[] {
  const order = Array.from({ length: total }, (_, index) => index);
  if (from === "end") return order.reverse();
  if (from === "center") return order.map((index) => Math.floor(Math.abs(index - (total - 1) / 2)));
  if (from === "random") return createRandom(seed).shuffle(order);
  return order;
}

function scrambled(
  characters: string[],
  resolveAt: number[],
  charset: string[],
  frame: number,
  seed: number | undefined,
): string {
  const prefix = seed === undefined ? "" : `${seed}:`;
  let out = "";
  characters.forEach((character, index) => {
    if (character.trim() === "" || frame >= resolveAt[index]) out += character;
    else out += charset[Math.floor(random(`${prefix}${index}:${Math.floor(frame)}`) * charset.length)];
  });
  return out;
}

export function Scramble(props: ScrambleProps): JSX.Element {
  const component = "Scramble";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const duration = positive(component, "durationInFrames", props.durationInFrames ?? 30);
  const charset = graphemes(props.charset ?? DEFAULT_CHARSET);
  if (charset.length === 0) fail(component, "charset must not be empty");
  const characters = graphemes(text);
  const from = props.from ?? "start";
  if (!SCRAMBLE_FROM.includes(from)) fail(component, `from must be one of ${SCRAMBLE_FROM.join(", ")}, not "${from}"`);
  const by = props.by ?? "char";
  if (by !== "char" && by !== "word") fail(component, `by must be char or word, not "${by}"`);
  const seed = optionalWhole(component, "seed", props.seed, 0);
  const units = scrambleUnits(characters, by);
  const total = Math.max(...units, -1) + 1;
  const ranks = settleRanks(total, from, seed ?? 0);
  const steps = Math.max(...ranks, -1) + 1;
  const resolveAt = units.map((unit) => delay + ((ranks[unit] + 1) * duration) / steps);
  const frame = FrameContext().frame;
  const styled = cachedTextStyle(colored(font, props));
  return <Text style={styled()}>{scrambled(characters, resolveAt, charset, frame(), seed)}</Text>;
}

function canvasSize(layout: TextLayout, pad: number): ViewStyle {
  return { width: layout.width + pad * 2, height: layout.height + pad * 2 };
}

function canvasPlacement(layout: TextLayout, pad: number): ViewStyle {
  return { position: "absolute", left: -pad, top: -pad, ...canvasSize(layout, pad) };
}

function readByCheck(font: Font, layout: TextLayout, text: string): JSX.Element {
  return <Text style={{ ...textStyle(font), ...canvasPlacement(layout, 0), color: "transparent" }}>{text}</Text>;
}

export function OutlineText(props: OutlineTextProps): JSX.Element {
  const component = "OutlineText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const strokeWidth = atLeast(component, "strokeWidth", props.strokeWidth ?? font.fontSize * 0.06, 0);
  const pad = strokeWidth + font.fontSize * 0.1;
  const layout = geometry(font, text, "char", {});
  return (
    <View style={containerStyle(layout())}>
      {readByCheck(font, layout(), text)}
      <Canvas
        style={canvasPlacement(layout(), pad)}
        draw={(context: CanvasRenderingContext2D) => {
          const value = layout();
          setCanvasFont(context, font);
          context.textBaseline = "alphabetic";
          context.lineJoin = "round";
          context.lineWidth = strokeWidth * 2;
          context.strokeStyle = props.strokeColor ?? "#000000";
          for (const unit of value.units) {
            context.strokeText(unit.text, pad + unit.x, pad + unit.y + value.ascent);
          }
          context.fillStyle = props.color ?? "#ffffff";
          for (const unit of value.units) {
            context.fillText(unit.text, pad + unit.x, pad + unit.y + value.ascent);
          }
        }}
      />
    </View>
  );
}

export function LayeredText(props: LayeredTextProps): JSX.Element {
  const component = "LayeredText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const strokesOf = () =>
    (props.strokes ?? [])
      .map((stroke, index) => ({ color: stroke.color, width: atLeast(component, `strokes[${index}].width`, stroke.width, 0) }))
      .sort((a, b) => b.width - a.width);
  const shadowsOf = () =>
    (props.shadows ?? []).map((shadow, index) => ({
      color: shadow.color,
      x: finite(component, `shadows[${index}].x`, shadow.x ?? 0),
      y: finite(component, `shadows[${index}].y`, shadow.y ?? 0),
      blur: atLeast(component, `shadows[${index}].blur`, shadow.blur ?? 0, 0),
    }));
  const reach = shadowsOf().reduce((most, s) => Math.max(most, Math.max(Math.abs(s.x), Math.abs(s.y)) + 2 * s.blur), 0);
  const pad = (strokesOf()[0]?.width ?? 0) + reach + font.fontSize * 0.1;
  const layout = geometry(font, text, "char", {});
  return (
    <View style={{ position: "relative", ...props.style, ...canvasSize(layout(), 0) }}>
      {readByCheck(font, layout(), text)}
      <Canvas
        style={canvasPlacement(layout(), pad)}
        draw={(context: CanvasRenderingContext2D) => {
          const value = layout();
          const strokes = strokesOf();
          const fill = props.color ?? "#ffffff";
          setCanvasFont(context, font);
          context.textBaseline = "alphabetic";
          context.lineJoin = "round";
          const outline = (width: number, color: string) => {
            context.lineWidth = width * 2;
            context.strokeStyle = color;
            for (const unit of value.units) context.strokeText(unit.text, pad + unit.x, pad + unit.y + value.ascent);
          };
          const letters = (color: string) => {
            context.fillStyle = color;
            for (const unit of value.units) context.fillText(unit.text, pad + unit.x, pad + unit.y + value.ascent);
          };
          const aside = Math.ceil(value.width + pad * 2);
          for (const shadow of shadowsOf().reverse()) {
            context.save();
            context.translate(-aside, 0);
            context.shadowColor = shadow.color;
            context.shadowOffsetX = shadow.x + aside;
            context.shadowOffsetY = shadow.y;
            context.shadowBlur = shadow.blur;
            if (strokes.length > 0) outline(strokes[0].width, strokes[0].color);
            letters(strokes[0]?.color ?? fill);
            context.restore();
          }
          for (const stroke of strokes) if (stroke.width > 0) outline(stroke.width, stroke.color);
          letters(fill);
        }}
      />
    </View>
  );
}

const LOOPED_AS_GIVEN = 3;
const LOOP_STOPS_CAP = 64;
const loopStopsCache = new Map<string, string[]>();

function loopStops(colors: string[]): string[] {
  if (colors.length <= LOOPED_AS_GIVEN) return colors;
  const key = colors.join("\0");
  const cached = loopStopsCache.get(key);
  if (cached !== undefined) return cached;
  let points: number[][];
  try {
    points = colors.map((color) => {
      const parsed = parseColor(color, "GradientText");
      return [...toOklab(parsed), parsed[3]];
    });
  } catch {
    return colors;
  }
  const apart = (a: number[], b: number[]): number => Math.hypot(...a.map((value, index) => value - b[index]));
  const widest = Math.max(...points.slice(1).map((point, index) => apart(points[index], point)));
  const steps = widest === 0 ? 1 : Math.round(apart(points[points.length - 1], points[0]) / widest);
  const result =
    steps < LOOPED_AS_GIVEN
      ? colors
      : [
          ...colors,
          ...Array.from({ length: steps - 1 }, (_, step) =>
            interpolateColors((step + 1) / steps, [0, 1], [colors[colors.length - 1], colors[0]], { space: "oklab" }),
          ),
        ];
  if (loopStopsCache.size >= LOOP_STOPS_CAP) {
    const oldest = loopStopsCache.keys().next().value;
    if (oldest !== undefined) loopStopsCache.delete(oldest);
  }
  loopStopsCache.set(key, result);
  return result;
}

export function GradientText(props: GradientTextProps): JSX.Element {
  const component = "GradientText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const colorsOf = (): string[] => {
    const colors = props.colors ?? ["#f472b6", "#38bdf8", "#a3e635"];
    if (colors.length < 2) fail(component, "colors needs at least two colors");
    return colors;
  };
  colorsOf();
  const angle = finite(component, "angle", props.angle ?? 0);
  const shift = finite(component, "shift", props.shift ?? 0);
  const pad = font.fontSize * 0.1;
  const frame = FrameContext().frame;
  const layout = geometry(font, text, "char", {});
  return (
    <View style={containerStyle(layout())}>
      {readByCheck(font, layout(), text)}
      <Canvas
        style={canvasPlacement(layout(), pad)}
        draw={(context: CanvasRenderingContext2D) => {
          const value = layout();
          const repeats = shift !== 0;
          const colors = repeats ? loopStops(colorsOf()) : colorsOf();
          const radians = (angle * Math.PI) / 180;
          const dx = Math.cos(radians);
          const dy = Math.sin(radians);
          const span = Math.abs(value.width * dx) + Math.abs(value.height * dy);
          if (span === 0) return;
          const travel = repeats ? wrapBy(shift * frame(), span) : 0;
          const along = -span / 2 - travel;
          const length = repeats ? 2 * span : span;
          const centerX = pad + value.width / 2;
          const centerY = pad + value.height / 2;
          const gradient = context.createLinearGradient(
            centerX + dx * along,
            centerY + dy * along,
            centerX + dx * (along + length),
            centerY + dy * (along + length),
          );
          const stops = repeats ? 2 * colors.length : colors.length - 1;
          for (let step = 0; step <= stops; step++) {
            gradient.addColorStop(step / stops, colors[repeats ? step % colors.length : step]);
          }
          setCanvasFont(context, font);
          context.textBaseline = "alphabetic";
          context.fillStyle = gradient;
          for (const unit of value.units) {
            context.fillText(unit.text, pad + unit.x, pad + unit.y + value.ascent);
          }
        }}
      />
    </View>
  );
}

export function HighlightText(props: HighlightTextProps): JSX.Element {
  const component = "HighlightText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const stagger = atLeast(component, "stagger", props.stagger ?? 8, 0);
  const duration = positive(component, "duration", props.duration ?? 14);
  const pad = font.fontSize * 0.14;
  const frame = FrameContext().frame;
  const painted = colored(font, props);
  const layout = geometry(font, text, "word", {});
  const barCache: { unit: TextUnit; width: number; bg: string; style: ViewStyle }[] = [];
  const barStyleAt = (unit: TextUnit, index: number): ViewStyle => {
    const width = (unit.width + pad * 2) * easeOutCubic(clamp01((frame() - delay - index * stagger) / duration));
    const bg = props.highlight ?? "#facc15";
    const cached = barCache[index];
    if (cached !== undefined && cached.unit === unit && cached.width === width && cached.bg === bg) {
      return cached.style;
    }
    const next: ViewStyle = {
      position: "absolute",
      left: unit.x - pad,
      top: unit.y + unit.height * 0.14,
      width,
      height: unit.height * 0.72,
      borderRadius: unit.height * 0.2,
      backgroundColor: bg,
    };
    barCache[index] = { unit, width, bg, style: next };
    return next;
  };
  const wordCache: { unit: TextUnit; font: Font; style: TextStyle }[] = [];
  const wordStyleAt = (unit: TextUnit, index: number): TextStyle => {
    const currentFont = painted();
    const cached = wordCache[index];
    if (cached !== undefined && cached.unit === unit && cached.font === currentFont) return cached.style;
    const next = placedStyle(unit, currentFont);
    wordCache[index] = { unit, font: currentFont, style: next };
    return next;
  };
  return (
    <View nativeID={ONE_TEXT} style={containerStyle(layout())}>
      <View style={FILL}>
        {inked(layout()).map(({ unit, index }) => (
          <View style={barStyleAt(unit, index)} />
        ))}
        {inked(layout()).map(({ unit, index }) => (
          <Text style={wordStyleAt(unit, index)}>{unit.text}</Text>
        ))}
      </View>
    </View>
  );
}

type BoxRow = { left: number; right: number };

function levelled(edges: number[], step: number, outer: (a: number, b: number) => number): number[] {
  const level = [...edges];
  for (let changed = true; changed; ) {
    changed = false;
    for (let row = 1; row < level.length; row++) {
      const above = level[row - 1];
      const below = level[row];
      if (above === below || Math.abs(above - below) >= step) continue;
      level[row - 1] = level[row] = outer(above, below);
      changed = true;
    }
  }
  return level;
}

function boxOutline(rows: BoxRow[], top: number, lineHeight: number, padding: number, radius: number): string {
  const corner = Math.min(radius, lineHeight / 2, ...rows.map((row) => (row.right - row.left) / 2));
  const lefts = levelled(rows.map((row) => row.left), 2 * corner, Math.min);
  const rights = levelled(rows.map((row) => row.right), 2 * corner, Math.max);
  const last = rows.length - 1;
  const bottom = top + rows.length * lineHeight + 2 * padding;
  const turn = (x: number, y: number, clockwise: boolean): string =>
    `A ${corner} ${corner} 0 0 ${clockwise ? 1 : 0} ${x} ${y}`;
  const boundary = (row: number): number => top + padding + row * lineHeight;
  const path = [`M ${lefts[0] + corner} ${top}`, `H ${rights[0] - corner}`, turn(rights[0], top + corner, true)];
  for (let row = 1; row <= last; row++) {
    const step = Math.sign(rights[row] - rights[row - 1]);
    if (step === 0) continue;
    const y = boundary(row);
    path.push(`V ${y - corner}`, turn(rights[row - 1] + step * corner, y, step < 0));
    path.push(`H ${rights[row] - step * corner}`, turn(rights[row], y + corner, step > 0));
  }
  path.push(`V ${bottom - corner}`, turn(rights[last] - corner, bottom, true));
  path.push(`H ${lefts[last] + corner}`, turn(lefts[last], bottom - corner, true));
  for (let row = last; row > 0; row--) {
    const step = Math.sign(lefts[row - 1] - lefts[row]);
    if (step === 0) continue;
    const y = boundary(row);
    path.push(`V ${y + corner}`, turn(lefts[row] + step * corner, y, step > 0));
    path.push(`H ${lefts[row - 1] - step * corner}`, turn(lefts[row - 1], y - corner, step < 0));
  }
  path.push(`V ${top + corner}`, turn(lefts[0] + corner, top, true), "Z");
  return path.join(" ");
}

export function TextBox(props: TextBoxProps): JSX.Element {
  const component = "TextBox";
  const text = content(component, props.text, "text");
  const font = resolveFont(component, props);
  const radius = atLeast(component, "radius", props.radius ?? font.fontSize * 0.3, 0);
  const padding = atLeast(component, "padding", props.padding ?? font.fontSize * 0.25, 0);
  const background = props.background ?? "rgba(0, 0, 0, 0.8)";
  const measured = useMeasureText({ ...props, text });
  const painted = colored(font, { color: props.color ?? "#ffffff" });
  const shape = computed(() => {
    const { lines, height } = measured();
    const lineHeight = height / Math.max(1, lines.length);
    const widest = lines.reduce((width, line) => Math.max(width, line.width), 0);
    const lean = font.align === "center" ? 0.5 : font.align === "right" ? 1 : 0;
    const placed = lines.map((line, index) => ({
      text: line.text,
      width: line.width,
      left: (widest - line.width) * lean,
      top: padding + index * lineHeight,
    }));
    const outlines: string[] = [];
    let run: BoxRow[] = [];
    let start = 0;
    [...placed, null].forEach((line, index) => {
      if (line !== null && line.text.trim() !== "") {
        if (run.length === 0) start = index;
        run.push({ left: line.left, right: line.left + line.width + 2 * padding });
      } else if (run.length > 0) {
        outlines.push(boxOutline(run, start * lineHeight, lineHeight, padding, radius));
        run = [];
      }
    });
    return { lines: placed, outlines, lineHeight, width: widest + 2 * padding, height: height + 2 * padding };
  });
  return (
    <View nativeID={ONE_TEXT} style={extentStyle(shape().width, shape().height)}>
      <Canvas
        style={{ position: "absolute", left: 0, top: 0, width: shape().width, height: shape().height }}
        draw={(context) => {
          context.fillStyle = background;
          for (const outline of shape().outlines) context.fill(new Path2D(outline));
        }}
      />
      {shape().lines.map((line) => (
        <Text
          style={{
            ...textStyle(painted()),
            position: "absolute",
            left: line.left + padding,
            top: line.top,
            width: line.width + font.fontSize,
            height: shape().lineHeight,
            numberOfLines: 1,
            textAlign: "left",
          }}
        >
          {line.text}
        </Text>
      ))}
    </View>
  );
}

export function UnderlineText(props: UnderlineTextProps): JSX.Element {
  const component = "UnderlineText";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const thickness = positive(component, "thickness", props.thickness ?? font.fontSize * 0.07);
  const offset = finite(component, "offset", props.offset ?? font.fontSize * 0.12);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const stagger = atLeast(component, "stagger", props.stagger ?? 6, 0);
  const duration = positive(component, "duration", props.duration ?? 16);
  const frame = FrameContext().frame;
  const painted = colored(font, props);
  const layout = geometry(font, text, "word", {});
  const wordCache: { unit: TextUnit; font: Font; style: TextStyle }[] = [];
  const wordStyleAt = (unit: TextUnit, index: number): TextStyle => {
    const currentFont = painted();
    const cached = wordCache[index];
    if (cached !== undefined && cached.unit === unit && cached.font === currentFont) return cached.style;
    const next = placedStyle(unit, currentFont);
    wordCache[index] = { unit, font: currentFont, style: next };
    return next;
  };
  const lineCache: { unit: TextUnit; ascent: number; width: number; bg: string; style: ViewStyle }[] = [];
  const lineStyleAt = (unit: TextUnit, index: number): ViewStyle => {
    const ascent = layout().ascent;
    const width = unit.width * easeOutCubic(clamp01((frame() - delay - index * stagger) / duration));
    const bg = props.lineColor ?? "#38bdf8";
    const cached = lineCache[index];
    if (
      cached !== undefined &&
      cached.unit === unit &&
      cached.ascent === ascent &&
      cached.width === width &&
      cached.bg === bg
    ) {
      return cached.style;
    }
    const next: ViewStyle = {
      position: "absolute",
      left: unit.x,
      top: unit.y + ascent + offset,
      width,
      height: thickness,
      borderRadius: thickness / 2,
      backgroundColor: bg,
    };
    lineCache[index] = { unit, ascent, width, bg, style: next };
    return next;
  };
  return (
    <View nativeID={ONE_TEXT} style={containerStyle(layout())}>
      <View style={FILL}>
        {inked(layout()).map(({ unit, index }) => (
          <Text style={wordStyleAt(unit, index)}>{unit.text}</Text>
        ))}
        {inked(layout()).map(({ unit, index }) => (
          <View style={lineStyleAt(unit, index)} />
        ))}
      </View>
    </View>
  );
}

function extentStyle(width: number, height: number): ViewStyle {
  return { position: "relative", width, height };
}

function rollCell(unit: TextUnit, font: () => Font, before: string, after: string, progress: () => number): JSX.Element {
  let lastSlotFont: Font | undefined;
  let lastSlot: TextStyle | undefined;
  const slot = (): TextStyle => {
    const current = font();
    if (lastSlot !== undefined && lastSlotFont === current) return lastSlot;
    lastSlotFont = current;
    lastSlot = placedStyle({ ...unit, x: 0, y: 0 }, current);
    return lastSlot;
  };
  let lastBoxSize = NaN;
  let lastBoxStyle: ViewStyle | undefined;
  const boxStyle = (): ViewStyle => {
    const fontSize = font().fontSize;
    if (lastBoxStyle !== undefined && lastBoxSize === fontSize) return lastBoxStyle;
    lastBoxSize = fontSize;
    lastBoxStyle = {
      position: "absolute",
      left: unit.x,
      top: unit.y,
      width: unit.width + fontSize,
      height: unit.height,
      overflow: "hidden",
    };
    return lastBoxStyle;
  };
  let lastBeforeBase: TextStyle | undefined;
  let lastBeforeProgress = NaN;
  let lastBeforeStyle: TextStyle | undefined;
  const beforeStyle = (): TextStyle => {
    const base = slot();
    const p = progress();
    if (lastBeforeStyle !== undefined && lastBeforeBase === base && lastBeforeProgress === p) return lastBeforeStyle;
    lastBeforeBase = base;
    lastBeforeProgress = p;
    lastBeforeStyle = { ...base, translate: [0, -p * unit.height], opacity: 1 - p };
    return lastBeforeStyle;
  };
  let lastAfterBase: TextStyle | undefined;
  let lastAfterProgress = NaN;
  let lastAfterStyle: TextStyle | undefined;
  const afterStyle = (): TextStyle => {
    const base = slot();
    const p = progress();
    if (lastAfterStyle !== undefined && lastAfterBase === base && lastAfterProgress === p) return lastAfterStyle;
    lastAfterBase = base;
    lastAfterProgress = p;
    lastAfterStyle = { ...base, translate: [0, (1 - p) * unit.height] };
    return lastAfterStyle;
  };
  return (
    <View style={boxStyle()}>
      {before === "" ? null : <Text style={beforeStyle()}>{before}</Text>}
      {after === "" ? null : <Text style={afterStyle()}>{after}</Text>}
    </View>
  );
}

export function RollingText(props: RollingTextProps): JSX.Element {
  const component = "RollingText";
  const from = content(component, props.from, "from");
  const to = content(component, props.to, "to");
  const font = resolveFont(component, props);
  const delay = atLeast(component, "delay", props.delay ?? 0, 0);
  const stagger = atLeast(component, "stagger", props.stagger ?? 2, 0);
  const duration = positive(component, "duration", props.duration ?? 18);
  const frame = FrameContext().frame;
  const painted = colored(font, props);
  const fromLayout = geometry(font, from, "char", {});
  const toLayout = geometry(font, to, "char", {});
  const progressAt = (index: number): number => clamp01((frame() - delay - index * stagger) / duration);
  return (
    <View
      nativeID={ONE_TEXT}
      style={extentStyle(
        Math.max(toLayout().width, fromLayout().width),
        Math.max(toLayout().height, fromLayout().height),
      )}
    >
      <View style={FILL}>
        {toLayout().units.map((unit, index) => {
          const before = fromLayout().units[index]?.text ?? "";
          if (before === unit.text) return <Text style={placedStyle(unit, painted())}>{unit.text}</Text>;
          return rollCell(unit, painted, before, unit.text, () => progressAt(index));
        })}
        {fromLayout().units.map((unit, index) =>
          index < toLayout().units.length ? null : rollCell(unit, painted, unit.text, "", () => progressAt(index)),
        )}
      </View>
    </View>
  );
}

function polyline(points: [number, number][]): PathData {
  if (!Array.isArray(points) || points.length < 2) fail("TextPath", "points needs at least two points");
  for (const [x, y] of points) {
    finite("TextPath", "point x", x);
    finite("TextPath", "point y", y);
  }
  const curves = points.slice(1).map(([x, y], index) => {
    const [px, py] = points[index];
    if (x === px && y === py) fail("TextPath", `points ${index} and ${index + 1} are the same point`);
    return lineCurve(px, py, x, y);
  });
  return [{ x: points[0][0], y: points[0][1], curves, closed: false }];
}

function trackOf(props: TextPathProps): { data: PathData; length: number } {
  const { points, d } = props;
  if ((points === undefined) === (d === undefined)) fail("TextPath", "give either points or d, one of the two");
  const data = d === undefined ? polyline(points as [number, number][]) : typeof d === "string" ? parsePath(d) : d;
  const length = pathLength(data);
  const awaitingAnswer = Array.isArray(d) && d.length === 0;
  if (!(length > 0) && !awaitingAnswer) fail("TextPath", "d must trace a path with length");
  return { data, length };
}

function checkOnPath(value: TextLayout, length: number, offset: number): void {
  const needed = offset + value.width;
  if (needed > length) {
    host.post("supermotion:cancel-render", {
      message: `TextPath: the text needs ${needed.toFixed(1)} points of path, but the path is ${length.toFixed(1)} points long`,
    });
  }
}

export function TextPath(props: TextPathProps): JSX.Element {
  const component = "TextPath";
  const text = content(component, props.children);
  const font = resolveFont(component, props);
  const track = computed(() => trackOf(props));
  const width = positive(component, "width", props.width);
  const height = positive(component, "height", props.height);
  const offset = finite(component, "offset", props.offset ?? 0);
  const revealed = (): number => {
    const progress = typeof props.progress === "function" ? props.progress() : (props.progress ?? 1);
    return unitInterval(component, "progress", progress) * track().length;
  };
  const painted = colored(font, props);
  const estimate = estimateLayout(font, text, "char");
  const measured = useKit<TextLayout | null>("text-units", kitArgs(font, text, { by: "char" }), null);
  const placed = (): Placed[] => {
    const { length } = track();
    if (length === 0) return [];
    const answer = measured();
    if (answer !== null) checkOnPath(answer, length, offset);
    return inked(answer ?? estimate);
  };
  const styleCache: {
    font: Font;
    trackData: PathData;
    along: number;
    opacity: number;
    unit: TextUnit;
    style: TextStyle;
  }[] = [];
  const glyphStyleAt = (unit: TextUnit, index: number): TextStyle => {
    const currentFont = painted();
    const trackData = track().data;
    const along = offset + unit.x + unit.width / 2;
    const opacity = along <= revealed() ? 1 : 0;
    const cached = styleCache[index];
    if (
      cached !== undefined &&
      cached.font === currentFont &&
      cached.trackData === trackData &&
      cached.unit === unit &&
      cached.along === along &&
      cached.opacity === opacity
    ) {
      return cached.style;
    }
    const sample = pointAtLength(trackData, along);
    const { angle } = tangentAtLength(trackData, along);
    const boxWidth = unit.width + font.fontSize;
    const next: TextStyle = {
      ...textStyle(currentFont),
      position: "absolute",
      left: sample.x - boxWidth / 2,
      top: sample.y - unit.height / 2,
      width: boxWidth,
      height: unit.height,
      numberOfLines: 1,
      textAlign: "center",
      transform: `rotate(${angle}deg)`,
      opacity,
    };
    styleCache[index] = { font: currentFont, trackData, along, opacity, unit, style: next };
    return next;
  };
  return (
    <View nativeID={ONE_TEXT} style={{ position: "relative", width, height }}>
      {placed().map(({ unit, index }) => (
        <Text style={glyphStyleAt(unit, index)}>{unit.text}</Text>
      ))}
    </View>
  );
}

