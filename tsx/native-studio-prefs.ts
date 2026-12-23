import { effect, signal, Storage, untracked, type Signal } from "nsh";

import { studioTheme, type ThemeName } from "./native-studio-theme";

export type WorkspaceName = "edit" | "animate" | "captions" | "colour";
export type LeftTab = "media" | "text" | "shapes" | "elements" | "effects" | "captions" | "layers";
export type SourceEditor = "default" | "vscode" | "cursor" | "zed";

export type StudioPrefs = {
  theme: ThemeName;
  recoverySeconds: number;
  versionsKept: number;
  sourceEditor: SourceEditor;
  notifyExports: boolean;
  welcome: boolean;
  keys: Record<string, string | null>;
};

export type StudioLayout = {
  workspace: WorkspaceName;
  leftOpen: boolean;
  rightOpen: boolean;
  leftSize: number;
  rightSize: number;
  leftTab: LeftTab;
  mediaView: "grid" | "list";
};

export const DEFAULT_PREFS: StudioPrefs = {
  theme: "dark",
  recoverySeconds: 2,
  versionsKept: 20,
  sourceEditor: "default",
  notifyExports: true,
  welcome: true,
  keys: {},
};

export const LEFT_TABS: readonly LeftTab[] = ["media", "text", "shapes", "elements", "effects", "captions", "layers"];
export const LEFT_RANGE = { min: 232, max: 560 } as const;
export const RIGHT_RANGE = { min: 280, max: 560 } as const;

const BASE_LAYOUT = { leftOpen: true, rightOpen: true, leftSize: 280, rightSize: 304, mediaView: "grid" } as const;

export const WORKSPACES: Record<WorkspaceName, StudioLayout> = {
  edit: { ...BASE_LAYOUT, workspace: "edit", leftTab: "media" },
  animate: { ...BASE_LAYOUT, workspace: "animate", leftTab: "layers", leftSize: 240, rightSize: 340 },
  captions: { ...BASE_LAYOUT, workspace: "captions", leftTab: "captions", leftSize: 340 },
  colour: { ...BASE_LAYOUT, workspace: "colour", leftTab: "effects", leftOpen: false, rightSize: 360 },
};

export const WORKSPACE_TITLES: Record<WorkspaceName, string> = { edit: "Edit", animate: "Animate", captions: "Captions", colour: "Colour" };

const PREFS_KEY = "supermotion.studio.preferences";
const LAYOUT_KEY = "supermotion.studio.layout";

export const studioPrefs = signal<StudioPrefs>(DEFAULT_PREFS);
export const studioLayout = signal<StudioLayout>(WORKSPACES.edit);

export type Check<T> = (value: unknown) => value is T;
export type Checks<T> = { [K in keyof T]: Check<T[K]> };

export const oneOf = <T>(...allowed: readonly T[]): Check<T> => (value): value is T => allowed.includes(value as T);
export const isBoolean: Check<boolean> = (value): value is boolean => typeof value === "boolean";
export const within = (min: number, max: number): Check<number> => (value): value is number => typeof value === "number" && value >= min && value <= max;
const isKeys: Check<Record<string, string | null>> = (value): value is Record<string, string | null> =>
  typeof value === "object" && value !== null && !Array.isArray(value) && Object.values(value).every((key) => key === null || typeof key === "string");

const PREF_CHECKS: Checks<StudioPrefs> = {
  theme: oneOf<ThemeName>("dark", "light"),
  recoverySeconds: within(1, 300),
  versionsKept: within(0, 200),
  sourceEditor: oneOf<SourceEditor>("default", "vscode", "cursor", "zed"),
  notifyExports: isBoolean,
  welcome: isBoolean,
  keys: isKeys,
};

const LAYOUT_CHECKS: Checks<StudioLayout> = {
  workspace: oneOf<WorkspaceName>("edit", "animate", "captions", "colour"),
  leftOpen: isBoolean,
  rightOpen: isBoolean,
  leftSize: within(LEFT_RANGE.min, LEFT_RANGE.max),
  rightSize: within(RIGHT_RANGE.min, RIGHT_RANGE.max),
  leftTab: oneOf(...LEFT_TABS),
  mediaView: oneOf<"grid" | "list">("grid", "list"),
};

export function readStored<T extends object>(text: string | null, checks: Checks<T>, defaults: T): T {
  if (text === null) return defaults;
  try {
    const stored = JSON.parse(text) as Record<string, unknown>;
    const next = { ...defaults };
    for (const key of Object.keys(checks) as (keyof T & string)[]) if (checks[key](stored[key])) next[key] = stored[key] as T[typeof key];
    return next;
  } catch {
    return defaults;
  }
}

export const parsePrefs = (text: string | null): StudioPrefs => readStored(text, PREF_CHECKS, DEFAULT_PREFS);
export const parseLayout = (text: string | null): StudioLayout => readStored(text, LAYOUT_CHECKS, WORKSPACES.edit);

let loading: Promise<void> | null = null;

export function loadPreferences(): Promise<void> {
  loading ??= Promise.all([Storage.getItem(PREFS_KEY), Storage.getItem(LAYOUT_KEY)]).then(
    ([prefs, layout]) => {
      studioPrefs.set(parsePrefs(prefs));
      studioLayout.set(parseLayout(layout));
      studioTheme.set(untracked(studioPrefs).theme);
    },
    () => {},
  );
  return loading;
}

export function setPrefs(changes: Partial<StudioPrefs>): void {
  const next = { ...untracked(studioPrefs), ...changes };
  studioPrefs.set(next);
  if (changes.theme !== undefined) studioTheme.set(changes.theme);
  void Storage.setItem(PREFS_KEY, JSON.stringify(next)).catch(() => {});
}

export function setLayout(changes: Partial<StudioLayout>): void {
  const next = { ...untracked(studioLayout), ...changes };
  studioLayout.set(next);
  void Storage.setItem(LAYOUT_KEY, JSON.stringify(next)).catch(() => {});
}

export function useWorkspace(name: WorkspaceName): void {
  setLayout({ ...WORKSPACES[name], mediaView: untracked(studioLayout).mediaView });
}

export type Kept<T extends object> = { [K in keyof T]: Signal<T[K]> };

export function readKept<T extends object>(signals: Kept<T>): T {
  return Object.fromEntries(Object.entries(signals).map(([key, value]) => [key, (value as Signal<unknown>)()])) as T;
}

export function writeKept<T extends object>(signals: Kept<T>, values: T): void {
  for (const key of Object.keys(signals) as (keyof T)[]) signals[key].set(values[key]);
}

export function keepSignals<T extends object>(storageKey: string, signals: Kept<T>, checks: Checks<T>, defaults: T): void {
  const kept = signal<string | null>(null);
  const text = (): string => JSON.stringify(readKept(signals));
  void Storage.getItem(storageKey).then(
    (stored) => {
      if (stored !== null) writeKept(signals, readStored(stored, checks, defaults));
      kept.set(untracked(text));
    },
    () => kept.set(untracked(text)),
  );
  effect(() => {
    const before = kept();
    const now = text();
    if (before === null || now === before) return;
    kept.set(now);
    void Storage.setItem(storageKey, now).catch(() => {});
  });
}

export function keysShown(command: { id: string; shortcut?: string }): string | undefined {
  const chosen = studioPrefs().keys[command.id];
  return chosen === null ? undefined : (chosen ?? command.shortcut);
}

export function resetPreferences(): void {
  setPrefs(DEFAULT_PREFS);
}
