import { context, host, signal, untracked, type AnimatedNode, type JSX } from "nsh";
import type { BakeSpecs } from "./bake";
import type { SchemaType } from "./schema";

export type FrameInfo = {
  frame: () => number;
  start: number;
  end: number;
  rate: number;
  trimBefore: number;
  toAbsolute: (localFrame: number) => number;
  animated?: AnimatedNode;
  looped: boolean;
  loop?: LoopSpan;
  depth?: number;
  visibleFrom?: number;
  nonAffine?: boolean;
};

export type LoopSpan = {
  length: number;
  times: number;
  start: number;
  shownFrom: number;
  end: number;
  at: number;
  to: number;
};

export function loopSpan(parent: FrameInfo, durationInFrames: number, times: number): LoopSpan | undefined {
  if (parent.looped) return undefined;
  const length = durationInFrames / parent.rate;
  return {
    length,
    times,
    start: parent.start - parent.trimBefore / parent.rate,
    shownFrom: Math.max(parent.start, parent.visibleFrom ?? 0),
    end: parent.end,
    at: 0,
    to: length,
  };
}

export function narrowLoop(
  parent: FrameInfo,
  start: number,
  durationInFrames: number | undefined,
): LoopSpan | undefined {
  const loop = parent.loop;
  if (loop === undefined) return undefined;
  const at = start - loop.start;
  const to = durationInFrames === undefined ? loop.to : Math.min(loop.to, at + durationInFrames / parent.rate);
  return { ...loop, at, to };
}

export function checkRange(component: string, prop: string, value: number, min: number, max: number): number {
  if (!Number.isFinite(value) || value < min || value > max) {
    const range =
      max === Number.MAX_SAFE_INTEGER ? `a finite number of ${min} or more` : `a finite number from ${min} to ${max}`;
    throw new Error(`${component}: ${prop} must be ${range}, got ${value}`);
  }
  return value;
}

export type VideoConfig = {
  width: number;
  height: number;
  fps: number;
  durationInFrames: number;
};

export const DEFAULT_CONFIG: VideoConfig = { width: 1920, height: 1080, fps: 30, durationInFrames: 0 };

const currentFrame = signal(0);
const selected = signal<string | null>(null);
const driverProps = signal<Record<string, unknown> | null>(null);

host.on("supermotion:frame", (value: unknown) => {
  const at = Number(value);
  try {
    currentFrame.set(at);
  } catch (error) {
    if (Number.isInteger(at)) throw error;
    currentFrame.set(Math.floor(at));
  }
});
host.on("supermotion:select", (value: unknown) => {
  selected.set(String(value));
});
host.on("supermotion:props", (value: unknown) => {
  driverProps.set(value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : null);
});

const resolveRequested = signal<string | null>(null);
host.on("supermotion:resolve", (value: unknown) => {
  resolveRequested.set(String(value));
});
export const resolveRequest = resolveRequested;

export type BakeEvent = {
  frame: number;
  sub: number;
  kind: string;
  a: string | null;
  b: string | null;
  strength: number;
  position: [number, number, number];
};

export type BakedData = {
  key: string;
  frames: number;
  tracks: { name: string; type: string; items: number; names: string[] }[];
  events: BakeEvent[];
};

const bakeRequested = signal<string | null>(null);
host.on("supermotion:bake-spec", (value: unknown) => {
  bakeRequested.set(String(value));
});
export const bakeRequest = bakeRequested;

let baked: Record<string, BakedData> = {};
host.on("supermotion:bakes", (value: unknown) => {
  baked = value as Record<string, BakedData>;
});

export function bakedByName(): Record<string, BakedData> {
  return baked;
}

const audioPassGlobal = globalThis as { __superMotionAudioPass?: boolean };
audioPassGlobal.__superMotionAudioPass = false;
let audioPass = false;
host.on("supermotion:audio-pass", (value: unknown) => {
  audioPass = value === true;
  audioPassGlobal.__superMotionAudioPass = audioPass;
});
host.on("supermotion:audio-sweep", (value: unknown) => {
  if (Array.isArray(value) && value.length === 2) {
    const start = Number(value[0]);
    const end = Number(value[1]);
    for (let frame = start; frame < end; frame++) currentFrame.set(frame);
  }
});

export function isAudioPass(): boolean {
  return audioPass;
}

let metadataTokens = 0;

export function nextMetadataToken(): number {
  metadataTokens += 1;
  return metadataTokens;
}

export const selectedComposition = selected;
export const propsOverride = driverProps;
export function absoluteFrame(frame: number): number {
  return frame;
}

let subframeOffset: number | null = null;

export function withSubframe<T>(offset: number, fn: () => T): T {
  const prev = subframeOffset;
  subframeOffset = offset;
  try {
    return fn();
  } finally {
    subframeOffset = prev;
  }
}

export function wholeNumber(value: number): number {
  if (Number.isInteger(value)) return value;
  const at = untracked(currentFrame);
  const offset = at - Math.floor(at) + (subframeOffset ?? 0);
  return offset === 0 ? value : Math.round(value - offset);
}

export const rootFrame: FrameInfo = {
  frame: () => (subframeOffset !== null ? untracked(currentFrame) + subframeOffset : currentFrame()),
  start: 0,
  end: Infinity,
  rate: 1,
  trimBefore: 0,
  toAbsolute: absoluteFrame,
  looped: false,
};
export const FrameContext = context<FrameInfo>(rootFrame);
export const ConfigContext = context<VideoConfig>(DEFAULT_CONFIG);

export type CompositionEntry = {
  id: string;
  width: number;
  height: number;
  fps: number;
  durationInFrames: number;
  background?: string;
  component: (props: Record<string, unknown>) => JSX.Element;
  defaultProps: Record<string, unknown>;
  schema?: SchemaType<unknown>;
  bakes?: (props: Record<string, unknown>, video: VideoConfig) => BakeSpecs;
};

let previewing = false;
let live = false;
let previewView: (() => JSX.Element) | null = null;
const registry = signal<CompositionEntry[]>([]);

export const fpsOverride: number | undefined = (globalThis as { __superMotionFps?: number }).__superMotionFps;

export function enablePreview(): void {
  previewing = true;
  live = true;
}

export function enableLive(): void {
  live = true;
}

export function isLive(): boolean {
  return live;
}

export function isPreview(): boolean {
  return previewing;
}

export type SequenceEntry = {
  name: string | null;
  from: number;
  end: number | null;
  depth: number;
};

const sequences = signal<SequenceEntry[]>([]);

export const previewSequences = sequences;

export function registerSequence(entry: SequenceEntry): void {
  sequences.set([...untracked(() => sequences()), entry]);
}

export function unregisterSequence(entry: SequenceEntry): void {
  const list = untracked(() => sequences());
  if (list.includes(entry)) sequences.set(list.filter((item) => item !== entry));
}

export function setPreviewView(view: () => JSX.Element): void {
  previewView = view;
}

export function previewWindowView(): JSX.Element {
  return previewView === null ? null : previewView();
}

export const previewCompositions = registry;

export function previewOwner(): string | null {
  return registry()[0]?.id ?? null;
}

const firstSeen = new Map<string, number>();

export function registerComposition(entry: CompositionEntry): void {
  if (!firstSeen.has(entry.id)) firstSeen.set(entry.id, firstSeen.size);
  const others = untracked(() => registry()).filter((item) => item.id !== entry.id);
  const list = [...others, entry];
  list.sort((a, b) => (firstSeen.get(a.id) ?? 0) - (firstSeen.get(b.id) ?? 0));
  registry.set(list);
}

export function unregisterComposition(entry: CompositionEntry): void {
  const list = untracked(() => registry());
  if (list.includes(entry)) registry.set(list.filter((item) => item !== entry));
}

function isStudio(): boolean {
  return (globalThis as { __superMotionStudio?: unknown }).__superMotionStudio === true;
}

const STUDIO_POST = "supermotion:studio";

export function postStudio(data: unknown): void {
  if (!isStudio()) return;
  host.post(STUDIO_POST, data);
}

export function send(name: string, data: unknown): void {
  if (isLive()) return;
  try {
    host.post(name, data);
  } catch {
    return;
  }
}
