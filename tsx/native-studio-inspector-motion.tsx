import { List, Text, View, computed, effect, signal, untracked, type JSX } from "nsh";

import { bendOf, easingOf } from "./native-studio-graph-math";
import { decibels, fieldsIn, FIRST_TRANSITION, gainOf, motionOf, patchTransition, ROWS, rowsOf, transitionOf, type CustomSpec, type NumberSpec, type Traits } from "./native-studio-inspector-fields";
import { LOOPS, loopEdit, loopOf, staggered, type LoopKind, type LoopSettings } from "./native-studio-inspector-animation";
import { FieldSection } from "./native-studio-inspector-rows";
import { trackPatch, type EditStep, type InspectorSession } from "./native-studio-inspector-session";
import { framesOf } from "./native-studio-inspector-transform";
import { EVERY_EASING_CAPTION } from "./native-studio-inspector-words";
import { Button, ColorField, CurveEditor, IconButton, NumberField, PropertyGrid, PropertyRow, RADIUS, Segmented, Select, SPACE, TYPE, UI } from "./native-studio-kit";
import { COLOR_PROPS, EASING_NAMES, isColorProp, isVisual, KEYFRAME_PROPS, keyframeRange, parseBezier, trackOf, transitionSpan, type BezierPoints, type KeyframeRef, type StudioEasing, type StudioLayer, type TrackProp } from "./native-studio-state";
import { toggleMode } from "./native-studio-timeline-commands";
import { timelineOf } from "./native-studio-timeline-model";
import { timecode } from "./playback";

const CUSTOM = "custom";
const KEY_ROW = 30;
const KEYS_SHOWN = 7;
const PREVIEW_TAIL = 6;

const DEFAULT_BEND: BezierPoints = [0.33, 1, 0.68, 1];

type EasingRowProps = { session: InspectorSession; label: string; testID: string; value: () => StudioEasing | null; step: EditStep; onChange: (easing: StudioEasing) => void };

const curveOf = (easing: StudioEasing | null): BezierPoints => bendOf(easing ?? "easeOut") ?? DEFAULT_BEND;

function EasingRow(props: EasingRowProps) {
  const { session, value, step } = props;
  const open = signal(false);
  const named = computed(() => {
    const easing = value();
    return easing === null ? null : parseBezier(easing) !== null ? CUSTOM : easing;
  });
  return (
    <View style={{ gap: SPACE.xs }}>
      <PropertyRow label="Easing" disabled={session.locked}>
        <Select
          label={props.label}
          testID={props.testID}
          searchable={false}
          options={[...EASING_NAMES.map((name) => ({ value: name as string, label: EVERY_EASING_CAPTION[name] })), { value: CUSTOM, label: "Custom curve" }]}
          value={named}
          disabled={session.locked}
          onChange={(next) => {
            open.set(open() || next === CUSTOM);
            step.run(() => props.onChange(next === CUSTOM ? easingOf(curveOf(value())) : (next as StudioEasing)));
          }}
        />
        <IconButton label={`Edit ${props.label.toLowerCase()} curve`} icon="curve" size="sm" selected={open} disabled={session.locked} onPress={() => open.set(!open())} />
      </PropertyRow>
      <If when={open()}>
        {() => (
          <View style={{ paddingRight: SPACE.sm, paddingVertical: SPACE.xs }}>
            <CurveEditor label={props.label} testID={`${props.testID}-curve`} value={() => curveOf(value())} disabled={session.locked} onBegin={step.onBegin} onEnd={step.onEnd} onChange={([x1, y1, x2, y2]) => step.run(() => props.onChange(easingOf([x1, y1, x2, y2])))} />
          </View>
        )}
      </If>
    </View>
  );
}

function easingSpec(id: string, section: string, takes: (traits: Traits) => boolean, render: () => JSX.Element): CustomSpec {
  return { type: "custom", id, label: "Easing", section, words: "ease curve bezier spring bounce", takes, render };
}

function TransitionSection(props: { session: InspectorSession; edge: "in" | "out" }) {
  const { session, edge } = props;
  const { store } = session;
  const title = edge === "in" ? "In" : "Out";
  const has = (traits: Traits): boolean => (edge === "in" ? traits.transitionIn : traits.transitionOut);
  const step = session.step(`${title} easing`);
  const easingValue = computed(() => session.common((layer) => transitionOf(layer, edge)?.easing ?? "linear", has));
  const easing = easingSpec(`${edge}-easing`, `animate-${edge}`, has, () => (
    <EasingRow session={session} label={`${title} easing`} testID={`inspector-${edge}-easing`} value={easingValue} step={step} onChange={(next) => session.patch((layer) => patchTransition(layer, edge, { easing: next }), has)} />
  ));
  return (
    <FieldSection
      session={session}
      id={`animate-${edge}`}
      title={`Animate ${edge}`}
      rows={[...rowsOf(`animate-${edge}`), easing]}
      actions={
        <IconButton
          label={`Preview the ${edge} animation`}
          icon="play"
          size="sm"
          disabled={() => !session.traits().some(has)}
          onPress={() => {
            const layer = store.selected().find((candidate) => transitionOf(candidate, edge) !== null);
            if (layer === undefined) return;
            const start = session.origin(layer) + layer.from;
            const span = transitionSpan(transitionOf(layer, edge) ?? FIRST_TRANSITION, layer.duration, edge === "out");
            session.preview(edge === "in" ? start : start + span.start, Math.min(start + layer.duration, start + span.start + span.length + PREVIEW_TAIL));
          }}
        />
      }
    />
  );
}

function TextMotionSection(props: { session: InspectorSession; edge: "in" | "out" }) {
  const { session, edge } = props;
  const { store } = session;
  const title = edge === "in" ? "Text in" : "Text out";
  const has = (traits: Traits): boolean => (edge === "in" ? traits.motionIn : traits.motionOut);
  const step = session.step(`${title} easing`);
  const easingValue = computed(() => session.common((layer) => motionOf(layer, edge)?.easing ?? "linear", has));
  const easing = easingSpec(`text-${edge}-easing`, `text-${edge}`, has, () => (
    <EasingRow session={session} label={`${title} easing`} testID={`inspector-text-${edge}-easing`} value={easingValue} step={step} onChange={(next) => session.patch({ textAnimation: { [edge]: { easing: next } } }, has)} />
  ));
  return (
    <FieldSection
      session={session}
      id={`text-${edge}`}
      title={title}
      rows={[...rowsOf(`text-${edge}`), easing]}
      actions={
        <IconButton
          label={`Preview the text ${edge} animation`}
          icon="play"
          size="sm"
          disabled={() => !session.traits().some(has)}
          onPress={() => {
            const layer = store.selected().find((candidate) => motionOf(candidate, edge) !== null);
            if (layer !== undefined) {
              const start = session.origin(layer) + layer.from;
              session.preview(edge === "in" ? start : start + Math.floor(layer.duration / 2), start + layer.duration);
            }
          }}
        />
      }
    />
  );
}

function LoopSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const settings = signal<LoopSettings>({ kind: "pulse", period: loopOf("pulse").period, amount: loopOf("pulse").amount, delay: 0, easing: "easeInOut" });
  const visual = ({ kind }: Traits): boolean => isVisual(kind);
  const change = (next: Partial<LoopSettings>): void => settings.set({ ...settings(), ...next });
  const number = (key: "period" | "amount" | "delay", label: string, unit: () => string, max: () => number) => (
    <PropertyRow label={label} disabled={session.locked}>
      <NumberField label={`Loop ${label.toLowerCase()}`} testID={`inspector-loop-${key}`} grow value={() => settings()[key]} min={key === "delay" ? 0 : key === "period" ? 2 : 0.1} max={max()} unit={unit()} disabled={session.locked} onChange={(value) => change({ [key]: key === "amount" ? value : Math.round(value) })} />
    </PropertyRow>
  );
  const local: EditStep = { run: (work) => work() };
  return (
    <FieldSection
      session={session}
      id="loop"
      title="Loop"
      rows={[]}
      words="repeat pulse float swing blink shake spin animation preset"
      when={() => session.traits().some(visual)}
      defaultOpen={false}
      before={() => (
        <PropertyGrid keyframes>
          <PropertyRow label="Preset" disabled={session.locked}>
            <Select
              label="Loop preset"
              testID="inspector-loop"
              options={LOOPS}
              value={() => settings().kind}
              disabled={session.locked}
              onChange={(kind: LoopKind) => change({ kind, period: loopOf(kind).period, amount: loopOf(kind).amount })}
            />
          </PropertyRow>
          {number("period", "Period", () => "f", () => 10_000)}
          {number("amount", "Amount", () => loopOf(settings().kind).unit, () => loopOf(settings().kind).max)}
          {number("delay", "Delay", () => "f", () => 10_000)}
          <If when={settings().kind !== "spin"}>{() => <EasingRow session={session} label="Loop easing" testID="inspector-loop-easing" value={() => settings().easing} step={local} onChange={(easing) => change({ easing })} />}</If>
          <PropertyRow label="" disabled={session.locked}>
            <Button
              label="Apply loop"
              testID="inspector-loop-apply"
              size="sm"
              disabled={session.locked}
              onPress={() => {
                session.once(`${loopOf(settings().kind).label} loop`, () => session.edit((layer, at) => loopEdit(layer, settings(), at), visual));
                session.keyProp.set(loopOf(settings().kind).prop);
              }}
            />
            <Button
              label="Remove"
              accessibilityLabel="Remove loop"
              size="sm"
              tone="ghost"
              disabled={() => session.locked() || !store.selected().some((layer) => trackOf(layer, loopOf(settings().kind).prop).length > 0)}
              onPress={() => session.once("Remove loop", () => session.patch((layer) => trackPatch(layer, loopOf(settings().kind).prop, []), visual))}
            />
          </PropertyRow>
        </PropertyGrid>
      )}
    />
  );
}

type StaggerOrder = "up" | "down";

function StaggerSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const by = signal(5);
  const order = signal<StaggerOrder>("down");
  const apply = (): void => {
    const layers = untracked(session.editable);
    const starts = staggered(untracked(store.layers), order() === "up" ? layers : [...layers].reverse(), by(), untracked(store.comp)?.duration ?? 1);
    session.once("Stagger layers", () => session.patch((layer) => (starts.has(layer.id) ? { from: starts.get(layer.id) } : null)));
  };
  return (
    <FieldSection
      session={session}
      id="stagger"
      title="Stagger"
      rows={[]}
      words="offset delay several layers sequence"
      when={() => store.selected().length > 1}
      before={() => (
        <PropertyGrid keyframes>
          <PropertyRow label="Every" disabled={session.locked}>
            <NumberField label="Stagger by" testID="inspector-stagger" grow unit="f" min={0} max={10_000} value={by} disabled={session.locked} onChange={(value) => by.set(Math.round(value))} />
          </PropertyRow>
          <PropertyRow label="From" disabled={session.locked}>
            <Segmented label="Stagger order" size="sm" grow options={[{ value: "down", label: "Top" }, { value: "up", label: "Bottom" }]} value={order} disabled={session.locked} onChange={(next: StaggerOrder) => order.set(next)} />
          </PropertyRow>
          <PropertyRow label="" disabled={session.locked}>
            <Button label="Stagger starts" testID="inspector-stagger-apply" size="sm" disabled={session.locked} onPress={apply} />
          </PropertyRow>
        </PropertyGrid>
      )}
    />
  );
}

const EXTRA_LABELS: Partial<Record<TrackProp, string>> = { stroke: "Stroke colour", color: "Text colour", fill: "Fill" };
const NUMBERS = new Map(ROWS.flatMap(fieldsIn).flatMap((field) => (field.type === "number" && field.track !== undefined ? [[field.track, field] as [TrackProp, NumberSpec]] : [])));

export function trackLabel(prop: TrackProp): string {
  return EXTRA_LABELS[prop] ?? NUMBERS.get(prop)?.label ?? prop;
}

function KeyframeRow(props: { session: InspectorSession; layer: () => StudioLayer; prop: () => TrackProp; index: () => number }) {
  const { session, layer, prop, index } = props;
  const { store } = session;
  const key = computed(() => trackOf(layer(), prop())[index()] ?? { frame: 0, value: 0, easing: "linear" as const });
  const start = () => session.origin(layer()) + layer().from;
  const fps = () => store.comp()?.fps ?? 30;
  const time = session.step("Keyframe time");
  const value = session.step("Keyframe value");
  const number = () => NUMBERS.get(prop());
  const loud = () => prop() === "volume";
  const range = () => {
    const at = prop();
    return isColorProp(at) ? ([0, 1] as const) : loud() ? ([number()?.min ?? 0, number()?.max ?? 0] as const) : keyframeRange(layer().kind, at);
  };
  const write = (next: number | string): void => {
    const at = prop();
    const { frame, easing } = key();
    if (isColorProp(at)) store.dispatch({ type: "SET_COLOR_KEYFRAME", id: layer().id, prop: at, frame, value: String(next), easing });
    else store.dispatch({ type: "SET_KEYFRAME", id: layer().id, prop: at, frame, value: loud() ? gainOf(Number(next)) : Number(next), easing });
  };
  const move = (to: number): void => {
    const track = trackOf(layer(), prop());
    const least = (track[index() - 1]?.frame ?? -1) + 1;
    const most = (track[index() + 1]?.frame ?? layer().duration) - 1;
    const delta = Math.min(most, Math.max(least, Math.round(to) - start())) - key().frame;
    if (delta !== 0) store.dispatch({ type: "MOVE_KEYFRAMES", keys: [{ id: layer().id, prop: prop(), frame: key().frame }], delta });
  };
  const here = computed(() => session.local(layer()) === key().frame);
  return (
    <View style={{ height: KEY_ROW, flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingHorizontal: SPACE.xs }}>
      <IconButton
        label={() => `Go to keyframe ${index() + 1}`}
        icon={() => (here() ? "keyframeFilled" : "keyframe")}
        color={() => (index() === session.keyIndex() ? UI.keyframe : UI.textSecondary)}
        size="sm"
        onPress={() => {
          store.dispatch({ type: "SELECT_KEYFRAMES", keys: [{ id: layer().id, prop: prop(), frame: key().frame }] });
          store.dispatch({ type: "SEEK", frame: start() + key().frame });
        }}
      />
      <NumberField label={`Keyframe ${index() + 1} time`} testID={`inspector-key-${index()}-time`} size="sm" width={68} decimals={0} value={() => start() + key().frame} format={(frame) => (session.timecodes() ? timecode(frame, fps()) : String(frame))} parse={(text) => framesOf(text, fps())} disabled={session.locked} onBegin={time.onBegin} onEnd={time.onEnd} onChange={(next) => time.run(() => move(next))} />
      {() =>
        isColorProp(prop()) ? (
          <ColorField label={`Keyframe ${index() + 1}`} testID={`inspector-key-${index()}-value`} size="sm" alpha value={() => String(key().value)} disabled={session.locked} onBegin={value.onBegin} onEnd={value.onEnd} onChange={(next) => value.run(() => write(next))} />
        ) : (
          <NumberField
            label={`Keyframe ${index() + 1} value`}
            testID={`inspector-key-${index()}-value`}
            size="sm"
            grow
            value={() => (loud() ? decibels(Number(key().value)) : Number(key().value))}
            min={range()[0]}
            max={range()[1]}
            step={number()?.step}
            factor={number()?.factor}
            decimals={number()?.decimals}
            unit={number()?.unit}
            disabled={session.locked}
            onBegin={value.onBegin}
            onEnd={value.onEnd}
            onChange={(next) => value.run(() => write(next))}
          />
        )
      }
      <IconButton label={() => `Delete keyframe ${index() + 1}`} icon="trash" size="sm" disabled={session.locked} onPress={() => session.act({ type: "DELETE_KEYFRAMES", keys: [{ id: layer().id, prop: prop(), frame: key().frame }] })} />
    </View>
  );
}

function KeyframeList(props: { session: InspectorSession; layer: () => StudioLayer }) {
  const { session, layer } = props;
  const { store } = session;
  const animated = computed<readonly TrackProp[]>((previous) => {
    const next = [...KEYFRAME_PROPS, ...COLOR_PROPS].filter((prop) => trackOf(layer(), prop).length > 0);
    return previous !== undefined && previous.join() === next.join() ? previous : next;
  });
  const prop = computed<TrackProp>(() => {
    const wanted = session.keyProp();
    return wanted !== null && animated().includes(wanted) ? wanted : (animated()[0] ?? "x");
  });
  const track = computed(() => trackOf(layer(), prop()));
  const rows = computed<readonly number[]>((previous) => (previous?.length === track().length ? previous : track().map((_, index) => index)));
  const chosen = () => track()[Math.min(session.keyIndex(), track().length - 1)];
  const refs = (keys: readonly { frame: number }[]): KeyframeRef[] => keys.map(({ frame }) => ({ id: layer().id, prop: prop(), frame }));
  const holds = (key: { frame: number } | undefined): boolean => key !== undefined && store.ui().selectedKeyframes.some((ref) => ref.id === layer().id && ref.prop === prop() && ref.frame === key.frame);
  const picked = (): KeyframeRef[] => {
    const key = chosen();
    return key === undefined ? [] : holds(key) ? store.ui().selectedKeyframes : refs([key]);
  };
  const step = session.step("Keyframe easing");
  effect(() => {
    const keys = store.ui().selectedKeyframes;
    const last = keys[keys.length - 1];
    if (last === undefined || last.id !== layer().id) return;
    untracked(() => {
      session.keyProp.set(last.prop);
      session.keyIndex.set(Math.max(0, trackOf(layer(), last.prop).findIndex((key) => key.frame === last.frame)));
    });
  });
  const ease = (easing: StudioEasing): void => {
    store.dispatch({ type: "SET_KEYFRAMES_EASING", keys: picked(), easing });
  };
  const copyKeys = (): void => {
    if (!holds(chosen())) store.dispatch({ type: "SELECT_KEYFRAMES", keys: refs(track()) });
    store.dispatch({ type: "COPY_KEYFRAMES" });
  };
  const graph = computed(() => timelineOf(store).mode() === "graph");
  const nothingCopied = computed(() => session.locked() || store.ui().keyframeClipboard.length === 0);
  return (
    <If when={animated().length > 0} else={<Text style={{ ...TYPE.small, color: UI.textTertiary, paddingRight: SPACE.sm }}>Press the diamond beside a property on the Style tab to animate it.</Text>}>
      {() => (
        <View style={{ gap: SPACE.sm }}>
          <View style={{ flexDirection: "row", gap: SPACE.xs, paddingRight: SPACE.sm }}>
            <Select label="Animated property" testID="inspector-key-property" options={() => animated().map((value) => ({ value, label: trackLabel(value) }))} value={prop} onChange={(next) => { session.keyProp.set(next); session.keyIndex.set(0); }} />
            <IconButton label="Copy keyframes" icon="copy" onPress={copyKeys} />
            <IconButton label="Paste keyframes at the playhead" icon="paste" disabled={nothingCopied} onPress={() => session.act({ type: "PASTE_KEYFRAMES", frame: store.frame() })} />
            <IconButton label="Graph editor" icon="curve" selected={graph} onPress={() => toggleMode(store)} />
            <IconButton label={() => `Remove all ${trackLabel(prop()).toLowerCase()} keyframes`} icon="trash" disabled={session.locked} onPress={() => session.act({ type: "DELETE_KEYFRAMES", keys: refs(track()) })} />
          </View>
          <View testID="inspector-keys" style={{ height: Math.min(KEYS_SHOWN, rows().length) * KEY_ROW + 2, marginRight: SPACE.sm, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line, overflow: "hidden" }}>
            <List each={rows()} keyExtractor={(row) => String(row)} estimatedItemSize={KEY_ROW} style={{ flex: 1 }}>
              {(row) => <KeyframeRow session={session} layer={layer} prop={prop} index={row} />}
            </List>
          </View>
          <PropertyGrid>
            <EasingRow session={session} label="Keyframe easing" testID="inspector-key-easing" value={() => chosen()?.easing ?? "linear"} step={step} onChange={ease} />
          </PropertyGrid>
        </View>
      )}
    </If>
  );
}

function KeyframesSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const only = computed(() => (store.selected().length === 1 ? store.selected() : []));
  return (
    <FieldSection
      session={session}
      id="keyframes"
      title="Keyframes"
      rows={[]}
      words="key animated property easing curve time value"
      when={() => only().length === 1}
      before={() => <Each of={only()} key={(layer) => layer.id}>{(layer) => <KeyframeList session={session} layer={layer} />}</Each>}
    />
  );
}

export function MotionSections(props: { session: InspectorSession }) {
  const { session } = props;
  effect(() => {
    const until = session.previewing();
    if (until === null) return;
    if (!session.store.playing()) untracked(() => session.previewing.set(null));
    else if (session.store.frame() >= until) untracked(() => session.stopPreview(until));
  });
  return (
    <>
      <TransitionSection session={session} edge="in" />
      <TransitionSection session={session} edge="out" />
      <TextMotionSection session={session} edge="in" />
      <TextMotionSection session={session} edge="out" />
      <LoopSection session={session} />
      <StaggerSection session={session} />
      <KeyframesSection session={session} />
    </>
  );
}
