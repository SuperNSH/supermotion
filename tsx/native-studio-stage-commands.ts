import type { Point } from "nsh";
import { Menu, type MenuItem } from "nsh/desktop";

import type { IconName } from "./native-studio-icons";
import type { StudioCommand } from "./native-studio-commands";
import { ALIGN_COMMANDS, DISTRIBUTE_COMMANDS, FLIP_COMMANDS, MATCH_COMMANDS } from "./native-studio-inspector-commands";
import type { StudioStore } from "./native-studio-store";
import { layerById, lockedIn, NUDGE, NUDGE_BIG, type StudioAction, type StudioTool } from "./native-studio-state";
import { keysShown } from "./native-studio-prefs";
import { item as clipItem, lockItem, shownItem } from "./native-studio-timeline-menus";
import { beginTextEdit, editSelectedText } from "./native-studio-stage-session";
import { moveMany, transformStart } from "./native-studio-stage-transform";
import {
  canCrop,
  canEditText,
  canEnterGroup,
  canMask,
  clearGuides,
  enterGroup,
  GRID_SIZES,
  guidesOf,
  insideGroup,
  leaveGroup,
  movableOnStage,
  PASTEBOARDS,
  placementOf,
  removeMask,
  SAFE_KINDS,
  setGridSize,
  setQuality,
  setSafeKind,
  stageSettings,
  toggleCheckerboard,
  toggleCompare,
  toggleCropMode,
  toggleEnclose,
  toggleExact,
  toggleFullscreen,
  toggleGuides,
  toggleGuidesLocked,
  toggleMaskMode,
  toggleMotionPath,
  toggleRulers,
  toggleSnapping,
  ZOOM_PRESETS,
  zoomFill,
  zoomFit,
  zoomIn,
  zoomOut,
  zoomSelection,
  zoomToScale,
} from "./native-studio-stage-view";

export type StageCommand = {
  id: string;
  title: string;
  section: string;
  run: (store: StudioStore) => void;
  icon?: IconName;
  shortcut?: string;
  otherShortcuts?: readonly string[];
  repeat?: boolean;
  enabled?: (store: StudioStore) => boolean;
  checked?: (store: StudioStore) => boolean;
  danger?: boolean;
  needs?: string;
};

const LINE: MenuItem = { type: "separator" };

const picked = (store: StudioStore): boolean => store.selection().length > 0;
const selectable = (store: StudioStore): boolean => store.layers().some((layer) => !lockedIn(store.layers(), layer));
const free = (store: StudioStore): boolean => movableOnStage(store).length > 0;

function single(store: StudioStore, action: StudioAction): void {
  store.endGesture();
  store.dispatch(action);
}

function act(action: StudioAction): (store: StudioStore) => void {
  return (store) => single(store, action);
}

export function nudge(store: StudioStore, dx: number, dy: number): void {
  const starts = movableOnStage(store).map((item) => transformStart(store.layers(), item, store.player.frame()));
  if (starts.length === 0) return;
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label: "Nudge" });
  store.dispatch({ type: "PLACE_LAYERS", places: moveMany(starts, dx, dy) });
  store.endGesture();
}

export function openSelected(store: StudioStore): void {
  if (canEditText(store)) editSelectedText(store);
  else if (canEnterGroup(store)) enterGroup(store);
  else if (canCrop(store)) toggleCropMode(store);
}

function tool(name: StudioTool, title: string, icon: IconName, shortcut: string): StageCommand {
  return { id: `stage.tool.${name}`, title, section: "Tools", icon, shortcut, run: act({ type: "SELECT_TOOL", tool: name }), checked: (store) => store.tool() === name };
}

function canReorder(store: StudioStore, up: boolean): boolean {
  const layers = store.layers();
  const layer = store.selection().length === 1 ? layerById(layers, store.selection()[0]) : undefined;
  if (layer === undefined || lockedIn(layers, layer)) return false;
  const siblings = layers.filter(({ parent }) => parent === layer.parent);
  return siblings.at(up ? -1 : 0) !== layer;
}

function reorder(dir: "up" | "down" | "front" | "back", title: string, icon: IconName, shortcut: string): StageCommand {
  return { id: `stage.order.${dir}`, title, section: "Arrange", icon, shortcut, run: (store) => single(store, { type: "REORDER_LAYER", id: store.selection()[0], dir }), enabled: (store) => canReorder(store, dir === "up" || dir === "front"), needs: dir === "up" || dir === "front" ? "Select one unlocked layer that is under another" : "Select one unlocked layer that is over another" };
}

const NUDGES: readonly StageCommand[] = [
  ["left", -1, 0],
  ["right", 1, 0],
  ["up", 0, -1],
  ["down", 0, 1],
].flatMap(([key, x, y]) =>
  ([["", NUDGE], ["shift+", NUDGE_BIG]] as const).map(
    ([held, by]): StageCommand => ({
      id: `stage.nudge.${key}${held === "" ? "" : ".big"}`,
      title: `Move ${key} ${by} px`,
      section: "Arrange",
      shortcut: `${held}${key}`,
      repeat: true,
      run: (store) => nudge(store, Number(x) * by, Number(y) * by),
      enabled: (store) => stageSettings(store).lastPressed() === "stage" && free(store),
      needs: "Click an unlocked layer on the stage",
    }),
  ),
);

export const stageCommandList: readonly StageCommand[] = [
  tool("select", "Select tool", "select", "v"),
  tool("text", "Text tool", "text", "t"),
  tool("shape", "Shape tool", "shape", "r"),
  tool("badge", "Badge tool", "badge", "b"),
  tool("hand", "Hand tool", "hand", "h"),
  { id: "stage.selectAll", title: "Select all", section: "Select", shortcut: "mod+a", run: act({ type: "SELECT_ALL" }), enabled: selectable, needs: "There is no unlocked layer" },
  { id: "stage.invert", title: "Invert selection", section: "Select", shortcut: "mod+shift+i", run: act({ type: "INVERT_SELECTION" }), enabled: selectable, needs: "There is no unlocked layer" },
  { id: "stage.deselect", title: "Deselect", section: "Select", shortcut: "mod+shift+a", run: act({ type: "CLEAR_SELECTION" }), enabled: picked, needs: "Select a layer" },
  { id: "stage.enclose", title: "Marquee selects only enclosed layers", section: "Select", run: toggleEnclose, checked: (store) => stageSettings(store).encloses() },
  { id: "stage.open", title: "Edit text or enter group", section: "Select", shortcut: "enter", run: openSelected, enabled: (store) => canEditText(store) || canEnterGroup(store) || canCrop(store), needs: "Select one unlocked text, badge, group, picture or video" },
  { id: "stage.enterGroup", title: "Enter group", section: "Select", run: enterGroup, enabled: canEnterGroup, needs: "Select one group that is not locked" },
  { id: "stage.leaveGroup", title: "Leave group", section: "Select", shortcut: "shift+enter", run: leaveGroup, enabled: insideGroup, needs: "Enter a group first" },
  { id: "stage.editText", title: "Edit text", section: "Edit", icon: "text", run: editSelectedText, enabled: canEditText, needs: "Select one text, badge or caption layer that is not locked" },
  { id: "stage.crop", title: "Crop", section: "Edit", shortcut: "shift+c", run: toggleCropMode, enabled: canCrop, checked: (store) => stageSettings(store).mode()?.kind === "crop", needs: "Select one picture or video that is not locked" },
  { id: "stage.mask", title: "Edit mask", section: "Edit", icon: "mask", shortcut: "shift+m", run: toggleMaskMode, enabled: canMask, checked: (store) => stageSettings(store).mode()?.kind === "mask", needs: "Select one unlocked layer that is not sound" },
  { id: "stage.removeMask", title: "Remove mask", section: "Edit", run: removeMask, enabled: (store) => canMask(store) && store.selected()[0]?.mask !== null, needs: "Select one unlocked layer that has a mask" },
  ...ALIGN_COMMANDS,
  ...DISTRIBUTE_COMMANDS,
  ...MATCH_COMMANDS,
  ...FLIP_COMMANDS,
  reorder("front", "Bring to front", "bringToFront", "mod+shift+]"),
  reorder("up", "Bring forward", "bringForward", "]"),
  reorder("down", "Send backward", "sendBackward", "["),
  reorder("back", "Send to back", "sendToBack", "mod+shift+["),
  ...NUDGES,
  { id: "stage.zoomIn", title: "Zoom in on the stage", section: "View", icon: "zoomIn", shortcut: "mod+=", repeat: true, run: zoomIn },
  { id: "stage.zoomOut", title: "Zoom out of the stage", section: "View", icon: "zoomOut", shortcut: "mod+-", repeat: true, run: zoomOut },
  { id: "stage.fit", title: "Fit the stage", section: "View", icon: "fit", shortcut: "f", run: zoomFit, checked: (store) => store.zoom() === "fit" },
  { id: "stage.fill", title: "Fill the view", section: "View", run: zoomFill },
  { id: "stage.zoom50", title: "Zoom to 50%", section: "View", shortcut: "mod+1", run: zoomToScale(0.5) },
  { id: "stage.zoom100", title: "Zoom to 100%", section: "View", shortcut: "mod+0", run: zoomToScale(1) },
  { id: "stage.zoom200", title: "Zoom to 200%", section: "View", shortcut: "mod+2", run: zoomToScale(2) },
  { id: "stage.zoomSelection", title: "Zoom to the selection", section: "View", shortcut: "shift+f", run: zoomSelection, enabled: picked, needs: "Select a layer" },
  { id: "stage.fullscreen", title: "Full-screen preview", section: "View", shortcut: "mod+shift+f", run: toggleFullscreen, checked: (store) => stageSettings(store).fullscreen() },
  { id: "stage.snapping", title: "Snap on the stage", section: "View", icon: "snap", shortcut: "shift+n", run: toggleSnapping, checked: (store) => stageSettings(store).snapping() },
  { id: "stage.rulers", title: "Rulers", section: "View", shortcut: "shift+r", run: toggleRulers, checked: (store) => stageSettings(store).rulers() },
  { id: "stage.guides", title: "Guides", section: "View", shortcut: "mod+;", run: toggleGuides, checked: (store) => stageSettings(store).guidesShown() },
  { id: "stage.lockGuides", title: "Lock guides", section: "View", icon: "lock", shortcut: "mod+alt+;", run: toggleGuidesLocked, checked: (store) => stageSettings(store).guidesLocked() },
  { id: "stage.clearGuides", title: "Delete all guides", section: "View", danger: true, run: clearGuides, enabled: (store) => !stageSettings(store).guidesLocked() && guidesOf(store).x.length + guidesOf(store).y.length > 0, needs: "There are no guides, or they are locked" },
  { id: "stage.grid", title: "Grid", section: "View", icon: "grid", shortcut: "g", run: act({ type: "TOGGLE_GRID" }), checked: (store) => store.ui().grid },
  { id: "stage.safe", title: "Safe areas", section: "View", icon: "safeArea", shortcut: "s", run: act({ type: "TOGGLE_SAFE" }), checked: (store) => store.ui().safeAreas },
  { id: "stage.checkerboard", title: "Checkerboard behind transparency", section: "View", run: toggleCheckerboard, checked: (store) => stageSettings(store).checkerboard() },
  { id: "stage.motionPath", title: "Motion paths", section: "View", run: toggleMotionPath, checked: (store) => stageSettings(store).motionPath() },
  { id: "stage.exact", title: "Show the exact picture when paused", section: "View", run: toggleExact, checked: (store) => stageSettings(store).exact() === "auto" },
  { id: "stage.compare", title: "Compare live and exact", section: "View", run: toggleCompare, checked: (store) => stageSettings(store).compare() },
];

export function stageCommands(store: StudioStore): StudioCommand[] {
  return stageCommandList.map(({ run, enabled, checked, ...rest }) => ({
    ...rest,
    run: () => run(store),
    ...(enabled === undefined ? {} : { enabled: () => enabled(store) }),
    ...(checked === undefined ? {} : { checked: () => checked(store) }),
  }));
}

export function stageCommand(id: string): StageCommand {
  const command = stageCommandList.find((item) => item.id === id);
  if (command === undefined) throw new Error(`no stage command "${id}"`);
  return command;
}

export function runStageCommand(store: StudioStore, id: string): boolean {
  const command = stageCommand(id);
  if (!(command.enabled?.(store) ?? true)) return false;
  command.run(store);
  return true;
}

function item(store: StudioStore, id: string, title?: string): MenuItem {
  const command = stageCommand(id);
  return {
    label: title ?? command.title,
    shortcut: keysShown(command),
    disabled: !(command.enabled?.(store) ?? true),
    checked: command.checked?.(store),
    destructive: command.danger,
    onSelect: () => void runStageCommand(store, id),
  };
}

function plain(store: StudioStore, label: string, run: (store: StudioStore) => void, more: Partial<MenuItem> = {}): MenuItem {
  return { label, onSelect: () => run(store), ...more } as MenuItem;
}

function layersUnder(store: StudioStore, ids: readonly string[]): MenuItem[] {
  if (ids.length < 2) return [];
  const names = new Map(store.layers().map((layer) => [layer.id, layer.name]));
  return [{ label: "Select layer below", submenu: ids.map((id) => ({ label: names.get(id) ?? id, checked: store.selection().includes(id), onSelect: () => { stageSettings(store).reached.set(id); single(store, { type: "SELECT_LAYER", id }); } })) }];
}

export function layerMenu(store: StudioStore, under: readonly string[]): MenuItem[] {
  const [first] = store.selected();
  const group = canEnterGroup(store);
  return [
    ...(canEditText(store) ? [item(store, "stage.editText")] : []),
    ...(group ? [item(store, "stage.enterGroup")] : []),
    ...(canCrop(store) ? [item(store, "stage.crop")] : []),
    item(store, "stage.mask"),
    ...(first?.mask == null ? [] : [item(store, "stage.removeMask")]),
    LINE,
    clipItem(store, "timeline.cut"),
    clipItem(store, "timeline.copy"),
    clipItem(store, "timeline.paste"),
    clipItem(store, "timeline.duplicate"),
    clipItem(store, "timeline.delete"),
    LINE,
    ...layersUnder(store, under),
    { label: "Order", submenu: ["front", "up", "down", "back"].map((dir) => item(store, `stage.order.${dir}`)) },
    { label: "Align", submenu: [...["left", "centerH", "right"].map((edge) => item(store, `stage.align.${edge}`)), LINE, ...["top", "centerV", "bottom"].map((edge) => item(store, `stage.align.${edge}`)), LINE, item(store, "stage.distribute.horizontal"), item(store, "stage.distribute.vertical"), item(store, "stage.matchWidth"), item(store, "stage.matchHeight")] },
    { label: "Flip", submenu: [item(store, "stage.flipHorizontal"), item(store, "stage.flipVertical")] },
    LINE,
    clipItem(store, "timeline.group"),
    clipItem(store, "timeline.ungroup"),
    clipItem(store, "timeline.rename"),
    shownItem(store),
    lockItem(store),
    LINE,
    item(store, "stage.zoomSelection"),
  ];
}

function addMenu(store: StudioStore, at: Point): MenuItem {
  const where = { at: { x: Math.round(at.x), y: Math.round(at.y) } };
  const add = (label: string, action: StudioAction): MenuItem => ({ label, onSelect: () => single(store, action) });
  return {
    label: "Add here",
    submenu: [
      {
        label: "Text",
        onSelect: () => {
          store.endGesture();
          store.dispatch({ type: "BEGIN_GESTURE", label: "Add text" });
          store.dispatch({ type: "ADD_LAYER", kind: "text", ...where });
          beginTextEdit(store, store.selection()[0], true);
        },
      },
      add("Badge", { type: "ADD_LAYER", kind: "badge", ...where }),
      LINE,
      ...(["rect", "ellipse", "triangle", "star", "line", "arrow"] as const).map((shape) => add(shape === "rect" ? "Rectangle" : shape[0].toUpperCase() + shape.slice(1), { type: "ADD_LAYER", kind: "shape", shape, ...where })),
    ],
  };
}

export function safeMenu(store: StudioStore): MenuItem[] {
  const now = stageSettings(store).safeKind();
  const shown = store.ui().safeAreas;
  return [item(store, "stage.safe", "Show"), LINE, ...SAFE_KINDS.map(({ kind, title }) => ({ label: title, checked: shown && kind === now, onSelect: () => setSafeKind(kind)(store) }))];
}

export function gridMenu(store: StudioStore): MenuItem[] {
  const now = stageSettings(store).gridSize();
  const shown = store.ui().grid;
  return [item(store, "stage.grid", "Show"), LINE, ...GRID_SIZES.map((size) => ({ label: size === "thirds" ? "Thirds" : `${size} px`, checked: shown && size === now, onSelect: () => setGridSize(size)(store) }))];
}

function pasteboardMenu(store: StudioStore): MenuItem[] {
  const { pasteboard } = stageSettings(store);
  return PASTEBOARDS.map(({ kind, title }) => ({ label: title, checked: pasteboard() === kind, onSelect: () => pasteboard.set(kind) }));
}

export function viewMenu(store: StudioStore): MenuItem[] {
  return [
    item(store, "stage.rulers"),
    { label: "Guides", submenu: [item(store, "stage.guides", "Show"), item(store, "stage.lockGuides", "Lock"), LINE, item(store, "stage.clearGuides")] },
    { label: "Grid", submenu: gridMenu(store) },
    { label: "Safe areas", submenu: safeMenu(store) },
    item(store, "stage.snapping"),
    item(store, "stage.motionPath"),
    LINE,
    item(store, "stage.checkerboard"),
    { label: "Surround", submenu: pasteboardMenu(store) },
  ];
}

export function emptyMenu(store: StudioStore, at: Point): MenuItem[] {
  return [
    addMenu(store, at),
    clipItem(store, "timeline.paste"),
    LINE,
    item(store, "stage.selectAll"),
    item(store, "stage.invert"),
    item(store, "stage.enclose"),
    ...(insideGroup(store) ? [item(store, "stage.leaveGroup")] : []),
    LINE,
    ...viewMenu(store),
    LINE,
    { label: "Zoom", submenu: zoomMenu(store) },
    item(store, "stage.fullscreen"),
  ];
}

export function guideMenu(store: StudioStore, guide: { axis: "x" | "y"; index: number }): MenuItem[] {
  return [plain(store, "Delete guide", act({ type: "DELETE_GUIDE", ...guide }), { destructive: true }), item(store, "stage.clearGuides"), LINE, item(store, "stage.lockGuides"), item(store, "stage.guides")];
}

export function zoomMenu(store: StudioStore): MenuItem[] {
  const { scale } = placementOf(store);
  return [
    item(store, "stage.fit"),
    item(store, "stage.fill"),
    item(store, "stage.zoomSelection"),
    LINE,
    ...ZOOM_PRESETS.map((zoom) => ({ label: `${zoom * 100}%`, checked: store.zoom() !== "fit" && Math.abs(scale - zoom) < 1e-4, onSelect: () => zoomToScale(zoom)(store) })),
    LINE,
    item(store, "stage.zoomIn", "Zoom in"),
    item(store, "stage.zoomOut", "Zoom out"),
  ];
}

export function pictureMenu(store: StudioStore): MenuItem[] {
  const { quality, exact } = stageSettings(store);
  const mode = (label: string, value: "auto" | "live"): MenuItem => ({ label, checked: exact() === value, onSelect: () => exact.set(value) });
  return [
    mode("Exact when paused", "auto"),
    mode("Always live", "live"),
    item(store, "stage.compare"),
    LINE,
    ...([[1, "Full resolution"], [0.5, "Half resolution"], [0.25, "Quarter resolution"]] as const).map(([value, label]) => ({ label, checked: quality() === value, onSelect: () => setQuality(value)(store) })),
  ];
}

export function popup(items: readonly MenuItem[], at: Point): void {
  Menu.popup([...items], at);
}
