import { signal, type Signal } from "nsh";

import type { StudioStore } from "./native-studio-store";
import { framesItsCrop } from "./native-studio-stage-picture";
import { boundsOf, heldInView, stageLayer, stagePlacement, zoomAround, zoomTo, type Box, type StageLayer, type StagePlacement, type StageView } from "./native-studio-stage-geometry";
import { ancestorsOf, clamp, layerById, lockedIn, MAX_ZOOM, MIN_ZOOM, selectionBounds, type StudioLayer, type StudioShape } from "./native-studio-state";

export type SafeKind = "tv" | "tiktok" | "reels" | "shorts";
export type GridSize = "thirds" | number;
export type Pasteboard = "studio" | "black" | "grey" | "white";
export type StageQuality = 1 | 0.5 | 0.25;
export type EditMode = { kind: "mask" | "crop"; id: string };
export type TextEdit = { id: string; cue: number | null; created: boolean };

export type StageSettings = {
  box: Signal<Box>;
  snapping: Signal<boolean>;
  rulers: Signal<boolean>;
  guidesShown: Signal<boolean>;
  guidesLocked: Signal<boolean>;
  gridSize: Signal<GridSize>;
  safeKind: Signal<SafeKind>;
  pasteboard: Signal<Pasteboard>;
  checkerboard: Signal<boolean>;
  exact: Signal<"auto" | "live">;
  quality: Signal<StageQuality>;
  compare: Signal<boolean>;
  comparePosition: Signal<number>;
  encloses: Signal<boolean>;
  motionPath: Signal<boolean>;
  fullscreen: Signal<boolean>;
  mode: Signal<EditMode | null>;
  editing: Signal<TextEdit | null>;
  draft: Signal<string>;
  hovered: Signal<string | null>;
  reached: Signal<string | null>;
  spaceHeld: Signal<boolean>;
  toolShape: Signal<StudioShape>;
  pictures: Signal<ReadonlyMap<string, Box>>;
};

export const ZOOM_PRESETS = [0.25, 0.5, 1, 2, 4, 8] as const;
export const GRID_SIZES: readonly GridSize[] = ["thirds", 10, 20, 40, 80, 100];
export const PASTEBOARDS: readonly { kind: Pasteboard; title: string; color: string | null }[] = [
  { kind: "studio", title: "Studio", color: null },
  { kind: "black", title: "Black", color: "#000000" },
  { kind: "grey", title: "Mid grey", color: "#808080" },
  { kind: "white", title: "White", color: "#ffffff" },
];
export const SAFE_KINDS: readonly { kind: SafeKind; title: string }[] = [
  { kind: "tv", title: "TV (action and title)" },
  { kind: "tiktok", title: "TikTok" },
  { kind: "reels", title: "Instagram Reels" },
  { kind: "shorts", title: "YouTube Shorts" },
];

const ZOOM_STEP = 1.25;
const ZOOM_MARGIN = 40;
const settings = new WeakMap<StudioStore, StageSettings>();

export function stageSettings(store: StudioStore): StageSettings {
  const known = settings.get(store);
  if (known !== undefined) return known;
  const made: StageSettings = {
    box: signal<Box>({ width: 0, height: 0 }),
    snapping: signal(true),
    rulers: signal(false),
    guidesShown: signal(true),
    guidesLocked: signal(false),
    gridSize: signal<GridSize>("thirds"),
    safeKind: signal<SafeKind>("tv"),
    pasteboard: signal<Pasteboard>("studio"),
    checkerboard: signal(true),
    exact: signal<"auto" | "live">("auto"),
    quality: signal<StageQuality>(1),
    compare: signal(false),
    comparePosition: signal(0.5),
    encloses: signal(false),
    motionPath: signal(true),
    fullscreen: signal(false),
    mode: signal<EditMode | null>(null),
    editing: signal<TextEdit | null>(null),
    draft: signal(""),
    hovered: signal<string | null>(null),
    reached: signal<string | null>(null),
    spaceHeld: signal(false),
    toolShape: signal<StudioShape>("rect"),
    pictures: signal<ReadonlyMap<string, Box>>(new Map()),
  };
  settings.set(store, made);
  return made;
}

export function placementOf(store: StudioStore): StagePlacement {
  return stagePlacement(store.zoom(), store.pan(), store.comp(), stageSettings(store).box());
}

export function setView(store: StudioStore, wanted: StageView): void {
  const view = heldInView(wanted, store.comp(), stageSettings(store).box());
  if (view.zoom !== store.zoom()) store.dispatch({ type: "SET_ZOOM", zoom: view.zoom });
  if (view.pan.x !== store.pan().x || view.pan.y !== store.pan().y) store.dispatch({ type: "SET_PAN", x: view.pan.x, y: view.pan.y });
}

function zoomCentred(store: StudioStore, scale: number): void {
  const box = stageSettings(store).box();
  setView(store, zoomAround({ zoom: store.zoom(), pan: store.pan() }, { x: box.width / 2, y: box.height / 2 }, box, store.comp(), scale));
}

export function zoomIn(store: StudioStore): void {
  zoomCentred(store, placementOf(store).scale * ZOOM_STEP);
}

export function zoomOut(store: StudioStore): void {
  zoomCentred(store, placementOf(store).scale / ZOOM_STEP);
}

export function zoomToScale(scale: number): (store: StudioStore) => void {
  return (store) => zoomCentred(store, scale);
}

export function zoomFit(store: StudioStore): void {
  store.dispatch({ type: "SET_ZOOM", zoom: "fit" });
}

export function zoomFill(store: StudioStore): void {
  const comp = store.comp();
  const box = stageSettings(store).box();
  if (comp === null || !(box.width > 0 && box.height > 0)) return;
  setView(store, { zoom: clamp(Math.max(box.width / comp.width, box.height / comp.height), MIN_ZOOM, MAX_ZOOM), pan: { x: 0, y: 0 } });
}

export function selectedOnStage(store: StudioStore): StageLayer[] {
  const comp = store.comp();
  if (comp === null) return [];
  return store.selected().flatMap((layer) => stageLayer(store.layers(), layer, store.player.frame(), comp) ?? []);
}

export function movableOnStage(store: StudioStore): StageLayer[] {
  const picked = new Set(store.selection());
  const layers = store.layers();
  return selectedOnStage(store).filter((item) => !lockedIn(layers, item.layer) && !ancestorsOf(layers, item.layer).some((group) => picked.has(group.id)));
}

export function zoomSelection(store: StudioStore): void {
  const comp = store.comp();
  const union = selectionBounds(selectedOnStage(store).map(boundsOf));
  if (comp !== null && union !== null) setView(store, zoomTo(union, stageSettings(store).box(), comp, ZOOM_MARGIN));
}

export function resetPan(store: StudioStore): void {
  store.dispatch({ type: "SET_PAN", x: 0, y: 0 });
}

function toggle(pick: (view: StageSettings) => Signal<boolean>): (store: StudioStore) => void {
  return (store) => {
    const value = pick(stageSettings(store));
    value.set(!value());
  };
}

export const toggleSnapping = toggle((view) => view.snapping);
export const toggleRulers = toggle((view) => view.rulers);
export const toggleGuides = toggle((view) => view.guidesShown);
export const toggleGuidesLocked = toggle((view) => view.guidesLocked);
export const toggleCheckerboard = toggle((view) => view.checkerboard);
export const toggleCompare = toggle((view) => view.compare);
export const toggleMotionPath = toggle((view) => view.motionPath);
export const toggleFullscreen = toggle((view) => view.fullscreen);
export const toggleEnclose = toggle((view) => view.encloses);

export function toggleExact(store: StudioStore): void {
  const { exact } = stageSettings(store);
  exact.set(exact() === "auto" ? "live" : "auto");
}

export function setQuality(quality: StageQuality): (store: StudioStore) => void {
  return (store) => stageSettings(store).quality.set(quality);
}

export function setSafeKind(kind: SafeKind): (store: StudioStore) => void {
  return (store) => {
    stageSettings(store).safeKind.set(kind);
    if (!store.ui().safeAreas) store.dispatch({ type: "TOGGLE_SAFE" });
  };
}

export function setGridSize(size: GridSize): (store: StudioStore) => void {
  return (store) => {
    stageSettings(store).gridSize.set(size);
    if (!store.ui().grid) store.dispatch({ type: "TOGGLE_GRID" });
  };
}

export function clearGuides(store: StudioStore): void {
  const { guides } = store.ui().documents[store.ui().activeCompId ?? ""] ?? {};
  if (guides === undefined || stageSettings(store).guidesLocked()) return;
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label: "Clear guides" });
  for (const axis of ["x", "y"] as const) for (let index = guides[axis].length - 1; index >= 0; index--) store.dispatch({ type: "DELETE_GUIDE", axis, index });
  store.endGesture();
}

export function guidesOf(store: StudioStore): { x: readonly number[]; y: readonly number[] } {
  return store.ui().documents[store.ui().activeCompId ?? ""]?.guides ?? { x: [], y: [] };
}

function onlyLayer(store: StudioStore): StudioLayer | null {
  const [layer, ...rest] = store.selected();
  return layer === undefined || rest.length > 0 || lockedIn(store.layers(), layer) ? null : layer;
}

export function canEditText(store: StudioStore): boolean {
  const layer = onlyLayer(store);
  return layer !== null && layer.text !== null;
}

export function canMask(store: StudioStore): boolean {
  const layer = onlyLayer(store);
  return layer !== null && layer.kind !== "audio";
}

export function canCrop(store: StudioStore): boolean {
  const layer = onlyLayer(store);
  return layer !== null && (layer.kind === "image" || layer.kind === "video") && Object.keys(layer.keyframes).every((prop) => prop !== "x" && prop !== "y");
}

export function wholeMask(store: StudioStore, layer: StudioLayer): void {
  if (layer.mask === null) store.dispatch({ type: "UPDATE_LAYER", id: layer.id, patch: { mask: { shape: "rect", x: 0, y: 0, width: 1, height: 1 } } });
}

export function pictureSize(store: StudioStore, layer: StudioLayer): Box | undefined {
  return stageSettings(store).pictures().get(layer.src ?? "");
}

export function measurePicture(store: StudioStore, src: string, size: Box): void {
  const { pictures } = stageSettings(store);
  const known = pictures().get(src);
  if (!(size.width > 0 && size.height > 0) || (known?.width === size.width && known.height === size.height)) return;
  pictures.set(new Map([...pictures(), [src, { width: size.width, height: size.height }]]));
}

export function cropsByFraming(store: StudioStore, layer: StudioLayer): boolean {
  return framesItsCrop(layer, pictureSize(store, layer));
}

export function toggleMaskMode(store: StudioStore): void {
  const { mode } = stageSettings(store);
  const layer = onlyLayer(store);
  if (layer === null) return;
  if (mode()?.kind === "mask") {
    leaveMode(store);
    return;
  }
  wholeMask(store, layer);
  mode.set({ kind: "mask", id: layer.id });
}

export function toggleCropMode(store: StudioStore): void {
  const { mode } = stageSettings(store);
  const layer = onlyLayer(store);
  if (layer === null || !canCrop(store)) return;
  if (mode()?.kind === "crop") {
    leaveMode(store);
    return;
  }
  if (!cropsByFraming(store, layer)) wholeMask(store, layer);
  mode.set({ kind: "crop", id: layer.id });
}

export function removeMask(store: StudioStore): void {
  const layer = onlyLayer(store);
  if (layer === null) return;
  stageSettings(store).mode.set(null);
  store.dispatch({ type: "UPDATE_LAYER", id: layer.id, patch: { mask: null } });
}

export function leaveMode(store: StudioStore): void {
  const { mode } = stageSettings(store);
  const mask = layerById(store.layers(), mode()?.id ?? null)?.mask ?? null;
  const id = mode()?.id;
  mode.set(null);
  const whole = mask !== null && mask.shape === "rect" && !mask.invert && mask.feather === 0 && mask.radius === 0 && mask.x === 0 && mask.y === 0 && mask.width === 1 && mask.height === 1;
  if (whole && id !== undefined) store.dispatch({ type: "UPDATE_LAYER", id, patch: { mask: null } });
}

export function enterGroup(store: StudioStore): void {
  const group = store.selected().find((layer) => layer.kind === "group");
  if (group !== undefined) store.dispatch({ type: "ENTER_GROUP", id: group.id });
}

export function leaveGroup(store: StudioStore): void {
  store.dispatch({ type: "LEAVE_GROUP" });
}

export function canEnterGroup(store: StudioStore): boolean {
  return store.selected().length === 1 && store.selected()[0].kind === "group";
}

export function insideGroup(store: StudioStore): boolean {
  return layerById(store.layers(), store.ui().enteredGroup) !== undefined;
}
