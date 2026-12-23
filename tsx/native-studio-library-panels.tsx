import { List, Text, View, computed, signal, untracked, type JSX, type ViewStyle } from "nsh";
import { Button as Pressable } from "nsh/base";

import { appOf } from "./native-studio-app";
import { importMedia } from "./native-studio-app-commands";
import { originOf } from "./native-studio-eval";
import { fileName } from "./native-studio-files";
import { Button, EmptyState, Icon, IconButton, KIND_ICONS, RADIUS, SPACE, ScrollArea, SearchField, Section, Segmented, TRACKS, TRACK_TONE_OF, TYPE, UI, focusRing, fuzzyScore, hint, toast } from "./native-studio-kit";
import { applyEffect, applyTransition, clearTransitions, effectTargets, addFromLibrary, EFFECTS, LIBRARY, TRANSITIONS, type Effect, type EffectDrag, type LibraryDrag, type LibraryGroup, type LibraryItem, type TransitionDrag } from "./native-studio-library";
import { messageOf } from "./native-studio-media";
import { studioLayout } from "./native-studio-prefs";
import type { StudioKind, StudioLayer, TransitionKind } from "./native-studio-model";
import type { StudioStore } from "./native-studio-store";
import { timeText } from "./native-studio-timeline-math";
import { timelineFormat } from "./native-studio-timeline-model";

const TILE = { width: 104, height: 58 } as const;
const TILE_GAP = SPACE.lg;
const tileWidth = computed(() => {
  const inner = studioLayout().leftSize - SPACE.lg - SPACE.sm - 2;
  const columns = Math.max(1, Math.floor((inner + TILE_GAP) / (TILE.width + TILE_GAP)));
  return Math.floor((inner - TILE_GAP * (columns - 1)) / columns);
});
const PREVIEW = { width: 320, height: 180 } as const;
const PICTURE = { back: "#17181c", line: "#5a5c66", shape: "#74a7ff", text: "#f4f4f6" } as const;

export function Tile(props: { label: string; title: string; drag?: unknown; disabled?: () => boolean; selected?: () => boolean; onPress: () => void; children: JSX.Element }): JSX.Element {
  const off = () => props.disabled?.() ?? false;
  const face = () => (
    <View style={{ width: tileWidth(), height: Math.round((tileWidth() * TILE.height) / TILE.width), borderRadius: RADIUS.control, overflow: "hidden", backgroundColor: PICTURE.back, borderWidth: 1, borderColor: props.selected?.() ? UI.accent : UI.line, alignItems: "center", justifyContent: "center" }}>
      <View style={{ width: TILE.width, height: TILE.height, flexShrink: 0, alignItems: "center", justifyContent: "center", transform: [{ scale: tileWidth() / TILE.width }] }}>{props.children}</View>
    </View>
  );
  return (
    <View
      role="button"
      accessibilityLabel={props.label}
      accessibilityState={{ disabled: off(), selected: props.selected?.() ?? false }}
      dragValue={off() ? undefined : props.drag}
      dragPreview={<View style={{ opacity: 0.9 }}>{face()}</View>}
      onPress={() => {
        if (!off()) props.onPress();
      }}
      tooltip={hint(() => props.label)}
      style={{ width: tileWidth(), gap: SPACE.xs, borderRadius: RADIUS.control, opacity: off() ? 0.4 : 1 }}
      hoverStyle={off() ? null : { opacity: 0.85 }}
      focusVisibleStyle={focusRing(2)}
    >
      {face()}
      <Text style={{ ...TYPE.small, color: UI.textSecondary, textAlign: "center", numberOfLines: 1 }}>{props.title}</Text>
    </View>
  );
}

const shapeStyle = (fill: string | null, stroke: string | null, more: ViewStyle = {}): ViewStyle => ({ backgroundColor: fill ?? "transparent", ...(stroke === null ? {} : { borderWidth: 2, borderColor: stroke }), ...more });

function ItemFace(props: { item: LibraryItem }): JSX.Element {
  const scale = TILE.width / PREVIEW.width;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: TILE.width, height: TILE.height }}>
      {props.item.make(PREVIEW).map(({ kind, shape, patch }) => {
        const wide = props.item.group === "shapes" && patch.width === undefined;
        const box = { left: (patch.x ?? (wide ? 115 : 0)) * scale, top: (patch.y ?? (wide ? 45 : 0)) * scale, width: (patch.width ?? 90) * scale, height: Math.max(2, (patch.height ?? 90) * scale) };
        const fill = typeof patch.box?.fill === "string" ? patch.box.fill : patch.box?.fill === null ? null : "#7c9cff";
        const stroke = patch.box?.stroke ?? null;
        if (kind === "shape" && (shape === "line" || shape === "arrow")) return <View style={{ position: "absolute", ...box, top: TILE.height / 2 - 6, height: 12, justifyContent: "center" }}><View style={{ height: 2, backgroundColor: stroke ?? "#ffffff" }} />{shape === "arrow" ? <View style={{ position: "absolute", right: -6 }}><Icon name="chevronRight" size={14} color={stroke ?? "#ffffff"} /></View> : null}</View>;
        if (kind === "shape" && (shape === "triangle" || shape === "star")) return <Text style={{ position: "absolute", left: 0, right: 0, top: 6, textAlign: "center", color: fill ?? "#7c9cff", fontSize: 32, lineHeight: 44 }}>{shape === "star" ? "★" : "▲"}</Text>;
        if (kind === "shape") return <View style={{ position: "absolute", ...box, ...shapeStyle(fill, stroke, { borderRadius: shape === "ellipse" ? 999 : (patch.box?.radius ?? 4) * scale }) }} />;
        const { text } = patch;
        const size = Math.max(6, (text?.fontSize ?? 14) * scale * (props.item.group === "text" ? 1.8 : 1.4));
        return (
          <View style={{ position: "absolute", ...box, ...(props.item.group === "text" ? { left: 2, right: 2, width: TILE.width - 4, top: 0, height: TILE.height } : {}), justifyContent: "center", ...(kind === "badge" ? { backgroundColor: fill ?? "transparent", borderRadius: 999 } : {}) }}>
            <Text style={{ color: text?.color ?? "#ffffff", fontSize: size, lineHeight: size * 1.25, fontWeight: (text?.fontWeight ?? 600) as 600, fontStyle: text?.fontStyle ?? "normal", textAlign: text?.align ?? "center", numberOfLines: props.item.group === "text" ? 2 : 1 }}>{text?.text ?? ""}</Text>
          </View>
        );
      })}
    </View>
  );
}

const Tiles = (props: { children: JSX.Element }): JSX.Element => <View style={{ flexDirection: "row", flexWrap: "wrap", gap: TILE_GAP, paddingTop: SPACE.xs }}>{props.children}</View>;

export function LibraryPanel(props: { store: StudioStore; group: LibraryGroup }): JSX.Element {
  const query = signal("");
  const items = LIBRARY.filter((item) => item.group === props.group);
  const shown = () => items.filter((item) => query().trim() === "" || fuzzyScore(query(), `${item.title} ${item.section}`) !== null);
  const sections = () => [...new Set(shown().map((item) => item.section))];
  return (
    <View testID="add-strip" style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      <View style={{ flexDirection: "row", padding: SPACE.md, paddingBottom: SPACE.xs }}>
        <SearchField label={`Search ${props.group}`} placeholder="Search" value={query} onChange={(value) => query.set(value)} />
      </View>
      <ScrollArea>
        {() => (sections().length === 0 ? <EmptyState icon="search" title="Nothing matches" /> : null)}
        <Each of={sections()} key={(title) => title}>
          {(title) => (
            <Section id={`library-${props.group}-${title()}`} title={title()}>
              <Tiles>
                {shown()
                  .filter((item) => item.section === title())
                  .map((item) => (
                    <Tile label={item.label} title={item.title} drag={{ kind: "library", id: item.id } satisfies LibraryDrag} disabled={() => props.store.comp() === null} onPress={() => addFromLibrary(props.store, item)}>
                      <ItemFace item={item} />
                    </Tile>
                  ))}
              </Tiles>
            </Section>
          )}
        </Each>
      </ScrollArea>
    </View>
  );
}

const TRANSITION_FACE: Record<TransitionKind, ViewStyle> = {
  fade: { left: 32, top: 14, opacity: 0.45 },
  slideUp: { left: 32, top: 28 },
  slideDown: { left: 32, top: 2 },
  slideLeft: { left: 50, top: 14 },
  slideRight: { left: 14, top: 14 },
  scalePop: { left: 38, top: 18, width: 26, height: 20 },
  blur: { left: 32, top: 14, filter: "blur(4px)" },
  wipe: { left: 32, top: 14, width: 20 },
  circleIris: { left: 38, top: 15, width: 28, height: 28, borderRadius: 14 },
};

function TransitionFace(props: { kind: TransitionKind }): JSX.Element {
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: TILE.width, height: TILE.height }}>
      <View style={{ position: "absolute", left: 32, top: 14, width: 40, height: 30, borderRadius: 3, borderWidth: 1, borderColor: PICTURE.line }} />
      <View style={{ position: "absolute", width: 40, height: 30, borderRadius: 3, backgroundColor: PICTURE.shape, ...TRANSITION_FACE[props.kind] }} />
    </View>
  );
}

function filterText(effect: Effect): string {
  const { filters } = effect.patch;
  if (filters === null || filters === undefined) return "none";
  return `brightness(${filters.brightness ?? 1}) contrast(${filters.contrast ?? 1}) saturate(${filters.saturate ?? 1}) hue-rotate(${filters.hue ?? 0}deg) grayscale(${filters.grayscale ?? 0}) sepia(${filters.sepia ?? 0}) invert(${filters.invert ?? 0})`;
}

const SWATCHES = ["#f97316", "#22c55e", "#3b82f6", "#ec4899", "#fde68a"];

function EffectFace(props: { effect: Effect }): JSX.Element {
  const { patch, section } = props.effect;
  if (section === "Filters") {
    return (
      <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, flexDirection: "row", filter: filterText(props.effect) }}>
        {SWATCHES.map((color) => (
          <View style={{ flexGrow: 1, backgroundColor: color }} />
        ))}
      </View>
    );
  }
  const shadow = patch.shadows?.[0];
  return (
    <Text
      style={{
        fontSize: 24,
        lineHeight: 32,
        fontWeight: 800,
        color: PICTURE.text,
        opacity: patch.opacity ?? 1,
        ...(patch.blur ? { filter: "blur(2px)" } : {}),
        ...(shadow ? { textShadow: `${shadow.x / 2}px ${shadow.y / 2}px ${shadow.blur / 3}px ${shadow.color}` } : {}),
      }}
    >
      {section === "Motion" ? "Abc" : "Aa"}
    </Text>
  );
}

export function EffectsPanel(props: { store: StudioStore }): JSX.Element {
  const edge = signal<"in" | "out" | "both">("in");
  const targets = computed(() => effectTargets(props.store));
  const none = () => targets().length === 0;
  const groups: Effect["section"][] = ["Filters", "Looks", "Motion"];
  return (
    <ScrollArea testID="effects-panel">
      {() =>
        none() ? (
          <Text style={{ ...TYPE.small, color: UI.textTertiary, padding: SPACE.lg, paddingBottom: SPACE.xs }}>Select a layer to apply these with a click, or drag one onto a layer.</Text>
        ) : null
      }
      <Section id="library-transitions" title="Transitions">
        <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingBottom: SPACE.xs }}>
          <Segmented label="Edge" size="sm" options={[{ value: "in", label: "Start" }, { value: "out", label: "End" }, { value: "both", label: "Both" }]} value={edge} onChange={(value) => edge.set(value)} />
          <Button size="sm" tone="ghost" label="Remove" accessibilityLabel="Remove the transitions" disabled={() => !targets().some((layer) => layer.transitionIn !== null || layer.transitionOut !== null)} onPress={() => clearTransitions(props.store, untracked(targets))} />
        </View>
        <Tiles>
          {TRANSITIONS.map(({ kind, title }) => (
            <Tile
              label={`${title} transition`}
              title={title}
              drag={{ kind: "transition", transition: kind, duration: 12, easing: "easeOut" } satisfies TransitionDrag}
              selected={() => targets().length > 0 && targets().every((layer) => (edge() !== "out" ? layer.transitionIn?.kind === kind : true) && (edge() !== "in" ? layer.transitionOut?.kind === kind : true))}
              onPress={() => (none() ? pickFirst() : applyTransition(props.store, kind, untracked(edge), untracked(targets)))}
            >
              <TransitionFace kind={kind} />
            </Tile>
          ))}
        </Tiles>
      </Section>
      {groups.map((section) => (
        <Section id={`library-${section}`} title={section === "Motion" ? "Text motion" : section}>
          <Tiles>
            {EFFECTS.filter((effect) => effect.section === section).map((effect) => (
              <Tile
                label={`Apply ${effect.title}`}
                title={effect.title}
                drag={{ kind: "effect", patch: effect.patch } satisfies EffectDrag}
                disabled={() => !none() && effectTargets(props.store, effect).length === 0}
                onPress={() => (none() ? pickFirst() : applyEffect(props.store, effect, untracked(() => effectTargets(props.store, effect))))}
              >
                <EffectFace effect={effect} />
              </Tile>
            ))}
          </Tiles>
        </Section>
      ))}
    </ScrollArea>
  );
}

function pickFirst(): void {
  toast({ title: "Select a layer first", message: "Or drag the tile onto a layer.", tone: "info" });
}

function LayerLine(props: { store: StudioStore; layer: () => StudioLayer }): JSX.Element {
  const { store } = props;
  const layer = props.layer;
  const depth = () => {
    let level = 0;
    for (let parent = layer().parent; parent !== null && level < 8; level += 1) parent = store.layers().find((other) => other.id === parent)?.parent ?? null;
    return level;
  };
  const chosen = () => store.selection().includes(layer().id);
  const flip = (type: "TOGGLE_VISIBLE" | "TOGGLE_LOCK"): void => {
    store.endGesture();
    store.dispatch({ type, id: layer().id });
  };
  return (
    <View style={{ height: 28, flexDirection: "row", alignItems: "center", paddingLeft: SPACE.md + depth() * 12, paddingRight: SPACE.xs, backgroundColor: chosen() ? UI.accentSoft : "transparent" }}>
      <View
        role="button"
        testID={`layer-line-${layer().id}`}
        accessibilityLabel={`Select layer ${layer().name}`}
        accessibilityState={{ selected: chosen() }}
        onPress={(e) => store.dispatch(e.modifiers.shift || e.modifiers.platform ? { type: "TOGGLE_SELECT_LAYER", id: layer().id } : { type: "SELECT_LAYER", id: layer().id })}
        style={{ flexGrow: 1, flexShrink: 1, height: 26, flexDirection: "row", alignItems: "center", gap: SPACE.md, opacity: layer().visible ? 1 : 0.5 }}
        focusVisibleStyle={focusRing(-2)}
      >
        <Icon name={() => KIND_ICONS[layer().kind]} size={14} color={() => TRACKS[TRACK_TONE_OF[layer().kind === "caption" ? "captions" : (layer().kind as Exclude<StudioKind, "caption">)]].line} />
        <Text style={{ ...TYPE.body, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{layer().name}</Text>
      </View>
      <IconButton size="sm" icon={() => (layer().visible ? "eye" : "eyeOff")} label={() => `${layer().visible ? "Hide" : "Show"} ${layer().name}`} onPress={() => flip("TOGGLE_VISIBLE")} />
      <IconButton size="sm" icon={() => (layer().locked ? "lock" : "unlock")} label={() => `${layer().locked ? "Unlock" : "Lock"} ${layer().name}`} onPress={() => flip("TOGGLE_LOCK")} />
    </View>
  );
}

export function LayersPanel(props: { store: StudioStore }): JSX.Element {
  const query = signal("");
  const shown = computed(() => {
    const words = query().trim().toLowerCase();
    return props.store.layers().filter((layer) => words === "" || layer.name.toLowerCase().includes(words)).reverse();
  });
  return (
    <View testID="layers-panel" style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      <View style={{ flexDirection: "row", padding: SPACE.md }}>
        <SearchField label="Search layers" placeholder="Search" value={query} onChange={(value) => query.set(value)} />
      </View>
      {() => (shown().length === 0 ? <EmptyState icon="layers" title={query() === "" ? "No layers yet" : "No layer matches"} message={query() === "" ? "Add text, a shape or media to start." : undefined} /> : <LayerLines store={props.store} shown={shown} />)}
    </View>
  );
}

function LayerLines(props: { store: StudioStore; shown: () => readonly StudioLayer[] }): JSX.Element {
  return (
    <List testID="layers-list" each={props.shown()} keyExtractor={(layer) => layer.id} estimatedItemSize={28} style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}>
      {(layer) => <LayerLine store={props.store} layer={layer} />}
    </List>
  );
}

export function CaptionsPanel(props: { store: StudioStore }): JSX.Element {
  const app = appOf(props.store);
  const { media, store } = app;
  const files = () => media.files().filter((file) => file.kind === "captions");
  const layers = () => store.layers().filter((layer) => layer.kind === "caption");
  const add = (path: string): void => {
    media.add({ path, kind: "captions" }).catch((error: unknown) => toast({ title: `${fileName(path)} could not be read`, message: messageOf(error), tone: "danger" }));
  };
  const addEmpty = (): void => {
    const fps = store.comp()?.fps ?? 30;
    store.endGesture();
    store.dispatch({ type: "ADD_LAYER", kind: "caption", duration: fps * 3, cues: [{ from: 0, to: fps * 3, text: "New caption" }] });
  };
  const noLayers = computed(() => layers().length === 0);
  return (
    <ScrollArea testID="captions-panel">
      <Section id="captions-files" title="Caption files" actions={<IconButton size="sm" icon="import" label="Import captions" disabled={app.host === null} onPress={() => void importMedia(store)} />}>
        {() =>
          files().length === 0 ? (
            <Text style={{ ...TYPE.small, color: UI.textTertiary }}>Import an SRT or VTT file, or word timings as JSON from Whisper or ElevenLabs.</Text>
          ) : (
            files().map((file) => (
              <View style={{ height: 28, flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
                <Icon name="captions" size={14} />
                <Text style={{ ...TYPE.body, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{file.path}</Text>
                <Button size="sm" label="Add" accessibilityLabel={`Add captions from ${file.path}`} onPress={() => add(file.path)} />
              </View>
            ))
          )
        }
      </Section>
      <Section id="captions-layers" title="Caption layers" actions={<IconButton size="sm" icon="plus" label="Add an empty caption layer" onPress={addEmpty} />}>
        {() =>
          noLayers() ? (
            <Text style={{ ...TYPE.small, color: UI.textTertiary }}>No captions in this composition.</Text>
          ) : (
            <Each of={layers()} key={(layer) => layer.id}>
              {(layer) => <CueList store={store} layer={layer()} />}
            </Each>
          )
        }
      </Section>
    </ScrollArea>
  );
}

function CueList(props: { store: StudioStore; layer: StudioLayer }): JSX.Element {
  const { store } = props;
  const cues = () => props.layer.caption?.cues ?? [];
  const start = () => originOf(store.layers(), props.layer) + props.layer.from;
  const go = (frame: number): void => {
    store.dispatch({ type: "SELECT_LAYER", id: props.layer.id });
    store.dispatch({ type: "SEEK", frame });
  };
  return (
    <View style={{ gap: 2 }}>
      <Text style={{ ...TYPE.strong, color: UI.text, numberOfLines: 1 }}>{`${props.layer.name} · ${cues().length} ${cues().length === 1 ? "caption" : "captions"}`}</Text>
      <List each={cues()} keyExtractor={(cue) => String(cue.from)} estimatedItemSize={26} style={{ height: Math.min(cues().length * 26, 260) }}>
        {(cue) => (
          <Pressable
            accessibilityLabel={`Go to ${cue().text}`}
            onPress={() => go(start() + cue().from)}
            style={{ height: 26, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.xs, borderRadius: RADIUS.sm }}
            hoverStyle={{ backgroundColor: UI.hover }}
            focusVisibleStyle={focusRing(-2)}
          >
            <Text style={{ ...TYPE.small, color: UI.textTertiary, width: 52, fontVariant: ["tabular-nums"] }}>{timeText(start() + cue().from, store.comp()?.fps ?? 30, timelineFormat())}</Text>
            <Text style={{ ...TYPE.small, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{cue().text}</Text>
          </Pressable>
        )}
      </List>
    </View>
  );
}
