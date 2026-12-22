import { untracked } from "nsh";

import { isTransitionKind, isEasing, DEFAULT_TRANSITION, type StudioEasing, type StudioKind, type StudioLayerPatch, type TransitionKind } from "./native-studio-model";
import type { HostMediaKind } from "./native-studio-host";
import { snapTargets } from "./native-studio-timeline-drag";
import { hitAt, type Point } from "./native-studio-timeline-hit";
import { snapDelta, timeText } from "./native-studio-timeline-math";
import { timelineFormat, timelineSnapping, type Timeline } from "./native-studio-timeline-model";
import { dropPlace, type DropPlace, type LayerRow } from "./native-studio-timeline-rows";

export type MediaDrop = { kind: "media"; path: string; mediaKind: HostMediaKind };
export type TransitionDrop = { kind: "transition"; transition: TransitionKind; duration?: number; easing?: StudioEasing };
export type EffectDrop = { kind: "effect"; patch: StudioLayerPatch };
export type TimelineDrop = MediaDrop | TransitionDrop | EffectDrop;

const LAYER_KINDS: Partial<Record<HostMediaKind, StudioKind>> = { image: "image", video: "video", audio: "audio", captions: "caption" };
const STILL_SECONDS = 4;
const NOTHING_MOVING: ReadonlySet<string> = new Set();

export function timelineDrop(value: unknown): TimelineDrop | null {
  if (typeof value !== "object" || value === null) return null;
  const drop = value as Partial<Record<string, unknown>>;
  if (drop.kind === "media") return typeof drop.path === "string" && LAYER_KINDS[drop.mediaKind as HostMediaKind] !== undefined ? (value as MediaDrop) : null;
  if (drop.kind === "transition") return isTransitionKind(drop.transition) ? (value as TransitionDrop) : null;
  if (drop.kind === "effect") return typeof drop.patch === "object" && drop.patch !== null ? (value as EffectDrop) : null;
  return null;
}

function clipUnder(tl: Timeline, at: Point): LayerRow | null {
  const hit = hitAt(tl, at);
  return hit.zone !== "empty" && hit.row.kind === "layer" && !hit.row.locked ? hit.row : null;
}

function landing(tl: Timeline, at: Point): { frame: number; place: DropPlace; snap: number | null } {
  const wanted = Math.max(0, tl.frameAt(at.x));
  const snap = timelineSnapping() ? snapDelta([wanted], 0, snapTargets(tl, NOTHING_MOVING), tl.px()) : { delta: 0, at: null };
  const place = dropPlace(tl.rows(), tl.store.layers(), at.y + tl.scrollTop(), NOTHING_MOVING) ?? { parent: null, index: 0, y: 0, depth: 0, into: null };
  return { frame: Math.min(tl.duration() - 1, snap.at ?? Math.round(wanted)), place, snap: snap.at };
}

function framesOf(tl: Timeline, drop: MediaDrop): number {
  const info = drop.mediaKind === "video" || drop.mediaKind === "audio" ? tl.strips.info(drop.path) : null;
  if (info?.status === "ready" && info.value.seconds !== undefined) return Math.max(1, Math.round(info.value.seconds * tl.fps()));
  return Math.round(STILL_SECONDS * tl.fps());
}

export function dragOver(tl: Timeline, value: unknown, at: Point): void {
  const drop = timelineDrop(value);
  if (drop === null) return;
  untracked(() => {
    if (drop.kind !== "media") {
      const row = clipUnder(tl, at);
      tl.dropOn.set(row?.layer.id ?? null);
      return;
    }
    const { frame, place, snap } = landing(tl, at);
    tl.drop.set(place);
    tl.snapAt.set(snap);
    tl.ghost.set({ from: frame, duration: Math.min(framesOf(tl, drop), tl.duration() - frame), y: place.y, text: `${drop.path.split("/").at(-1)}  ${timeText(frame, tl.fps(), timelineFormat())}` });
  });
}

export function dragLeave(tl: Timeline): void {
  tl.drop.set(null);
  tl.dropOn.set(null);
  tl.ghost.set(null);
  tl.snapAt.set(null);
}

async function addMedia(tl: Timeline, drop: MediaDrop, frame: number, place: DropPlace): Promise<void> {
  const { store } = tl;
  const kind = LAYER_KINDS[drop.mediaKind];
  if (kind === undefined) return;
  const host = untracked(tl.strips.host);
  const fps = tl.fps();
  const add = { type: "ADD_LAYER", kind, from: frame, index: place.index, parent: place.parent } as const;
  if (kind === "caption") {
    const cues = host === null ? [] : await host.captions(drop.path, fps).catch(() => []);
    store.endGesture();
    store.dispatch({ ...add, cues, duration: Math.max(1, ...cues.map((cue) => cue.to)) });
    return;
  }
  const info = host === null ? null : await host.probe(drop.path).catch(() => null);
  const size = info?.width !== undefined && info.height !== undefined ? { width: info.width, height: info.height } : undefined;
  const seconds = kind === "image" ? STILL_SECONDS : (info?.seconds ?? STILL_SECONDS);
  store.endGesture();
  store.dispatch({ ...add, src: drop.path, size, duration: Math.max(1, Math.round(seconds * fps)) });
}

export async function dropOn(tl: Timeline, value: unknown, at: Point): Promise<void> {
  const drop = timelineDrop(value);
  const { store } = tl;
  dragLeave(tl);
  if (drop === null) return;
  if (drop.kind === "media") {
    const { frame, place } = landing(tl, at);
    dragLeave(tl);
    return addMedia(tl, drop, frame, place);
  }
  const row = clipUnder(tl, at);
  if (row === null) return;
  const { layer } = row;
  store.endGesture();
  if (drop.kind === "effect") return store.dispatch({ type: "UPDATE_LAYER", id: layer.id, patch: drop.patch });
  const middle = tl.x(row.origin + layer.from + layer.duration / 2);
  const wanted = drop.duration ?? Math.min(DEFAULT_TRANSITION, Math.max(1, Math.floor(layer.duration / 2)));
  const easing = isEasing(drop.easing) ? drop.easing : "easeOut";
  store.dispatch({ type: "SET_TRANSITION", id: layer.id, edge: at.x < middle ? "in" : "out", transition: { kind: drop.transition, duration: Math.min(layer.duration, wanted), delay: 0, easing } });
}
