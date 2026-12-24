export type SfxName = "whoosh" | "impact" | "tick" | "click" | "pop" | "ding" | "riser" | "braam";

export type SfxOptions = { seed?: number; seconds?: number };

export function sfx(name: SfxName, options: SfxOptions = {}): string {
  const length = options.seconds === undefined ? "" : `&seconds=${options.seconds}`;
  return `sfx:${name}?seed=${options.seed ?? 0}${length}`;
}
