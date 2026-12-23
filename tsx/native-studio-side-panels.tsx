import { List, Text, View, computed, openUrl, signal, untracked, type JSX, type ViewStyle } from "nsh";
import { Button as Pressable } from "nsh/base";

import { appOf, checkProblems, openFile, projectRoot, watchProblems, type StudioApp } from "./native-studio-app";
import { TAB_TITLES } from "./native-studio-app-commands";
import type { HostFinding } from "./native-studio-host";
import { MotionTab, StyleTab } from "./native-studio-inspector";
import { LABEL_INK, LabelPicker } from "./native-studio-inspector-label";
import { inspectorSession } from "./native-studio-inspector-session";
import { framesOf } from "./native-studio-inspector-transform";
import { Button, EmptyState, FIGURES, Icon, IconButton, NumberField, Panel, PanelHeader, RADIUS, SPACE, ScrollArea, TYPE, TabBar, TextField, UI, focusRing } from "./native-studio-kit";
import type { StudioLabel, StudioMarker } from "./native-studio-model";
import { studioPrefs } from "./native-studio-prefs";
import { STUDIO_TABS, type StudioTab } from "./native-studio-reducer";
import { timeText } from "./native-studio-timeline-math";
import { timelineFormat } from "./native-studio-timeline-model";
import type { StudioStore } from "./native-studio-store";

export function HistoryPanel(props: { store: StudioStore }): JSX.Element {
  const { store } = props;
  const steps = computed(() => [{ index: 0, label: "Opened" }, ...store.history().labels.map((label, at) => ({ index: at + 1, label }))].reverse());
  const now = () => store.history().index;
  return (
    <List testID="history-list" each={steps()} keyExtractor={(step) => String(step.index)} estimatedItemSize={26} contentStyle={{ paddingVertical: SPACE.xs }} style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      {(step) => (
        <Pressable
          testID={`history-${step().index}`}
          accessibilityLabel={`Go to step ${step().index}: ${step().label}`}
          selected={step().index === now()}
          onPress={() => {
            store.endGesture();
            store.dispatch({ type: "JUMP_TO_HISTORY", index: step().index });
          }}
          style={{ height: 26, marginHorizontal: SPACE.xs, paddingHorizontal: SPACE.md, flexDirection: "row", alignItems: "center", gap: SPACE.md, borderRadius: RADIUS.control, backgroundColor: step().index === now() ? UI.accentSoft : "transparent" }}
          hoverStyle={step().index === now() ? null : { backgroundColor: UI.raised }}
          focusVisibleStyle={focusRing(-2)}
        >
          <Text style={{ ...TYPE.micro, ...FIGURES, color: UI.textTertiary, width: 22, textAlign: "right" }}>{step().index}</Text>
          <Text style={{ ...TYPE.body, color: step().index > now() ? UI.textTertiary : UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{step().label}</Text>
        </Pressable>
      )}
    </List>
  );
}

const WHOLE = /^\s*\d+\s*$/;

function MarkerCard(props: { store: StudioStore; marker: () => StudioMarker; index: number }): JSX.Element {
  const { store, marker } = props;
  const session = inspectorSession(store);
  const fps = () => store.comp()?.fps ?? 30;
  const patch = (changes: { frame?: number; label?: string; color?: StudioLabel | null }): void => store.dispatch({ type: "UPDATE_MARKER", frame: untracked(marker).frame, patch: changes });
  const time = () => timeText(marker().frame, fps(), timelineFormat());
  const moving = session.step("Move marker");
  const typing = session.step("Edit note", "typing");
  const empty = signal(false);
  return (
    <View testID={`marker-${marker().frame}`} style={{ padding: SPACE.md, gap: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>
        <IconButton size="sm" icon="marker" label={() => `Go to the marker at ${time()}`} color={() => LABEL_INK[marker().color ?? "none"]} onPress={() => store.dispatch({ type: "SEEK", frame: marker().frame })} />
        <NumberField
          size="sm"
          testID={`marker-time-${props.index}`}
          label={untracked(() => `Time of the marker at ${time()}`)}
          width={84}
          decimals={0}
          min={0}
          value={() => marker().frame}
          format={(frame) => timeText(frame, fps(), timelineFormat())}
          parse={(text) => (timelineFormat() === "frames" && WHOLE.test(text) ? Number(text) : framesOf(text, fps()))}
          onBegin={moving.onBegin}
          onEnd={moving.onEnd}
          onChange={(frame) => moving.run(() => patch({ frame }))}
        />
        <View style={{ flexGrow: 1 }} />
        <LabelPicker label={`Colour of the marker at ${time()}`} value={() => marker().color ?? null} onChange={(color) => session.act({ type: "UPDATE_MARKER", frame: marker().frame, patch: { color } })} />
        <IconButton size="sm" icon="trash" label={() => `Delete the marker at ${time()}`} onPress={() => session.act({ type: "DELETE_MARKER", frame: marker().frame })} />
      </View>
      <TextField
        label={untracked(() => `Note at ${time()}`)}
        placeholder="Write a note"
        value={() => (empty() ? "" : marker().label)}
        onBegin={typing.onBegin}
        onEnd={() => {
          empty.set(false);
          typing.onEnd?.();
        }}
        onChange={(label) => {
          empty.set(label === "");
          if (label !== "") typing.run(() => patch({ label }));
        }}
      />
    </View>
  );
}

export function MarkersPanel(props: { store: StudioStore }): JSX.Element {
  const { store } = props;
  const add = (): void => {
    store.endGesture();
    store.dispatch({ type: "ADD_MARKER", frame: untracked(store.frame), label: "" });
  };
  const empty = computed(() => store.markers().length === 0);
  const taken = computed(() => store.markers().some((marker) => marker.frame === store.frame()));
  return (
    <View testID="markers-panel" style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      {() =>
        empty() ? (
          <EmptyState icon="marker" title="No markers" message="A marker keeps a note at a frame. It is saved with the project and never drawn in the video." action={<Button icon="plus" label="Add at the playhead" onPress={add} />} />
        ) : (
          <ScrollArea>
            <Each of={store.markers()} key={(_, index) => index}>
              {(marker, index) => <MarkerCard store={store} marker={marker} index={untracked(index)} />}
            </Each>
            <View style={{ padding: SPACE.md, alignItems: "flex-start" }}>
              <Button icon="plus" label="Add at the playhead" disabled={taken} onPress={add} />
            </View>
          </ScrollArea>
        )
      }
    </View>
  );
}

const EDITOR_URL = { vscode: "vscode://file", cursor: "cursor://file", zed: "zed://file" } as const;

export async function openSource(app: StudioApp, place: { file: string | null; line: number | null; column: number | null }): Promise<void> {
  const file = place.file ?? app.store.entryPath();
  if (file === null) return;
  const path = file.startsWith("/") || /^[a-z]:/i.test(file) ? file : `${projectRoot(app)}/${file}`;
  const { sourceEditor } = untracked(studioPrefs);
  if (sourceEditor !== "default") {
    const opened = await openUrl(`${EDITOR_URL[sourceEditor]}${encodeURI(path)}:${place.line ?? 1}:${place.column ?? 1}`).catch(() => null);
    if (opened?.opened === true) return;
  }
  await openFile(path);
}

export function layerOf(app: StudioApp, finding: HostFinding): string | null {
  const { node } = finding;
  if (node === undefined) return null;
  return app.store.layers().find((layer) => node === layer.id || node.includes(`${layer.id}`) || node === layer.name)?.id ?? null;
}

function Finding(props: { app: StudioApp; finding: HostFinding }): JSX.Element {
  const { app, finding } = props;
  const { store } = app;
  const fps = store.comp()?.fps ?? 30;
  const color = () => (finding.severity === "error" ? UI.danger : UI.warning);
  const layer = () => layerOf(app, finding);
  return (
    <View style={{ borderBottomWidth: 1, borderBottomColor: UI.line, padding: SPACE.md, gap: SPACE.xs }}>
      <Pressable
        accessibilityLabel={`${finding.severity}: ${finding.message}`}
        onPress={() => {
          store.dispatch({ type: "SEEK", frame: finding.frame });
          const id = untracked(layer);
          if (id !== null) store.dispatch({ type: "SELECT_LAYER", id });
        }}
        style={{ flexDirection: "row", gap: SPACE.md, borderRadius: RADIUS.sm }}
        hoverStyle={{ backgroundColor: UI.raised }}
        focusVisibleStyle={focusRing()}
      >
        <Icon name={finding.severity === "error" ? "error" : "warning"} size={14} color={color} />
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, gap: 2 }}>
          <Text style={{ ...TYPE.body, color: UI.text }}>{finding.message}</Text>
          {finding.fix === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textSecondary }}>{finding.fix}</Text>}
          <Text style={{ ...TYPE.micro, ...FIGURES, color: UI.textTertiary }}>{`${timeText(finding.frame, fps, timelineFormat())}${finding.end === undefined || finding.end === finding.frame ? "" : ` to ${timeText(finding.end, fps, timelineFormat())}`} · ${finding.code}`}</Text>
        </View>
      </Pressable>
      {() => (layer() === null ? <View style={{ flexDirection: "row", paddingLeft: 22 }}><Button size="sm" tone="ghost" icon="file" label="Open the source" onPress={() => void openSource(app, { file: null, line: null, column: null })} /></View> : null)}
    </View>
  );
}

export function ProblemsPanel(props: { store: StudioStore }): JSX.Element {
  const app = appOf(props.store);
  const { problems } = app;
  watchProblems(app);
  const status = () => {
    const { state, findings } = problems();
    if (state === "checking") return "Checking every part of the composition…";
    if (state === "failed") return "The check did not finish";
    return findings.length === 0 ? "No problems" : `${findings.length} problem${findings.length === 1 ? "" : "s"}`;
  };
  return (
    <View testID="problems-panel" style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      <View style={{ height: 32, flexDirection: "row", alignItems: "center", paddingLeft: SPACE.lg, paddingRight: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
        <Text testID="problems-status" style={{ ...TYPE.small, color: UI.textSecondary, flexGrow: 1 }}>{status()}</Text>
        <IconButton size="sm" icon="loop" label="Check again" disabled={() => app.host === null || problems().state === "checking"} onPress={() => void checkProblems(app)} />
      </View>
      {() => {
        const { state, findings, error } = problems();
        if (app.host === null) return <EmptyState icon="info" title="Checks need a project file" message="Open a composition with supermotion preview." />;
        if (state === "failed") return <EmptyState icon="error" title="The check failed" message={error ?? undefined} action={<Button label="Check again" onPress={() => void checkProblems(app)} />} />;
        if (findings.length === 0) return <EmptyState icon={state === "ready" ? "check" : "search"} title={state === "ready" ? "Nothing to fix" : "Looking for problems"} message="Text that is cut off, low contrast, layers outside the picture and other things that look wrong in the video show here." />;
        return <ScrollArea>{findings.map((finding) => <Finding app={app} finding={finding} />)}</ScrollArea>;
      }}
    </View>
  );
}

export const problemCount = (app: StudioApp): number => app.problems().findings.length;

export function RightPanel(props: { app: StudioApp; style?: ViewStyle }): JSX.Element {
  const { app } = props;
  const { store } = app;
  const count = computed(() => problemCount(app));
  const tabs = (): { value: StudioTab; label: string }[] => STUDIO_TABS.map((value) => ({ value, label: value === "problems" && count() > 0 ? `${TAB_TITLES.problems} ${count()}` : TAB_TITLES[value] }));
  return (
    <Panel label="Properties" style={props.style ?? { flex: 1 }} testID="right-panel">
      <PanelHeader>{() => <TabBar label="Properties" tabs={tabs()} value={store.activeTab} onChange={(tab) => store.dispatch({ type: "SET_TAB", tab })} />}</PanelHeader>
      {() => {
        switch (store.activeTab()) {
          case "inspector":
            return <StyleTab store={store} />;
          case "animate":
            return <MotionTab store={store} />;
          case "markers":
            return <MarkersPanel store={store} />;
          case "history":
            return <HistoryPanel store={store} />;
          case "problems":
            return <ProblemsPanel store={store} />;
        }
      }}
    </Panel>
  );
}
