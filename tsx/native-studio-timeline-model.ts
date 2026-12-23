import { computed, effect, signal, untracked, type Accessor, type Signal, type ViewStyle } from "nsh";

import { previewSequences } from "./host";
import type { StudioHost } from "./native-studio-host";
import { originOf } from "./native-studio-eval";
import { clamp, type StudioLayer } from "./native-studio-model";
import { StripCache } from "./native-studio-timeline-media";
import { centreOn, clipX, fitView, frameAtX, framePx, heldView, pageTo, zoomAround, type TimeFormat, type TimelineView } from "./native-studio-timeline-math";
import { buildRows, rowsHeight, rowsWithin, type DropPlace, type Row, type RowSize } from "./native-studio-timeline-rows";
import type { StudioStore } from "./native-studio-store";

export type Cursor = NonNullable<ViewStyle["cursor"]>;
export type FollowMode = "page" | "smooth" | "off";
type DockMode = "clips" | "graph";
export type Box = { left: number; top: number; right: number; bottom: number };
type Tip = { x: number; y: number; text: string };
type Renaming = { kind: "layer"; id: string } | { kind: "marker"; frame: number };
export type Marks = { from: number; end: number };
export type Ghost = { from: number; duration: number; y: number; text: string };

export const MIN_DOCK_HEIGHT = 190;
export const DEFAULT_DOCK_HEIGHT = 340;
const OVERSCAN = 80;

export const timelineHeight = signal(DEFAULT_DOCK_HEIGHT);
export const timelineRowSize = signal<RowSize>("normal");
export const timelineSnapping = signal(true);
export const timelineRipple = signal(false);
export const timelineFollow = signal<FollowMode>("page");
export const timelineFormat = signal<TimeFormat>("timecode");

export type MediaHost = Pick<StudioHost, "status" | "mediaVersion" | "filmstrip" | "waveform" | "thumbnail" | "probe" | "captions">;

const NONE: ReadonlySet<string> = new Set();

function sameSet(previous: ReadonlySet<string> | undefined, next: ReadonlySet<string>): ReadonlySet<string> {
  return previous !== undefined && previous.size === next.size && [...next].every((item) => previous.has(item)) ? previous : next;
}

export class Timeline {
  readonly store: StudioStore;
  readonly strips: StripCache;
  readonly laneWidth = signal(0);
  readonly laneHeight = signal(0);
  readonly view: Signal<TimelineView>;
  readonly scrollTop = signal(0);
  readonly mode = signal<DockMode>("clips");
  readonly folded = signal<ReadonlySet<string>>(NONE);
  readonly expanded = signal<ReadonlySet<string>>(NONE);
  readonly soloed = signal<ReadonlySet<string>>(NONE);
  readonly dragging = signal(false);
  readonly cursor = signal<Cursor>("default");
  readonly hovered = signal<string | null>(null);
  readonly tip = signal<Tip | null>(null);
  readonly snapAt = signal<number | null>(null);
  readonly drop = signal<DropPlace | null>(null);
  readonly dropOn = signal<string | null>(null);
  readonly ghost = signal<Ghost | null>(null);
  readonly marquee = signal<Box | null>(null);
  readonly renaming = signal<Renaming | null>(null);
  readonly goingTo = signal(false);
  readonly duration: Accessor<number>;
  readonly fps: Accessor<number>;
  readonly rows: Accessor<Row[]>;
  readonly shownRows: Accessor<Row[]>;
  readonly selectedIds: Accessor<ReadonlySet<string>>;
  readonly selectedKeys: Accessor<ReadonlySet<string>>;
  readonly marks: Accessor<Marks | null>;

  constructor(store: StudioStore) {
    this.store = store;
    this.strips = new StripCache();
    this.duration = computed(() => Math.max(1, store.comp()?.duration ?? 0));
    this.fps = computed(() => store.comp()?.fps ?? 30);
    this.view = signal<TimelineView>(fitView(untracked(this.duration)));
    this.rows = computed<Row[]>((previous) =>
      buildRows({ layers: store.layers(), sequences: previewSequences(), size: timelineRowSize(), folded: this.folded(), expanded: this.expanded() }, previous),
    );
    this.shownRows = computed<Row[]>((previous) => {
      const top = this.scrollTop();
      const next = rowsWithin(this.rows(), top - OVERSCAN, top + this.laneHeight() + OVERSCAN);
      return previous !== undefined && previous.length === next.length && next.every((row, index) => row === previous[index]) ? previous : next;
    });
    this.marks = computed<Marks | null>((previous) => {
      const { inFrame, outFrame } = store.ui();
      if (inFrame === null && outFrame === null) return null;
      const next = { from: inFrame ?? 0, end: (outFrame ?? this.duration() - 1) + 1 };
      return previous?.from === next.from && previous.end === next.end ? previous : next;
    });
    this.selectedIds = computed<ReadonlySet<string>>((previous) => sameSet(previous, new Set(store.selection())));
    this.selectedKeys = computed<ReadonlySet<string>>((previous) => sameSet(previous, new Set(store.ui().selectedKeyframes.map(({ id, prop, frame }) => `${id}/${prop}/${frame}`))));
  }

  watch(): void {
    const compKey = (): string => {
      const comp = this.store.comp();
      return comp === null ? "" : `${comp.id}:${comp.duration}`;
    };
    let shown = untracked(compKey);
    effect(() => {
      const key = compKey();
      if (key === shown) return;
      shown = key;
      untracked(() => {
        this.view.set(fitView(this.duration()));
        this.scrollTop.set(0);
      });
    });
    let seen = untracked(this.store.frame);
    effect(() => {
      const frame = this.store.frame();
      if (frame === seen) return;
      seen = frame;
      untracked(() => this.follow(frame));
    });
    effect(() => {
      const most = this.mostScroll();
      untracked(() => {
        if (this.scrollTop() > most) this.scrollTop.set(most);
      });
    });
  }

  private follow(frame: number): void {
    const mode = timelineFollow();
    if (mode === "off" || this.dragging()) return;
    const view = this.view();
    const next = mode === "smooth" && this.store.playing() ? centreOn(frame, view, this.duration()) : pageTo(frame, view, this.duration());
    if (next !== view) this.view.set(next);
  }

  mostScroll(): number {
    return Math.max(0, rowsHeight(this.rows()) - this.laneHeight());
  }

  x(frame: number): number {
    return clipX(frame, this.laneWidth(), this.view());
  }

  frameAt(x: number): number {
    return frameAtX(x, this.laneWidth(), this.view());
  }

  readonly px = (): number => framePx(this.laneWidth(), this.view());

  show(view: TimelineView): void {
    const next = heldView(view, this.duration(), this.laneWidth());
    const now = this.view();
    if (next.start !== now.start || next.span !== now.span) this.view.set(next);
  }

  zoomTo(span: number, frame = this.store.frame()): void {
    this.view.set(zoomAround(this.view(), span, frame, this.duration(), this.laneWidth()));
  }

  scrollBy(dx: number, dy: number): void {
    const px = this.px();
    if (dx !== 0 && px > 0) this.show({ ...this.view(), start: this.view().start + dx / px });
    if (dy !== 0) this.scrollTop.set(clamp(this.scrollTop() + dy, 0, this.mostScroll()));
  }

  reveal(id: string): void {
    const row = this.rows().find((item) => item.key === id);
    if (row === undefined) return;
    const top = this.scrollTop();
    if (row.top < top) this.scrollTop.set(row.top);
    else if (row.top + row.height > top + this.laneHeight()) this.scrollTop.set(clamp(row.top + row.height - this.laneHeight(), 0, this.mostScroll()));
  }

  startOf(layer: StudioLayer): number {
    return originOf(this.store.layers(), layer) + layer.from;
  }

  toggle(set: Signal<ReadonlySet<string>>, id: string): void {
    const next = new Set(set());
    if (!next.delete(id)) next.add(id);
    set.set(next);
  }

  audible(layer: StudioLayer): boolean {
    if (layer.media === null || layer.media.muted) return false;
    return this.soloed().size === 0 || this.soloed().has(layer.id);
  }
}

const timelines = new WeakMap<StudioStore, Timeline>();

export function timelineOf(store: StudioStore): Timeline {
  const known = timelines.get(store);
  if (known !== undefined) return known;
  const made = new Timeline(store);
  timelines.set(store, made);
  return made;
}
