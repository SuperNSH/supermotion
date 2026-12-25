import { computed } from "nsh";
import { useKitLive } from "./kit";
import { parsePath, type PathData, type PathInput } from "./path";

export type PathOffsetOptions = { join?: "miter" | "round" | "bevel" };

export type PathBooleanOperation = "union" | "difference" | "intersect" | "exclude";

const JOINS = ["miter", "round", "bevel"];
const OPERATIONS = ["union", "difference", "intersect", "exclude"];
const NOTHING: PathData = [];

type Live<T> = T | (() => T);

function read<T>(value: Live<T>): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

function pathOf(input: Live<PathInput>): PathData {
  const path = read(input);
  return typeof path === "string" ? parsePath(path) : path;
}

function usePathTool(args: () => Record<string, unknown>): () => PathData {
  const answer = useKitLive<PathData>("path-tool", args, NOTHING);
  return computed(() => answer());
}

export function usePathOffset(d: Live<PathInput>, amount: Live<number>, options: PathOffsetOptions = {}): () => PathData {
  const join = options.join ?? "miter";
  if (!JOINS.includes(join)) throw new Error(`usePathOffset: join must be miter, round or bevel, got ${join}`);
  return usePathTool(() => {
    const by = read(amount);
    if (!Number.isFinite(by)) throw new Error(`usePathOffset: amount must be a finite number, got ${by}`);
    return { tool: "offset", a: pathOf(d), amount: by, join };
  });
}

export function useRoundedPath(d: Live<PathInput>, radius: Live<number>): () => PathData {
  return usePathTool(() => {
    const by = read(radius);
    if (!Number.isFinite(by) || by < 0) {
      throw new Error(`useRoundedPath: radius must be a finite number of at least 0, got ${by}`);
    }
    return { tool: "round", a: pathOf(d), radius: by };
  });
}

export function usePathBoolean(a: Live<PathInput>, b: Live<PathInput>, operation: PathBooleanOperation): () => PathData {
  if (!OPERATIONS.includes(operation)) {
    throw new Error(`usePathBoolean: operation must be union, difference, intersect or exclude, got ${operation}`);
  }
  return usePathTool(() => ({ tool: "boolean", a: pathOf(a), b: pathOf(b), operation }));
}
