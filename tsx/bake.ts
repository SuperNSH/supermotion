import { effect, untracked } from "nsh";
import { bakeRequest, bakedByName, isLive, send, type BakeEvent } from "./host";
import type { Baked3D, BakedInstances3D, ColorInput3D, Instances3D } from "./three";

export type { BakeEvent };

export type BakeSpec = { kind: string; [field: string]: unknown };

export type BakeSpecs = Record<string, BakeSpec>;

export type BakeHandle = {
  ready: boolean;
  frames: number;
  count: (track: string) => number;
  names: (track: string) => string[];
  events: (filter?: { kind?: string }) => BakeEvent[];
  instances: (track: string, at: number, options?: { colors?: ColorInput3D[] }) => Instances3D | BakedInstances3D;
  transform: (track: string, item: number, at: number) => Baked3D | null;
  image: (track: string, at: number) => string;
};

const BLANK = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=";

const NOT_READY: BakeHandle = {
  ready: false,
  frames: 0,
  count: () => 0,
  names: () => [],
  events: () => [],
  instances: () => ({ matrices: [] }),
  transform: () => null,
  image: () => BLANK,
};

function quoted(names: string[]): string {
  return names.length === 0 ? "none" : names.map((name) => `"${name}"`).join(", ");
}

export function useBake(name: string): BakeHandle {
  if (isLive()) return NOT_READY;
  const declared = bakedByName();
  const names = Object.keys(declared);
  if (!names.includes(name)) {
    throw new Error(`useBake: no bake named "${name}"; this composition declares ${quoted(names)}`);
  }
  const bake = declared[name];
  const track = (wanted: string) => {
    const found = bake.tracks.find((item) => item.name === wanted);
    if (found === undefined) {
      throw new Error(`bake "${name}": no track "${wanted}"; it has ${quoted(bake.tracks.map((item) => item.name))}`);
    }
    return found;
  };
  return {
    ready: true,
    frames: bake.frames,
    count: (wanted) => track(wanted).items,
    names: (wanted) => track(wanted).names.slice(),
    events: (filter) => bake.events.filter((event) => filter?.kind === undefined || event.kind === filter.kind),
    instances: (wanted, at, options) => ({
      baked: { key: bake.key, track: track(wanted).name, at },
      colors: options?.colors,
    }),
    transform: (wanted, item, at) => ({ key: bake.key, track: track(wanted).name, item, at }),
    image: (wanted, at) => {
      const found = track(wanted);
      if (found.type !== "grid") {
        throw new Error(`bake "${name}": track "${wanted}" holds ${found.type === "pose" ? "poses" : found.type}, not a grid`);
      }
      if (!Number.isFinite(at)) {
        throw new Error(`bake "${name}": image frame must be a finite number, got ${at}`);
      }
      return `asset:/.supermotion-bake/${bake.key}/${at}/${found.name}`;
    },
  };
}

function checkPlain(bake: string, path: string, value: unknown): void {
  const refuse = (why: string) => {
    throw new Error(`bake "${bake}": ${path === "" ? "its spec" : path} ${why}`);
  };
  if (value === null || typeof value === "string" || typeof value === "boolean") return;
  if (typeof value === "number") {
    if (!Number.isFinite(value)) refuse(`is ${value}; a bake takes finite numbers only`);
    return;
  }
  if (typeof value === "function") refuse("is a function; a bake takes plain data only");
  if (Array.isArray(value)) {
    value.forEach((item, index) => checkPlain(bake, `${path}[${index}]`, item));
    return;
  }
  if (typeof value !== "object") refuse("is not plain data");
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== Object.prototype && prototype !== null) refuse("is not plain data");
  for (const [key, item] of Object.entries(value as object)) {
    if (item !== undefined) checkPlain(bake, path === "" ? key : `${path}.${key}`, item);
  }
}

export function declareBakes(id: string, specs: () => BakeSpecs | null): void {
  const answer = () => {
    let declared: BakeSpecs | null;
    try {
      declared = specs();
    } catch (reason) {
      const why = reason instanceof Error ? reason.message : String(reason);
      send("supermotion:bake-spec", { id, error: `bakes of "${id}" failed: ${why}` });
      return;
    }
    if (declared === null) return;
    try {
      for (const [name, spec] of Object.entries(declared)) checkPlain(name, "", spec);
    } catch (reason) {
      send("supermotion:bake-spec", { id, error: (reason as Error).message });
      return;
    }
    send("supermotion:bake-spec", { id, specs: declared });
  };
  effect(() => {
    if (bakeRequest() === id) untracked(answer);
  });
}
