import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";
import groups from "../fixtures/studio/format2-groups.studio.json";
import layers from "../fixtures/studio/format2-layers.studio.json";
import media from "../fixtures/studio/format2-media.studio.json";
import text from "../fixtures/studio/format2-text.studio.json";
import { diceOf, OUTSIDE_EDITS, randomAction, type Dice } from "./fuzz-actions.ts";

const SEEDS = 300;
const STEPS = 80;
const COMPS: S.StudioComp[] = [
  { id: "main", width: 640, height: 360, fps: 30, duration: 60 },
  { id: "other", width: 360, height: 640, fps: 60, duration: 90 },
];

const copy = (value: unknown): unknown => JSON.parse(JSON.stringify(value));

function start(seed: number): S.StudioState {
  const base = S.initialStudioState({ comps: COMPS, activeCompId: "main", documents: {} });
  const files = [groups, layers, media, text, { format: 2, compositions: {} }];
  return S.reduceStudio(base, { type: "LOAD_SIDECAR", json: files[seed % files.length] });
}

function shapeProblem(state: S.StudioState): string | null {
  for (const [compId, document] of Object.entries(state.documents)) {
    const known = new Map(document.layers.map((layer) => [layer.id, layer]));
    if (known.size !== document.layers.length) return `${compId} holds one id twice`;
    for (const layer of document.layers) {
      const seen = new Set<string>([layer.id]);
      for (let { parent } = layer; parent !== null; ) {
        const group = known.get(parent);
        if (group?.kind !== "group") return `the parent ${parent} of ${layer.id} is no group`;
        if (seen.has(parent)) return `the groups around ${layer.id} go in a circle`;
        seen.add(parent);
        parent = group.parent;
      }
      if (seen.size - 1 > S.MAX_GROUP_DEPTH) return `${layer.id} is ${seen.size - 1} groups deep`;
      if (!Number.isInteger(layer.from) || !Number.isInteger(layer.duration) || layer.from < 0 || layer.duration < 1) return `${layer.id} runs from ${layer.from} for ${layer.duration}`;
      for (const prop of [...S.KEYFRAME_PROPS, ...S.COLOR_PROPS]) {
        const frames = S.trackOf(layer, prop).map((keyframe) => keyframe.frame);
        if (frames.some((frame, index) => frame < 0 || frame >= layer.duration || (index > 0 && frame <= frames[index - 1]))) return `${layer.id} has ${prop} keyframes at ${frames.join(", ")} in ${layer.duration} frames`;
      }
    }
  }
  return null;
}

function asWritten(layer: S.StudioLayer): S.StudioLayer {
  const { starPoints, starInner, headLength, headAngle } = S.defaultLayer(layer.kind, "rect", 30);
  return { ...layer, ...(layer.shape === "star" ? {} : { starPoints, starInner }), ...(layer.shape === "arrow" ? {} : { headLength, headAngle }) };
}

function fileProblem(state: S.StudioState): string | null {
  const written = copy(S.serializeStudioSidecar(state));
  try {
    const read = S.parseStudioSidecar(written, (id) => state.comps.find((comp) => comp.id === id)?.fps ?? 30);
    for (const [id, document] of Object.entries(state.documents)) {
      const back = read[id] ?? { layers: [], markers: [] };
      const kept = { ...document, layers: document.layers.map(asWritten) };
      if (!S.sameData(back, kept)) return `${id} reads back as ${firstDifference(kept, back, id)}`;
    }
    return null;
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

function firstDifference(expected: unknown, found: unknown, at: string): string {
  if (typeof expected !== "object" || typeof found !== "object" || expected === null || found === null) return `${at}: ${JSON.stringify(found)}, not ${JSON.stringify(expected)}`;
  const [left, right] = [expected, found] as Record<string, unknown>[];
  const key = [...new Set([...Object.keys(left), ...Object.keys(right)])].find((name) => !S.sameData(left[name], right[name]));
  return key === undefined ? at : firstDifference(left[key], right[key], `${at}.${key}`);
}

function historyProblem(before: S.StudioState, action: S.StudioAction, after: S.StudioState): string | null {
  if (OUTSIDE_EDITS.includes(action.type)) return null;
  const grew = after.undoStack.length - before.undoStack.length;
  if (S.sameData(after.documents, before.documents)) return grew === 0 || !S.sameData(after.selectedIds, before.selectedIds) ? null : "a step that changed nothing can be undone";
  if (after.redoStack.length > 0) return "an edit left steps to redo";
  if (grew !== 1 && before.undoStack.length < S.MAX_UNDO) return `one edit is ${grew} undo steps`;
  const undone = S.reduceStudio(after, { type: "UNDO" });
  if (!S.sameData(undone.documents, before.documents)) return `undo gives ${firstDifference(before.documents, undone.documents, "documents")}`;
  if (!S.sameData(S.reduceStudio(undone, { type: "REDO" }).documents, after.documents)) return "redo does not give the edit back";
  return null;
}

function unwindProblem(state: S.StudioState): string | null {
  const seen = [state.documents];
  let back = state;
  while (back.undoStack.length > 0) {
    back = S.reduceStudio(back, { type: "UNDO" });
    seen.push(back.documents);
  }
  let forward = back;
  for (let index = seen.length - 1; index >= 0; index -= 1) {
    if (!S.sameData(forward.documents, seen[index])) return `redo step ${seen.length - 1 - index} differs from what undo showed`;
    forward = S.reduceStudio(forward, { type: "REDO" });
  }
  return null;
}

function gestureProblem(before: S.StudioState, dice: Dice): string | null {
  let state = S.reduceStudio(before, { type: "BEGIN_GESTURE", label: "Drag" });
  const types: string[] = [];
  for (let count = 0; count < 4; count += 1) {
    const action = randomAction(state, dice);
    if (OUTSIDE_EDITS.includes(action.type)) continue;
    types.push(action.type);
    state = S.reduceStudio(state, action);
  }
  const cancelled = S.reduceStudio(state, { type: "CANCEL_GESTURE" });
  if (!S.sameData(cancelled.documents, before.documents) || !S.sameData(cancelled.redoStack, before.redoStack)) return `a cancelled drag (${types.join(", ")}) leaves a change`;
  const ended = S.reduceStudio(state, { type: "END_GESTURE" });
  if (ended.undoStack === before.undoStack) return S.sameData(ended.documents, before.documents) ? null : `a drag (${types.join(", ")}) cannot be undone`;
  const undone = S.reduceStudio(ended, { type: "UNDO" });
  return S.sameData(undone.documents, before.documents) ? null : `a drag (${types.join(", ")}) is more than one undo step`;
}

function walk(seed: number, steps: number): number {
  const dice = diceOf(seed);
  const trail: string[] = [];
  let state = start(seed);
  let edits = 0;
  for (let count = 0; count < steps; count += 1) {
    const action = randomAction(state, dice);
    trail.push(JSON.stringify(action.type === "REPLAY_GESTURE" || action.type === "LOAD_SIDECAR" || action.type === "RESTORE_DOCUMENTS" ? action.type : action));
    const settled = state.gesture === null ? state : S.reduceStudio(state, { type: "END_GESTURE" });
    const after = S.reduceStudio(settled, action);
    const changed = after.documents !== settled.documents;
    const problem =
      (changed ? shapeProblem(after) ?? fileProblem(after) : null) ??
      historyProblem(settled, action, after) ??
      (count % 8 === 0 ? gestureProblem(after.gesture === null ? after : settled, dice) : null);
    if (problem !== null) throw new Error(`seed ${seed}, step ${count}: ${problem} after\n${trail.slice(-3).join("\n")}`);
    if (changed) edits += 1;
    state = after;
  }
  const problem = unwindProblem(state);
  if (problem !== null) throw new Error(`seed ${seed}: ${problem}`);
  return edits;
}

test("any run of any actions keeps a document both readers take, and undoes and redoes exactly", async () => {
  let edits = 0;
  const problems: string[] = [];
  for (let seed = 1; seed <= SEEDS; seed += 1) {
    try {
      edits += walk(seed, STEPS);
    } catch (error) {
      problems.push(error instanceof Error ? error.message : String(error));
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  if (problems.length > 0) throw new Error(problems.slice(0, 12).join("\n\n"));
  expect(edits).toBeGreaterThan(SEEDS * STEPS * 0.2);
}, 240000);
