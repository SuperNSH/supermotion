import { parseColor } from "./color-parse";
import { send } from "./host";

export type ShaderParam = number | string | readonly (number | string | readonly number[])[];

export function checkShaderValue(label: string, value: unknown): void {
  if (typeof value === "string") {
    parseColor(value, label);
    return;
  }
  const parts: readonly unknown[] = Array.isArray(value) ? value : [value];
  const valid = parts.length > 0 && parts.every((part) =>
    Array.isArray(part) ? part.every((n) => Number.isFinite(n)) : typeof part === "string" || Number.isFinite(part),
  );
  if (!valid) throw new Error(`${label} must be a finite number, a color or a list of numbers, got ${String(value)}`);
}

export function checkWgsl(who: string, source: string, values?: Readonly<Record<string, unknown>>): void {
  send("supermotion:wgsl-check", { who, source, values });
}

export function blankWgslComments(source: string): string {
  let out = "";
  let depth = 0;
  for (let at = 0; at < source.length; at++) {
    const pair = source.slice(at, at + 2);
    if (depth === 0 && pair === "//") {
      const end = source.indexOf("\n", at);
      const stop = end < 0 ? source.length : end;
      out += " ".repeat(stop - at);
      at = stop - 1;
    } else if (pair === "/*" || (depth > 0 && pair === "*/")) {
      depth += pair === "/*" ? 1 : -1;
      out += "  ";
      at++;
    } else {
      out += depth > 0 && source[at] !== "\n" ? " " : source[at];
    }
  }
  return out;
}

export function smearWgsl(name: string): string {
  return `
fn ${name}(uv: vec2f, offset: vec2f) -> vec4f {
  var sum = vec4f(0.0);
  var weight = 0.0;
  let taps = i32(clamp(length(offset * nsh.size) * 0.5, 8.0, 128.0));
  for (var i = -taps; i <= taps; i++) {
    let d = f32(i) / f32(taps);
    let w = exp(-2.0 * d * d);
    let c = sample_content(clamp(uv + offset * d, vec2f(0.0), vec2f(1.0)));
    sum += vec4f(c.rgb * c.a, c.a) * w;
    weight += w;
  }
  if (sum.a <= 0.0) {
    return vec4f(0.0);
  }
  return vec4f(sum.rgb / sum.a, sum.a / weight);
}
`;
}

export function leakWgsl(name: string): string {
  return `
fn ${name}(rgb: vec3f, uv: vec2f, origin: vec2f, color: vec3f, intensity: f32, spread: f32) -> vec3f {
  let p = (uv - origin) * vec2f(nsh.size.x / nsh.size.y, 1.0);
  let leak = clamp(color * exp(-dot(p, p) * spread) * intensity, vec3f(0.0), vec3f(1.0));
  return vec3f(1.0) - (vec3f(1.0) - rgb) * (vec3f(1.0) - leak);
}
`;
}
