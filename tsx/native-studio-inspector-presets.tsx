import { List, Text, View, computed, signal, untracked, type Signal } from "nsh";
import { Button as Pressable } from "nsh/base";

import { writeAtomic } from "./native-studio-files";
import { applyStyle, styleOf } from "./native-studio-inspector-animation";
import { STYLE_COMMANDS } from "./native-studio-inspector-commands";
import { reasonOf } from "./native-studio-inspector-files";
import { CommandButton, FieldSection } from "./native-studio-inspector-rows";
import type { InspectorSession, LayerStyle } from "./native-studio-inspector-session";
import { Button, focusRing, IconButton, RADIUS, SPACE, TextField, toast, TYPE, UI } from "./native-studio-kit";
import type { StudioShadow } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export const STYLES_FILE = "supermotion.styles.json";
const FORMAT = 1;
const MAX_NAME = 60;
const PRESET_ROW = 28;
const PRESETS_SHOWN = 6;

export type StylePreset = { name: string; style: LayerStyle };
export type StyleFiles = { read: () => Promise<string | null>; write: (text: string) => Promise<void> };
export type StyleLibrary = {
  presets: Signal<readonly StylePreset[]>;
  problem: Signal<string | null>;
  save: (presets: readonly StylePreset[]) => Promise<void>;
};

const libraries = new WeakMap<StudioStore, StyleLibrary>();

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function parseStyles(text: string): readonly StylePreset[] {
  const file: unknown = JSON.parse(text);
  if (!isRecord(file) || file.format !== FORMAT || !Array.isArray(file.styles)) throw new Error(`${STYLES_FILE} must be { "format": ${FORMAT}, "styles": [...] }`);
  return file.styles.map((item: unknown, index) => {
    if (!isRecord(item) || typeof item.name !== "string" || item.name.trim() === "" || !isRecord(item.style)) throw new Error(`styles[${index}] needs a name and a style`);
    return { name: item.name, style: withShadowList(item.style) };
  });
}

function withShadowList({ shadow, ...style }: Record<string, unknown>): LayerStyle {
  if (shadow === undefined) return style as LayerStyle;
  return { ...style, shadows: shadow === null ? [] : [{ inset: false, ...(shadow as Omit<StudioShadow, "inset">) }] } as LayerStyle;
}

export function stylesText(presets: readonly StylePreset[]): string {
  return `${JSON.stringify({ format: FORMAT, styles: presets }, null, 2)}\n`;
}

function besideSidecar(store: StudioStore): StyleFiles | null {
  const sidecar = store.sidecarPath();
  if (sidecar === null) return null;
  const path = sidecar.slice(0, Math.max(sidecar.lastIndexOf("/"), sidecar.lastIndexOf("\\")) + 1) + STYLES_FILE;
  return {
    read: async () => {
      const fs = await import("fs/promises");
      try {
        return await fs.readFile(path, "utf8");
      } catch (error) {
        if ((error as { code?: unknown }).code === "ENOENT") return null;
        throw error;
      }
    },
    write: (text) => writeAtomic(path, text),
  };
}

export function openStyles(store: StudioStore, files: StyleFiles | null = besideSidecar(store)): StyleLibrary {
  const presets = signal<readonly StylePreset[]>([]);
  const loaded = signal(false);
  const problem = signal<string | null>(files === null ? "Style presets need a project file: open the window with supermotion preview." : null);
  let writes: Promise<void> = Promise.resolve();
  const library: StyleLibrary = {
    presets,
    problem,
    save: async (next) => {
      if (files === null || problem() !== null) return;
      if (!untracked(loaded)) throw new Error(`${STYLES_FILE} is still loading`);
      const before = presets();
      presets.set(next);
      const written = writes.then(() => files.write(stylesText(next)));
      writes = written.catch(() => {});
      try {
        await written;
      } catch (error) {
        presets.set(before);
        throw error;
      }
    },
  };
  void files?.read().then(
    (text) => presets.set(text === null ? [] : parseStyles(text)),
    (error: unknown) => problem.set(reasonOf(error)),
  ).catch((error: unknown) => problem.set(`${reasonOf(error)}. The file was left unchanged.`)).then(() => loaded.set(true));
  libraries.set(store, library);
  return library;
}

export function styleLibrary(store: StudioStore): StyleLibrary {
  return libraries.get(store) ?? openStyles(store);
}

function PresetRow(props: { session: InspectorSession; preset: () => StylePreset; onRename: () => void; onDelete: () => void }) {
  const { session, preset } = props;
  return (
    <View style={{ height: PRESET_ROW, flexDirection: "row", alignItems: "center", gap: SPACE.xxs, paddingRight: SPACE.xs }}>
      <Pressable
        accessibilityLabel={`Apply the style ${preset().name}`}
        disabled={session.locked()}
        onPress={() => applyStyle(session, preset().style, `Apply ${preset().name}`)}
        style={{ flexGrow: 1, flexShrink: 1, minWidth: 0, height: PRESET_ROW, justifyContent: "center", paddingHorizontal: SPACE.md, borderRadius: RADIUS.control }}
        hoverStyle={{ backgroundColor: UI.hover }}
        focusVisibleStyle={focusRing(-2)}
      >
        <Text style={{ ...TYPE.small, color: session.locked() ? UI.textTertiary : UI.text, numberOfLines: 1 }}>{preset().name}</Text>
      </Pressable>
      <IconButton label={() => `Rename the style ${preset().name}`} icon="text" size="sm" onPress={props.onRename} />
      <IconButton label={() => `Delete the style ${preset().name}`} icon="trash" size="sm" onPress={props.onDelete} />
    </View>
  );
}

type Naming = { renames: string | null };

function Presets(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const library = styleLibrary(store);
  const naming = signal<Naming | null>(null);
  const name = signal("");
  const taken = computed(() => library.presets().some((preset) => preset.name === name().trim() && preset.name !== naming()?.renames));
  const valid = () => name().trim() !== "" && !taken();
  const keep = (next: readonly StylePreset[]): void => {
    library.save(next).catch((error: unknown) => toast({ title: "The style presets were not saved", message: reasonOf(error), tone: "danger" }));
  };
  const start = (renames: string | null): void => {
    name.set(renames ?? "");
    naming.set({ renames });
  };
  const submit = (): void => {
    const mode = naming();
    if (mode === null || !valid()) return;
    const title = name().trim();
    const layer = untracked(store.selected)[0];
    if (mode.renames !== null) keep(library.presets().map((preset) => (preset.name === mode.renames ? { ...preset, name: title } : preset)));
    else if (layer !== undefined) keep([...library.presets(), { name: title, style: styleOf(layer) }]);
    naming.set(null);
  };
  const remove = (gone: StylePreset): void => {
    const before = library.presets();
    keep(before.filter((preset) => preset !== gone));
    toast({ title: `Deleted the style ${gone.name}`, action: { label: "Undo", run: () => keep(before) } });
  };
  const renaming = () => (naming()?.renames ?? null) !== null;
  return (
    <View style={{ gap: SPACE.sm, paddingRight: SPACE.sm }}>
      <View style={{ flexDirection: "row", gap: SPACE.xs }}>
        {STYLE_COMMANDS.map((command) => (
          <CommandButton store={store} command={command} size="sm" titled />
        ))}
      </View>
      <If when={library.problem()} else={
        <View style={{ gap: SPACE.sm }}>
          <If when={library.presets().length > 0}>
            {() => (
              <View testID="inspector-style-presets" style={{ height: Math.min(PRESETS_SHOWN, library.presets().length) * PRESET_ROW + 2, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line, overflow: "hidden" }}>
                <List each={library.presets()} keyExtractor={(preset) => preset.name} estimatedItemSize={PRESET_ROW} style={{ flex: 1 }}>
                  {(preset) => <PresetRow session={session} preset={preset} onRename={() => start(preset().name)} onDelete={() => remove(preset())} />}
                </List>
              </View>
            )}
          </If>
          <If when={naming() !== null} else={
            <View style={{ flexDirection: "row" }}>
              <Button label="Save as preset" icon="plus" size="sm" disabled={() => store.selected().length !== 1} onPress={() => start(null)} />
            </View>
          }>
            {() => (
              <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>
                <TextField label="Preset name" testID="inspector-style-name" size="sm" autoFocus placeholder="Preset name" value={name} invalid={taken} onChange={(next) => name.set([...next].slice(0, MAX_NAME).join(""))} onSubmit={submit} />
                <Button label={renaming() ? "Rename" : "Save"} accessibilityLabel={renaming() ? "Rename preset" : "Save preset"} size="sm" disabled={() => !valid()} onPress={submit} />
                <IconButton label="Cancel naming" icon="close" size="sm" onPress={() => naming.set(null)} />
              </View>
            )}
          </If>
        </View>
      }>
        {(problem) => <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{problem()}</Text>}
      </If>
    </View>
  );
}

export function PresetsSection(props: { session: InspectorSession }) {
  const { session } = props;
  return <FieldSection session={session} id="presets" title="Style presets" rows={[]} words="copy paste style look save" defaultOpen={false} before={() => <Presets session={session} />} />;
}
