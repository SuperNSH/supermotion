import { Text, View, effect, keymap, reduceMotion, signal, type JSX } from "nsh";
import { Command as CommandList, ContextMenu, Dialog, Menu, MenuBar, MenuItem, MenuSeparator, Submenu } from "nsh/base";
import { Menu as NativeMenu, type MenuItem as NativeMenuItem } from "nsh/desktop";

import { Kbd } from "./native-studio-buttons";
import { Icon, type IconName } from "./native-studio-icons";
import { typing } from "./native-studio-keys";
import { DISABLED_OPACITY, MOTION, RADIUS, SPACE, TYPE, UI, live, popupSurface, type Live } from "./native-studio-theme";

export type StudioCommand = {
  id: string;
  title: Live<string>;
  run: () => void;
  icon?: IconName;
  shortcut?: string;
  otherShortcuts?: readonly string[];
  repeat?: boolean;
  section?: string;
  keywords?: readonly string[];
  enabled?: () => boolean;
  checked?: () => boolean;
  danger?: boolean;
  needs?: string;
};

export type Commands = Live<readonly StudioCommand[]>;
export type MenuEntry = string | "-" | { title: string; icon?: IconName; items: readonly MenuEntry[] };
export type MenuTitle = { title: string; items: readonly MenuEntry[] };

const ITEM_HEIGHT = 26;

export function enabledOf(command: StudioCommand): boolean {
  return command.enabled?.() ?? true;
}

export function lackOf(command: StudioCommand): string | null {
  return enabledOf(command) ? null : (command.needs ?? null);
}

export function commandOf(commands: Commands, id: string): StudioCommand {
  const command = live(commands).find((candidate) => candidate.id === id);
  if (command === undefined) throw new Error(`no studio command "${id}"`);
  return command;
}

export function runCommand(commands: Commands, id: string): boolean {
  const command = commandOf(commands, id);
  if (!enabledOf(command)) return false;
  command.run();
  return true;
}

export function bindCommands(commands: Commands): void {
  const bound = new Set<string>();
  for (const command of live(commands)) {
    for (const keys of [command.shortcut, ...(command.otherShortcuts ?? [])]) {
      if (keys === undefined) continue;
      if (bound.has(keys)) throw new Error(`two studio commands use ${keys}`);
      bound.add(keys);
      keymap.bind(keys, () => void runCommand(commands, command.id), { repeat: command.repeat ?? false });
    }
  }
}

function MenuRow(props: { title: string; mark: IconName | null; markColor?: string; keys?: string; danger?: boolean; arrow?: boolean }) {
  const ink = () => (props.danger ? UI.danger : UI.text);
  return (
    <View style={{ height: ITEM_HEIGHT, flexGrow: 1, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.md }}>
      <View style={{ width: 14, height: 14 }}>{props.mark === null ? null : <Icon name={() => props.mark ?? "check"} size={14} color={() => props.markColor ?? (props.danger ? UI.danger : UI.textSecondary)} />}</View>
      <Text style={{ ...TYPE.body, flexGrow: 1, flexShrink: 1, color: ink(), numberOfLines: 1 }}>{props.title}</Text>
      {props.keys === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textSecondary, marginLeft: SPACE.xl }}>{keymap.label(props.keys)}</Text>}
      {props.arrow ? <Icon name="chevronRight" size={12} color={() => UI.textTertiary} /> : null}
    </View>
  );
}

const itemStyle = { borderRadius: RADIUS.control - 1, flexDirection: "row", alignItems: "center" } as const;

function menuEntries(commands: Commands, entries: readonly MenuEntry[]): JSX.Element {
  return entries.map((entry) => {
    if (entry === "-") return <MenuSeparator style={{ height: 1, marginVertical: SPACE.xs, marginHorizontal: SPACE.md, backgroundColor: UI.line }} />;
    if (typeof entry !== "string") {
      return (
        <Submenu
          trigger={
            <MenuItem accessibilityLabel={entry.title} style={itemStyle} class={`aria-expanded:bg-[${UI.highlight}]`} focusStyle={{ backgroundColor: UI.highlight }}>
              <MenuRow title={entry.title} mark={entry.icon ?? null} arrow />
            </MenuItem>
          }
        >
          {menuEntries(commands, entry.items)}
        </Submenu>
      );
    }
    const command = commandOf(commands, entry);
    const off = () => !enabledOf(command);
    return (
      <MenuItem
        testID={`menu-${command.id}`}
        accessibilityLabel={live(command.title)}
        accessibilityHint={lackOf(command) ?? undefined}
        disabled={off()}
        destructive={command.danger ?? false}
        checked={command.checked?.()}
        onSelect={() => void runCommand(commands, command.id)}
        style={{ ...itemStyle, opacity: off() ? DISABLED_OPACITY : 1 }}
        focusStyle={{ backgroundColor: UI.highlight }}
      >
        <MenuRow
          title={live(command.title)}
          mark={command.checked === undefined ? (command.icon ?? null) : command.checked() ? "check" : null}
          markColor={command.checked === undefined ? undefined : UI.accent}
          keys={command.shortcut}
          danger={command.danger}
        />
      </MenuItem>
    );
  });
}

const popupMotion = { transitionProperty: "opacity", transitionDuration: MOTION.fast } as const;

type CommandMenuProps = { commands: Commands; items: readonly MenuEntry[]; trigger: JSX.Element; testID?: string };

export function CommandMenu(props: CommandMenuProps & { align?: "start" | "center" | "end"; placement?: "top" | "bottom" | "left" | "right" }) {
  return (
    <Menu
      testID={props.testID}
      trigger={props.trigger}
      placement={props.placement ?? "bottom"}
      align={props.align ?? "start"}
      offset={4}
      margin={8}
      popupStyle={{ ...popupSurface(), ...popupMotion, minWidth: 180, padding: SPACE.xs }}
      popupEndingStyle={{ opacity: 0 }}
    >
      {menuEntries(props.commands, props.items)}
    </Menu>
  );
}

export function CommandContextMenu(props: CommandMenuProps & { disabled?: Live<boolean> }) {
  return (
    <ContextMenu testID={props.testID} trigger={props.trigger} disabled={live(props.disabled ?? false)} margin={8} popupStyle={{ ...popupSurface(), ...popupMotion, minWidth: 180, padding: SPACE.xs }} popupEndingStyle={{ opacity: 0 }}>
      {menuEntries(props.commands, props.items)}
    </ContextMenu>
  );
}

const MODIFIED = /^(mod|ctrl|cmd|alt)\+/;

// why: AppKit offers a menu key to the menu before the focused text field, and only an item with the standard role edits the text.
const TEXT_ROLES: Record<string, NonNullable<Extract<NativeMenuItem, { label?: string }>["role"]>> = { "mod+a": "selectAll", "mod+c": "copy", "mod+x": "cut", "mod+v": "paste" };

function nativeEntries(commands: Commands, entries: readonly MenuEntry[]): NativeMenuItem[] {
  return entries.map((entry): NativeMenuItem => {
    if (entry === "-") return { type: "separator" };
    if (typeof entry !== "string") return { label: entry.title, submenu: nativeEntries(commands, entry.items) };
    const command = commandOf(commands, entry);
    const role = typing() ? TEXT_ROLES[command.shortcut ?? ""] : undefined;
    if (role !== undefined) return { label: live(command.title), role };
    return {
      label: live(command.title),
      // why: a menu key without a modifier would take the letter from a focused text field on macOS.
      shortcut: command.shortcut !== undefined && MODIFIED.test(command.shortcut) ? command.shortcut : undefined,
      when: "auto",
      disabled: !enabledOf(command),
      checked: command.checked?.(),
      destructive: command.danger,
      onSelect: () => void runCommand(commands, command.id),
    };
  });
}

export function applicationMenu(commands: Commands, menus: readonly MenuTitle[]): NativeMenuItem[] {
  return menus.map((menu) => ({ label: menu.title, submenu: nativeEntries(commands, menu.items) }));
}

export function CommandMenuBar(props: { commands: Commands; menus: readonly MenuTitle[] }) {
  effect(() => NativeMenu.setApplicationMenu(applicationMenu(props.commands, props.menus)));
  return (
    <MenuBar
      style={{ flexDirection: "row", alignItems: "center", gap: 2 }}
      titleClass={`h-[24px] px-2 rounded-[4px] items-center justify-center text-[12px] text-[${UI.textSecondary}] hover:bg-[${UI.hover}] aria-expanded:bg-[${UI.hover}]`}
      popupClass={`min-w-[200px] p-1 rounded-[8px] border bg-[${UI.overlay}] border-[${UI.lineStrong}]`}
      itemClass={`h-[26px] px-2 gap-2 flex-row items-center rounded-[4px] text-[12px] text-[${UI.text}] focus:bg-[${UI.highlight}] disabled:opacity-40`}
      shortcutClass={`ml-auto pl-6 text-[11px] text-[${UI.textSecondary}]`}
      checkClass={`w-4 text-[${UI.accent}]`}
      separatorClass={`h-px my-1 mx-2 bg-[${UI.line}]`}
    />
  );
}

const WORD_START = /[\s\-_/:.]/;

export function fuzzyScore(query: string, text: string): number | null {
  const wanted = query.toLowerCase().replace(/\s+/g, "");
  const letters = text.toLowerCase();
  if (wanted === "") return 0;
  const direct = letters.indexOf(query.trim().toLowerCase());
  if (direct >= 0) return 1000 - direct * 2 - letters.length + (direct === 0 || WORD_START.test(letters[direct - 1]) ? 200 : 0);
  let score = 0;
  let from = 0;
  let last = -2;
  for (const letter of wanted) {
    const at = letters.indexOf(letter, from);
    if (at < 0) return null;
    score += at === last + 1 ? 12 : 1;
    if (at === 0 || WORD_START.test(letters[at - 1])) score += 16;
    score -= Math.min(6, at - from);
    last = at;
    from = at + 1;
  }
  return score - letters.length * 0.1;
}

export function searchCommands(commands: readonly StudioCommand[], query: string): StudioCommand[] {
  if (query.trim() === "") return [...commands];
  return commands
    .flatMap((command, index) => {
      const own = fuzzyScore(query, live(command.title));
      const others = (command.keywords ?? []).map((word) => fuzzyScore(query, word)).filter((score) => score !== null);
      const best = Math.max(own ?? -Infinity, ...others.map((score) => score - 100));
      return best === -Infinity ? [] : [{ command, best, index }];
    })
    .sort((a, b) => b.best - a.best || a.index - b.index)
    .map(({ command }) => command);
}

const PALETTE_WIDTH = 520;

export function CommandPalette(props: { commands: Commands; open: Live<boolean>; onClose: () => void; placeholder?: string }) {
  const query = signal("");
  const found = () => searchCommands(live(props.commands), query());
  const close = (): void => {
    query.set("");
    props.onClose();
  };
  return (
    <Dialog
      testID="command-palette"
      open={live(props.open)}
      animation={reduceMotion() ? "none" : "fade"}
      accessibilityLabel="Commands"
      onOpenChange={(e) => {
        if (!e.open) close();
      }}
      backdropStyle={{ backgroundColor: UI.scrim }}
      style={{ ...popupSurface(), marginTop: 96, marginHorizontal: "auto", marginBottom: "auto", width: PALETTE_WIDTH, maxWidth: "92%", overflow: "hidden" }}
    >
      <CommandList
        accessibilityLabel="Commands"
        searchAccessibilityLabel="Search commands"
        placeholder={props.placeholder ?? "Search commands"}
        autoFocus
        filterable={false}
        separator={false}
        query={query()}
        items={found().map((command) => ({ id: command.id, label: live(command.title), group: query() === "" ? command.section : undefined, shortcut: command.shortcut, disabled: !enabledOf(command), checked: command.checked?.() ?? false }))}
        onQueryChange={(e) => query.set(e.query)}
        onCancel={close}
        onSelect={(e) => {
          close();
          runCommand(props.commands, e.id);
        }}
        searchPrefix={<Icon name="search" size={16} color={() => UI.textTertiary} />}
        searchBarStyle={{ height: 44, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.xl, borderBottomWidth: 1, borderBottomColor: UI.line }}
        searchStyle={{ ...TYPE.title, fontWeight: 400, flexGrow: 1, height: 42, color: UI.text, placeholderColor: UI.textTertiary, borderWidth: 0, backgroundColor: "transparent" }}
        listStyle={{ maxHeight: 340, padding: SPACE.sm }}
        itemStyle={{ height: 32, borderRadius: RADIUS.control }}
        itemClass={`focus:bg-[${UI.highlight}]`}
        renderItem={(entry) => {
          const command = commandOf(props.commands, entry.id);
          const { icon } = command;
          const lack = lackOf(command);
          return (
            <View style={{ height: 32, flexDirection: "row", alignItems: "center", gap: SPACE.lg, paddingHorizontal: SPACE.lg }}>
              <View style={{ width: 16, height: 16 }}>{icon === undefined ? null : <Icon name={icon} color={() => (entry.disabled ? UI.textTertiary : UI.textSecondary)} />}</View>
              <Text style={{ ...TYPE.body, flexGrow: 1, flexShrink: 0, color: entry.disabled ? UI.textTertiary : UI.text, numberOfLines: 1 }}>{entry.label}</Text>
              {lack === null ? null : <Text testID={`needs-${entry.id}`} style={{ ...TYPE.small, flexShrink: 1, color: UI.textTertiary, numberOfLines: 1 }}>{lack}</Text>}
              {entry.checked ? <Icon name="check" size={14} color={() => UI.accent} /> : null}
              {entry.shortcut == null ? null : <Kbd keys={entry.shortcut} />}
            </View>
          );
        }}
        renderGroup={(group) => <Text style={{ ...TYPE.micro, color: UI.textTertiary, paddingHorizontal: SPACE.lg, paddingTop: SPACE.md, paddingBottom: SPACE.xs }}>{group.heading}</Text>}
        empty={<Text style={{ ...TYPE.body, color: UI.textTertiary, padding: SPACE.xl, textAlign: "center" }}>No command matches</Text>}
      />
    </Dialog>
  );
}
