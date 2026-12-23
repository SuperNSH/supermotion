import { View, cleanup, computed, effect, signal, untracked, type JSX } from "nsh";
import { Application, Menu, currentWindow, isAvailable, type MenuItem } from "nsh/desktop";

import type { PlayerState } from "./player";
import { appOf, type StudioApp } from "./native-studio-app";
import { commandsFor, LEFT_TITLES, requestClose, STUDIO_MENUS } from "./native-studio-app-commands";
import { StudioDialogs } from "./native-studio-dialogs";
import { DropArea } from "./native-studio-drop";
import { ExportDialog, ExportQueuePanel } from "./native-studio-export-dialog";
import { fileName } from "./native-studio-files";
import { inspectorSession } from "./native-studio-inspector-session";
import { CommandPalette, IconButton, Panel, Pane, SPACE, SplitPane, ToastHost, UI, applicationMenu, type Commands, type IconName } from "./native-studio-kit";
import { CaptionsPanel, EffectsPanel, LayersPanel, LibraryPanel } from "./native-studio-library-panels";
import { MediaPanel, RelinkDialog } from "./native-studio-media-bin";
import { Notices, SourceErrorCard, WelcomeCard } from "./native-studio-notices";
import { LEFT_RANGE, LEFT_TABS, loadPreferences, RIGHT_RANGE, setLayout, studioLayout, studioPrefs, type LeftTab } from "./native-studio-prefs";
import { RightPanel } from "./native-studio-side-panels";
import { useStudioShortcuts } from "./native-studio-shortcuts";
import { loadStudioFonts, StudioStage } from "./native-studio-stage";
import { keepStageSettings } from "./native-studio-stage-prefs";
import { createStudioStore, type StudioStore } from "./native-studio-store";
import { StudioTimeline } from "./native-studio-timeline";
import { timelineOf } from "./native-studio-timeline-model";
import { keepTimelineSettings } from "./native-studio-timeline-prefs";
import { TopBar } from "./native-studio-top-bar";

export { saveStatusText } from "./native-studio-top-bar";
export { arrowMetrics, pillMetrics } from "./native-studio-library";

const stores = new WeakMap<PlayerState, StudioStore>();
let fontsLoaded = false;

const LEFT_ICONS: Record<LeftTab, IconName> = { media: "folder", text: "text", shapes: "shape", elements: "badge", effects: "effects", captions: "captions", layers: "layers" };
const STAGE_LEAST = 320;

export function nativeStudioWindow(state: PlayerState): () => JSX.Element {
  return () => <NativeStudio state={state} />;
}

function LeftPanel(props: { store: StudioStore }): JSX.Element {
  const { store } = props;
  const tab = () => studioLayout().leftTab;
  return (
    <Panel label="Library" style={{ flex: 1 }} testID="left-panel">
      <View style={{ height: 34, flexShrink: 0, flexDirection: "row", alignItems: "center", gap: SPACE.xxs, paddingHorizontal: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
        {LEFT_TABS.map((name) => (
          <IconButton testID={`left-tab-${name}`} icon={LEFT_ICONS[name]} label={LEFT_TITLES[name]} selected={() => tab() === name} onPress={() => setLayout({ leftTab: name })} />
        ))}
      </View>
      {() => {
        switch (tab()) {
          case "media":
            return <MediaPanel store={store} />;
          case "text":
          case "shapes":
          case "elements":
            return <LibraryPanel store={store} group={tab() as "text" | "shapes" | "elements"} />;
          case "effects":
            return <EffectsPanel store={store} />;
          case "captions":
            return <CaptionsPanel store={store} />;
          case "layers":
            return <LayersPanel store={store} />;
        }
      }}
    </Panel>
  );
}

function nativeMenu(commands: Commands): MenuItem[] {
  const [preferences] = applicationMenu(commands, [{ title: "Super Motion", items: ["app.preferences"] }]);
  const preferencesItems = "submenu" in preferences ? (preferences.submenu ?? []) : [];
  return [
    { label: "Super Motion", submenu: [{ role: "about" }, { type: "separator" }, ...preferencesItems, { type: "separator" }, { role: "hide" }, { role: "hideOthers" }, { role: "showAll" }, { type: "separator" }, { role: "quit" }] },
    ...applicationMenu(commands, STUDIO_MENUS),
    { label: "Window", submenu: [{ role: "minimize" }, { role: "zoom" }, { role: "toggleFullScreen" }] },
  ];
}

function useDesktopWindow(app: StudioApp, commands: Commands): void {
  if (!isAvailable) return;
  const { store } = app;
  const shown = currentWindow();
  app.window = shown;
  effect(() => Menu.setApplicationMenu(nativeMenu(commands)));
  effect(() => {
    const name = store.comp()?.id;
    const file = fileName(store.entryPath() ?? "");
    const running = app.exports.running();
    shown.set({
      title: [name, file, "Super Motion"].filter(Boolean).join(" · "),
      closeOnPress: false,
      progress: running === null || running.total === 0 ? null : { value: running.done / running.total },
    });
  });
  effect(() => shown.on("closePress", () => requestClose(store)));
  effect(() => {
    if (!store.dirty() && app.exports.running() === null) return undefined;
    return Application.on("quitRequest", () => {
      Application.cancelQuitRequest();
      requestClose(store);
    });
  });
}

export function NativeStudio(props: { state: PlayerState; store?: StudioStore }): JSX.Element {
  // why: the dev host renders the window before the entry module's body publishes the project's paths and fonts, so the studio is built in a later microtask.
  const published = signal(props.store !== undefined);
  if (!untracked(published)) queueMicrotask(() => published.set(true));
  return () => (published() ? <Studio state={props.state} store={props.store} /> : <View style={{ flex: 1, backgroundColor: UI.base }} />);
}

function Studio(props: { state: PlayerState; store?: StudioStore }): JSX.Element {
  let store = props.store ?? stores.get(props.state);
  if (store === undefined) {
    store = createStudioStore(props.state);
    stores.set(props.state, store);
  }
  const app = appOf(store);
  // why: NSH frees a computed with the component or computed that made it, so what the whole window shares is made here and not where it is first read.
  inspectorSession(store);
  timelineOf(store);
  const shown = store;
  const commands = computed(() => commandsFor(shown, studioPrefs().keys));
  useStudioShortcuts(store);
  useDesktopWindow(app, commands);
  void loadPreferences();
  keepTimelineSettings();
  keepStageSettings(store);
  cleanup(untracked(app.start));
  if (!fontsLoaded) {
    fontsLoaded = true;
    queueMicrotask(loadStudioFonts);
  }
  return (
    <View testID="studio-window" style={{ flex: 1, backgroundColor: UI.base }}>
      <TopBar app={app} commands={commands} />
      <Notices app={app} />
      <View style={{ flex: 1, minHeight: 0 }}>
        <SplitPane label="Resize the panels" axis="horizontal">
          <Pane fixed size={studioLayout().leftSize} minSize={LEFT_RANGE.min} maxSize={LEFT_RANGE.max} visible={studioLayout().leftOpen} onResize={({ size }) => setLayout({ leftSize: size })}>
            <LeftPanel store={shown} />
          </Pane>
          <Pane minSize={STAGE_LEAST}>
            <DropArea app={app} place="stage" style={{ flex: 1, minHeight: 0 }}>
              <StudioStage store={shown} style={{ flex: 1 }} />
              <WelcomeCard app={app} />
              <SourceErrorCard app={app} />
            </DropArea>
          </Pane>
          <Pane fixed size={studioLayout().rightSize} minSize={RIGHT_RANGE.min} maxSize={RIGHT_RANGE.max} visible={studioLayout().rightOpen} onResize={({ size }) => setLayout({ rightSize: size })}>
            <RightPanel app={app} />
          </Pane>
        </SplitPane>
      </View>
      <DropArea app={app} place="timeline">
        <StudioTimeline store={shown} />
      </DropArea>
      <ExportQueuePanel app={app} />
      <ExportDialog app={app} />
      <RelinkDialog app={app} />
      <StudioDialogs app={app} />
      <CommandPalette commands={commands} open={() => app.dialog() === "palette"} onClose={() => { if (untracked(app.dialog) === "palette") app.dialog.set(null); }} />
      <ToastHost />
    </View>
  );
}
