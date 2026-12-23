import { computed, keymap, untracked } from "nsh";

import { appOf, canExport, openExport, type StudioDialog } from "./native-studio-app";
import { editorCommands, type BoundCommand } from "./native-studio-bindings";
import type { MenuEntry, MenuTitle, StudioCommand } from "./native-studio-commands";
import { addFromLibrary, LIBRARY, type LibraryGroup } from "./native-studio-library";
import { toast } from "./native-studio-panels";
import { LEFT_TABS, setLayout, setPrefs, studioLayout, studioPrefs, useWorkspace, WORKSPACE_TITLES, type LeftTab, type WorkspaceName } from "./native-studio-prefs";
import { NUDGE_BIG, STUDIO_TABS, unlistedDocuments, type StudioAction, type StudioTab } from "./native-studio-state";
import { copyStudioTsx, type StudioStore } from "./native-studio-store";
import { reportImport } from "./native-studio-media";
import { FOLLOW_TITLES, FORMAT_TITLES, ROW_TITLES } from "./native-studio-timeline-commands";

export const LEFT_TITLES: Record<LeftTab, string> = { media: "Media", text: "Text", shapes: "Shapes", elements: "Elements", effects: "Effects", captions: "Captions", layers: "Layers" };
export const TAB_TITLES: Record<StudioTab, string> = { inspector: "Style", animate: "Motion", markers: "Markers", history: "History", problems: "Problems" };

const act = (action: StudioAction) => (store: StudioStore): void => {
  store.endGesture();
  store.dispatch(action);
};
const show = (dialog: StudioDialog) => (store: StudioStore): void => {
  const { dialog: open } = appOf(store);
  open.set(untracked(open) === dialog ? null : dialog);
};
const step = (by: number) => (store: StudioStore): void => {
  store.endGesture();
  store.dispatch({ type: "SEEK", frame: store.frame() + by });
};
const NO_COMP = "This file has no composition";
const hasComp = (store: StudioStore): boolean => store.comp() !== null;
const hasFile = (store: StudioStore): boolean => store.sidecarPath() !== null;
const canSave = (store: StudioStore): boolean => store.saveStatus() !== "saving";

export function save(store: StudioStore): void {
  if (untracked(() => canSave(store))) void appOf(store).safety.save();
}

export async function importMedia(store: StudioStore): Promise<void> {
  setLayout({ leftOpen: true, leftTab: "media" });
  const { media } = appOf(store);
  reportImport(await media.pick().catch((error: unknown) => ({ added: [], failed: [error instanceof Error ? error.message : String(error)] })));
}

async function copyTsx(store: StudioStore): Promise<void> {
  const result = await copyStudioTsx(store);
  toast(result === "failed" ? { title: "The layers were not copied", tone: "danger" } : { title: "Layers copied as TSX", tone: "success" });
}

function switchWorkspace(store: StudioStore, name: WorkspaceName): void {
  useWorkspace(name);
  store.dispatch({ type: "SET_TAB", tab: name === "animate" ? "animate" : "inspector" });
}

const SHELL_COMMANDS: readonly BoundCommand[] = [
  { id: "file.import", title: "Import media…", section: "File", icon: "import", shortcut: "mod+i", keywords: ["add", "video", "picture", "sound"], run: (store) => void importMedia(store), enabled: (store) => appOf(store).host !== null, needs: "The helper process is not running" },
  { id: "file.save", title: "Save", section: "File", icon: "save", shortcut: "mod+s", keywords: ["sidecar"], run: save, enabled: canSave, needs: "It is being saved" },
  { id: "file.versions", title: "Versions and copies…", section: "File", icon: "history", shortcut: "mod+shift+s", keywords: ["snapshot", "save as", "backup", "restore"], run: show("versions"), enabled: hasFile, needs: "This project has no file to save to" },
  { id: "file.copyOverlay", title: "Copy layers from a composition…", section: "File", icon: "duplicate", keywords: ["duplicate composition"], run: show("copyOverlay"), enabled: (store) => store.ui().comps.length > 1 || unlistedDocuments(store.ui().comps, store.ui().documents).length > 0, needs: "This file has one composition only" },
  { id: "file.revert", title: "Revert to the saved file…", section: "File", icon: "reset", danger: true, run: show("revert"), enabled: (store) => hasFile(store) && store.dirty(), needs: "There is nothing to revert" },
  { id: "file.export", title: "Export…", section: "File", icon: "export", shortcut: "mod+e", keywords: ["render", "mp4", "video", "gif"], run: (store) => openExport(appOf(store)), enabled: canExport, needs: NO_COMP },
  { id: "file.exportFrame", title: "Export this frame…", section: "File", icon: "image", shortcut: "mod+shift+e", keywords: ["still", "png", "screenshot"], run: (store) => openExport(appOf(store), { format: "still", range: "frame" }), enabled: canExport, needs: NO_COMP },
  { id: "file.copyTsx", title: "Copy the layers as TSX", section: "File", icon: "copy", run: (store) => void copyTsx(store), enabled: hasComp, needs: NO_COMP },
  { id: "file.queue", title: "Show the export queue", section: "File", icon: "export", run: (store) => appOf(store).queueShown.set(!appOf(store).queueShown()), checked: (store) => appOf(store).queueShown() },
  { id: "file.close", title: "Close the window", section: "File", shortcut: "mod+w", run: (store) => requestClose(store) },
  { id: "edit.undo", title: "Undo", section: "Edit", icon: "undo", shortcut: "mod+z", repeat: true, run: act({ type: "UNDO" }), enabled: (store) => store.canUndo(), needs: "There is nothing to undo" },
  { id: "edit.redo", title: "Redo", section: "Edit", icon: "redo", shortcut: "mod+shift+z", otherShortcuts: ["mod+y"], repeat: true, run: act({ type: "REDO" }), enabled: (store) => store.canRedo(), needs: "There is nothing to redo" },
  {
    id: "edit.release",
    title: "Clear the selection and take the Select tool",
    section: "Select",
    shortcut: "escape",
    run: (store) => {
      act({ type: "CLEAR_SELECTION" })(store);
      act({ type: "SELECT_TOOL", tool: "select" })(store);
    },
  },
  { id: "play.toggle", title: "Play or pause", section: "Playback", icon: "play", shortcut: "space", run: act({ type: "TOGGLE_PLAY" }), enabled: hasComp, needs: NO_COMP },
  { id: "play.previous", title: "Previous frame", section: "Playback", icon: "previousFrame", shortcut: "left", repeat: true, run: step(-1), enabled: hasComp, needs: NO_COMP },
  { id: "play.next", title: "Next frame", section: "Playback", icon: "nextFrame", shortcut: "right", repeat: true, run: step(1), enabled: hasComp, needs: NO_COMP },
  { id: "play.back", title: `Back ${NUDGE_BIG} frames`, section: "Playback", shortcut: "shift+left", repeat: true, run: step(-NUDGE_BIG), enabled: hasComp, needs: NO_COMP },
  { id: "play.forward", title: `Forward ${NUDGE_BIG} frames`, section: "Playback", shortcut: "shift+right", repeat: true, run: step(NUDGE_BIG), enabled: hasComp, needs: NO_COMP },
  { id: "play.start", title: "Go to the start", section: "Playback", icon: "start", shortcut: "home", run: act({ type: "SEEK", frame: 0 }), enabled: hasComp, needs: NO_COMP },
  { id: "play.end", title: "Go to the end", section: "Playback", icon: "end", shortcut: "end", run: (store) => act({ type: "SEEK", frame: (store.comp()?.duration ?? 1) - 1 })(store), enabled: hasComp, needs: NO_COMP },
  { id: "play.loop", title: "Loop", section: "Playback", icon: "loop", shortcut: "l", run: act({ type: "TOGGLE_LOOP" }), checked: (store) => store.ui().loop, enabled: hasComp, needs: NO_COMP },
  { id: "play.in", title: "Set the in point", section: "Playback", icon: "markIn", shortcut: "i", run: act({ type: "SET_IN" }), enabled: hasComp, needs: NO_COMP },
  { id: "play.out", title: "Set the out point", section: "Playback", icon: "markOut", shortcut: "o", run: act({ type: "SET_OUT" }), enabled: hasComp, needs: NO_COMP },
  { id: "play.clearMarks", title: "Clear the in and out points", section: "Playback", shortcut: "alt+x", run: act({ type: "CLEAR_MARKS" }), enabled: (store) => store.ui().inFrame !== null || store.ui().outFrame !== null, needs: "There is no in or out point" },
  { id: "play.marker", title: "Add or remove a marker", section: "Playback", icon: "marker", shortcut: "m", keywords: ["note"], run: (store) => act({ type: "ADD_MARKER", frame: store.frame() })(store), enabled: hasComp, needs: NO_COMP },
  ...LIBRARY.map((item): BoundCommand => ({ id: `add.${item.id}`, title: item.label, section: "Add", icon: item.icon, keywords: [item.title, "insert"], run: (store) => addFromLibrary(store, item), enabled: hasComp, needs: NO_COMP })),
  ...LEFT_TABS.map((tab): BoundCommand => ({ id: `panel.${tab}`, title: `${LEFT_TITLES[tab]} panel`, section: "Panels", run: () => setLayout({ leftOpen: true, leftTab: tab }), checked: () => studioLayout().leftOpen && studioLayout().leftTab === tab })),
  { id: "panel.left", title: "Left panel", section: "Panels", icon: "sidebarLeft", shortcut: "mod+alt+[", run: () => setLayout({ leftOpen: !untracked(studioLayout).leftOpen }), checked: () => studioLayout().leftOpen },
  { id: "panel.right", title: "Right panel", section: "Panels", icon: "sidebarRight", shortcut: "mod+alt+]", run: () => setLayout({ rightOpen: !untracked(studioLayout).rightOpen }), checked: () => studioLayout().rightOpen },
  ...STUDIO_TABS.map((tab, index): BoundCommand => ({
    id: `panel.${tab}`,
    title: `${TAB_TITLES[tab]} panel`,
    section: "Panels",
    shortcut: String(index + 1),
    run: (store) => {
      setLayout({ rightOpen: true });
      store.dispatch({ type: "SET_TAB", tab });
    },
    checked: (store) => studioLayout().rightOpen && store.activeTab() === tab,
  })),
  ...(Object.keys(WORKSPACE_TITLES) as WorkspaceName[]).map(
    (name, index): BoundCommand => ({ id: `workspace.${name}`, title: `${WORKSPACE_TITLES[name]} workspace`, section: "Workspace", shortcut: `mod+alt+${index + 1}`, keywords: ["layout"], run: (store) => switchWorkspace(store, name), checked: () => studioLayout().workspace === name }),
  ),
  { id: "workspace.reset", title: "Reset this workspace", section: "Workspace", icon: "reset", keywords: ["layout", "panels"], run: (store) => switchWorkspace(store, untracked(studioLayout).workspace) },
  { id: "view.theme", title: "Light appearance", section: "View", icon: "theme", keywords: ["dark", "theme"], run: () => setPrefs({ theme: untracked(studioPrefs).theme === "dark" ? "light" : "dark" }), checked: () => studioPrefs().theme === "light" },
  { id: "app.preferences", title: "Preferences…", section: "Studio", icon: "settings", shortcut: "mod+,", keywords: ["settings", "options"], run: show("preferences") },
  { id: "app.palette", title: "Search commands…", section: "Studio", icon: "command", shortcut: "mod+k", run: show("palette") },
  { id: "app.shortcuts", title: "Keyboard shortcuts", section: "Studio", icon: "command", shortcut: "shift+/", keywords: ["keys", "rebind"], run: show("shortcuts") },
  { id: "app.help", title: "Help", section: "Studio", icon: "help", shortcut: "f1", keywords: ["docs", "manual"], run: show("help") },
  { id: "app.system", title: "Check this computer", section: "Studio", icon: "info", keywords: ["ffmpeg", "gpu", "doctor"], run: show("system") },
];

export function requestClose(store: StudioStore): void {
  const app = appOf(store);
  const busy = (): boolean => untracked(app.exports.jobs).some((job) => job.state === "running" || job.state === "waiting");
  if (untracked(store.dirty) || busy()) {
    app.dialog.set("close");
    return;
  }
  if (untracked(store.saveStatus) === "saving" || app.safety.isSaving()) {
    void app.safety.whenSaved().then(() => {
      if (untracked(store.dirty) || untracked(store.saveStatus) === "error" || busy()) app.dialog.set("close");
      else app.window?.close();
    });
    return;
  }
  app.window?.close();
}

export const studioCommandList: readonly BoundCommand[] = [...editorCommands, ...SHELL_COMMANDS];

export type StudioKeys = Readonly<Record<string, string | null>>;

// why: NSH throws when an app binds a key the platform or its dev host keeps.
const PLATFORM_KEYS = new Set(["mod+q", "mod+h", "mod+alt+h", "mod+m", "mod+r", "mod+ctrl+f", "alt+f4", "f11"]);

export function canBind(keys: string): boolean {
  if (PLATFORM_KEYS.has(normalKeys(keys))) return false;
  try {
    keymap.label(keys);
    return true;
  } catch {
    return false;
  }
}

export function keysOf(command: BoundCommand, keys: StudioKeys): string[] {
  const chosen = keys[command.id];
  if (chosen === null) return [];
  if (chosen !== undefined && canBind(chosen)) return [chosen];
  return [...(command.shortcut === undefined ? [] : [command.shortcut]), ...(command.otherShortcuts ?? [])];
}

const MODIFIER_ORDER = ["mod", "ctrl", "alt", "shift"];

export function normalKeys(keys: string): string {
  const parts = keys.toLowerCase().split("+");
  const key = parts.pop() ?? "";
  return [...MODIFIER_ORDER.filter((modifier) => parts.includes(modifier)), key].join("+");
}

function sharedByDesign(a: BoundCommand, b: BoundCommand, key: string): boolean {
  const own = (command: BoundCommand): string[] => keysOf(command, {}).map(normalKeys);
  return own(a).includes(key) && own(b).includes(key);
}

export function keyConflicts(id: string, wanted: string, keys: StudioKeys, commands: readonly BoundCommand[] = studioCommandList): BoundCommand[] {
  const key = normalKeys(wanted);
  const command = commands.find((candidate) => candidate.id === id);
  return commands.filter((other) => other.id !== id && keysOf(other, keys).map(normalKeys).includes(key) && !(command !== undefined && sharedByDesign(command, other, key)));
}

export function keyTable(keys: StudioKeys, commands: readonly BoundCommand[] = studioCommandList): Map<string, BoundCommand[]> {
  const table = new Map<string, BoundCommand[]>();
  for (const command of commands) {
    for (const key of keysOf(command, keys).map(normalKeys)) table.set(key, [...(table.get(key) ?? []), command]);
  }
  return table;
}

export function commandsFor(store: StudioStore, keys: StudioKeys, commands: readonly BoundCommand[] = studioCommandList): StudioCommand[] {
  return commands.map(({ run, enabled, checked, ...rest }) => {
    const [shortcut, ...otherShortcuts] = keysOf({ run, ...rest }, keys);
    return {
      ...rest,
      shortcut,
      otherShortcuts,
      run: () => run(store),
      ...(enabled === undefined ? {} : { enabled: computed(() => enabled(store)) }),
      ...(checked === undefined ? {} : { checked: computed(() => checked(store)) }),
    };
  });
}

const added = (group: LibraryGroup): string[] => LIBRARY.filter((item) => item.group === group).map((item) => `add.${item.id}`);

export const STUDIO_MENUS: readonly MenuTitle[] = [
  { title: "File", items: ["file.import", "-", "file.save", "file.versions", "file.copyOverlay", "file.revert", "-", "file.export", "file.exportFrame", "file.queue", "file.copyTsx", "-", "file.close"] },
  { title: "Edit", items: ["edit.undo", "edit.redo", "-", "timeline.cut", "timeline.copy", "timeline.paste", "timeline.duplicate", "timeline.delete", "-", "style.copy", "style.paste", "animation.copy", "animation.paste", "animation.remove", "-", "stage.selectAll", "stage.invert", "stage.deselect", "-", "stage.open", "stage.leaveGroup", "stage.crop", "stage.mask", "stage.removeMask"] },
  { title: "Add", items: [{ title: "Text", icon: "text", items: added("text") }, { title: "Shape", icon: "shape", items: added("shapes") }, { title: "Element", icon: "layers", items: added("elements") }] },
  {
    title: "Clip",
    items: ["timeline.split", "timeline.splitAll", "timeline.trimStart", "timeline.trimEnd", "timeline.rippleDelete", "timeline.closeGaps", "-", "timeline.group", "timeline.ungroup", "timeline.visibility", "timeline.lock", "timeline.rename", "-", "timeline.nudgeLeft", "timeline.nudgeRight", "-", "timeline.mute", "timeline.solo"],
  },
  {
    title: "Timeline",
    items: [
      "timeline.snapping", "timeline.ripple", "-", "timeline.graph", "timeline.keyframes", "timeline.previousKeyframe", "timeline.nextKeyframe", "-",
      "timeline.zoomIn", "timeline.zoomOut", "timeline.fit", "timeline.zoomSelection", "timeline.zoomMarks", "-",
      { title: "Row height", items: Object.keys(ROW_TITLES).map((name) => `timeline.rows.${name}`) },
      { title: "Follow the playhead", items: Object.keys(FOLLOW_TITLES).map((name) => `timeline.follow.${name}`) },
      { title: "Time format", items: Object.keys(FORMAT_TITLES).map((name) => `timeline.format.${name}`) },
    ],
  },
  {
    title: "Arrange",
    items: [
      "stage.order.front", "stage.order.up", "stage.order.down", "stage.order.back", "-",
      { title: "Align", icon: "alignLeft", items: ["stage.align.left", "stage.align.centerH", "stage.align.right", "-", "stage.align.top", "stage.align.centerV", "stage.align.bottom"] },
      "stage.distribute.horizontal", "stage.distribute.vertical", "stage.matchWidth", "stage.matchHeight", "-", "stage.flipHorizontal", "stage.flipVertical",
    ],
  },
  { title: "Playback", items: ["play.toggle", "play.loop", "-", "play.previous", "play.next", "play.start", "play.end", "timeline.previousEdit", "timeline.nextEdit", "timeline.goTo", "-", "play.in", "play.out", "timeline.marksToSelection", "play.clearMarks", "play.marker"] },
  {
    title: "View",
    items: [
      "stage.zoomIn", "stage.zoomOut", "stage.fit", "stage.fill", "stage.zoom50", "stage.zoom100", "stage.zoom200", "stage.zoomSelection", "stage.fullscreen", "-",
      "stage.grid", "stage.safe", "stage.rulers", "stage.guides", "stage.lockGuides", "stage.clearGuides", "stage.snapping", "stage.motionPath", "stage.checkerboard", "stage.exact", "stage.compare", "-",
      { title: "Workspace", items: ["workspace.edit", "workspace.animate", "workspace.captions", "workspace.colour", "-", "workspace.reset"] },
      { title: "Panels", items: [...LEFT_TABS.map((tab) => `panel.${tab}`), "-", ...STUDIO_TABS.map((tab) => `panel.${tab}`)] },
      "panel.left", "panel.right", "view.theme",
    ],
  },
  { title: "Help", items: ["app.palette", "app.shortcuts", "app.help", "app.system"] },
];
