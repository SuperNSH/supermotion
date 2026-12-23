import { computed, effect, keymap, OffscreenCanvas, signal, View, type TextStyle, type ViewStyle } from "nsh";
import { Input } from "nsh/base";

import type { StudioStore } from "./native-studio-store";
import { quadOf, stageLayer } from "./native-studio-stage-geometry";
import { endTextEdit, writeTextEdit } from "./native-studio-stage-session";
import { VERTICAL } from "./native-studio-stage-style";
import { placementOf, stageSettings, type TextEdit } from "./native-studio-stage-view";
import { layerAtFrame, layerById, type StudioLayer, type StudioTextStyle } from "./native-studio-state";
import { typingIn, UI } from "./native-studio-kit";

const CARET_ROOM = 6;

function lineWidth(text: string, style: StudioTextStyle): number {
  const context = new OffscreenCanvas(1, 1).getContext("2d");
  context.font = `${style.fontStyle === "italic" ? "italic " : ""}${style.fontWeight} ${style.fontSize}px "${style.fontFamily}"`;
  return Math.max(...text.split("\n").map((line) => context.measureText(line).width + Math.max(0, [...line].length) * style.letterSpacing));
}

export function TextEditor(props: { store: StudioStore }) {
  const { editing } = stageSettings(props.store);
  const sessions = () => {
    const edit = editing();
    return edit === null ? [] : [edit];
  };
  return (
    <Each of={sessions()} key={(edit) => `${edit.id}/${edit.cue}`}>
      {(edit) => <Editor store={props.store} edit={edit()} />}
    </Each>
  );
}

function Editor(props: { store: StudioStore; edit: TextEdit }) {
  const { store, edit } = props;
  const { draft } = stageSettings(store);
  const placed = computed(() => {
    const comp = store.comp();
    const layer = layerById(store.layers(), edit.id);
    const item = comp === null || layer === undefined ? null : stageLayer(store.layers(), layer, store.player.frame(), comp);
    return item === null || layer === undefined ? null : { item, layer: layerAtFrame(layer, item.placed.local) };
  });
  effect(() => {
    if (placed() === null) endTextEdit(store);
  });
  keymap.bind("escape", () => endTextEdit(store), { when: "always" });
  keymap.bind("mod+enter", () => endTextEdit(store), { when: "always" });
  const contentHeight = signal<number | null>(null);
  const initial = draft();
  const look = () => {
    const now = placed();
    if (now === null) return null;
    const { item, layer } = now;
    const { scale, left, top } = placementOf(store);
    const quad = quadOf(item.matrix, item.placed.width, item.placed.height);
    const text = layer.text as StudioTextStyle;
    const zoom = (quad.height / item.placed.height) * scale;
    const width = widthOf(layer, text, draft()) * zoom;
    const boxHeight = item.placed.height * zoom;
    const fontSize = text.fontSize * zoom;
    const lineHeight = fontSize * text.lineHeight;
    const offset = layer.kind === "badge" ? (item.placed.width * zoom - width) / 2 : 0;
    const centre = { x: left + quad.centre.x * scale, y: top + quad.centre.y * scale };
    const box: ViewStyle = {
      position: "absolute",
      left: centre.x - (item.placed.width * zoom) / 2 + offset,
      top: centre.y - boxHeight / 2,
      width,
      height: boxHeight,
      justifyContent: layer.kind === "badge" ? "center" : VERTICAL[text.verticalAlign],
    };
    const lines = Math.max(1, draft().split("\n").length);
    const input: TextStyle = {
      width,
      height: Math.max(contentHeight() ?? 0, lines * lineHeight),
      padding: 0,
      borderWidth: 0,
      backgroundColor: "transparent",
      color: text.color,
      fontSize,
      fontFamily: text.fontFamily,
      fontWeight: text.fontWeight,
      fontStyle: text.fontStyle,
      letterSpacing: text.letterSpacing * zoom,
      lineHeight,
      textAlign: text.align,
    };
    return { box, input };
  };
  return (
    <If when={look()}>
      {(at) => {
        const focus = typingIn({ onBlur: () => endTextEdit(store) });
        return (
          <View testID="stage-text-editor" style={at().box}>
            <Input
              testID="stage-text-input"
              accessibilityLabel="Edit text"
              multiline
              autoFocus
              selectTextOnFocus
              autoCorrect={false}
              autoCapitalize="none"
              allowFontScaling={false}
              scrollbar={false}
              defaultValue={initial}
              onChange={(e) => writeTextEdit(store, e.value)}
              onContentSizeChange={(e) => contentHeight.set(e.size.height)}
              onFocus={focus.onFocus}
              onBlur={focus.onBlur}
              style={{ ...at().input, caretColor: UI.accent }}
            />
          </View>
        );
      }}
    </If>
  );
}

function widthOf(layer: StudioLayer, text: StudioTextStyle, value: string): number {
  if (layer.kind !== "badge") return Math.min(layer.width, text.maxWidth ?? layer.width);
  const inner = layer.width - (layer.padding ?? 0) * 2;
  return Math.max(inner, lineWidth(value, text) + CARET_ROOM);
}
