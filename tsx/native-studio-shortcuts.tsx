import { Text, View, effect, keymap, signal, untracked, type JSX } from "nsh";
import { Button as Pressable } from "nsh/base";

import { appOf } from "./native-studio-app";
import { canBind, keyConflicts, keysOf, keyTable, normalKeys, studioCommandList } from "./native-studio-app-commands";
import type { BoundCommand } from "./native-studio-bindings";
import { Button, EmptyState, IconButton, Kbd, Modal, SPACE, ScrollArea, SearchField, TYPE, UI, focusRing, fuzzyScore, RADIUS } from "./native-studio-kit";
import { setPrefs, studioPrefs } from "./native-studio-prefs";
import type { StudioStore } from "./native-studio-store";

const SHEET_KEY = "app.shortcuts";

export function runKey(store: StudioStore, commands: readonly BoundCommand[]): boolean {
  const command = commands.find((candidate) => candidate.enabled?.(store) ?? true);
  if (command === undefined) return false;
  store.endGesture();
  command.run(store);
  return true;
}

export function useStudioShortcuts(store: StudioStore): void {
  const { dialog } = appOf(store);
  effect(() => {
    const table = keyTable(studioPrefs().keys);
    const open = dialog();
    const releases = [...table].flatMap(([keys, commands]) => {
      const live = open === null ? commands : commands.filter(({ id }) => open === "shortcuts" && id === SHEET_KEY);
      if (live.length === 0) return [];
      const repeat = live.some((command) => command.repeat ?? false);
      return [keymap.bind(keys, () => void untracked(() => runKey(store, live)), { repeat, ...(keys === "space" ? { overFocused: "pointer" as const } : {}) })];
    });
    return () => {
      for (const release of releases) release();
    };
  });
}

type Group = { title: string; commands: BoundCommand[] };

export function shortcutGroups(query: string, commands: readonly BoundCommand[] = studioCommandList): Group[] {
  const { keys } = studioPrefs();
  const groups = new Map<string, BoundCommand[]>();
  for (const command of commands) {
    const words = [command.title, ...(command.keywords ?? []), ...keysOf(command, keys).map((key) => keymap.label(key))];
    if (query.trim() !== "" && words.every((word) => fuzzyScore(query, word) === null)) continue;
    groups.set(command.section, [...(groups.get(command.section) ?? []), command]);
  }
  return [...groups].map(([title, found]) => ({ title, commands: found }));
}

export function setKeys(id: string, keys: string | null): void {
  setPrefs({ keys: { ...untracked(studioPrefs).keys, [id]: keys } });
}

export function resetKeys(id: string): void {
  const { [id]: _removed, ...rest } = untracked(studioPrefs).keys;
  setPrefs({ keys: rest });
}

const PLAIN_KEYS = [..."abcdefghijklmnopqrstuvwxyz0123456789[];',./\\", "plus", "minus", "space", "enter", "backspace", "delete", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", ...Array.from({ length: 12 }, (_, index) => `f${index + 1}`)];
const HELD = ["", "mod+", "shift+", "alt+", "mod+shift+", "mod+alt+", "alt+shift+", "mod+alt+shift+"];

function useCapture(waiting: () => string | null, take: (keys: string) => void, cancel: () => void): void {
  effect(() => {
    if (waiting() === null) return undefined;
    const bindings: Record<string, () => void> = { escape: cancel };
    for (const held of HELD) for (const key of PLAIN_KEYS) if (canBind(held + key)) bindings[held + key] = () => take(held + key);
    return keymap.bind(bindings, { when: "always", overFocused: true });
  });
}

function ShortcutRow(props: { command: BoundCommand; waiting: boolean; onChange: () => void }): JSX.Element {
  const { command } = props;
  const keys = () => keysOf(command, studioPrefs().keys);
  const changed = () => studioPrefs().keys[command.id] !== undefined;
  const clashes = () => [...new Set(keys().flatMap((key) => keyConflicts(command.id, key, studioPrefs().keys)))];
  return (
    <View testID={`shortcut-${command.id}`} style={{ minHeight: 28, flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0 }}>
        <Text style={{ ...TYPE.body, color: UI.text, numberOfLines: 1 }}>{command.title}</Text>
        {() => (clashes().length === 0 ? null : <Text style={{ ...TYPE.small, color: UI.warning }}>{`Also: ${clashes().map((other) => other.title).join(", ")}`}</Text>)}
      </View>
      {() => (changed() ? <IconButton icon="reset" size="sm" label={`Reset the shortcut of ${command.title}`} onPress={() => resetKeys(command.id)} /> : null)}
      {() => (keys().length > 0 && !props.waiting ? <IconButton icon="close" size="sm" label={`Remove the shortcut of ${command.title}`} onPress={() => setKeys(command.id, null)} /> : null)}
      <Pressable
        accessibilityLabel={`Change the shortcut of ${command.title}`}
        onPress={props.onChange}
        style={{ minWidth: 92, height: 24, paddingHorizontal: SPACE.sm, flexDirection: "row", alignItems: "center", justifyContent: "flex-end", gap: SPACE.xs, borderRadius: RADIUS.control, borderWidth: 1, borderColor: props.waiting ? UI.accent : UI.line }}
        hoverStyle={{ backgroundColor: UI.hover }}
        focusVisibleStyle={focusRing()}
      >
        {() =>
          props.waiting ? (
            <Text style={{ ...TYPE.small, color: UI.accent }}>Press keys…</Text>
          ) : keys().length === 0 ? (
            <Text style={{ ...TYPE.small, color: UI.textTertiary }}>None</Text>
          ) : (
            keys().map((key) => <Kbd keys={key} />)
          )
        }
      </Pressable>
    </View>
  );
}

export function ShortcutList(): JSX.Element {
  const query = signal("");
  const waiting = signal<string | null>(null);
  useCapture(
    waiting,
    (keys) => {
      const id = untracked(waiting);
      waiting.set(null);
      if (id !== null) setKeys(id, normalKeys(keys));
    },
    () => waiting.set(null),
  );
  const groups = () => shortcutGroups(query());
  return (
    <View style={{ gap: SPACE.lg, flexShrink: 1, minHeight: 0 }}>
      <View style={{ flexDirection: "row", gap: SPACE.md, alignItems: "center" }}>
        <SearchField testID="shortcuts-search" label="Search shortcuts" placeholder="Search by name or key" value={query} onChange={(value) => query.set(value)} />
        <Button label="Reset all" tone="ghost" icon="reset" disabled={() => Object.keys(studioPrefs().keys).length === 0} onPress={() => setPrefs({ keys: {} })} />
      </View>
      <ScrollArea testID="shortcuts-list" style={{ height: 420 }} contentStyle={{ paddingRight: SPACE.lg, gap: SPACE.xl }}>
        <Each of={groups()} key={(group) => group.title}>
          {(group) => (
            <View style={{ gap: SPACE.xxs }}>
              <Text role="header" style={{ ...TYPE.small, fontWeight: 600, color: UI.textTertiary, marginBottom: SPACE.xs }}>{group().title}</Text>
              <Each of={group().commands} key={(command) => command.id}>
                {(command) => <ShortcutRow command={command()} waiting={waiting() === command().id} onChange={() => waiting.set(waiting() === command().id ? null : command().id)} />}
              </Each>
            </View>
          )}
        </Each>
        {() => (groups().length === 0 ? <EmptyState icon="search" title="No shortcut matches" /> : null)}
      </ScrollArea>
      <Text style={{ ...TYPE.small, color: UI.textTertiary }}>Option-click a marker on the timeline to delete it. Shift-click adds to the selection.</Text>
    </View>
  );
}

export function ShortcutsModal(props: { onClose: () => void; open?: () => boolean }): JSX.Element {
  return (
    <Modal testID="shortcuts-modal" open={props.open ?? true} title="Keyboard shortcuts" size="md" closeLabel="Close shortcuts" onClose={props.onClose}>
      <ShortcutList />
    </Modal>
  );
}
