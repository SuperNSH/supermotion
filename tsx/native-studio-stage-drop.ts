import { signal, untracked, type Point, type Signal } from "nsh";

import { addMedia, mediaDrag, reportUnread, type MediaDrag, type MediaHost } from "./native-studio-media-add";
import type { StudioStore } from "./native-studio-store";
import { hitsAt, type StageLayer } from "./native-studio-stage-geometry";
import { placementOf } from "./native-studio-stage-view";
import { applyAffine, lockedIn } from "./native-studio-state";

export type DropTarget = { layer: StageLayer | null; at: Point; replaces: boolean };
export type StageDrop = { target: Signal<DropTarget | null>; over: (value: unknown, at: Point) => void; leave: () => void; drop: (value: unknown, at: Point) => Promise<void> };

export const REPLACE_ZONE = { width: 108, height: 30 };

export function middleOf(item: StageLayer): Point {
  return applyAffine(item.matrix, item.placed.width / 2, item.placed.height / 2);
}

export function createStageDrop(store: StudioStore, drawn: () => StageLayer[], host: () => MediaHost | null): StageDrop {
  const target = signal<DropTarget | null>(null);
  const toComp = (at: Point): Point => {
    const { left, top, scale } = placementOf(store);
    return { x: (at.x - left) / scale, y: (at.y - top) / scale };
  };
  const find = (drop: MediaDrag, at: Point): DropTarget => {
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
      const drop = mediaDrag(value);
      untracked(() => target.set(drop === null || !(placementOf(store).scale > 0) ? null : find(drop, at)));
    },
    leave: () => target.set(null),
    drop: async (value, at) => {
      const drop = mediaDrag(value);
      const found = drop === null || !(untracked(() => placementOf(store).scale) > 0) ? null : untracked(() => find(drop, at));
      target.set(null);
      if (drop === null || found === null) return;
      if (found.replaces && found.layer !== null) {
        store.endGesture();
        store.dispatch({ type: "REPLACE_MEDIA", id: found.layer.layer.id, src: drop.path });
        store.dispatch({ type: "SELECT_LAYER", id: found.layer.layer.id });
        return;
      }
      await addMedia(store, untracked(host), drop, { at: { x: Math.round(found.at.x), y: Math.round(found.at.y) } }).catch(reportUnread(drop.path));
    },
  };
}
