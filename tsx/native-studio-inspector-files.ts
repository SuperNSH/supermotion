import { effect, signal, untracked } from "nsh";

import { isStaleHostAnswer, type HostMediaFile, type HostMediaKind, type StudioHost } from "./native-studio-host";
import { studioHost, type StudioStore } from "./native-studio-store";

export type InspectorHost = Pick<StudioHost, "listMedia" | "captions" | "waveform" | "probe" | "mediaVersion">;
export type ProjectFiles = { host: InspectorHost | null; of: (kind: HostMediaKind) => readonly string[]; error: () => string | null };

const overrides = new WeakMap<StudioStore, InspectorHost>();

export function setInspectorHost(store: StudioStore, host: InspectorHost): void {
  overrides.set(store, host);
}

export function reasonOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function useProjectFiles(store: StudioStore): ProjectFiles {
  const host = overrides.get(store) ?? studioHost(store);
  const files = signal<readonly HostMediaFile[]>([]);
  const error = signal<string | null>(null);
  effect(() => {
    host?.mediaVersion();
    untracked(() => {
      host?.listMedia().then(
        (next) => {
          files.set(next);
          error.set(null);
        },
        (reason: unknown) => {
          if (!isStaleHostAnswer(reason)) error.set(reasonOf(reason));
        },
      );
    });
  });
  return { host, error, of: (kind) => files().filter((file) => file.kind === kind).map((file) => file.path) };
}
