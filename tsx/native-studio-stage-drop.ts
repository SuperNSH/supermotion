import { signal, untracked, type Point, type Signal } from "nsh";

import type { HostMediaKind, StudioHost } from "./native-studio-host";
import type { StudioStore } from "./native-studio-store";
import { hitsAt, type StageLayer } from "./native-studio-stage-geometry";
import { placementOf } from "./native-studio-stage-view";
import { applyAffine, lockedIn, type StudioKind } from "./native-studio-state";

export type MediaDrop = { kind: "media"; path: string; mediaKind: HostMediaKind };
export type DropTarget = { layer: StageLayer | null; at: Point; replaces: boolean };
export type StageDrop = { target: Signal<DropTarget | null>; over: (value: unknown, at: Point) => void; leave: () => void; drop: (value: unknown, at: Point) => Promise<void> };

const LAYER_KINDS: Partial<Record<HostMediaKind, StudioKind>> = { image: "image", video: "video", audio: "audio", captions: "caption" };
const STILL_SECONDS = 4;
export const REPLACE_ZONE = { width: 108, height: 30 };

export function mediaDrop(value: unknown): MediaDrop | null {
  if (typeof value !== "object" || value === null) return null;
  const drop = value as Partial<Record<string, unknown>>;
  return drop.kind === "media" && typeof drop.path === "string" && LAYER_KINDS[drop.mediaKind as HostMediaKind] !== undefined ? (value as MediaDrop) : null;
}

export function middleOf(item: StageLayer): Point {
  return applyAffine(item.matrix, item.placed.width / 2, item.placed.height / 2);
}

export type DropHost = Pick<StudioHost, "probe" | "captions">;

export function createStageDrop(store: StudioStore, drawn: () => StageLayer[], host: () => DropHost | null): StageDrop {
  const target = signal<DropTarget | null>(null);
  const toComp = (at: Point): Point => {
    const { left, top, scale } = placementOf(store);
    return { x: (at.x - left) / scale, y: (at.y - top) / scale };
  };
  const find = (drop: MediaDrop, at: Point): DropTarget => {
    const point = toComp(at);
    const { scale } = placementOf(store);
    const layer = hitsAt(drawn(), point).find((item) => item.layer.kind === drop.mediaKind && !lockedIn(store.layers(), item.layer)) ?? null;
    const middle = layer === null ? null : middleOf(layer);
    const replaces = middle !== null && Math.abs(middle.x - point.x) * scale <= REPLACE_ZONE.width / 2 && Math.abs(middle.y - point.y) * scale <= REPLACE_ZONE.height / 2;
    return { layer, at: point, replaces };
  };
  return {
    target,
    over: (value, at) => {
      const drop = mediaDrop(value);
      untracked(() => target.set(drop === null || !(placementOf(store).scale > 0) ? null : find(drop, at)));
    },
    leave: () => target.set(null),
    drop: async (value, at) => {
      const drop = mediaDrop(value);
      const found = drop === null || !(untracked(() => placementOf(store).scale) > 0) ? null : untracked(() => find(drop, at));
      target.set(null);
      if (drop === null || found === null) return;
      if (found.replaces && found.layer !== null) {
        store.endGesture();
        store.dispatch({ type: "REPLACE_MEDIA", id: found.layer.layer.id, src: drop.path });
        store.dispatch({ type: "SELECT_LAYER", id: found.layer.layer.id });
        return;
      }
      await addMedia(store, untracked(host), drop, { x: Math.round(found.at.x), y: Math.round(found.at.y) });
    },
  };
}

export async function addMedia(store: StudioStore, host: DropHost | null, drop: MediaDrop, at: Point | null): Promise<void> {
  const kind = LAYER_KINDS[drop.mediaKind];
  const fps = untracked(() => store.comp()?.fps ?? 30);
  if (kind === undefined) return;
  const where = at === null ? {} : { at };
  if (kind === "caption") {
    const cues = host === null ? [] : await host.captions(drop.path, fps).catch(() => []);
    store.endGesture();
    store.dispatch({ type: "ADD_LAYER", kind, ...where, cues, duration: Math.max(1, ...cues.map((cue) => cue.to)) });
    return;
  }
  const info = host === null ? null : await host.probe(drop.path).catch(() => null);
  const size = info?.width !== undefined && info.height !== undefined ? { width: info.width, height: info.height } : undefined;
  const seconds = kind === "image" ? STILL_SECONDS : (info?.seconds ?? STILL_SECONDS);
  store.endGesture();
  store.dispatch({ type: "ADD_LAYER", kind, src: drop.path, ...(size === undefined ? {} : { size }), ...where, duration: Math.max(1, Math.round(seconds * fps)) });
}
