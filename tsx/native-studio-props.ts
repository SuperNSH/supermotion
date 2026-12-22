import { computed } from "nsh";

import type { CompositionEntry } from "./host";
import type { StudioProps } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export type PropShape =
  | { type: "string"; multiline?: boolean; rows?: number; maxLength?: number }
  | { type: "number"; min?: number; max?: number; integer?: boolean }
  | { type: "boolean" }
  | { type: "color" }
  | { type: "enum"; values: readonly string[] }
  | { type: "array"; items: PropShape; minItems?: number; maxItems?: number; default?: unknown }
  | { type: "object"; fields: Readonly<Record<string, PropShape & PropNotes>> };
export type PropNotes = { description?: string; default?: unknown; required?: boolean };
export type PropField = { name: string; shape: PropShape & PropNotes };

function shapeOf(value: unknown): PropShape | null {
  switch (typeof value) {
    case "string":
      return /^#[0-9a-f]{3,8}$/i.test(value) ? { type: "color" } : { type: "string" };
    case "number":
      return { type: "number" };
    case "boolean":
      return { type: "boolean" };
    default:
      return null;
  }
}

export function propFields(entry: CompositionEntry | undefined): readonly PropField[] {
  if (entry === undefined) return [];
  const described = entry.schema?.describe() as unknown as PropShape | undefined;
  if (described?.type === "object") return Object.entries(described.fields).map(([name, shape]) => ({ name, shape }));
  return Object.entries(entry.defaultProps).flatMap(([name, value]) => {
    const shape = shapeOf(value);
    return shape === null ? [] : [{ name, shape }];
  });
}

export function emptyValue(shape: PropShape & PropNotes): unknown {
  if (shape.default !== undefined) return shape.default;
  switch (shape.type) {
    case "string":
      return "";
    case "number":
      return Math.max(shape.min ?? 0, Math.min(0, shape.max ?? 0));
    case "boolean":
      return false;
    case "color":
      return "#ffffff";
    case "enum":
      return shape.values[0];
    case "array":
      return Array.from({ length: shape.minItems ?? 0 }, () => emptyValue(shape.items));
    case "object":
      return Object.fromEntries(Object.entries(shape.fields).map(([name, field]) => [name, emptyValue(field)]));
  }
}

export function propsProblem(entry: CompositionEntry, props: StudioProps): string | null {
  try {
    entry.schema?.parse({ ...entry.defaultProps, ...props });
    return null;
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

export function documentProps(store: StudioStore): StudioProps | undefined {
  const { activeCompId, documents } = store.ui();
  return documents[activeCompId ?? ""]?.props;
}

export function stagedEntries(store: StudioStore): () => readonly CompositionEntry[] {
  return computed<readonly CompositionEntry[]>(() => {
    const entry = store.player.current();
    const props = documentProps(store);
    if (entry === undefined) return [];
    return [props === undefined ? entry : { ...entry, defaultProps: { ...entry.defaultProps, ...props } }];
  });
}
