import { List, Scroll, Text, View, computed, signal, type JSX, type Signal } from "nsh";
import { Button as Pressable } from "nsh/base";

import { previewSequences } from "./host";
import type { IconName } from "./native-studio-icons";
import { ALIGN_COMMANDS } from "./native-studio-inspector-commands";
import { LABEL_INK } from "./native-studio-inspector-label";
import { CommandButton } from "./native-studio-inspector-rows";
import { inspectorSession } from "./native-studio-inspector-session";
import { Button, EmptyState, FIGURES, focusRing, Icon, IconButton, PropertyGrid, PropertyRow, RADIUS, ScrollArea, Section, Select, SPACE, Switch, TYPE, UI } from "./native-studio-kit";
import { exportStudioTsx, lockedIn, type StudioKind, type StudioLayer } from "./native-studio-state";
import { copyStudioTsx, exportStudioMp4, mp4StatusText, outputSuggestions, saveBlocked, saveStudioSidecar, type LoadStatus, type Mp4Status, type StudioStore } from "./native-studio-store";
import { timecode } from "./playback";

type ReorderDirection = "up" | "down" | "front" | "back";

export const KIND_ICONS: Record<StudioKind, IconName> = { text: "text", shape: "shape", badge: "badge", image: "image", video: "video", audio: "audio", group: "group", caption: "captions" };
const REORDERS: readonly { dir: ReorderDirection; icon: IconName; label: (name: string) => string }[] = [
  { dir: "up", icon: "bringForward", label: (name) => `Bring ${name} forward` },
  { dir: "down", icon: "sendBackward", label: (name) => `Send ${name} backward` },
  { dir: "front", icon: "bringToFront", label: (name) => `Bring ${name} to front` },
  { dir: "back", icon: "sendToBack", label: (name) => `Send ${name} to back` },
];
const LAYER_ROW = 34;
const GROUP_INDENT = 14;
const SEQUENCES_HEIGHT = 150;
const PREVIEW_LINES = 40;
const FAILURE_LINES = 8;

const NOTE = (color: string) => ({ ...TYPE.small, color });

function LayerRow(props: { store: StudioStore; layer: () => StudioLayer }) {
  const { store, layer } = props;
  const session = inspectorSession(store);
  const selected = computed(() => store.selection().includes(layer().id));
  return (
    <View style={{ height: LAYER_ROW, flexDirection: "row", alignItems: "center", gap: SPACE.xxs, paddingRight: SPACE.sm, paddingLeft: SPACE.xs + (layer().parent === null ? 0 : GROUP_INDENT) }}>
      <View
        accessibilityLabel={`Select layer ${layer().name}`}
        accessibilityState={{ selected: selected() }}
        role="button"
        focusable
        onPress={(e) => store.dispatch({ type: "SELECT_LAYER", id: layer().id, extend: e.modifiers.shift })}
        style={{ flexGrow: 1, flexShrink: 1, minWidth: 0, height: LAYER_ROW - SPACE.xs, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.md, borderRadius: RADIUS.control, backgroundColor: selected() ? UI.selection : "transparent", opacity: layer().visible ? 1 : 0.55 }}
        hoverStyle={selected() ? null : { backgroundColor: UI.hover }}
        focusVisibleStyle={focusRing(-2)}
      >
        <Icon name={() => KIND_ICONS[layer().kind]} size={14} color={() => LABEL_INK[layer().label ?? "none"]} />
        <Text style={{ ...TYPE.body, flexShrink: 1, color: UI.text, numberOfLines: 1 }}>{layer().name}</Text>
      </View>
      <IconButton testID={`layer-eye-${layer().id}`} label={() => `Visibility of ${layer().name}`} icon={() => (layer().visible ? "eye" : "eyeOff")} size="sm" color={() => (layer().visible ? UI.textSecondary : UI.textTertiary)} onPress={() => session.act({ type: "TOGGLE_VISIBLE", id: layer().id })} />
      <IconButton testID={`layer-lock-${layer().id}`} label={() => (layer().locked ? `Unlock ${layer().name}` : `Lock ${layer().name}`)} icon={() => (layer().locked ? "lock" : "unlock")} size="sm" color={() => (layer().locked ? UI.warning : UI.textTertiary)} onPress={() => session.act({ type: "TOGGLE_LOCK", id: layer().id })} />
    </View>
  );
}

export function LayersTab(props: { store: StudioStore }) {
  const { store } = props;
  const session = inspectorSession(store);
  const topmost = computed(() => store.layers().slice().reverse());
  const only = computed(() => (store.selected().length === 1 ? store.selected()[0] : null));
  const fixed = () => {
    const layer = only();
    return layer === null || lockedIn(store.layers(), layer);
  };
  const add = (kind: StudioKind, title: string, icon: IconName): JSX.Element => <IconButton label={`Layers: add ${title}`} icon={icon} onPress={() => session.act({ type: "ADD_LAYER", kind })} />;
  return (
    <View style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xxs, paddingHorizontal: SPACE.sm, paddingVertical: SPACE.xs, borderBottomWidth: 1, borderBottomColor: UI.line }}>
        {add("text", "text", "text")}
        {add("shape", "shape", "shape")}
        {add("badge", "badge", "badge")}
        <View style={{ flexGrow: 1 }} />
        {REORDERS.map(({ dir, icon, label }) => (
          <IconButton
            label={() => label(only()?.name ?? "the layer")}
            icon={icon}
            disabled={fixed}
            onPress={() => {
              const layer = only();
              if (layer !== null) session.act({ type: "REORDER_LAYER", id: layer.id, dir });
            }}
          />
        ))}
      </View>
      <If when={store.selection().length > 0}>
        {() => (
          <View style={{ flexDirection: "row", justifyContent: "space-between", paddingHorizontal: SPACE.sm, paddingVertical: SPACE.xs, borderBottomWidth: 1, borderBottomColor: UI.line }}>
            {ALIGN_COMMANDS.map((command) => (
              <CommandButton store={store} command={command} />
            ))}
          </View>
        )}
      </If>
      <View style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
        <If when={topmost().length > 0} else={<EmptyState icon="layers" title="No overlay layers yet" message="Add text, a shape or a badge above, or drop media on the stage." />}>
          {() => (
            <List testID="layer-list" each={topmost()} keyExtractor={(layer) => layer.id} estimatedItemSize={LAYER_ROW} style={{ flex: 1 }}>
              {(layer) => <LayerRow store={store} layer={layer} />}
            </List>
          )}
        </If>
      </View>
      <If when={previewSequences().length > 0}>
        {() => (
          <View style={{ maxHeight: SEQUENCES_HEIGHT, borderTopWidth: 1, borderTopColor: UI.line, paddingTop: SPACE.sm }}>
            <Text style={{ ...TYPE.strong, color: UI.text, paddingHorizontal: SPACE.lg }}>Sequences</Text>
            <ScrollArea contentStyle={{ padding: SPACE.xs }}>
              <Each of={previewSequences()} key={(sequence, index) => `${sequence.name ?? "sequence"}-${index}`}>
                {(sequence, index) => (
                  <Pressable
                    accessibilityLabel={`Seek to sequence ${sequence().name ?? index() + 1}`}
                    onPress={() => store.dispatch({ type: "SEEK", frame: sequence().from })}
                    style={{ height: 24, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.md, borderRadius: RADIUS.control }}
                    hoverStyle={{ backgroundColor: UI.hover }}
                    focusVisibleStyle={focusRing(-2)}
                  >
                    <Text style={{ ...TYPE.body, flexGrow: 1, flexShrink: 1, color: UI.text, numberOfLines: 1 }}>{sequence().name ?? `Sequence ${index() + 1}`}</Text>
                    <Text style={{ ...TYPE.small, ...FIGURES, color: UI.textTertiary }}>{`${sequence().from} → ${sequence().end ?? "end"}`}</Text>
                  </Pressable>
                )}
              </Each>
            </ScrollArea>
          </View>
        )}
      </If>
    </View>
  );
}

export function exportDisabled(store: Pick<StudioStore, "mp4Status"> & Partial<Pick<StudioStore, "loadStatus" | "saveStatus">>, suggestions: readonly string[]): boolean {
  const load: LoadStatus = store.loadStatus?.() ?? "loaded";
  return suggestions.length === 0 || store.mp4Status() === "rendering" || saveBlocked(load, store.saveStatus?.() ?? "idle");
}

function mp4Color(status: Mp4Status): string {
  return status === "done" ? UI.success : status === "error" ? UI.danger : UI.textSecondary;
}

export function ProjectTab(props: { store: StudioStore; copyStatus: Signal<string> }) {
  const { store, copyStatus } = props;
  const { player } = store;
  const entry = () => player.current();
  const duration = () => store.comp()?.duration ?? 0;
  const tsx = computed(() => exportStudioTsx(store.ui()));
  const preview = () => tsx().split("\n").slice(0, PREVIEW_LINES).join("\n");
  const mp4Line = () => mp4StatusText(store.mp4Status(), store.mp4Message());
  const exportError = signal("");
  const saveError = () => (store.saveStatus() === "error" ? (store.saveError() ?? "") : "");
  const status = () => {
    if (store.loadStatus() === "error") return { text: "Not loaded", color: UI.danger };
    if (store.loadStatus() === "idle") return { text: "Loading…", color: UI.textSecondary };
    if (store.dirty()) return { text: "Unsaved changes", color: UI.warning };
    if (store.saveStatus() === "saved" || store.loadStatus() === "loaded") return { text: "Saved", color: UI.success };
    return { text: "No sidecar yet", color: UI.textTertiary };
  };
  const copy = () => {
    const { length } = tsx();
    void copyStudioTsx(store).then((result) => copyStatus.set(result === "failed" ? "Clipboard refused" : `Copied ${length} chars`));
  };
  const exportMp4 = () => {
    const target = outputSuggestions(store)[0];
    if (target === undefined) return;
    exportError.set("");
    void saveStudioSidecar(store).then(() => {
      if (store.saveStatus() === "error") {
        exportError.set(`Export needs the sidecar: ${store.saveError() ?? "unknown error"}`);
        return;
      }
      return exportStudioMp4(store, target).catch(() => {});
    });
  };
  const fact = (label: string, value: () => string): JSX.Element => (
    <PropertyRow label={label}>
      <Text style={{ ...TYPE.small, ...FIGURES, color: UI.text }}>{value()}</Text>
    </PropertyRow>
  );
  const toggle = (label: string, value: () => boolean, onChange: (on: boolean) => void): JSX.Element => (
    <PropertyRow label={label}>
      <View style={{ flexGrow: 1 }} />
      <Switch label={label} value={value} onChange={onChange} />
    </PropertyRow>
  );
  return (
    <ScrollArea>
      <Section id="project-composition" title="Composition">
        <PropertyGrid>
          <PropertyRow label="Shown">
            <Select label="Composition" testID="project-composition" options={() => player.entries().map(({ id }) => ({ value: id, label: id }))} value={() => store.ui().activeCompId} onChange={(id) => store.dispatch({ type: "SWITCH_COMP", id })} />
          </PropertyRow>
          {fact("Size", () => `${entry()?.width ?? 0} × ${entry()?.height ?? 0}`)}
          {fact("Frame rate", () => `${player.fps()} fps`)}
          {fact("Duration", () => `${duration()} frames · ${timecode(duration(), player.fps())}`)}
        </PropertyGrid>
      </Section>
      <Section id="project-sidecar" title="Sidecar">
        <Text style={{ ...NOTE(UI.textSecondary), numberOfLines: 2 }}>{store.sidecarPath() ?? "No entry: this window was not opened by supermotion preview"}</Text>
        <Text testID="project-status" style={NOTE(status().color)}>{status().text}</Text>
        <If when={store.loadStatus() === "error"}>
          {() => <Text style={{ ...NOTE(UI.danger), numberOfLines: 3 }}>{`Not loaded: ${store.loadError() ?? "unknown error"}. The file was left unchanged; Save and Export are off until it loads.`}</Text>}
        </If>
        <If when={saveError() !== ""}>{() => <Text style={{ ...NOTE(UI.danger), numberOfLines: 3 }}>{saveError()}</Text>}</If>
        <View style={{ flexDirection: "row", gap: SPACE.xs, paddingTop: SPACE.xs }}>
          <Button testID="project-save" label="Save" accessibilityLabel="Save the sidecar" size="sm" disabled={() => saveBlocked(store.loadStatus(), store.saveStatus())} onPress={() => void saveStudioSidecar(store)} />
          <Button testID="project-copy" label="Copy TSX" accessibilityLabel="Copy the overlay as TSX" size="sm" onPress={copy} />
          <Button testID="project-export" label="Export MP4" accessibilityLabel="Export an MP4 with the overlay" size="sm" disabled={() => exportDisabled(store, outputSuggestions(store))} onPress={exportMp4} />
        </View>
        <Text style={{ ...NOTE(UI.textSecondary), numberOfLines: 1 }}>{copyStatus()}</Text>
        <If when={mp4Line() !== null}>
          {() => <Text testID="project-mp4" style={{ ...NOTE(mp4Color(store.mp4Status())), numberOfLines: FAILURE_LINES }}>{mp4Line()}</Text>}
        </If>
        <If when={exportError() !== ""}>
          {() => <Text testID="project-export-error" style={{ ...NOTE(UI.danger), numberOfLines: FAILURE_LINES }}>{exportError()}</Text>}
        </If>
      </Section>
      <Section id="project-tsx" title="TSX preview">
        <Scroll style={{ maxHeight: 160, borderRadius: RADIUS.control, backgroundColor: UI.field }} contentStyle={{ padding: SPACE.md }}>
          <Text testID="tsx-preview" style={{ color: UI.textSecondary, fontFamily: "JetBrains Mono", fontSize: 10 }}>{preview()}</Text>
        </Scroll>
      </Section>
      <Section id="project-preview" title="Preview">
        <PropertyGrid labelWidth={140}>
          {toggle("Loop the preview", () => store.ui().loop, (on) => {
            if (on !== store.ui().loop) store.dispatch({ type: "TOGGLE_LOOP" });
          })}
          {toggle("Safe guides", () => store.ui().safeAreas, () => store.dispatch({ type: "TOGGLE_SAFE" }))}
          {toggle("Background grid", () => store.ui().grid, () => store.dispatch({ type: "TOGGLE_GRID" }))}
        </PropertyGrid>
      </Section>
    </ScrollArea>
  );
}
