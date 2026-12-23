import { Text, View, computed, windowSize, type JSX } from "nsh";

import { canExport, openExport, type StudioApp } from "./native-studio-app";
import { save, STUDIO_MENUS } from "./native-studio-app-commands";
import { ExportBadge } from "./native-studio-export-dialog";
import { fileName } from "./native-studio-files";
import { Button, CommandMenu, IconButton, SPACE, Select, TYPE, UI, commandOf, hint, live, type Commands, type StudioCommand } from "./native-studio-kit";
import { setLayout, studioLayout, WORKSPACE_TITLES } from "./native-studio-prefs";
import { saveBlocked, type StudioStore } from "./native-studio-store";

export const TOP_BAR_HEIGHT = 44;

const ROOMY = 1440;

const roomy = (): boolean => windowSize().width >= ROOMY;

export function saveStatusText(store: StudioStore): { text: string; color: string } {
  const file = fileName(store.sidecarPath() ?? "");
  if (store.saveStatus() === "saving") return { text: "Saving…", color: UI.textSecondary };
  if (store.saveStatus() === "error") return { text: `Not saved: ${store.saveError() ?? "unknown error"}`, color: UI.danger };
  if (store.loadStatus() === "error") return { text: `Not loaded: ${store.loadError() ?? "unknown error"}. The file was left unchanged; Save and Export are off until it loads.`, color: UI.danger };
  if (store.loadStatus() === "idle") return { text: `Loading ${file}…`, color: UI.textSecondary };
  if (store.saveStatus() === "saved" && store.dirty() && store.editedWhileSaving()) return { text: `Saved ${file}, except the changes made while it was saving`, color: UI.warning };
  if (store.dirty()) return { text: "Unsaved changes", color: UI.warning };
  if (store.saveStatus() === "saved") return { text: `Saved ${file}`, color: UI.success };
  if (store.loadStatus() === "loaded") return { text: `Loaded ${file}`, color: UI.textSecondary };
  return { text: "No sidecar yet", color: UI.textTertiary };
}

function saveStatusWord(store: StudioStore): string {
  if (store.saveStatus() === "saving") return "Saving…";
  if (store.saveStatus() === "error") return "Not saved";
  if (store.loadStatus() === "error") return "Not loaded";
  if (store.loadStatus() === "idle") return "Loading…";
  if (store.dirty()) return "Edited";
  return store.loadStatus() === "missing" && store.saveStatus() !== "saved" ? "New" : "Saved";
}

function CommandButton(props: { commands: Commands; id: string; testID?: string; toggle?: boolean; label?: string }): JSX.Element {
  const command = (): StudioCommand => commandOf(props.commands, props.id);
  return (
    <IconButton
      testID={props.testID}
      icon={() => command().icon ?? "more"}
      label={() => props.label ?? live(command().title)}
      shortcut={command().shortcut}
      selected={props.toggle ? () => command().checked?.() ?? false : undefined}
      disabled={() => !(command().enabled?.() ?? true)}
      onPress={() => command().run()}
    />
  );
}

const Rule = (): JSX.Element => <View style={{ width: 1, height: 18, marginHorizontal: SPACE.xs, backgroundColor: UI.line }} />;
const TOOL_IDS = ["stage.tool.select", "stage.tool.text", "stage.tool.shape", "stage.tool.badge", "stage.tool.hand", "timeline.razor", "timeline.slip"];

export function TopBar(props: { app: StudioApp; commands: Commands }): JSX.Element {
  const { app, commands } = props;
  const { store } = app;
  const status = computed(() => saveStatusText(store));
  const has = (id: string): boolean => live(commands).some((command) => command.id === id);
  const viewShown = computed(() => roomy() || app.exports.running() === null);
  return (
    <View testID="top-bar" role="toolbar" accessibilityLabel="Studio" style={{ height: TOP_BAR_HEIGHT, flexShrink: 0, flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingHorizontal: SPACE.md, backgroundColor: UI.panel, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0, flexDirection: "row", alignItems: "center", gap: SPACE.xxs }}>
        <CommandMenu commands={commands} items={STUDIO_MENUS.map(({ title, items }) => ({ title, items }))} trigger={<IconButton testID="top-menu" icon="command" label="Menu" onPress={() => {}} />} />
        <View style={{ width: 132, flexShrink: 1 }}>
          <Select testID="top-composition" label="Composition" options={() => store.ui().comps.map((comp) => ({ value: comp.id, label: comp.id }))} value={() => store.comp()?.id ?? null} onChange={(id) => store.dispatch({ type: "SWITCH_COMP", id })} />
        </View>
        <IconButton testID="top-save" icon="save" label="Save the sidecar" shortcut="mod+s" color={() => (store.dirty() ? UI.warning : UI.textSecondary)} disabled={() => saveBlocked(store.loadStatus(), store.saveStatus())} onPress={() => save(store)} />
        <CommandButton commands={commands} id="edit.undo" label="Undo the last edit" />
        <CommandButton commands={commands} id="edit.redo" label="Redo the undone edit" />
        <Rule />
        {TOOL_IDS.filter(has).map((id) => (
          <CommandButton commands={commands} id={id} toggle />
        ))}
        <Text testID="save-status" style={{ ...TYPE.small, color: status().color, marginLeft: SPACE.sm, flexShrink: 1, flexGrow: 1, flexBasis: 0, numberOfLines: 1 }} accessibilityLabel={status().text} tooltip={hint(() => status().text)}>{roomy() ? status().text : saveStatusWord(store)}</Text>
      </View>
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0, flexDirection: "row", alignItems: "center", justifyContent: "flex-end", gap: SPACE.xxs }}>
        <ExportBadge app={app} short={() => !roomy()} />
        {() =>
          viewShown() ? (
            <>
              <CommandButton commands={commands} id="stage.grid" toggle />
              <CommandButton commands={commands} id="stage.safe" toggle />
              <Rule />
            </>
          ) : null
        }
        <CommandMenu
          commands={commands}
          align="end"
          items={[...Object.keys(WORKSPACE_TITLES).map((name) => `workspace.${name}`), "-", "workspace.reset"]}
          trigger={<Button testID="top-workspace" tone="ghost" label={() => WORKSPACE_TITLES[studioLayout().workspace]} accessibilityLabel="Workspace" onPress={() => {}} />}
        />
        <IconButton icon="sidebarLeft" label="Show the left panel" selected={() => studioLayout().leftOpen} onPress={() => setLayout({ leftOpen: !studioLayout().leftOpen })} />
        <IconButton icon="sidebarRight" label="Show the right panel" selected={() => studioLayout().rightOpen} onPress={() => setLayout({ rightOpen: !studioLayout().rightOpen })} />
        <IconButton icon="help" label="Shortcuts" shortcut="shift+/" selected={() => app.dialog() === "shortcuts"} onPress={() => app.dialog.set("shortcuts")} />
        <Button testID="top-export" label="Export" icon="export" tone="primary" disabled={() => !canExport(store)} onPress={() => openExport(app)} style={{ marginLeft: SPACE.xs }} />
      </View>
    </View>
  );
}
