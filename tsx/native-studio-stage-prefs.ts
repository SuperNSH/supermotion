import { isBoolean, keepSignals, oneOf, readKept, readStored, writeKept, type Checks, type Kept } from "./native-studio-prefs";
import { GRID_SIZES, PASTEBOARDS, SAFE_KINDS, stageSettings, type GridSize, type Pasteboard, type SafeKind, type StageQuality } from "./native-studio-stage-view";
import type { StudioStore } from "./native-studio-store";

export type StagePrefs = {
  snapping: boolean;
  rulers: boolean;
  guidesShown: boolean;
  gridSize: GridSize;
  safeKind: SafeKind;
  pasteboard: Pasteboard;
  checkerboard: boolean;
  exact: "auto" | "live";
  quality: StageQuality;
  encloses: boolean;
  motionPath: boolean;
};

const STORAGE_KEY = "supermotion.studio.stage";

export const DEFAULT_STAGE: StagePrefs = { snapping: true, rulers: false, guidesShown: true, gridSize: "thirds", safeKind: "tv", pasteboard: "studio", checkerboard: true, exact: "auto", quality: 1, encloses: false, motionPath: true };

const CHECKS: Checks<StagePrefs> = {
  snapping: isBoolean,
  rulers: isBoolean,
  guidesShown: isBoolean,
  gridSize: oneOf(...GRID_SIZES),
  safeKind: oneOf(...SAFE_KINDS.map(({ kind }) => kind)),
  pasteboard: oneOf(...PASTEBOARDS.map(({ kind }) => kind)),
  checkerboard: isBoolean,
  exact: oneOf<"auto" | "live">("auto", "live"),
  quality: oneOf<StageQuality>(1, 0.5, 0.25),
  encloses: isBoolean,
  motionPath: isBoolean,
};

function signalsOf(store: StudioStore): Kept<StagePrefs> {
  const { snapping, rulers, guidesShown, gridSize, safeKind, pasteboard, checkerboard, exact, quality, encloses, motionPath } = stageSettings(store);
  return { snapping, rulers, guidesShown, gridSize, safeKind, pasteboard, checkerboard, exact, quality, encloses, motionPath };
}

export const parseStage = (text: string | null): StagePrefs => readStored(text, CHECKS, DEFAULT_STAGE);
export const readStage = (store: StudioStore): StagePrefs => readKept(signalsOf(store));
export const setStage = (store: StudioStore, settings: StagePrefs): void => writeKept(signalsOf(store), settings);
export const keepStageSettings = (store: StudioStore): void => keepSignals(STORAGE_KEY, signalsOf(store), CHECKS, DEFAULT_STAGE);
