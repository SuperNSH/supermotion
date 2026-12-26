import { signal, untracked } from "nsh";

import { appOf } from "../../../../tsx/native-studio-app";
import { commandsFor } from "../../../../tsx/native-studio-app-commands";
import { inspectorSession } from "../../../../tsx/native-studio-inspector-session";
import { setLayout, setPrefs, studioLayout, studioPrefs, WORKSPACES } from "../../../../tsx/native-studio-prefs";
import { stageSettings } from "../../../../tsx/native-studio-stage-view";
import type { StudioStore } from "../../../../tsx/native-studio-store";
import { timelineFollow, timelineFormat, timelineOf, timelineRipple, timelineRowSize, timelineSnapping } from "../../../../tsx/native-studio-timeline-model";

export type Swept = { id: string; title: string; enabled: boolean; changed: string[]; steps: number; error: string | null; needs: string | null };

export type Report = { sweep: string; swept: Swept[] };

export const sweepReport = signal("null");

// why: nsh interrupts a call into JS after 2000 ms.
const BATCH_MS = 300;
const NOT_HERE = new Set(["file.close", "file.import"]);
const OF_A_LAYER = /^(stage\.(open|enter|leave|edit|crop|mask|remove|align|distribute|match|flip|order|nudge|selectAll|invert)|timeline\.(?!follow|format|rows|zoomIn|zoomOut|fit)|style|animation)/;
export const DIALOGS: Record<string, string> = { "file.versions": "Versions and copies", "file.copyOverlay": "Copy layers into main", "file.revert": "Revert to the saved file", "file.export": "Export", "file.exportFrame": "Export", "app.preferences": "Preferences", "app.palette": "Commands", "app.shortcuts": "Keyboard shortcuts", "app.help": "Help", "app.system": "This computer" };
const BOX = { from: 0, duration: 60, x: 40, y: 30, width: 100, height: 60 };
const MASK = { shape: "rect", x: 0, y: 0, width: 0.5, height: 0.5 };
const LAYERS: Record<string, object[]> = {
  "a shape": [
    { ...BOX, id: "low", name: "low", kind: "shape", fill: "#00ff00" },
    { ...BOX, id: "one", name: "one", kind: "shape", fill: "#ff0000", from: 5, duration: 40, mask: MASK, transitionIn: { kind: "fade", duration: 5 }, keyframes: { x: [{ frame: 0, value: 40 }, { frame: 30, value: 90 }] } },
    { ...BOX, id: "high", name: "high", kind: "shape", fill: "#0000ff", from: 50, duration: 10 },
  ],
  text: [{ ...BOX, id: "words", name: "words", kind: "text", text: "Words" }],
  media: [{ ...BOX, id: "clip", name: "clip", kind: "video", src: "assets/city.mp4" }],
  three: ["a", "b", "c"].map((id, index) => ({ ...BOX, id, name: id, kind: "shape", fill: "#ff0000", x: 10 + index * index * 40, y: index * index * 20, width: 30 + index * 10, height: 20 + index * 10 })),
  "a group": [
    { ...BOX, id: "inner", name: "inner", kind: "shape", fill: "#ff0000", parent: "set" },
    { ...BOX, id: "set", name: "set", kind: "group", width: 200, height: 120 },
  ],
  "a locked layer": [{ ...BOX, id: "low", name: "low", kind: "shape", fill: "#00ff00" }, { ...BOX, id: "shut", name: "shut", kind: "text", text: "Shut", locked: true, mask: MASK, transitionIn: { kind: "fade", duration: 5 }, keyframes: { x: [{ frame: 0, value: 40 }, { frame: 30, value: 90 }] } }],
};
const SELECTED: Record<string, string[]> = { "a shape": ["one"], text: ["words"], media: ["clip"], three: ["a", "b", "c"], "a group": ["set"], "a locked layer": ["shut"] };

function parts(store: StudioStore): Record<string, string> {
  const app = appOf(store);
  const { undoStack: _undo, redoStack: _redo, gesture: _gesture, saved: _saved, dirty: _dirty, documents: _documents, nextId: _next, copies: _copies, ...ui } = store.ui() as unknown as Record<string, unknown>;
  const settings = Object.fromEntries(Object.entries(stageSettings(store)).filter(([name]) => !["box", "pictures", "unread", "hovered", "lastPressed"].includes(name)).map(([name, value]) => [name, value()]));
  const tl = timelineOf(store);
  const session = inspectorSession(store);
  const all: Record<string, unknown> = {
    ...ui,
    ...settings,
    layers: store.layers(),
    guides: store.ui().documents[store.ui().activeCompId ?? ""]?.guides ?? null,
    markers: store.markers(),
    playing: store.playing(),
    frame: store.frame(),
    selection: store.selection(),
    dialog: app.dialog(),
    queue: app.queueShown(),
    layout: studioLayout(),
    prefs: studioPrefs(),
    timelineView: tl.view(),
    dock: tl.mode(),
    lanes: [...tl.expanded()],
    solo: [...tl.soloed()],
    renaming: tl.renaming(),
    goingTo: tl.goingTo(),
    timelineSettings: [timelineFollow(), timelineFormat(), timelineRipple(), timelineRowSize(), timelineSnapping()],
    copied: [session.copiedAnimation(), session.copiedStyle()],
    saving: store.saveStatus(),
  };
  return Object.fromEntries(Object.entries(all).map(([name, value]) => [name, JSON.stringify(value) ?? ""]));
}

function lay(store: StudioStore, scene: string, selected: boolean): void {
  const app = appOf(store);
  const settings = stageSettings(store);
  const tl = timelineOf(store);
  store.dispatch({ type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers: LAYERS[scene] ?? [], markers: [] } } } });
  store.dispatch({ type: "PAUSE" });
  store.dispatch({ type: "SELECT_TOOL", tool: "select" });
  store.dispatch({ type: "SET_ZOOM", zoom: "fit" });
  store.dispatch({ type: "SET_PAN", x: 0, y: 0 });
  store.dispatch({ type: "CLEAR_MARKS" });
  store.dispatch({ type: "SEEK", frame: 20 });
  if (selected) store.dispatch({ type: "SELECT_LAYERS", ids: SELECTED[scene] ?? [] });
  else store.dispatch({ type: "CLEAR_SELECTION" });
  settings.mode.set(null);
  settings.editing.set(null);
  settings.fullscreen.set(false);
  settings.lastPressed.set("stage");
  tl.view.set({ start: 0, span: 60 });
  tl.expanded.set(new Set());
  tl.soloed.set(new Set());
  tl.renaming.set(null);
  tl.goingTo.set(false);
  app.dialog.set(null);
  app.queueShown.set(false);
  setLayout(WORKSPACES.edit);
  setPrefs({ theme: "dark" });
  timelineFollow.set("page");
  timelineFormat.set("timecode");
  timelineRowSize.set("normal");
  store.dispatch({ type: "SET_TAB", tab: "inspector" });
}

function sweepOne(store: StudioStore, id: string, scene: string, selected: boolean, playing: boolean): Swept {
  return untracked(() => {
    lay(store, scene, selected);
    if (playing) store.dispatch({ type: "PLAY" });
    const command = commandsFor(store, {}).find((candidate) => candidate.id === id)!;
    const enabled = command.enabled?.() ?? true;
    const before = parts(store);
    const steps = store.history().labels.length;
    let error: string | null = null;
    try {
      if (enabled && !(id in DIALOGS)) command.run();
    } catch (thrown) {
      error = String(thrown);
    }
    const after = parts(store);
    const title = typeof command.title === "function" ? command.title() : command.title;
    return { id, title, enabled, changed: enabled && id in DIALOGS ? ["dialog"] : Object.keys(after).filter((name) => after[name] !== before[name]), steps: store.history().labels.length - steps, error, needs: command.needs ?? null };
  });
}

export async function sweep(store: StudioStore, scene: string, selected: boolean, playing: boolean): Promise<Swept[]> {
  const all = scene === "empty" || scene === "a shape";
  const ids = commandsFor(store, {}).map(({ id }) => id).filter((id) => !NOT_HERE.has(id) && (all || OF_A_LAYER.test(id)));
  const rest = (): void => untracked(() => lay(store, "empty", false));
  const swept: Swept[] = [];
  let since = Date.now();
  for (const id of ids) {
    swept.push(sweepOne(store, id, scene, selected, playing));
    if (Date.now() - since < BATCH_MS) continue;
    rest();
    await new Promise((resume) => setTimeout(resume, 0));
    since = Date.now();
  }
  rest();
  return swept;
}

export function sweepActions(store: StudioStore): Record<string, () => void> {
  const run = (name: string, scene: string, selected: boolean, playing = false) => ({
    [`sweep: ${name}`]: () => void sweep(store, scene, selected, playing).then((swept) => sweepReport.set(JSON.stringify({ sweep: name, swept } satisfies Report))),
  });
  return {
    ...run("empty", "empty", false),
    ...run("nothing selected", "a shape", false),
    ...run("playing", "a shape", true, true),
    ...Object.assign({}, ...Object.keys(LAYERS).map((scene) => run(scene, scene, true))),
  };
}
