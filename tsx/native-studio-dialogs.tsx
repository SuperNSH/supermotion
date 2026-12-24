import { Text, View, computed, effect, signal, untracked, type JSX } from "nsh";
import { FileDialog } from "nsh/desktop";

import { checkSystem, projectRoot, type StudioApp } from "./native-studio-app";
import { fileName, wallTime } from "./native-studio-files";
import { Button, EmptyState, FIGURES, Icon, Modal, NumberField, PropertyGrid, PropertyRow, SPACE, ScrollArea, Segmented, Select, Switch, TYPE, TabBar, TextField, UI, toast } from "./native-studio-kit";
import { messageOf } from "./native-studio-media";
import { DEFAULT_PREFS, resetPreferences, setPrefs, studioPrefs, type SourceEditor } from "./native-studio-prefs";
import type { TimeFormat } from "./native-studio-timeline-math";
import { timelineFormat, timelineSnapping } from "./native-studio-timeline-model";
import { DEFAULT_TIMELINE, readTimeline, setTimeline } from "./native-studio-timeline-prefs";
import { notReplaced } from "./native-studio-notices";
import { differences } from "./native-studio-safety";
import { ShortcutList, ShortcutsModal } from "./native-studio-shortcuts";
import { unlistedDocuments } from "./native-studio-state";
import { DEFAULT_STAGE, readStage, setStage } from "./native-studio-stage-prefs";
import { stageSettings, type StageQuality } from "./native-studio-stage-view";
import { studioTheme, type ThemeName } from "./native-studio-theme";

const body = () => ({ ...TYPE.body, color: UI.textSecondary });
const failed = (title: string) => (error: unknown): void => void toast({ title, message: messageOf(error), tone: "danger" });

const QUALITIES = [{ value: "1", label: "Full" }, { value: "0.5", label: "Half" }, { value: "0.25", label: "Quarter" }] as const;

type PreferencesTab = "general" | "saving" | "shortcuts";

export function PreferencesDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { store } = app;
  const { quality } = stageSettings(store);
  const tab = signal<PreferencesTab>("general");
  const untouched = () => JSON.stringify([studioPrefs(), readTimeline(), readStage(store)]) === JSON.stringify([DEFAULT_PREFS, DEFAULT_TIMELINE, DEFAULT_STAGE]);
  const reset = (): void => {
    resetPreferences();
    setTimeline(DEFAULT_TIMELINE);
    setStage(store, DEFAULT_STAGE);
  };
  return (
    <Modal
      testID="preferences-dialog"
      open={() => app.dialog() === "preferences"}
      title="Preferences"
      onClose={() => app.dialog.set(null)}
      footer={<Button label="Reset everything" tone="ghost" icon="reset" disabled={untouched} onPress={reset} />}
    >
      <View style={{ height: 34, marginBottom: SPACE.lg, borderBottomWidth: 1, borderBottomColor: UI.line }}>
        <TabBar label="Preferences" tabs={[{ value: "general", label: "General" }, { value: "saving", label: "Saving" }, { value: "shortcuts", label: "Shortcuts" }]} value={tab} onChange={(value) => tab.set(value)} />
      </View>
      {() => {
        if (tab() === "shortcuts") return <ShortcutList />;
        if (tab() === "saving") {
          return (
            <PropertyGrid labelWidth={150}>
              <PropertyRow label="Recovery copy after">
                <NumberField testID="pref-recovery" label="Seconds until a recovery copy" value={() => studioPrefs().recoverySeconds} min={1} max={300} step={1} unit="s" onChange={(recoverySeconds) => setPrefs({ recoverySeconds })} />
              </PropertyRow>
              <Text style={{ ...TYPE.small, color: UI.textTertiary, paddingLeft: 150 }}>Unsaved edits are kept in .supermotion/recovery and offered again after a crash.</Text>
              <PropertyRow label="Versions to keep">
                <NumberField testID="pref-versions" label="Versions to keep" value={() => studioPrefs().versionsKept} min={0} max={200} step={1} onChange={(versionsKept) => setPrefs({ versionsKept })} />
              </PropertyRow>
              <Text style={{ ...TYPE.small, color: UI.textTertiary, paddingLeft: 150 }}>Every save is also kept in .supermotion/versions. 0 keeps none.</Text>
            </PropertyGrid>
          );
        }
        return (
          <PropertyGrid labelWidth={150}>
            <PropertyRow label="Appearance">
              <Segmented label="Appearance" options={[{ value: "dark", label: "Dark" }, { value: "light", label: "Light" }] satisfies { value: ThemeName; label: string }[]} value={studioTheme} onChange={(theme) => setPrefs({ theme })} />
            </PropertyRow>
            <PropertyRow label="Time">
              <Segmented label="Time format" options={[{ value: "timecode", label: "Timecode" }, { value: "frames", label: "Frames" }, { value: "seconds", label: "Seconds" }] satisfies { value: TimeFormat; label: string }[]} value={timelineFormat} onChange={(format) => timelineFormat.set(format)} />
            </PropertyRow>
            <PropertyRow label="Snap on the timeline">
              <Switch label="Snap on the timeline" value={timelineSnapping} onChange={(on) => timelineSnapping.set(on)} />
            </PropertyRow>
            <PropertyRow label="Live view quality">
              <Segmented label="Live view quality" options={QUALITIES} value={() => String(quality()) as "1" | "0.5" | "0.25"} onChange={(value) => quality.set(Number(value) as StageQuality)} />
            </PropertyRow>
            <PropertyRow label="Open source in">
              <Select label="Source editor" options={[{ value: "default", label: "The system's editor" }, { value: "vscode", label: "VS Code" }, { value: "cursor", label: "Cursor" }, { value: "zed", label: "Zed" }] satisfies { value: SourceEditor; label: string }[]} value={() => studioPrefs().sourceEditor} onChange={(sourceEditor) => setPrefs({ sourceEditor })} />
            </PropertyRow>
            <PropertyRow label="Notify after an export">
              <Switch label="Notify after an export" value={() => studioPrefs().notifyExports} onChange={(notifyExports) => setPrefs({ notifyExports })} />
            </PropertyRow>
            <PropertyRow label="Start suggestions">
              <Switch label="Show the start card on an empty composition" value={() => studioPrefs().welcome} onChange={(welcome) => setPrefs({ welcome })} />
            </PropertyRow>
          </PropertyGrid>
        );
      }}
    </Modal>
  );
}

const HELP: readonly { title: string; text: string }[] = [
  { title: "What the studio edits", text: "The composition is your TSX file. The studio draws layers over it and keeps them in a .studio.json file next to it. Nothing here changes the TSX." },
  { title: "Add things", text: "Click a tile in Text, Shapes or Elements, or drag it to the stage or the timeline. Double-click a media file to add it at the playhead." },
  { title: "Animate", text: "Move the playhead, press the diamond next to a value in the inspector, move the playhead again and change the value. Every diamond on the timeline can be dragged." },
  { title: "Transitions and effects", text: "Select a layer and click a tile in Effects, or drag the tile to a layer. Start and End choose the edge." },
  { title: "Captions", text: "Import an SRT or VTT file, or word timings as JSON, in the Captions panel. Each cue is one step in the timing of one caption layer." },
  { title: "Preview", text: "A paused frame is drawn by the renderer itself. Playback is drawn live and may differ in small details; the export matches the paused picture." },
  { title: "Save and recover", text: "Save writes the .studio.json file. Unsaved edits are copied every few seconds and come back after a crash. Older versions are under File, Versions and copies." },
  { title: "Export", text: "The export runs in the background from a copy of what you see. The same file is made by: supermotion render FILE -o out.mp4 --studio FILE.studio.json" },
  { title: "Without ffmpeg", text: "Editing, still pictures, PNG sequences and exports with the system encoder work. Video in the preview, sound, GIF and WebM need ffmpeg: brew install ffmpeg, winget install ffmpeg, or your Linux package manager." },
];

export function HelpDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  return (
    <Modal testID="help-dialog" open={() => app.dialog() === "help"} title="Help" onClose={() => app.dialog.set(null)} footer={<Button label="Keyboard shortcuts" icon="command" onPress={() => app.dialog.set("shortcuts")} />}>
      <ScrollArea style={{ height: 420 }} contentStyle={{ gap: SPACE.xl, paddingRight: SPACE.lg }}>
        {HELP.map(({ title, text }) => (
          <View style={{ gap: SPACE.xs }}>
            <Text role="header" style={{ ...TYPE.strong, color: UI.text }}>{title}</Text>
            <View selectable><Text style={body()}>{text}</Text></View>
          </View>
        ))}
      </ScrollArea>
    </Modal>
  );
}

export function SystemDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const open = () => app.dialog() === "system";
  effect(() => {
    if (open()) untracked(() => void checkSystem(app));
  });
  return (
    <Modal testID="system-dialog" open={open} title="This computer" onClose={() => app.dialog.set(null)} footer={<Button label="Check again" onPress={() => void checkSystem(app)} />}>
      {() => {
        const checks = app.system();
        if (checks === null) return <Text style={body()}>Checking…</Text>;
        return checks.map(({ name, status, detail }) => (
          <View style={{ minHeight: 26, flexDirection: "row", gap: SPACE.md, paddingVertical: SPACE.xs }}>
            <Icon name={status === "ok" ? "check" : "warning"} size={14} color={() => (status === "ok" ? UI.success : UI.warning)} />
            <Text style={{ ...TYPE.strong, color: UI.text, width: 84 }}>{name}</Text>
            <View selectable style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0 }}><Text style={body()}>{detail}</Text></View>
          </View>
        ));
      }}
    </Modal>
  );
}

export function VersionsDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { safety } = app;
  const label = signal("");
  const open = () => app.dialog() === "versions";
  const empty = computed(() => safety.versions().length === 0);
  effect(() => {
    if (open()) untracked(() => void safety.listVersions());
  });
  const keep = (): void => {
    const name = untracked(label);
    label.set("");
    void safety.keepVersion(name === "" ? "kept" : name);
  };
  const copy = async (): Promise<void> => {
    const sidecar = app.store.sidecarPath() ?? "";
    const path = await FileDialog.saveFile({ title: "Save a copy", fileName: fileName(sidecar).replace(/\.studio\.json$/, "-copy.studio.json"), directory: projectRoot(app), filters: [{ name: "Studio file", extensions: ["json"] }] });
    if (path === null) return;
    await safety.saveCopy(path);
    toast({ title: `${fileName(path)} was saved`, message: `Render it with --studio ${path}`, tone: "success" });
  };
  return (
    <Modal testID="versions-dialog" open={open} title="Versions and copies" onClose={() => app.dialog.set(null)} footer={<Button label="Save a copy…" icon="save" onPress={() => void copy().catch(failed("The copy was not saved"))} />}>
      <View style={{ gap: SPACE.lg }}>
        <View style={{ flexDirection: "row", gap: SPACE.md, alignItems: "center" }}>
          <TextField testID="version-name" label="Name of the version" placeholder="Name this version" value={label} onChange={(text) => label.set(text)} onSubmit={keep} />
          <Button label="Keep a version" onPress={keep} />
        </View>
        <ScrollArea style={{ height: 300 }}>
          {() =>
            empty() ? (
              <EmptyState icon="history" title="No versions yet" message="Each save adds one." />
            ) : (
              <Each of={safety.versions()} key={(version) => version.file}>
                {(version) => (
                  <View style={{ height: 32, flexDirection: "row", alignItems: "center", gap: SPACE.md, borderBottomWidth: 1, borderBottomColor: UI.line }}>
                    <Text style={{ ...TYPE.body, ...FIGURES, color: UI.text, width: 150 }}>{wallTime(version().savedAt)}</Text>
                    <Text style={{ ...TYPE.small, color: UI.textSecondary, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{version().label}</Text>
                    <Button
                      size="sm"
                      label="Restore"
                      accessibilityLabel={`Restore the version of ${wallTime(version().savedAt)}`}
                      onPress={() => {
                        app.dialog.set(null);
                        void safety.restoreVersion(version()).then(() => toast({ title: "The version is open", message: "Save to keep it. What you had is in the list as “before restore”.", tone: "success" }), failed("The version was not restored"));
                      }}
                    />
                  </View>
                )}
              </Each>
            )
          }
        </ScrollArea>
      </View>
    </Modal>
  );
}

export function CompareDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { safety, store } = app;
  const rows = computed(() => {
    const conflict = safety.conflict();
    return conflict === null ? [] : differences(store.ui().documents, conflict.documents ?? {});
  });
  const close = (): void => app.dialog.set(null);
  return (
    <Modal
      testID="compare-dialog"
      open={() => app.dialog() === "compare"}
      title="The studio file changed on disk"
      onClose={close}
      footer={
        <>
          <Button label="Keep mine and save" onPress={() => { close(); void safety.keepMine().catch(notReplaced); }} />
          <Button label="Use the file" onPress={() => { close(); void safety.takeTheirs().catch(notReplaced); }} />
        </>
      }
    >
      <ScrollArea style={{ height: 260 }}>
        {() => (rows().length === 0 ? <Text style={body()}>{safety.conflict()?.documents === null ? "The file is gone or cannot be read." : "Both hold the same layers."}</Text> : rows().map(({ comp, text }) => <Text style={{ ...body(), paddingVertical: 3 }}>{`${comp}: ${text}`}</Text>))}
      </ScrollArea>
    </Modal>
  );
}

export function CloseDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { store, safety, exports } = app;
  const stay = (): void => app.dialog.set(null);
  const leave = (): void => {
    exports.stopAll();
    app.window?.close();
  };
  const running = () => exports.jobs().some((job) => job.state === "running" || job.state === "waiting");
  const save = async (): Promise<void> => {
    if ((await safety.save()) && !untracked(store.dirty)) leave();
    else stay();
  };
  return (
    <Modal
      testID="close-dialog"
      size="sm"
      open={() => app.dialog() === "close"}
      title={store.dirty() ? "Save the changes?" : "Stop the export?"}
      onClose={stay}
      footer={
        <>
          <Button label={store.dirty() ? "Do not save" : "Stop and close"} tone="danger" onPress={() => { void safety.dropRecovery().finally(leave); }} />
          <View style={{ flexGrow: 1 }} />
          <Button label="Stay" onPress={stay} />
          {() => (store.dirty() ? <Button label="Save and close" tone="primary" onPress={() => void save()} /> : null)}
        </>
      }
    >
      <Text style={body()}>{`${store.dirty() ? `${fileName(store.sidecarPath() ?? "The studio file")} has edits that are not saved.` : ""}${running() ? " An export is still running and stops when the window closes." : ""}`.trim()}</Text>
    </Modal>
  );
}

export function RevertDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const close = (): void => app.dialog.set(null);
  return (
    <Modal
      testID="revert-dialog"
      size="sm"
      open={() => app.dialog() === "revert"}
      title="Go back to the saved file?"
      onClose={close}
      footer={
        <>
          <Button label="Cancel" onPress={close} />
          <Button label="Revert" tone="danger" onPress={() => { close(); void app.safety.revert().catch(failed("The file was not read")); }} />
        </>
      }
    >
      <Text style={body()}>Your unsaved edits leave the window. They stay in Versions as “before revert”.</Text>
    </Modal>
  );
}

export function CopyOverlayDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { store } = app;
  const others = () => [...store.ui().comps.map((comp) => comp.id).filter((id) => id !== store.comp()?.id), ...unlistedDocuments(store.ui().comps, store.ui().documents)];
  const listed = (id: string): boolean => store.ui().comps.some((comp) => comp.id === id);
  return (
    <Modal testID="copy-overlay-dialog" size="sm" open={() => app.dialog() === "copyOverlay"} title={`Copy layers into ${store.comp()?.id ?? ""}`} onClose={() => app.dialog.set(null)}>
      <View style={{ gap: SPACE.md }}>
        <Text style={body()}>The layers and markers here are replaced by those of the composition you choose. Undo brings them back.</Text>
        {() =>
          others().map((id) => {
            const count = store.ui().documents[id]?.layers.length ?? 0;
            return (
              <Button
                label={`${id} · ${count} layers${listed(id) ? "" : " · not in the source"}`}
                disabled={count === 0}
                onPress={() => {
                  app.dialog.set(null);
                  store.endGesture();
                  store.dispatch({ type: "COPY_DOCUMENT", from: id });
                }}
              />
            );
          })
        }
      </View>
    </Modal>
  );
}

export function StudioDialogs(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  return (
    <>
      <PreferencesDialog app={app} />
      <HelpDialog app={app} />
      <SystemDialog app={app} />
      <VersionsDialog app={app} />
      <CompareDialog app={app} />
      <CloseDialog app={app} />
      <RevertDialog app={app} />
      <CopyOverlayDialog app={app} />
      <ShortcutsModal open={() => app.dialog() === "shortcuts"} onClose={() => app.dialog.set(null)} />
    </>
  );
}
