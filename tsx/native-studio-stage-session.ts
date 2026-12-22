import { batch, untracked } from "nsh";

import type { StudioStore } from "./native-studio-store";
import { stageSettings, type TextEdit } from "./native-studio-stage-view";
import { layerById, lockedIn, originOf, type StudioLayer } from "./native-studio-state";

function cueNow(store: StudioStore, layer: StudioLayer): number {
  const local = store.player.frame() - originOf(store.layers(), layer) - layer.from;
  return layer.caption?.cues.findIndex((cue) => local >= cue.from && local < cue.to) ?? -1;
}

export function editedText(layer: StudioLayer, edit: TextEdit): string {
  return edit.cue === null ? (layer.text?.text ?? "") : (layer.caption?.cues[edit.cue]?.text ?? "");
}

export function beginTextEdit(store: StudioStore, id: string, created: boolean): void {
  untracked(() => {
    const layer = layerById(store.layers(), id);
    if (layer === undefined || layer.text === null || lockedIn(store.layers(), layer)) return;
    const cue = layer.caption === null ? null : cueNow(store, layer);
    if (cue !== null && cue < 0) {
      store.dispatch({ type: "SET_TAB", tab: "inspector" });
      return;
    }
    if (store.playing()) store.dispatch({ type: "PAUSE" });
    if (!created) store.dispatch({ type: "BEGIN_GESTURE", label: "Edit text" });
    const edit = { id, cue, created };
    batch(() => {
      stageSettings(store).draft.set(editedText(layer, edit));
      stageSettings(store).editing.set(edit);
    });
  });
}

export function writeTextEdit(store: StudioStore, value: string): void {
  untracked(() => {
    const { editing, draft } = stageSettings(store);
    const edit = editing();
    const layer = layerById(store.layers(), edit?.id ?? null);
    draft.set(value);
    if (edit === null || layer === undefined || value.trim() === "" || value === editedText(layer, edit)) return;
    if (edit.cue === null) {
      store.dispatch({ type: "UPDATE_LAYER", id: edit.id, patch: { text: { text: value } } });
      return;
    }
    const cues = (layer.caption?.cues ?? []).map((cue, index) => (index === edit.cue ? { from: cue.from, to: cue.to, text: value } : cue));
    store.dispatch({ type: "UPDATE_LAYER", id: edit.id, patch: { caption: { cues } } });
  });
}

export function endTextEdit(store: StudioStore): void {
  untracked(() => {
    const { editing, draft } = stageSettings(store);
    const edit = editing();
    if (edit === null) return;
    editing.set(null);
    const layer = layerById(store.layers(), edit.id);
    if (draft().trim() === "" && layer !== undefined) {
      if (edit.created) {
        store.dispatch({ type: "CANCEL_GESTURE" });
        return;
      }
      if (edit.cue === null) {
        store.dispatch({ type: "SELECT_LAYER", id: edit.id });
        store.dispatch({ type: "DELETE_SELECTED" });
      } else {
        store.dispatch({ type: "UPDATE_LAYER", id: edit.id, patch: { caption: { cues: (layer.caption?.cues ?? []).filter((_, index) => index !== edit.cue) } } });
      }
    }
    store.dispatch({ type: "END_GESTURE" });
  });
}

export function editSelectedText(store: StudioStore): void {
  const [layer] = store.selected();
  if (layer !== undefined) beginTextEdit(store, layer.id, false);
}
