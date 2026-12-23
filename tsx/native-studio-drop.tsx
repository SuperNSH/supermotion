import { View, signal, untracked, type JSX, type ViewRef, type ViewStyle } from "nsh";

import type { StudioApp } from "./native-studio-app";
import { timelineFrameAt } from "./native-studio-bindings";
import { applyAffine, drawnLayers, invert, lockedIn } from "./native-studio-eval";
import { RADIUS, UI, toast } from "./native-studio-kit";
import { addFromLibrary, applyEffect, applyTransition, isLibraryDrag, libraryItem, type EffectDrag, type TransitionDrag } from "./native-studio-library";
import { reportImport } from "./native-studio-media";
import type { StudioLayer } from "./native-studio-model";
import { placementOf } from "./native-studio-stage-view";
import type { StudioStore } from "./native-studio-store";

type Over = { x: number; y: number; width: number; height: number };
type Place = "stage" | "timeline";
type Landing = { at?: { x: number; y: number }; from?: number };

const isLook = (value: unknown): value is EffectDrag | TransitionDrag => typeof value === "object" && value !== null && ["effect", "transition"].includes((value as { kind?: string }).kind ?? "");

export function layerUnder(store: StudioStore, point: { x: number; y: number }): StudioLayer | null {
  const comp = store.comp();
  if (comp === null) return null;
  const layers = store.layers();
  for (const { layer, placed, matrix } of drawnLayers(layers, store.frame(), comp).reverse()) {
    const back = invert(matrix);
    if (back === null || layer.kind === "group" || lockedIn(layers, layer)) continue;
    const at = applyAffine(back, point.x, point.y);
    if (at.x >= 0 && at.y >= 0 && at.x <= placed.width && at.y <= placed.height) return layer;
  }
  return null;
}

function stagePointAt(store: StudioStore, over: Over): { x: number; y: number } | null {
  const { scale, left, top } = placementOf(store);
  return scale > 0 ? { x: Math.round((over.x - left) / scale), y: Math.round((over.y - top) / scale) } : null;
}

function landing(store: StudioStore, place: Place, over: Over): Landing {
  return place === "stage" ? { at: stagePointAt(store, over) ?? undefined } : { from: timelineFrameAt(store, over) };
}

function addDropped(app: StudioApp, value: unknown, { at, from }: Landing): boolean {
  if (!isLibraryDrag(value)) return false;
  const item = libraryItem(value.id);
  if (item !== undefined) addFromLibrary(app.store, item, { ...at, frame: from });
  return true;
}

export function dropOnStage(app: StudioApp, value: unknown, over: Over): void {
  const { store } = app;
  const point = stagePointAt(store, over);
  if (point === null || addDropped(app, value, { at: point }) || !isLook(value)) return;
  const layer = layerUnder(store, point);
  if (layer === null) {
    toast({ title: "Drop it on a layer", tone: "info" });
    return;
  }
  store.dispatch({ type: "SELECT_LAYER", id: layer.id });
  if (value.kind === "effect") applyEffect(store, { title: "Apply an effect", patch: value.patch }, [layer]);
  else applyTransition(store, value.transition, "in", [layer], value.duration);
}

export function dropOnTimeline(app: StudioApp, value: unknown, over: Over): void {
  addDropped(app, value, landing(app.store, "timeline", over));
}

export function DropArea(props: { app: StudioApp; place: Place; style?: ViewStyle; children: JSX.Element }): JSX.Element {
  const { app } = props;
  const over = signal(false);
  let area: ViewRef | null = null;
  const landingAt = async (page: { x: number; y: number } | undefined): Promise<Landing> => {    const box = page === undefined ? null : ((await area?.measure()) ?? null);
    if (page === undefined || box === null) return {};
    const over = { x: page.x - box.pagePosition.x, y: page.y - box.pagePosition.y, width: box.bounds.size.width, height: box.bounds.size.height };
    return untracked(() => landing(app.store, props.place, over));
  };
  const takes = (value: unknown): boolean => isLibraryDrag(value) || (props.place === "stage" && isLook(value));
  return (
    <View
      ref={(view) => (area = view)}
      testID={`drop-${props.place}`}
      canDrop={takes}
      onDragEnter={() => over.set(true)}
      onDragLeave={() => over.set(false)}
      onDrop={(e) => {
        over.set(false);
        untracked(() => (props.place === "stage" ? dropOnStage : dropOnTimeline)(app, e.value, e));
      }}
      onFileDragEnter={() => over.set(true)}
      onFileDragLeave={() => over.set(false)}
      onFileDrop={(e) => {
        over.set(false);
        void landingAt(e.pagePosition).then((place) => importAndAdd(app, e.uris, place));
      }}
      style={props.style}
    >
      {props.children}
      {() => (over() ? <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderRadius: RADIUS.panel, borderWidth: 2, borderColor: UI.accent, pointerEvents: "none" }} /> : null)}
    </View>
  );
}

async function importAndAdd(app: StudioApp, uris: readonly string[], place: Landing): Promise<void> {
  const result = await app.media.importUris(uris);
  reportImport(result);
  for (const path of result.added) {
    const file = untracked(app.media.files).find((candidate) => candidate.path === path);
    if (file !== undefined) await app.media.add(file, place).catch(() => null);
  }
}
