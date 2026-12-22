import { computed, effect, keymap, signal, untracked, type Signal } from "nsh";

import type { Gesture } from "./native-studio-number";
import type { KeyframeState } from "./native-studio-buttons";
import { FIELDS, NO_COLOR, colorOf, fieldsIn, hasCorners, type AnyField, type Field, type LayerEdit, type Rowed, type Traits } from "./native-studio-inspector-fields";
import {
  clamp,
  isColorProp,
  isKeyframeProp,
  lockedIn,
  originOf,
  propAt,
  sameData,
  trackOf,
  upsertKeyframe,
  type ColorProp,
  type LayerPatch,
  type LayerValue,
  type StudioAction,
  type StudioAlignTarget,
  type StudioEasing,
  type StudioFill,
  type StudioLayer,
  type StudioLayerPatch,
  type StudioPoint,
  type TrackProp,
} from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export type Takes = (traits: Traits) => boolean;
export type EditStep = Gesture & { run: (work: () => void) => void };
export type StepKind = "drag" | "typing";
export type LayerStyle = Pick<StudioLayerPatch, "opacity" | "blend" | "blur" | "backdropBlur" | "box" | "shadows" | "filters" | "filterOrder" | "padding" | "text" | "caption">;
export type CopiedAnimation = Pick<StudioLayer, "keyframes" | "colorKeyframes" | "transitionIn" | "transitionOut" | "textAnimation">;

const traitsByLook = new Map<string, Traits>();
const traitsByLayer = new WeakMap<StudioLayer, Traits>();

export function traitsOf(layer: StudioLayer): Traits {
  const known = traitsByLayer.get(layer);
  if (known !== undefined) return known;
  const fresh: Traits = {
    kind: layer.kind,
    shape: layer.shape,
    shadows: layer.shadows.length,
    corners: hasCorners(layer),
    mask: layer.mask !== null,
    motionIn: (layer.textAnimation?.in ?? null) !== null,
    motionOut: (layer.textAnimation?.out ?? null) !== null,
    transitionIn: layer.transitionIn !== null,
    transitionOut: layer.transitionOut !== null,
  };
  const look = Object.values(fresh).join("/");
  const traits = traitsByLook.get(look) ?? fresh;
  traitsByLook.set(look, traits);
  traitsByLayer.set(layer, traits);
  return traits;
}

export function hasTrack(layer: StudioLayer, prop: TrackProp): boolean {
  return trackOf(layer, prop).length > 0;
}

export type AnyKeyframe = { frame: number; value: number | string; easing: StudioEasing };

export function trackPatch(layer: StudioLayer, prop: TrackProp, track: readonly AnyKeyframe[]): StudioLayerPatch {
  const kind = isColorProp(prop) ? "colorKeyframes" : "keyframes";
  return { [kind]: { ...layer[kind], [prop]: track } };
}

function sameList<T>(a: readonly T[] | undefined, b: readonly T[]): a is readonly T[] {
  return a !== undefined && a.length === b.length && a.every((item, index) => item === b[index]);
}

export class InspectorSession {
  readonly query: Signal<string> = signal("");
  readonly reference: Signal<StudioPoint> = signal<StudioPoint>({ x: 0, y: 0 });
  readonly ratioLocked = signal(false);
  readonly timecodes = signal(false);
  readonly alignTo = signal<StudioAlignTarget>("selection");
  readonly traits: () => readonly Traits[];
  readonly editable: () => readonly StudioLayer[];
  readonly locked: () => boolean;
  readonly mutedFilters = signal<Readonly<Record<string, number>>>({});
  readonly addedFilters = signal<readonly string[]>([]);
  readonly lastFills = new Map<string, StudioFill>();
  readonly keyProp = signal<TrackProp | null>(null);
  readonly keyIndex = signal(0);
  readonly copiedStyle = signal<LayerStyle | null>(null);
  readonly copiedAnimation = signal<CopiedAnimation | null>(null);
  readonly previewing = signal<number | null>(null);
  private owner: EditStep | null = null;
  private freeEscape: (() => void) | null = null;

  constructor(readonly store: StudioStore) {
    this.traits = computed<readonly Traits[]>((previous) => {
      const next = [...new Set(store.selected().map(traitsOf))];
      return sameList(previous, next) ? previous : next;
    });
    this.editable = computed<readonly StudioLayer[]>((previous) => {
      const layers = store.selected();
      const next = layers.filter((layer) => !lockedIn(layer.parent === null ? [] : store.layers(), layer));
      return sameList(previous, next) ? previous : next;
    });
    this.locked = computed(() => this.editable().length === 0);
    effect(() => {
      store.selection();
      untracked(() => this.finish());
    });
  }

  origin(layer: StudioLayer): number {
    return layer.parent === null ? 0 : originOf(this.store.layers(), layer);
  }

  local(layer: StudioLayer): number {
    return clamp(Math.round(this.store.frame() - this.origin(layer) - layer.from), 0, layer.duration - 1);
  }

  private localFor<V>(field: Field<V>, layer: StudioLayer): number {
    const moves = (field.track !== undefined && hasTrack(layer, field.track)) || (field.follows?.some((prop) => hasTrack(layer, prop)) ?? false);
    return moves ? this.local(layer) : 0;
  }

  takes(field: { takes: Takes }): boolean {
    return this.traits().some(field.takes);
  }

  matches(...words: (string | undefined)[]): boolean {
    const wanted = this.query().trim().toLowerCase().split(/\s+/).filter((word) => word !== "");
    const text = words.join(" ").toLowerCase();
    return wanted.every((word) => text.includes(word));
  }

  shows(row: Rowed, title = ""): boolean {
    if (row.type === "custom") return this.takes(row) && this.matches(row.label, row.words, title);
    return fieldsIn(row).some((field) => this.takes(field) && this.matches(row.label, field.label, field.words, title));
  }

  read<V>(field: Field<V>, layer: StudioLayer): V {
    return field.read(layer, this.localFor(field, layer));
  }

  common<V>(read: (layer: StudioLayer) => V, takes: Takes = () => true): V | null {
    let shared: V | null = null;
    let found = false;
    for (const layer of this.store.selected()) {
      if (!takes(traitsOf(layer))) continue;
      const value = read(layer);
      if (!found) {
        shared = value;
        found = true;
      } else if (!sameData(shared, value)) return null;
    }
    return shared;
  }

  value<V>(field: Field<V>): () => V | null {
    return computed<V | null>(() => this.common((layer) => this.read(field, layer), field.takes));
  }

  step(label: string, kind: StepKind = "drag"): EditStep {
    let open = false;
    let cancelled = false;
    const begin = (): void => {
      this.finish();
      this.store.endGesture();
      this.store.dispatch({ type: "BEGIN_GESTURE", label });
      this.owner = step;
      this.freeEscape = keymap.bind("escape", () => {
        if (kind === "drag") cancelled = true;
        this.release();
        this.store.dispatch({ type: "CANCEL_GESTURE" });
      }, { when: "always", forFocus: true, overFocused: true });
    };
    const step: EditStep = {
      onBegin: () => {
        open = true;
        cancelled = false;
        begin();
      },
      onEnd: () => {
        open = false;
        cancelled = false;
        if (this.owner === step) this.finish();
      },
      run: (work) => {
        if (open && cancelled) return;
        if (this.owner !== step || !untracked(this.store.gesture)) begin();
        work();
        if (!open) this.finish();
      },
    };
    return step;
  }

  private release(): void {
    this.freeEscape?.();
    this.freeEscape = null;
    this.owner = null;
  }

  finish(): void {
    if (this.owner === null) return;
    this.release();
    this.store.dispatch({ type: "END_GESTURE" });
  }

  once(label: string, work: () => void): void {
    this.step(label).run(work);
  }

  act(action: StudioAction): void {
    this.finish();
    this.store.endGesture();
    this.store.dispatch(action);
  }

  edit(make: (layer: StudioLayer, local: number) => LayerEdit | null, takes: Takes = () => true): void {
    const patches: LayerPatch[] = [];
    const values: LayerValue[] = [];
    for (const layer of untracked(this.editable)) {
      if (!takes(traitsOf(layer))) continue;
      const edit = make(layer, untracked(() => this.local(layer)));
      if (edit?.patch !== undefined) patches.push({ id: layer.id, patch: edit.patch });
      for (const [prop, value] of edit?.values ?? []) values.push({ id: layer.id, prop, value });
    }
    if (patches.length > 0) this.store.dispatch({ type: "UPDATE_LAYERS", patches });
    if (values.length > 0) this.store.dispatch({ type: "SET_VALUES", values });
  }

  patch(make: StudioLayerPatch | ((layer: StudioLayer) => StudioLayerPatch | null), takes?: Takes): void {
    this.edit((layer) => {
      const patch = typeof make === "function" ? make(layer) : make;
      return patch === null ? null : { patch };
    }, takes);
  }

  set<V>(field: Field<V>, value: V): void {
    this.edit((layer, local) => field.edit(layer, value, local), field.takes);
  }

  setEach<V>(field: Field<V>, map: (value: V) => V): void {
    this.edit((layer, local) => field.edit(layer, map(field.read(layer, local)), local), field.takes);
  }

  changed(field: AnyField): boolean {
    if (field.initial === undefined) return false;
    const read = field as Field<unknown>;
    return this.store.selected().some((layer) => field.takes(traitsOf(layer)) && this.read(read, layer) !== field.initial);
  }

  reset(fields: readonly AnyField[]): void {
    for (const field of fields) if (field.initial !== undefined && untracked(() => this.takes(field))) this.set(field as Field<unknown>, field.initial);
  }

  keyState(props: readonly TrackProp[], takes: Takes): KeyframeState {
    let state: KeyframeState = "none";
    let every = true;
    for (const layer of this.store.selected()) {
      if (!takes(traitsOf(layer))) continue;
      for (const prop of props) {
        if (!hasTrack(layer, prop)) every = false;
        else {
          state = "animated";
          if (every && !trackOf(layer, prop).some((key) => key.frame === this.local(layer))) every = false;
        }
      }
    }
    return state !== "none" && every ? "key" : state;
  }

  toggleKeys(props: readonly TrackProp[], takes: Takes): void {
    const remove = untracked(() => this.keyState(props, takes)) === "key";
    this.edit((layer, local) => {
      const values: [TrackProp, number | string][] = [];
      let patch: StudioLayerPatch = {};
      for (const prop of props) {
        const track = trackOf(layer, prop);
        const value = isKeyframeProp(prop) ? propAt(layer, prop, local) : colorOf(layer, prop, local);
        if (value === NO_COLOR) continue;
        const easing = track.findLast((key) => key.frame <= local)?.easing ?? "linear";
        const next = remove ? track.filter((key) => key.frame !== local) : upsertKeyframe<number | string>([...track], local, value, easing);
        if (next === null) continue;
        patch = trackPatch({ ...layer, ...patch } as StudioLayer, prop, next);
        if (next.length === 0) values.push([prop, value]);
      }
      return { patch, values };
    }, takes);
  }

  keyFrames(props: readonly TrackProp[]): number[] {
    const frames = this.store.selected().flatMap((layer) => props.flatMap((prop) => trackOf(layer, prop).map((key) => this.origin(layer) + layer.from + key.frame)));
    return [...new Set(frames)].sort((a, b) => a - b);
  }

  seekKey(props: readonly TrackProp[], direction: -1 | 1): void {
    const frames = untracked(() => this.keyFrames(props));
    const now = untracked(this.store.frame);
    const target = direction > 0 ? frames.find((frame) => frame > now) : frames.findLast((frame) => frame < now);
    if (target !== undefined) this.store.dispatch({ type: "SEEK", frame: target });
  }

  preview(from: number, until: number): void {
    this.act({ type: "PAUSE" });
    this.store.dispatch({ type: "SEEK", frame: from });
    this.store.dispatch({ type: "PLAY" });
    this.previewing.set(until);
  }

  stopPreview(at: number): void {
    this.previewing.set(null);
    this.store.dispatch({ type: "PAUSE" });
    this.store.dispatch({ type: "SEEK", frame: at });
  }

  clearColor(prop: ColorProp, takes: Takes): void {
    this.patch((layer) => ({ ...trackPatch(layer, prop, []), ...(layer.box !== null ? { box: { [prop]: null } } : { text: { stroke: null } }) }), takes);
  }

  isAnimated(prop: TrackProp): boolean {
    return this.store.selected().some((layer) => hasTrack(layer, prop));
  }
}

const sessions = new WeakMap<StudioStore, InspectorSession>();

export function inspectorSession(store: StudioStore): InspectorSession {
  const known = sessions.get(store);
  if (known !== undefined) return known;
  const session = new InspectorSession(store);
  sessions.set(store, session);
  return session;
}
