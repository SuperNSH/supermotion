import { computed, effect, keymap, Overlay, pixelRatio, signal, Text, untracked, View, type GestureResponderEvent, type Modifiers, type MouseEvent, type Point, type PressEvent, type ViewRef, type ViewStyle } from "nsh";
import { currentWindow } from "nsh/desktop";

import { CompositionStage } from "./player";
import { TYPE, UI } from "./native-studio-kit";
import { mediaDrag } from "./native-studio-media-add";
import { stagedEntries } from "./native-studio-props";
import { studioHost, type StudioStore } from "./native-studio-store";
import { emptyMenu, guideMenu, layerMenu, popup } from "./native-studio-stage-commands";
import { createStageDrop } from "./native-studio-stage-drop";
import { CompareWipe, ExactLayer, useExactView, type ExactHost, type ExactView } from "./native-studio-stage-exact";
import { stagePoint, wheelZoom, zoomAround, type StagePlacement } from "./native-studio-stage-geometry";
import { createStageGestures, dragCursor, type StageGestures, type StageKeys, type StagePress } from "./native-studio-stage-gestures";
import { DragMarks, HoverMark, SelectionMarks } from "./native-studio-stage-gizmo";
import { Checkerboard, GridMarks, GuideMarks, Rulers, SafeMarks } from "./native-studio-stage-guides";
import { Breadcrumb, DropMark, ExactError, FontsNotice, ModeBar, PointerCaption, StageHud } from "./native-studio-stage-hud";
import { OverlayLayers, type LayerScene } from "./native-studio-stage-layers";
import { useStageSound } from "./native-studio-stage-media";
import { endTextEdit } from "./native-studio-stage-session";
import { TextEditor } from "./native-studio-stage-text";
import { holdUnread, insideGroup, leaveGroup, leaveMode, measurePicture, PASTEBOARDS, placementOf, setView, stageSettings } from "./native-studio-stage-view";
import { timelineOf } from "./native-studio-timeline-model";
import { fitStage } from "./playback";

export { loadStudioFonts, registerStudioFonts, fontsStatus } from "./native-studio-stage-fonts";
export * from "./native-studio-stage-style";
export * from "./native-studio-stage-geometry";
export * from "./native-studio-stage-commands";

const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, right: 0, bottom: 0 };
const NONE: ViewStyle = { pointerEvents: "none" };
const WHEEL_LINE = 40;

type Located = { position: Point; pagePosition: Point };

function keysOf(modifiers: Modifiers): StageKeys {
  return { shift: modifiers.shift, alt: modifiers.alt, command: modifiers.platform || modifiers.control };
}

function snapped(value: number): number {
  const ratio = pixelRatio();
  return Math.round(value * ratio) / ratio;
}

function StagePicture(props: { store: StudioStore; exact: ExactView; placed: () => StagePlacement }) {
  const { store, exact, placed } = props;
  const { player } = store;
  const { compare, comparePosition, editing, quality } = stageSettings(store);
  const entry = () => player.current();
  const size = computed(() => {
    const current = entry();
    return current === undefined ? null : { width: current.width, height: current.height, fps: current.fps };
  });
  const frame = computed(() => {
    const now = player.frame();
    return player.playing() ? now - (now % (1 / quality())) : now;
  });
  const scene: LayerScene = { layers: store.layers, size, player, frame, editing: () => editing()?.id ?? null, audible: (layer) => timelineOf(store).audible(layer), measured: (src, natural) => untracked(() => measurePicture(store, src, natural)), unread: (id) => holdUnread(store, id) };
  const stages = stagedEntries(store);
  const covered = () => exact.shown() !== null && !compare();
  return (
    <View
      testID="stage-frame"
      style={{ position: "absolute", left: snapped(placed().left), top: snapped(placed().top), width: placed().width, height: placed().height, overflow: "hidden", backgroundColor: entry()?.background ?? undefined, ...NONE }}
    >
      <View testID="stage-live" style={{ width: size()?.width, height: size()?.height, transform: `scale(${placed().scale})`, transformOrigin: "top left", overflow: "hidden", opacity: covered() ? 0 : 1 }}>
        <View style={{ ...FILL, ...NONE }}>
          <Each of={stages()}>
            {(item) => <CompositionStage entry={item()} frame={frame} />}
          </Each>
        </View>
        <View style={{ ...FILL, ...NONE }}>
          <OverlayLayers scene={scene} />
        </View>
      </View>
      <If when={compare()} else={<ExactLayer exact={exact} />}>
        {() => (
          <CompareWipe position={comparePosition} width={() => placed().width} height={() => placed().height}>
            <ExactLayer exact={exact} />
          </CompareWipe>
        )}
      </If>
    </View>
  );
}

function CompareDivider(props: { store: StudioStore }) {
  const { compare, comparePosition } = stageSettings(props.store);
  return (
    <If when={compare()}>
      {() => {
        const at = () => {
          const { left, width } = placementOf(props.store);
          return left + width * comparePosition();
        };
        return (
          <View testID="stage-divider" style={{ position: "absolute", left: at() - 60, top: 0, bottom: 0, width: 120, alignItems: "center", ...NONE }}>
            <View style={{ position: "absolute", left: 59.5, top: 0, bottom: 0, width: 1, backgroundColor: UI.accent }} />
            <View style={{ marginTop: 8, flexDirection: "row", gap: 12, paddingHorizontal: 8, height: 18, alignItems: "center", borderRadius: 9, backgroundColor: UI.accentFill }}>
              <Text style={{ ...TYPE.micro, color: UI.onAccent }}>Live</Text>
              <Text style={{ ...TYPE.micro, color: UI.onAccent }}>Exact</Text>
            </View>
          </View>
        );
      }}
    </If>
  );
}

function FullscreenPreview(props: { store: StudioStore; exact: ExactView }) {
  const { store, exact } = props;
  const { fullscreen } = stageSettings(store);
  const room = signal({ width: 0, height: 0 });
  const window = currentWindow();
  const leave = (): void => fullscreen.set(false);
  effect(() => {
    window.setMode("fullScreen");
    return () => window.setMode("normal");
  });
  window.on("modeChange", (e) => {
    if (e.mode !== "fullScreen") leave();
  });
  keymap.bind("escape", leave, { when: "always" });
  const placed = computed((): StagePlacement => {
    const comp = store.comp();
    const { width, height } = room();
    if (comp === null || !(width > 0)) return { scale: 0, left: 0, top: 0, width: 0, height: 0 };
    const { scale } = fitStage(comp.width, comp.height, width, height);
    return { scale, left: (width - comp.width * scale) / 2, top: (height - comp.height * scale) / 2, width: comp.width * scale, height: comp.height * scale };
  });
  return (
    <Overlay style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0 }}>
      <View
        testID="stage-fullscreen"
        onLayout={({ bounds }) => {
          const { width, height } = bounds.size;
          const prev = untracked(room);
          if (prev.width !== width || prev.height !== height) room.set({ width, height });
        }}
        onPress={(e) => (e.clickCount === 2 ? leave() : store.dispatch({ type: "TOGGLE_PLAY" }))}
        style={{ ...FILL, backgroundColor: "#000000" }}
      >
        <StagePicture store={store} exact={exact} placed={placed} />
      </View>
    </Overlay>
  );
}

function useEscape(store: StudioStore, gestures: StageGestures): void {
  const { mode, editing } = stageSettings(store);
  const armed = computed(() => gestures.dragging() !== null || editing() !== null || mode() !== null || insideGroup(store));
  effect(() =>
    armed()
      ? keymap.bind(
          "escape",
          () => {
            if (gestures.cancel()) return;
            if (editing() !== null) endTextEdit(store);
            else if (mode() !== null) leaveMode(store);
            else leaveGroup(store);
          },
          { when: "notEditing" },
        )
      : undefined,
  );
  effect(() => {
    const now = mode();
    if (now !== null && (store.selection().length !== 1 || store.selection()[0] !== now.id)) untracked(() => leaveMode(store));
  });
}

export function StudioStage(props: { store: StudioStore; style?: ViewStyle; host?: ExactHost | null; exact?: ExactView }) {
  const { store } = props;
  const { player } = store;
  const settings = stageSettings(store);
  const gestures = createStageGestures(store);
  const host = () => (props.host === undefined ? studioHost(store) : props.host);
  const exact = props.exact ?? useExactView(store, host);
  const drop = createStageDrop(store, gestures.drawn, host);
  const placed = computed(() => placementOf(store));
  let stage: ViewRef | null = null;
  let origin: Point | null = null;
  let panned = false;
  useStageSound(store);
  useEscape(store, gestures);

  effect(() => {
    const { zoom, pan } = store.ui();
    if (zoom === "fit" && (pan.x !== 0 || pan.y !== 0)) untracked(() => store.dispatch({ type: "SET_PAN", x: 0, y: 0 }));
  });
  effect(() => {
    if (gestures.pointer() === null) return;
    untracked(() => gestures.hover(gestures.pointer()));
  });

  const locate = (e: Located): Point => stagePoint(e, origin);
  const pressAt = (e: Located, modifiers: Modifiers): StagePress => ({ at: locate(e), page: e.pagePosition, keys: keysOf(modifiers) });
  const fix = (e: Located): void => {
    origin = { x: e.pagePosition.x - e.position.x, y: e.pagePosition.y - e.position.y };
  };

  const settle = async (): Promise<void> => {
    const at = await stage?.measure();
    if (at !== null && at !== undefined) origin = at.pagePosition;
  };

  const mouseMove = (e: MouseEvent): void => {
    if (gestures.busy()) {
      if (e.pressedButton === null) gestures.release();
      else gestures.move(pressAt(e, e.modifiers));
      if (settings.spaceHeld()) panned = true;
      return;
    }
    if (e.pressedButton === "middle") {
      fix(e);
      gestures.pan(pressAt(e, e.modifiers));
      return;
    }
    if (origin === null) void settle();
    gestures.hover(locate(e));
  };
  const touchMove = (e: GestureResponderEvent): void => {
    gestures.move(pressAt({ position: { x: e.locationX, y: e.locationY }, pagePosition: { x: e.pageX, y: e.pageY } }, e.modifiers));
    if (settings.spaceHeld()) panned = true;
  };
  const spaceDown = (): void => {
    if (gestures.pointer() === null || settings.editing() !== null) {
      store.dispatch({ type: "TOGGLE_PLAY" });
      return;
    }
    panned = false;
    settings.spaceHeld.set(true);
    stage?.focus();
  };
  const spaceUp = (): void => {
    if (!settings.spaceHeld()) return;
    settings.spaceHeld.set(false);
    if (!panned) store.dispatch({ type: "TOGGLE_PLAY" });
  };
  keymap.bind("space", spaceDown, { when: "notEditing" });

  const cursor = () => {
    const dragged = gestures.dragging();
    const held = dragged === null ? undefined : dragCursor(dragged);
    if (held !== undefined) return held;
    if (settings.spaceHeld()) return "grab";
    const tool = store.tool();
    if (tool === "hand") return "grab";
    if (tool === "text") return "text";
    return tool === "shape" || tool === "badge" ? "crosshair" : tool === "razor" ? "default" : gestures.cursor();
  };
  const pasteboard = () => PASTEBOARDS.find((item) => item.kind === settings.pasteboard())?.color ?? UI.sunken;
  const menuAt = (e: Located): void => {
    fix(e);
    const at = locate(e);
    if (store.comp() === null) return;
    endTextEdit(store);
    const guide = gestures.guideUnder(at);
    if (guide !== null) {
      popup(guideMenu(store, guide), e.pagePosition);
      return;
    }
    const under = gestures.layersUnder(at);
    const held = under.find((id) => store.selection().includes(id));
    if (under.length > 0 && held === undefined) store.dispatch({ type: "SELECT_LAYER", id: under[0] });
    if (under.length === 0) store.dispatch({ type: "CLEAR_SELECTION" });
    popup(under.length > 0 ? layerMenu(store, under) : emptyMenu(store, gestures.toComp(at)), e.pagePosition);
  };

  return (
    <View style={{ ...props.style, overflow: "hidden" }} onLayout={() => void settle()}>
      <View
        ref={(ref) => {
          stage = ref;
        }}
        testID="stage"
        focusable
        style={{ ...FILL, backgroundColor: pasteboard(), overflow: "hidden", cursor: cursor(), outlineWidth: 0 }}
        onLayout={({ bounds }) => {
          const { width, height } = bounds.size;
          const prev = untracked(settings.box);
          if (prev.width !== width || prev.height !== height) settings.box.set({ width, height });
        }}
        onKeyUp={(e) => {
          if (e.key === " " || e.key === "space") spaceUp();
        }}
        onBlur={() => settings.spaceHeld.set(false)}
        onPressDown={(e: PressEvent) => {
          settings.lastPressed.set("stage");
          fix(e);
          gestures.press(pressAt(e, e.modifiers));
        }}
        onPress={(e: PressEvent) => gestures.click(keysOf(e.modifiers), e.clickCount)}
        onMouseMove={mouseMove}
        onMouseUp={() => gestures.release()}
        onMouseEnter={() => void settle()}
        onMouseLeave={() => gestures.hover(null)}
        onTouchMove={touchMove}
        onTouchEnd={() => gestures.release()}
        onTouchCancel={() => gestures.release()}
        onWheel={(e) => {
          fix(e);
          const line = e.deltaMode === "lines" ? WHEEL_LINE : 1;
          const [dx, dy] = [e.delta.x * line, e.delta.y * line];
          if (keysOf(e.modifiers).command) {
            setView(store, wheelZoom(store.zoom(), store.pan(), locate(e), settings.box(), store.comp(), dy));
            return;
          }
          const { scale } = placed();
          if (scale > 0) setView(store, { zoom: store.zoom() === "fit" ? scale : store.zoom(), pan: { x: store.pan().x - dx, y: store.pan().y - dy } });
        }}
        onPinch={(e) => {
          fix(e);
          setView(store, zoomAround({ zoom: store.zoom(), pan: store.pan() }, locate(e), settings.box(), store.comp(), placed().scale * (1 + e.delta)));
        }}
        onContextMenu={menuAt}
        canDrop={(value) => mediaDrag(value) !== null}
        onDragOver={(e) => drop.over(e.value, e)}
        onDragLeave={drop.leave}
        onDrop={(e) => void drop.drop(e.value, e)}
      >
        <If when={player.current() !== undefined} else={<Text style={{ ...TYPE.body, position: "absolute", left: 12, top: 12, color: UI.textSecondary }}>No composition registered</Text>}>
          {() => (
            <>
              <If when={settings.checkerboard() && player.current()?.background == null}>{() => <Checkerboard store={store} />}</If>
              <If when={!settings.fullscreen()} else={<FullscreenPreview store={store} exact={exact} />}>{() => <StagePicture store={store} exact={exact} placed={placed} />}</If>
              <GridMarks store={store} />
              <SafeMarks store={store} />
              <GuideMarks store={store} gestures={gestures} />
              <CompareDivider store={store} />
              <SelectionMarks store={store} gestures={gestures} />
              <HoverMark store={store} gestures={gestures} />
              <DragMarks store={store} gestures={gestures} />
              <DropMark store={store} drop={drop} />
              <If when={settings.rulers()}>{() => <Rulers store={store} gestures={gestures} />}</If>
            </>
          )}
        </If>
      </View>
      <TextEditor store={store} />
      <PointerCaption store={store} gestures={gestures} />
      <FontsNotice />
      <ExactError exact={exact} />
      <Breadcrumb store={store} />
      <ModeBar store={store} />
      <StageHud store={store} exact={exact} />
    </View>
  );
}
