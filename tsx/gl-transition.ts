import { GL_TRANSITIONS } from "./gl-transitions";
import type { TransitionShader } from "./transitions";
import { checkShaderValue, type ShaderParam } from "./wgsl";

type Table = typeof GL_TRANSITIONS;

export type GlTransitionName = keyof Table;

type ValueOf<Kind> = Kind extends "number" | "integer"
  ? number
  : Kind extends "boolean"
    ? boolean
    : Kind extends "color"
      ? string | readonly number[]
      : readonly number[];

export type GlTransitionParams<Name extends GlTransitionName> = {
  readonly [Key in keyof Table[Name]["params"]]?: Table[Name]["params"][Key] extends { readonly kind: infer Kind }
    ? ValueOf<Kind>
    : never;
};

type Param = {
  readonly kind: "number" | "integer" | "boolean" | "color" | "vector" | "integers";
  readonly value: number | boolean | readonly number[];
  readonly min?: number;
  readonly max?: number;
};

type Entry = {
  readonly author: string;
  readonly licence: string;
  readonly params: Readonly<Record<string, Param>>;
  readonly source: string;
};

const SCENES = `fn gl_premultiplied(c: vec4f) -> vec4f {
  return vec4f(c.rgb * c.a, c.a);
}
fn gl_from(uv: vec2f) -> vec4f {
  return gl_premultiplied(sample_from(clamp(uv, vec2f(0.0), vec2f(1.0))));
}
fn gl_to(uv: vec2f) -> vec4f {
  let at = clamp(uv, vec2f(0.0), vec2f(1.0));
  let scene = gl_premultiplied(sample_to(at));
  if (scene.a >= 1.0) {
    return scene;
  }
  return scene + gl_from(at) * (1.0 - scene.a);
}
fn shade(uv: vec2f) -> vec4f {
  var at = vec2f(uv.x, 1.0 - uv.y);
  var c: vec4f;
  if (nsh.progress <= 0.0) {
    c = gl_from(uv);
  } else if (nsh.progress >= 1.0) {
    c = gl_to(uv);
  } else {
    c = transition(&at);
  }
  let alpha = max(c.a, gl_from(uv).a);
  return vec4f(c.rgb / max(alpha, 0.0001), alpha);
}
`;

function distance(a: string, b: string): number {
  let row = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const next = [i];
    for (let j = 1; j <= b.length; j++) {
      next.push(Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1)));
    }
    row = next;
  }
  return row[b.length];
}

function nearest(input: string, known: readonly string[]): string {
  const typed = input.toLowerCase().replace(/[^a-z0-9]/g, "");
  const far = (name: string): number => {
    const lower = name.toLowerCase();
    return typed.length > 3 && (lower.includes(typed) || typed.includes(lower)) ? 0.5 : distance(typed, lower);
  };
  return known.reduce((best, name) => (far(name) < far(best) ? name : best));
}

function own(table: object, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(table, key);
}

function checked(label: string, param: Param, value: unknown): ShaderParam {
  const { kind, min = -Infinity, max = Infinity } = param;
  if (kind === "boolean") {
    if (typeof value !== "boolean") throw new Error(`${label} must be true or false, not ${String(value)}`);
    return value ? 1 : 0;
  }
  if (kind === "number" || kind === "integer") {
    const fits = typeof value === "number" && value >= min && value <= max;
    if (!fits || !Number.isFinite(value) || (kind === "integer" && !Number.isInteger(value))) {
      const range = param.min !== undefined && param.max !== undefined ? ` from ${min} to ${max}` : "";
      throw new Error(`${label} must be ${kind === "integer" ? "a whole number" : "a number"}${range}, not ${String(value)}`);
    }
    return value;
  }
  if (kind === "color" && typeof value === "string") {
    checkShaderValue(label, value);
    return value;
  }
  const { length } = param.value as readonly number[];
  const whole = kind === "integers";
  const numbers = Array.isArray(value) && value.length === length;
  if (!numbers || !value.every((n) => (whole ? Number.isInteger(n) && n > 0 : Number.isFinite(n)))) {
    const list = `a list of ${length} ${whole ? "whole numbers above 0" : "numbers"}`;
    throw new Error(`${label} must be ${kind === "color" ? "a color or " : ""}${list}, not ${String(value)}`);
  }
  return value;
}

export function glTransition<Name extends GlTransitionName>(
  name: Name,
  params: GlTransitionParams<Name> = {},
): TransitionShader {
  if (!own(GL_TRANSITIONS, name)) {
    const names = Object.keys(GL_TRANSITIONS);
    throw new Error(`glTransition: there is no "${String(name)}"; the nearest name is "${nearest(String(name), names)}"`);
  }
  const entry: Entry = GL_TRANSITIONS[name];
  const known = Object.keys(entry.params);
  for (const key of Object.keys(params)) {
    if (own(entry.params, key)) continue;
    const hint = known.length === 0 ? "it takes none" : `the nearest is "${nearest(key, known)}"`;
    throw new Error(`glTransition: "${name}" has no param "${key}"; ${hint}`);
  }
  const given = params as Readonly<Record<string, unknown>>;
  const values = Object.entries(entry.params).map(([key, param]) => [
    key,
    checked(`glTransition: "${name}" param "${key}"`, param, given[key] ?? param.value),
  ]);
  return {
    name,
    source: `${entry.source}${SCENES}`,
    params: Object.fromEntries(values),
    author: entry.author,
    licence: entry.licence,
  };
}
