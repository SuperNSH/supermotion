import { Text, View, computed, effect, signal, untracked } from "nsh";

import { BlurSection, BorderSection, FillSection, FiltersSection, MaskSection, ShadowSection } from "./native-studio-inspector-appearance";
import { CaptionSections } from "./native-studio-inspector-captions";
import { ANIMATION_COMMANDS } from "./native-studio-inspector-commands";
import { CompositionView } from "./native-studio-inspector-composition";
import { LabelPicker } from "./native-studio-inspector-label";
import { MediaSections } from "./native-studio-inspector-media";
import { MotionSections } from "./native-studio-inspector-motion";
import { PresetsSection } from "./native-studio-inspector-presets";
import { KIND_ICONS, LayersTab, ProjectTab } from "./native-studio-inspector-project";
import { CommandButton, FieldSection } from "./native-studio-inspector-rows";
import { inspectorSession, type InspectorSession } from "./native-studio-inspector-session";
import { TextSection } from "./native-studio-inspector-text";
import { ArrangeSection, TimingSection, TransformSection } from "./native-studio-inspector-transform";
import { KIND_CAPTIONS } from "./native-studio-inspector-words";
import { Button, EmptyState, Icon, IconButton, Panel, PanelHeader, ScrollArea, SearchField, SPACE, TabBar, TextField, TYPE, UI } from "./native-studio-kit";
import type { StudioLabel, StudioTab } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export { exportDisabled } from "./native-studio-inspector-project";

const SIDEBAR_WIDTH = 300;
const TABS: readonly { value: StudioTab; label: string }[] = [
  { value: "inspector", label: "Style" },
  { value: "animate", label: "Motion" },
  { value: "layers", label: "Layers" },
  { value: "project", label: "Project" },
];

function NameField(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const name = computed(() => store.selected()[0]?.name ?? "");
  const cleared = signal(false);
  const step = session.step("Rename", "typing");
  effect(() => {
    name();
    store.selection();
    untracked(() => cleared.set(false));
  });
  return (
    <TextField
      label="Layer name"
      testID="inspector-name"
      value={() => (cleared() ? "" : name())}
      disabled={session.locked}
      onBegin={step.onBegin}
      onEnd={() => {
        cleared.set(false);
        step.onEnd?.();
      }}
      onChange={(next) => {
        cleared.set(next === "");
        if (next !== "") step.run(() => session.patch({ name: next }));
      }}
    />
  );
}

function SelectionHeader(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const several = computed(() => store.selected().length > 1);
  const first = computed(() => store.selected()[0]);
  const visible = computed(() => store.selected().every((layer) => layer.visible));
  const locked = computed(() => store.selected().every((layer) => layer.locked));
  const label = computed(() => session.common((layer) => layer.label ?? "none"));
  const toggle = (type: "TOGGLE_VISIBLE" | "TOGGLE_LOCK", key: "visible" | "locked", on: boolean, title: string): void =>
    session.once(title, () => {
      for (const layer of untracked(store.selected)) if (layer[key] !== on) store.dispatch({ type, id: layer.id });
    });
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingLeft: SPACE.lg, paddingRight: SPACE.sm, paddingVertical: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <If when={several()} else={
        <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: SPACE.sm }}>
          <Icon name={() => KIND_ICONS[first()?.kind ?? "shape"]} size={14} color={() => UI.textSecondary} />
          <NameField session={session} />
        </View>
      }>
        {() => <Text style={{ ...TYPE.strong, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{`${store.selected().length} layers selected`}</Text>}
      </If>
      <LabelPicker label="Label color" testID="inspector-label" disabled={session.locked} value={() => (label() === "none" ? null : (label() as StudioLabel | null))} onChange={(next) => session.once("Label color", () => session.patch({ label: next }))} />
      <IconButton label={() => (visible() ? "Hide layer" : "Show layer")} testID="inspector-visible" icon={() => (visible() ? "eye" : "eyeOff")} size="sm" onPress={() => toggle("TOGGLE_VISIBLE", "visible", !visible(), "Show or hide")} />
      <IconButton label={() => (locked() ? "Unlock layer" : "Lock layer")} testID="inspector-lock" icon={() => (locked() ? "lock" : "unlock")} size="sm" selected={locked} onPress={() => toggle("TOGGLE_LOCK", "locked", !locked(), "Lock or unlock")} />
      <IconButton label="Duplicate layer" icon="duplicate" size="sm" disabled={session.locked} onPress={() => session.act({ type: "DUPLICATE_SELECTED" })} />
      <IconButton label="Delete layer" icon="trash" size="sm" disabled={session.locked} onPress={() => session.act({ type: "DELETE_SELECTED" })} />
    </View>
  );
}

function GroupSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const grouped = computed(() => {
    const ids = new Set(store.selected().filter((layer) => layer.kind === "group").map((layer) => layer.id));
    return ids.size === 0 ? [] : store.layers().filter((layer) => layer.parent !== null && ids.has(layer.parent)).map((layer) => layer.id);
  });
  return (
    <FieldSection
      session={session}
      id="group"
      title="Group"
      rows={[]}
      words="ungroup contents members"
      when={() => session.traits().some(({ kind }) => kind === "group")}
      before={() => (
        <View style={{ gap: SPACE.sm }}>
          <Text style={{ ...TYPE.small, color: UI.textSecondary }}>{`Contains ${grouped().length} ${grouped().length === 1 ? "layer" : "layers"}. The contents move, turn, scale and fade with the group.`}</Text>
          <View style={{ flexDirection: "row", gap: SPACE.xs }}>
            <Button label="Select contents" icon="layers" size="sm" disabled={() => grouped().length === 0} onPress={() => store.dispatch({ type: "SELECT_LAYERS", ids: grouped() })} />
            <Button label="Ungroup" icon="ungroup" size="sm" disabled={session.locked} onPress={() => session.act({ type: "UNGROUP_SELECTED" })} />
          </View>
        </View>
      )}
    />
  );
}

function StyleSections(props: { session: InspectorSession }) {
  const { session } = props;
  return (
    <>
      <ArrangeSection session={session} />
      <GroupSection session={session} />
      <CaptionSections session={session} />
      <TextSection session={session} />
      <MediaSections session={session} />
      <TransformSection session={session} />
      <FieldSection session={session} id="shape" title="Shape" />
      <FillSection session={session} />
      <BorderSection session={session} />
      <ShadowSection session={session} />
      <BlurSection session={session} />
      <FiltersSection session={session} />
      <MaskSection session={session} />
      <TimingSection session={session} />
      <PresetsSection session={session} />
    </>
  );
}

function AnimationActions(props: { session: InspectorSession }) {
  const { session } = props;
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingLeft: SPACE.lg, paddingRight: SPACE.sm, paddingVertical: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <Text style={{ ...TYPE.small, color: UI.textSecondary, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>Whole animation</Text>
      {ANIMATION_COMMANDS.map((command) => (
        <CommandButton store={session.store} command={command} size="sm" />
      ))}
    </View>
  );
}

function PropertySearch(props: { session: InspectorSession }) {
  const { session } = props;
  return (
    <View style={{ flexDirection: "row", paddingHorizontal: SPACE.lg, paddingVertical: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <SearchField label="Search properties" testID="inspector-search" size="sm" placeholder="Search properties" value={session.query} onChange={(query) => session.query.set(query)} />
    </View>
  );
}

function StyleTab(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const any = computed(() => store.selected().length > 0);
  return (
    <>
      <If when={any()}>{() => <SelectionHeader session={session} />}</If>
      <PropertySearch session={session} />
      <ScrollArea testID="inspector-style">
        <If when={any()} else={<CompositionView session={session} />}>
          {() => <StyleSections session={session} />}
        </If>
      </ScrollArea>
    </>
  );
}

function MotionTab(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const moving = computed(() => store.selected().length > 0);
  return (
    <If when={moving()} else={<EmptyState icon="keyframe" title="Select a layer to animate it" message="In and out transitions, loops, text animation and keyframes are edited here." />}>
      {() => (
        <>
          <SelectionHeader session={session} />
          <PropertySearch session={session} />
          <ScrollArea testID="inspector-motion">
            <AnimationActions session={session} />
            <MotionSections session={session} />
          </ScrollArea>
        </>
      )}
    </If>
  );
}

export function StudioSidebar(props: { store: StudioStore; width?: number }) {
  const { store } = props;
  const session = inspectorSession(store);
  const copyStatus = signal("");
  const on = (tab: StudioTab) => computed(() => store.activeTab() === tab);
  const [style, motion, layers, project] = [on("inspector"), on("animate"), on("layers"), on("project")];
  return (
    <Panel label="Inspector" style={{ width: props.width ?? SIDEBAR_WIDTH, borderLeftWidth: 1, borderLeftColor: UI.line }}>
      <PanelHeader>
        <TabBar label="Inspector tabs" tabs={TABS} value={store.activeTab} onChange={(tab) => store.dispatch({ type: "SET_TAB", tab })} />
      </PanelHeader>
      <If when={style()}>{() => <StyleTab session={session} />}</If>
      <If when={motion()}>{() => <MotionTab session={session} />}</If>
      <If when={layers()}>{() => <LayersTab store={store} />}</If>
      <If when={project()}>{() => <ProjectTab store={store} copyStatus={copyStatus} />}</If>
    </Panel>
  );
}
