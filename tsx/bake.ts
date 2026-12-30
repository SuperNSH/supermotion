import { context, effect, untracked } from "nsh";
import { bakeRequest, bakedByName, isLive, send, type BakedData, type BakeEvent } from "./host";
import { useKit } from "./kit";
import type { Baked3D, BakedIndices3D, BakedInstances3D, BakedPoints3D, ColorInput3D, Instances3D } from "./three";

export type { BakeEvent };

export type BakeSpec = { kind: string; [field: string]: unknown };

export type BakeSpecs = Record<string, BakeSpec>;

export type BakeRows = (at: number) => (number[] | null)[];

type TrackNumbers = {
  frames: number;
  items: number;
  channels: number;
  pose: boolean;
  start: number[] | null;
  values: Float32Array;
};

type TrackWire = Omit<TrackNumbers, "values"> & { values: string };

function decodeTrack(wire: TrackWire): TrackNumbers {
  const bytes = Buffer.from(wire.values, "base64");
  const values =
    bytes.byteOffset % 4 === 0
      ? new Float32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength >> 2)
      : new Float32Array(bytes.slice().buffer);
  return { ...wire, values };
}

export type BakeHandle = {
  ready: boolean;
  frames: number;
  count: (track: string) => number;
  names: (track: string) => string[];
  events: (filter?: { kind?: string }) => BakeEvent[];
  instances: (track: string, at: number, options?: { colors?: ColorInput3D[] }) => Instances3D | BakedInstances3D;
  transform: (track: string, item: number, at: number) => Baked3D | null;
  image: (track: string, at: number) => string;
  useTrack: (track: string) => BakeRows;
  points: (track: string, at: number) => BakedPoints3D | null;
  indices: (track: string) => BakedIndices3D | null;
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
  useTrack: () => () => [],
  points: () => null,
  indices: () => null,
};

function rowsAt(data: TrackNumbers, at: number): (number[] | null)[] {
  if (!Number.isFinite(at)) throw new Error(`useTrack: at must be a finite number, got ${at}`);
  const { frames, items, channels, pose, start, values } = data;
  const held = Math.min(Math.max(at, 0), frames - 1);
  const frame = Math.floor(held);
  const next = Math.min(frame + 1, frames - 1);
  const t = held - frame;
  const rows: (number[] | null)[] = new Array(items);
  for (let item = 0; item < items; item++) {
    if (start !== null && frame < start[item]) {
      rows[item] = null;
      continue;
    }
    const from = (frame * items + item) * channels;
    const row = Array.from(values.subarray(from, from + channels));
    if (t !== 0) {
      const to = (next * items + item) * channels;
      let turned = false;
      if (pose) {
        let dot = 0;
        for (let i = 3; i < channels; i++) dot += row[i] * values[to + i];
        turned = dot < 0;
      }
      for (let i = 0; i < channels; i++) {
        const goal = turned && i >= 3 ? -values[to + i] : values[to + i];
        row[i] += (goal - row[i]) * t;
      }
      if (pose) {
        const length = Math.hypot(row[3], row[4], row[5], row[6]);
        if (length > 0) for (let i = 3; i < 7; i++) row[i] /= length;
      }
    }
    rows[item] = row;
  }
  return rows;
}

function quoted(names: string[]): string {
  return names.length === 0 ? "none" : names.map((name) => `"${name}"`).join(", ");
}

export type LiveBaker = (
  request: { specs: string; fps: number; frames: number },
  done: (bakes: Record<string, BakedData>) => void,
  failed: (message: string) => void,
) => () => void;

let baker: LiveBaker | null = null;

export function setLiveBaker(next: LiveBaker): void {
  baker = next;
}

export function liveBaker(): LiveBaker | null {
  return baker;
}

type LiveBakes = { names: string[]; bakes: Record<string, BakedData> | null };

export const LiveBakeContext = context<LiveBakes | null>(null);

export function bakeFinder(caller: string): (name: string) => BakedData | null {
  const live = isLive() ? LiveBakeContext() : undefined;
  return (name) => {
    if (live === null) return null;
    const names = live === undefined ? Object.keys(bakedByName()) : live.names;
    if (!names.includes(name)) {
      throw new Error(`${caller}: no bake named "${name}"; this composition declares ${quoted(names)}`);
    }
    const declared = live === undefined ? bakedByName() : live.bakes;
    return declared === null ? null : declared[name];
  };
}

export function useBake(name: string): BakeHandle {
  return bakeNamed(name, isLive() ? LiveBakeContext() : undefined);
}

export function bakeNamed(name: string, live: LiveBakes | null | undefined): BakeHandle {
  if (live === null) return NOT_READY;
  const names = live === undefined ? Object.keys(bakedByName()) : live.names;
  if (!names.includes(name)) {
    throw new Error(`useBake: no bake named "${name}"; this composition declares ${quoted(names)}`);
  }
  const declared = live === undefined ? bakedByName() : live.bakes;
  if (declared === null) return NOT_READY;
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
    useTrack: (wanted) => {
      const answer = useKit<TrackWire | null>("bake-track", { key: bake.key, track: track(wanted).name }, null);
      let decoded: { wire: TrackWire; data: TrackNumbers } | undefined;
      return (at) => {
        const wire = answer();
        if (wire === null) return [];
        if (decoded?.wire !== wire) decoded = { wire, data: decodeTrack(wire) };
        return rowsAt(decoded.data, at);
      };
    },
    points: (wanted, at) => ({ baked: { key: bake.key, track: track(wanted).name, at } }),
    indices: (wanted) => ({ baked: { key: bake.key, track: track(wanted).name } }),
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

export class BakePending extends Error {
  readonly settled: Promise<void>;

  constructor(message: string, settled: Promise<void>) {
    super(message);
    this.settled = settled;
  }
}

type CheckedBakes = { specs: BakeSpecs } | { error: string } | { pending: Promise<void> } | null;

export function checkedBakes(id: string, specs: () => BakeSpecs | null): CheckedBakes {
  let declared: BakeSpecs | null;
  try {
    declared = specs();
  } catch (reason) {
    if (reason instanceof BakePending) return { pending: reason.settled };
    const why = reason instanceof Error ? reason.message : String(reason);
    return { error: `bakes of "${id}" failed: ${why}` };
  }
  if (declared === null) return null;
  try {
    for (const [name, spec] of Object.entries(declared)) checkPlain(name, "", spec);
  } catch (reason) {
    return { error: (reason as Error).message };
  }
  return { specs: declared };
}

export function declareBakes(id: string, specs: () => BakeSpecs | null): void {
  const answer = (): void => {
    const checked = checkedBakes(id, specs);
    if (checked === null) return;
    if ("pending" in checked) void checked.pending.then(() => untracked(answer));
    else send("supermotion:bake-spec", { id, ...checked });
  };
  effect(() => {
    if (bakeRequest() === id) untracked(answer);
  });
}
