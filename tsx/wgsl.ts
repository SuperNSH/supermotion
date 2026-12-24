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

export function checkWgsl(who: string, source: string): void {
  send("supermotion:wgsl-check", { who, source });
}
