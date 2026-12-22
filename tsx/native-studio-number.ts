import { live, type Live } from "./native-studio-theme";

export const COARSE = 10;
export const FINE = 0.1;
const MAX_DECIMALS = 4;
const DEFAULT_DECIMALS = 2;

export type Gesture = { onBegin?: () => void; onEnd?: () => void };

export type NumberSpec = Gesture & {
  value: Live<number | null>;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  factor?: number;
  unit?: string;
  decimals?: number;
  disabled?: Live<boolean>;
};

export function roundTo(value: number, decimals: number): number {
  const scale = 10 ** decimals;
  const rounded = Math.round(value * scale + Math.sign(value) * 1e-9) / scale;
  return rounded === 0 ? 0 : rounded;
}

function decimalsOf(step: number): number {
  for (let decimals = 0; decimals < MAX_DECIMALS; decimals++) {
    if (Math.abs(roundTo(step, decimals) - step) < 1e-9) return decimals;
  }
  return MAX_DECIMALS;
}

export function clampNumber(value: number, min = -Infinity, max = Infinity): number {
  return Math.min(max, Math.max(min, value));
}

const NUMBER = /^(?:\d+(?:[.,]\d*)?|[.,]\d+)/;
const UNIT = /^(?:px|deg|°|×|x|fps|fr|f|ms|s|dB|db)(?![a-z])/i;

class Entry {
  private rest: string;
  constructor(text: string, private readonly percentOf: number | null) {
    this.rest = text;
  }

  private take(symbols: string): string | null {
    this.rest = this.rest.trimStart();
    const next = this.rest[0];
    if (next === undefined || !symbols.includes(next)) return null;
    this.rest = this.rest.slice(1);
    return next;
  }

  done(): boolean {
    return this.rest.trim() === "";
  }

  sum(): number {
    let total = this.product();
    for (let sign = this.take("+-"); sign !== null; sign = this.take("+-")) {
      const next = this.product();
      total = sign === "+" ? total + next : total - next;
    }
    return total;
  }

  private product(): number {
    let total = this.factor();
    for (let sign = this.take("*/"); sign !== null; sign = this.take("*/")) {
      const next = this.factor();
      total = sign === "*" ? total * next : total / next;
    }
    return total;
  }

  private factor(): number {
    const sign = this.take("+-");
    if (sign !== null) return sign === "-" ? -this.factor() : this.factor();
    if (this.take("(") !== null) {
      const inner = this.sum();
      return this.take(")") === null ? NaN : inner;
    }
    const digits = NUMBER.exec(this.rest.trimStart());
    if (digits === null) return NaN;
    this.rest = this.rest.trimStart().slice(digits[0].length);
    const value = Number(digits[0].replace(",", "."));
    if (this.take("%") !== null) return this.percentOf === null ? value : (value / 100) * this.percentOf;
    this.rest = this.rest.trimStart().replace(UNIT, "");
    return value;
  }
}

const RELATIVE = /^\s*([+\-*/])=(.*)$/;
const CONTINUED = /^\s*[*/]/;

export function evaluateEntry(text: string, current: number, unit?: string): number | null {
  const relative = RELATIVE.exec(text);
  const body = relative !== null ? relative[2] : CONTINUED.test(text) ? `${current}${text}` : text.replace(/^\s*=/, "");
  const entry = new Entry(body, unit === "%" ? null : current);
  const value = entry.sum();
  if (!entry.done()) return null;
  const result = relative === null ? value : { "+": current + value, "-": current - value, "*": current * value, "/": current / value }[relative[1] as "+" | "-" | "*" | "/"];
  return Number.isFinite(result) ? result : null;
}

export type StepKeys = { shift: boolean; alt: boolean };

function multiplier(keys: StepKeys): number {
  return keys.shift ? COARSE : keys.alt ? FINE : 1;
}

export type NumberModel = {
  shown: () => number | null;
  text: () => string;
  disabled: () => boolean;
  current: () => number | null;
  stepped: (from: number, steps: number, keys: StepKeys) => number;
  nudge: (steps: number, keys: StepKeys) => void;
  enter: (text: string) => boolean;
  set: (value: number) => void;
};

export function numberModel(spec: NumberSpec): NumberModel {
  const factor = () => spec.factor ?? 1;
  const step = () => spec.step ?? 1;
  const decimals = () => spec.decimals ?? Math.max(DEFAULT_DECIMALS, decimalsOf(step() * factor()));
  const current = (): number | null => live<number | null>(spec.value);
  const set = (value: number): void => {
    const next = clampNumber(value, spec.min, spec.max);
    if (next !== current()) spec.onChange(next);
  };
  const shown = (): number | null => {
    const value = current();
    return value === null ? null : roundTo(value * factor(), decimals());
  };
  const stepped = (from: number, steps: number, keys: StepKeys): number => {
    const grid = decimalsOf(step() * (keys.alt ? FINE : 1));
    return clampNumber(roundTo(from + steps * step() * multiplier(keys), Math.max(grid, decimalsOf(from))), spec.min, spec.max);
  };
  return {
    shown,
    text: () => {
      const value = shown();
      return value === null ? "" : String(value);
    },
    disabled: () => live(spec.disabled ?? false),
    set,
    current,
    stepped,
    nudge: (steps, keys) => {
      const value = current();
      if (value !== null) set(stepped(value, steps, keys));
    },
    enter: (text) => {
      const entered = evaluateEntry(text, shown() ?? 0, spec.unit);
      if (entered === null) return false;
      if (entered !== shown()) set(roundTo(entered / factor(), MAX_DECIMALS + decimalsOf(1 / factor())));
      return true;
    },
  };
}
