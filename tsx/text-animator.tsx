import { computed, Text, View, type JSX, type TextStyle } from "nsh";

import { interpolateColors } from "./color";
import { FrameContext } from "./host";
import { Easing, hashSeed } from "./math";
import { createRandom, wiggle } from "./noise";
import { measureTextUnits } from "./text";
import {
  containerStyle,
  content,
  fail,
  finite,
  inked,
  ONE_TEXT,
  placedStyle,
  positive,
  resolveFont,
  textBy,
  type Font,
  type Placed,
  type TextBy,
  type TextFont,
} from "./text-layout";

export type TextSelector = (index: number, total: number, frame: number) => number;

const rangeShapes = ["square", "ramp-up", "ramp-down", "triangle", "round", "smooth"] as const;

export type RangeShape = (typeof rangeShapes)[number];

export type RangeSelectorOptions = {
  start?: number | (() => number);
  end?: number | (() => number);
  shape?: RangeShape;
  smoothness?: number | (() => number);
  easeHigh?: number;
  easeLow?: number;
  random?: number;
};

export type WigglySelectorOptions = { frequency?: number; seed?: number };

type Axes = Record<string, number>;

export type TextChange = {
  x?: number;
  y?: number;
  rotate?: number;
  scale?: number;
  opacity?: number;
  color?: string;
  tracking?: number;
  wordSpacing?: number;
  axes?: Axes;
};

export type TextAnimatorProps = TextFont & {
  children: string;
  by?: TextBy;
  selectors: TextSelector[];
  change: TextChange;
  axes?: Axes;
};

type Weighted = Placed & { weight: number; shift: number };

const CHANGES = ["x", "y", "rotate", "scale", "opacity", "color", "tracking", "wordSpacing", "axes"] as const;

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function coverage(shape: RangeShape, index: number, from: number, to: number): number {
  const span = to - from;
  const ramp = span > 0 ? clamp01((0.5 + index - from) / span) : index >= to ? 1 : 0;
  if (shape === "ramp-up") return ramp;
  if (shape === "ramp-down") return 1 - ramp;
  if (shape === "square") {
    if (index < Math.floor(from)) return 0;
    return index < from ? clamp01(Math.min(to, 1) - (from - index)) : clamp01(to - index);
  }
  if (span <= 0) return 0;
  const inside = Math.min(span, Math.max(0, index + 0.5 - from));
  if (shape === "triangle") return 1 - Math.abs(2 * ramp - 1);
  if (shape === "round") return Math.sqrt(Math.max(0, 1 - ((2 * inside) / span - 1) ** 2));
  return (1 - Math.cos((2 * Math.PI * inside) / span)) / 2;
}

function easePercent(name: string, value: number): number {
  if (!(value >= -100 && value <= 100)) fail("rangeSelector", `${name} must be from -100 to 100, not ${value}`);
  return value / 100;
}

export function rangeSelector(options: RangeSelectorOptions = {}): TextSelector {
  const component = "rangeSelector";
  const shape = options.shape ?? "square";
  if (!rangeShapes.includes(shape)) fail(component, `shape must be one of ${rangeShapes.join(", ")}, not "${shape}"`);
  const high = easePercent("easeHigh", options.easeHigh ?? 0);
  const low = easePercent("easeLow", options.easeLow ?? 0);
  const ease =
    high === 0 && low === 0
      ? (weight: number) => weight
      : Easing.bezier(Math.max(low, 0), Math.max(-low, 0), 1 - Math.max(high, 0), 1 + Math.min(high, 0));
  const read = (name: string, value: number | (() => number)) =>
    finite(component, name, typeof value === "function" ? value() : value);
  const seed = options.random;
  if (seed !== undefined) createRandom(seed);
  const orders = new Map<number, number[]>();
  const shuffled = (index: number, total: number): number => {
    if (seed === undefined) return index;
    let order = orders.get(total);
    if (order === undefined) {
      order = createRandom(seed).shuffle(Array.from({ length: total }, (_, at) => at));
      orders.set(total, order);
    }
    return order[index];
  };
  return (index, total) => {
    const scale = total / 100;
    const start = read("start", options.start ?? 0) * scale;
    const end = read("end", options.end ?? 100) * scale;
    const eased = ease(coverage(shape, shuffled(index, total), Math.min(start, end), Math.max(start, end)));
    const smoothness = Math.max(read("smoothness", options.smoothness ?? 100) / 100, 1e-8);
    return smoothness === 1 ? eased : clamp01((eased - (0.5 - smoothness / 2)) / smoothness);
  };
}

export function wigglySelector(options: WigglySelectorOptions = {}): TextSelector {
  const component = "wigglySelector";
  const frequency = positive(component, "frequency", options.frequency ?? 0.05);
  const seed = options.seed ?? 0;
  if (!Number.isInteger(seed) || seed < 0) fail(component, `seed must be a whole number from 0, not ${seed}`);
  return (index, _total, frame) => clamp01((wiggle(frame, { freq: frequency, seed: hashSeed(`${seed}:${index}`) }) + 1) / 2);
}

function checkAxes(name: string, axes: Axes): void {
  const component = "TextAnimator";
  for (const [tag, value] of Object.entries(axes)) {
    if (!/^[ !#-&(-~]{4}$/.test(tag)) fail(component, `${name}.${tag} is not a four-character axis tag`);
    finite(component, `${name}.${tag}`, value);
  }
}

function axisSettings(axes: Axes): string {
  // why: NSH keeps every distinct fontVariationSettings string for the life of the process.
  const rounded = (value: number) => Math.round(value * 100) / 100;
  return Object.keys(axes)
    .sort()
    .map((tag) => `"${tag}" ${rounded(axes[tag])}`)
    .join(", ") || "normal";
}

function checkChange(change: TextChange, color: string | undefined, rest: Axes): TextChange {
  const component = "TextAnimator";
  for (const [name, value] of Object.entries(change)) {
    if (!(CHANGES as readonly string[]).includes(name)) {
      fail(component, `change.${name} is unknown; use ${CHANGES.join(", ")}`);
    }
    if (name !== "color" && name !== "axes") finite(component, `change.${name}`, value as number);
  }
  const axes = change.axes ?? {};
  checkAxes("change.axes", axes);
  const startless = Object.keys(axes).find((tag) => tag !== "wght" && !(tag in rest));
  if (startless !== undefined) {
    fail(component, `change.axes.${startless} needs the axes prop to name its starting value`);
  }
  if (change.color !== undefined && color === undefined) fail(component, "change.color needs the color prop to start from");
  return change;
}

function weigh(selectors: TextSelector[], index: number, total: number, frame: number): number {
  return selectors.reduce((product, select) => {
    const weight = select(index, total, frame);
    if (!(weight >= 0 && weight <= 1)) fail("TextAnimator", `a selector weight must be from 0 to 1, not ${weight}`);
    return product * weight;
  }, 1);
}

function place(by: TextBy, units: Placed[], selectors: TextSelector[], change: TextChange, frame: number): Weighted[] {
  let shift = 0;
  return units.map((placed, position) => {
    const weight = weigh(selectors, position, units.length, frame);
    const previous = units[position - 1];
    if (previous === undefined || previous.unit.line !== placed.unit.line) shift = 0;
    else {
      const gap = placed.index - previous.index;
      const newWord = by === "word" || gap > 1;
      shift += ((change.tracking ?? 0) * gap + (newWord ? (change.wordSpacing ?? 0) : 0)) * weight;
    }
    return { ...placed, weight, shift };
  });
}

function posed(item: Weighted, font: Font, change: TextChange, rest: Axes): TextStyle {
  const { unit, weight, shift } = item;
  const style: TextStyle = {
    ...placedStyle(unit, font),
    opacity: clamp01(1 + (change.opacity ?? 0) * weight),
    translate: [(change.x ?? 0) * weight + shift, (change.y ?? 0) * weight],
  };
  const rotate = (change.rotate ?? 0) * weight;
  const scale = 1 + (change.scale ?? 0) * weight;
  if (rotate !== 0 || scale !== 1) {
    style.transform = `rotate(${rotate}deg) scale(${scale})`;
    style.transformOrigin = `${unit.width / 2}px ${unit.height / 2}px`;
  }
  if (change.color !== undefined && weight > 0) {
    style.color = interpolateColors(weight, [0, 1], [font.color!, change.color]);
  }
  if (change.axes !== undefined) {
    const posedAxes = { ...rest };
    for (const [tag, added] of Object.entries(change.axes)) {
      posedAxes[tag] = (rest[tag] ?? font.fontWeight) + added * weight;
    }
    style.fontVariationSettings = axisSettings(posedAxes);
  }
  return style;
}

export function TextAnimator(props: TextAnimatorProps): JSX.Element {
  const component = "TextAnimator";
  const text = content(component, props.children);
  const rest = props.axes ?? {};
  checkAxes("axes", rest);
  const font: Font = resolveFont(component, props);
  if (props.axes !== undefined) font.fontVariationSettings = axisSettings(rest);
  const by = textBy(component, props.by ?? "char");
  if (!Array.isArray(props.selectors) || props.selectors.length === 0) {
    fail(component, "selectors must be a list with at least one selector");
  }
  const layout = measureTextUnits(component, props, text, by, font.fontVariationSettings);
  const frame = FrameContext().frame;
  let lastColor: string | undefined = props.color;
  let paintedFont: Font = { ...font, color: lastColor };
  const painted = (): Font => {
    const color = props.color;
    if (color !== lastColor) {
      lastColor = color;
      paintedFont = { ...font, color };
    }
    return paintedFont;
  };
  const change = computed(() => checkChange(props.change, props.color, rest));
  const weighted = computed(() => place(layout().by, inked(layout()), props.selectors, change(), frame()));
  const styleCache: {
    unit: Weighted["unit"];
    weight: number;
    shift: number;
    change: TextChange;
    font: Font;
    style: TextStyle;
  }[] = [];
  const styleAt = (position: number): TextStyle => {
    const item = weighted()[position];
    const currentChange = change();
    const currentFont = painted();
    const cached = styleCache[position];
    if (
      cached !== undefined &&
      cached.unit === item.unit &&
      cached.weight === item.weight &&
      cached.shift === item.shift &&
      cached.change === currentChange &&
      cached.font === currentFont
    ) {
      return cached.style;
    }
    const next = posed(item, currentFont, currentChange, rest);
    styleCache[position] = {
      unit: item.unit,
      weight: item.weight,
      shift: item.shift,
      change: currentChange,
      font: currentFont,
      style: next,
    };
    return next;
  };
  return (
    <View nativeID={ONE_TEXT} style={containerStyle(layout())}>
      {inked(layout()).map((_, position) => (
        <Text style={styleAt(position)}>{weighted()[position].unit.text}</Text>
      ))}
    </View>
  );
}
