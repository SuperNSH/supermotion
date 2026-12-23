import { untracked, type Point } from "nsh";

import type { HostMediaKind, StudioHost } from "./native-studio-host";
import type { StudioKind, StudioLayer } from "./native-studio-model";
import { toast } from "./native-studio-panels";
import type { StudioStore } from "./native-studio-store";

export type MediaDrag = { kind: "media"; path: string; mediaKind: HostMediaKind };
export type MediaHost = Pick<StudioHost, "probe" | "captions">;
export type MediaPlace = { at?: Point; from?: number; index?: number; parent?: string | null };

export const LAYER_KIND_OF: Partial<Record<HostMediaKind, StudioKind>> = { image: "image", video: "video", audio: "audio", captions: "caption" };
export const STILL_SECONDS = 4;

export function mediaDrag(value: unknown): MediaDrag | null {
  if (typeof value !== "object" || value === null) return null;
  const drag = value as Partial<Record<string, unknown>>;
  return drag.kind === "media" && typeof drag.path === "string" && LAYER_KIND_OF[drag.mediaKind as HostMediaKind] !== undefined ? (value as MediaDrag) : null;
}

export function layerNameOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1).replace(/\.[^.]*$/, "").slice(0, 80);
}

export function reportUnread(path: string): (error: unknown) => void {
  return (error) => void toast({ title: `${path.slice(path.lastIndexOf("/") + 1)} could not be added`, message: error instanceof Error ? error.message : String(error), tone: "danger" });
}

export async function addMedia(store: StudioStore, host: MediaHost | null, media: { path: string; mediaKind: HostMediaKind }, place: MediaPlace = {}): Promise<StudioLayer | null> {
  const { path, mediaKind } = media;
  const kind = LAYER_KIND_OF[mediaKind];
  const comp = untracked(store.comp);
  if (kind === undefined || comp === null) return null;
  const cues = kind === "caption" ? ((await host?.captions(path, comp.fps)) ?? []) : undefined;
  const info = kind === "caption" ? null : ((await host?.probe(path).catch(() => null)) ?? null);
  if (untracked(store.comp)?.id !== comp.id) return null;
  const size = info?.width !== undefined && info.height !== undefined ? { width: info.width, height: info.height } : undefined;
  const seconds = kind === "image" ? STILL_SECONDS : (info?.seconds ?? STILL_SECONDS);
  const duration = cues === undefined ? Math.round(seconds * comp.fps) : Math.max(0, ...cues.map((cue) => cue.to));
  const { at, ...where } = place;
  const before = untracked(store.layers);
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label: `Add ${path.slice(path.lastIndexOf("/") + 1)}` });
  store.dispatch({ type: "ADD_LAYER", kind, ...where, ...(at === undefined ? {} : { at }), ...(cues === undefined ? { src: path } : { cues }), ...(size === undefined ? {} : { size }), duration: Math.max(1, duration) });
  const added = untracked(store.layers).find((candidate) => !before.includes(candidate)) ?? null;
  if (added !== null) store.dispatch({ type: "UPDATE_LAYER", id: added.id, patch: { name: layerNameOf(path) } });
  store.endGesture();
  return added;
}
