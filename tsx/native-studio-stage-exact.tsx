import { cleanup, computed, effect, Image, pixelRatio, signal, untracked, View, type JSX, type Signal, type ViewStyle } from "nsh";

import { isStaleHostAnswer, StudioHostError, type StudioHost } from "./native-studio-host";
import type { StudioStore } from "./native-studio-store";
import { placementOf, stageSettings } from "./native-studio-stage-view";
import { clamp, drawnLayers, serializeDocument, EMPTY_DOCUMENT, type StudioDocument } from "./native-studio-state";

export type ExactHost = Pick<StudioHost, "frame" | "probe" | "captions" | "sourcesVersion" | "sourceError">;
export type ExactPhase = "live" | "waiting" | "rendering" | "exact" | "missing" | "error" | "off";
export type ExactStatus = { phase: ExactPhase; message: string | null };
export type ExactPicture = { id: number; url: string; subject: string; scale: number };
export type ExactView = { status: () => ExactStatus; pictures: Signal<ExactPicture[]>; shown: Signal<number | null>; loaded: (picture: ExactPicture) => void; failed: (picture: ExactPicture, message: string) => void };

export const REST_MS = 150;
const MAX_SIDE = 4096;
const HOST_SCALE = { min: 0.05, max: 4 };
const LIVE: ExactStatus = { phase: "live", message: null };
const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, right: 0, bottom: 0 };

const identities = new WeakMap<object, number>();
let identity = 0;

function identityOf(value: object): number {
  const known = identities.get(value);
  if (known !== undefined) return known;
  identity += 1;
  identities.set(value, identity);
  return identity;
}

function placeOf(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  if (!(error instanceof StudioHostError) || error.file === null) return message;
  return `${error.file}${error.line === null ? "" : `:${error.line}${error.column === null ? "" : `:${error.column}`}`} ${message}`;
}

function drawnDocument(document: StudioDocument): object {
  const { markers: _markers, guides: _guides, ...drawn } = serializeDocument(document);
  return drawn;
}

export function exactScale(shown: number, quality: number, width: number, height: number): number {
  const wanted = shown * untracked(pixelRatio) * quality;
  return Number(clamp(Math.min(wanted, MAX_SIDE / Math.max(width, height)), HOST_SCALE.min, HOST_SCALE.max).toFixed(4));
}

export function useExactView(store: StudioStore, host: () => ExactHost | null): ExactView {
  const settings = stageSettings(store);
  const status = signal<ExactStatus>(LIVE, { equals: (a, b) => a.phase === b.phase && a.message === b.message });
  const pictures = signal<ExactPicture[]>([]);
  const shown = signal<number | null>(null);
  let nextId = 0;
  let timer: number | undefined;
  let running: AbortController | null = null;
  let subject = "";

  const stop = (): void => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    running?.abort();
    running = null;
  };
  const clear = (): void => {
    if (pictures().length > 0) pictures.set([]);
    if (shown() !== null) shown.set(null);
  };
  const wanted = computed(() => settings.exact() === "auto" || settings.compare());
  const scale = computed(() => {
    const comp = store.comp();
    return comp === null ? 1 : exactScale(placementOf(store).scale, settings.quality(), comp.width, comp.height);
  });

  effect(() => {
    const comp = store.comp();
    const document = store.ui().documents[comp?.id ?? ""] ?? EMPTY_DOCUMENT;
    const service = host();
    const sources = service?.sourcesVersion() ?? 0;
    const fault = service?.sourceError() ?? null;
    const resting = !store.playing() && !store.gesture() && settings.editing() === null;
    const frame = resting ? store.frame() : -1;
    const asked = wanted();
    const pixels = scale();
    const unread = settings.unread();
    const missing = resting && comp !== null && unread.length > 0 && drawnLayers(document.layers, frame, comp).some(({ layer }) => unread.includes(layer.id));
    untracked(() => {
      const key = [comp?.id, frame, identityOf(document.layers), document.props === undefined ? "" : identityOf(document.props), sources].join("/");
      stop();
      if (key !== subject || !resting || !asked) clear();
      subject = key;
      if (service === null || comp === null) {
        status.set({ phase: "off", message: "no renderer is connected" });
        return;
      }
      if (fault !== null) {
        clear();
        status.set({ phase: "error", message: placeOf(fault) });
        return;
      }
      if (!asked || !resting) {
        status.set(LIVE);
        return;
      }
      if (missing) {
        clear();
        status.set({ phase: "missing", message: null });
        return;
      }
      if (pictures().some((picture) => picture.id === shown() && picture.subject === key && picture.scale === pixels)) {
        status.set({ phase: "exact", message: null });
        return;
      }
      if (shown() === null) status.set({ phase: "waiting", message: null });
      timer = setTimeout(() => {
        timer = undefined;
        const abort = new AbortController();
        running = abort;
        if (untracked(shown) === null) status.set({ phase: "rendering", message: null });
        service.frame({ composition: comp.id, frame, scale: pixels, document: drawnDocument(document), props: null }, { signal: abort.signal }).then(
          (answer) => {
            if (running !== abort) return;
            running = null;
            nextId += 1;
            const picture = { id: nextId, url: answer.url, subject: key, scale: pixels };
            pictures.set([...untracked(pictures).filter((item) => item.id === untracked(shown)), picture]);
          },
          (error: unknown) => {
            if (running !== abort || isStaleHostAnswer(error)) return;
            running = null;
            clear();
            status.set({ phase: "error", message: placeOf(error) });
          },
        );
      }, REST_MS);
    });
  });
  cleanup(stop);

  return {
    status,
    pictures,
    shown,
    loaded: (picture) => {
      if (picture.subject !== subject || !untracked(pictures).some((item) => item.id === picture.id)) return;
      shown.set(picture.id);
      pictures.set([picture]);
      status.set({ phase: "exact", message: null });
    },
    failed: (picture, message) => {
      if (picture.subject !== subject) return;
      clear();
      status.set({ phase: "error", message });
    },
  };
}

export function ExactLayer(props: { exact: ExactView }) {
  const { exact } = props;
  return (
    <Each of={exact.pictures()} key={(picture) => String(picture.id)}>
      {(picture) => (
        <Image
          testID={exact.shown() === picture().id ? "stage-exact-picture" : "stage-exact-loading"}
          src={picture().url}
          fadeDuration={0}
          onLoad={() => exact.loaded(picture())}
          onError={(e) => exact.failed(picture(), e.message)}
          style={{ ...FILL, width: "100%", height: "100%", objectFit: "fill", opacity: exact.shown() === picture().id ? 1 : 0 }}
        />
      )}
    </Each>
  );
}

export function CompareWipe(props: { position: () => number; width: () => number; height: () => number; children: JSX.Element }) {
  const left = () => props.position() * props.width();
  return (
    <View testID="stage-compare" style={{ position: "absolute", left: left(), top: 0, width: Math.max(0, props.width() - left()), height: props.height(), overflow: "hidden" }}>
      <View style={{ position: "absolute", left: -left(), top: 0, width: props.width(), height: props.height() }}>{props.children}</View>
    </View>
  );
}
