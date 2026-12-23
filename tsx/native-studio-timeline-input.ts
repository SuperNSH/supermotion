import type { GestureResponderEvent, Modifiers, MouseEvent, PressEvent } from "nsh";

import { lockedIn } from "./native-studio-eval";
import { marqueeClips, dragFade, dragTransition, dragVolume, moveClips, moveKeys, moveRows, panView, slipClip, stretchKeys, trimClip, Dragger, type Keys, type Session } from "./native-studio-timeline-drag";
import { stageSettings } from "./native-studio-stage-view";
import { neighbourAt } from "./native-studio-timeline-edits";
import { hitAt, type ClipZone, type Hit, type Point } from "./native-studio-timeline-hit";
import { snapDelta, sortedFrames } from "./native-studio-timeline-math";
import { timelineSnapping, type Cursor, type Timeline } from "./native-studio-timeline-model";
import type { LayerRow, Row } from "./native-studio-timeline-rows";

export function keysOf(modifiers: Modifiers): Keys {
  return { alt: modifiers.alt, shift: modifiers.shift, mod: modifiers.platform || modifiers.control };
}

export class Pointer {
  readonly dragger: Dragger;
  private readonly tl: Timeline;
  private origin: Point = { x: 0, y: 0 };
  private keys: Keys = { alt: false, shift: false, mod: false };

  constructor(tl: Timeline) {
    this.tl = tl;
    this.dragger = new Dragger(tl);
  }

  press(e: PressEvent, at: Point): Point {
    this.origin = { x: e.pagePosition.x - at.x, y: e.pagePosition.y - at.y };
    this.keys = keysOf(e.modifiers);
    stageSettings(this.tl.store).lastPressed.set("timeline");
    return at;
  }

  readonly release = (): void => this.dragger.release();

  readonly touchMove = (e: GestureResponderEvent): void => this.dragger.move({ x: e.pageX - this.origin.x, y: e.pageY - this.origin.y }, this.keys);

  readonly mouseMove = (e: MouseEvent): void => {
    if (e.pressedButton === null) {
      if (this.dragger.holding) this.release();
      return;
    }
    this.keys = keysOf(e.modifiers);
    this.dragger.move({ x: e.pagePosition.x - this.origin.x, y: e.pagePosition.y - this.origin.y }, this.keys);
  };

  readonly hover = (e: MouseEvent): void => {
    this.mouseMove(e);
    if (e.pressedButton === null) hoverLanes(this.tl, e.position, keysOf(e.modifiers));
  };

  readonly leave = (): void => {
    if (!this.dragger.holding) this.tl.hovered.set(null);
  };

  readonly cancel = (): void => {
    this.dragger.cancel();
  };
}

function selectClip(tl: Timeline, id: string, keys: Keys): void {
  const { store } = tl;
  store.endGesture();
  if (keys.mod) return store.dispatch({ type: "TOGGLE_SELECT_LAYER", id });
  const last = store.selection().at(-1);
  if (!keys.shift || last === undefined) return store.dispatch({ type: "SELECT_LAYER", id });
  const order = tl.rows().filter((row): row is LayerRow => row.kind === "layer").map((row) => row.layer.id);
  const [from, to] = [order.indexOf(last), order.indexOf(id)].sort((a, b) => a - b);
  store.dispatch({ type: "SELECT_LAYERS", ids: from < 0 ? [id] : [...store.selection(), ...order.slice(from, to + 1), id] });
}

function splitAt(tl: Timeline, row: LayerRow, x: number): void {
  const { store } = tl;
  if (row.locked) return;
  const frame = tl.frameAt(x);
  const targets = timelineSnapping() ? sortedFrames([store.frame(), ...store.markers().map((marker) => marker.frame)]) : [];
  store.endGesture();
  store.dispatch({ type: "SPLIT_CLIP_AT", id: row.layer.id, frame: snapDelta([frame], 0, targets, tl.px()).at ?? Math.round(frame) });
}

type Press = { session: Session | null; click: (() => void) | null };

function pressEmpty(tl: Timeline, row: Row | null, at: Point, keys: Keys): Press {
  const { store } = tl;
  const click = (): void => {
    store.endGesture();
    if (keys.shift || keys.mod) return;
    store.dispatch({ type: "CLEAR_SELECTION" });
    store.dispatch({ type: "SEEK", frame: Math.round(tl.frameAt(at.x)) });
  };
  return { session: marqueeClips(tl, at, keys, row?.kind === "prop"), click };
}

function clipSession(tl: Timeline, zone: ClipZone, row: LayerRow, at: Point, keys: Keys): Session | null {
  if (tl.store.tool() === "slip" || (keys.mod && keys.alt && zone === "body")) return slipClip(tl, row, at);
  switch (zone) {
    case "start":
    case "end":
      return trimClip(tl, row, zone, at, keys);
    case "fadeIn":
    case "fadeOut":
      return dragFade(tl, row, zone, at);
    case "volume":
      return dragVolume(tl, row, at);
    case "transitionIn":
      return dragTransition(tl, row, "in", at);
    case "transitionOut":
      return dragTransition(tl, row, "out", at);
    case "body":
      return moveClips(tl, row, at, keys);
  }
}

function pressHit(tl: Timeline, hit: Hit, at: Point, keys: Keys, clicks: number): Press {
  const { store } = tl;
  const tool = store.tool();
  if (tool === "hand") return { session: panView(tl, at), click: null };
  switch (hit.zone) {
    case "empty":
      return pressEmpty(tl, hit.row, at, keys);
    case "base": {
      const frame = hit.row.kind === "sequence" ? hit.row.sequence.from : Math.round(tl.frameAt(at.x));
      return { session: null, click: () => store.dispatch({ type: "SEEK", frame }) };
    }
    case "stretchStart":
    case "stretchEnd":
      return { session: hit.row.locked ? null : stretchKeys(tl, hit, at), click: null };
    case "key": {
      const { row, frame } = hit;
      const ref = { id: row.layer.id, prop: row.prop, frame };
      const click = (): void => {
        if (clicks === 2) {
          tl.mode.set("graph");
          return;
        }
        const chosen = store.ui().selectedKeyframes;
        const at = chosen.findIndex((key) => key.id === ref.id && key.prop === ref.prop && key.frame === frame);
        if (keys.mod || keys.shift) store.dispatch({ type: "SELECT_KEYFRAMES", keys: at < 0 ? [...chosen, ref] : chosen.filter((_, index) => index !== at) });
        else store.dispatch({ type: "SELECT_KEYFRAMES", keys: [ref] });
      };
      return { session: row.locked ? null : moveKeys(tl, hit, at, keys), click };
    }
    default: {
      const { row, zone } = hit;
      if (tool === "razor") return { session: null, click: () => splitAt(tl, row, at.x) };
      const click = (): void => {
        if (clicks !== 2) return selectClip(tl, row.layer.id, keys);
        if (row.layer.kind === "group") tl.toggle(tl.folded, row.layer.id);
        else store.dispatch({ type: "SET_TAB", tab: "inspector" });
      };
      return { session: row.locked ? null : clipSession(tl, zone, row, at, keys), click };
    }
  }
}

export function pressLanes(tl: Timeline, dragger: Dragger, at: Point, keys: Keys, clicks: number): void {
  const { session, click } = pressHit(tl, hitAt(tl, at), at, keys, clicks);
  dragger.begin(at, session, click, keys);
}

export function pressHeader(tl: Timeline, dragger: Dragger, row: LayerRow, at: Point, keys: Keys, clicks: number): void {
  const { id } = row.layer;
  const click = (): void => {
    if (clicks === 2 && !row.locked) tl.renaming.set({ kind: "layer", id });
    else selectClip(tl, id, keys);
  };
  dragger.begin(at, lockedIn(tl.store.layers(), row.layer) ? null : moveRows(tl, id), click, keys);
}

const ZONE_CURSORS: Record<ClipZone, Cursor> = { body: "default", start: "ew-resize", end: "ew-resize", fadeIn: "ew-resize", fadeOut: "ew-resize", volume: "ns-resize", transitionIn: "ew-resize", transitionOut: "ew-resize" };

function cursorAt(tl: Timeline, hit: Hit, keys: Keys): Cursor {
  const tool = tl.store.tool();
  if (tool === "hand") return "grab";
  if (hit.zone === "empty") return "default";
  if (hit.zone === "base" || hit.zone === "key") return "pointer";
  if (hit.zone === "stretchStart" || hit.zone === "stretchEnd") return "ew-resize";
  if (tool === "razor") return "crosshair";
  if (hit.row.locked) return "default";
  if (tool === "slip") return "ew-resize";
  if (keys.alt && (hit.zone === "start" || hit.zone === "end") && neighbourAt(tl.store.layers(), hit.row.layer, hit.zone) !== null) return "col-resize";
  return ZONE_CURSORS[hit.zone];
}

function hoverLanes(tl: Timeline, at: Point, keys: Keys): void {
  const hit = hitAt(tl, at);
  tl.cursor.set(cursorAt(tl, hit, keys));
  tl.hovered.set(hit.zone !== "empty" && hit.row.kind === "layer" ? hit.row.layer.id : null);
}
