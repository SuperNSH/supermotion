import { Text, View, effect, keymap, untracked, type ViewStyle } from "nsh";

import { GraphList, GraphPlot } from "./native-studio-graph";
import { TimelineBar } from "./native-studio-timeline-bar";
import { LaneRow } from "./native-studio-timeline-clips";
import { dragLeave, dragOver, dropOn, timelineDrop } from "./native-studio-timeline-drop";
import { panView } from "./native-studio-timeline-drag";
import { HeaderRow } from "./native-studio-timeline-headers";
import { Pointer, keysOf, pressLanes } from "./native-studio-timeline-input";
import { lanesMenu, popup } from "./native-studio-timeline-menus";
import { MIN_DOCK_HEIGHT, timelineHeight, timelineOf, type MediaHost, type Timeline } from "./native-studio-timeline-model";
import { Minimap, RowScrollbar, Ruler, RULER_HEIGHT, MINIMAP_HEIGHT, SCROLLBAR_ROOM, wheelLanes } from "./native-studio-timeline-ruler";
import { studioHost, type StudioStore } from "./native-studio-store";
import { FIGURES, RADIUS, TYPE, UI } from "./native-studio-kit";

export { splitAtPlayhead } from "./native-studio-timeline-commands";
export { LayerEye, LayerLock } from "./native-studio-timeline-headers";
export { timelineHeight } from "./native-studio-timeline-model";

const TIMELINE_GUTTER = 240;
const HANDLE_HEIGHT = 6;
const MOST_DOCK_HEIGHT = 900;
const HEAD = 11;
const TIP_WIDTH = 280;
const FILL: ViewStyle = { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 };

export function StudioTimeline(props: { store: StudioStore; host?: MediaHost | null }) {
  const { store } = props;
  const tl = timelineOf(store);
  const pointer = new Pointer(tl);
  tl.watch();
  tl.strips.watch();
  tl.strips.host.set(props.host === undefined ? studioHost(store) : props.host);
  effect(() => (tl.dragging() ? keymap.bind("escape", () => pointer.cancel(), { when: "always", overFocused: true }) : undefined));
  return (
    <View testID="timeline-dock" style={{ height: timelineHeight(), flexShrink: 0, position: "relative", overflow: "hidden", borderRadius: RADIUS.panel, borderWidth: 1, borderColor: UI.line, backgroundColor: UI.panel }}>
      <TimelineBar tl={tl} />
      <View style={{ flex: 1, minHeight: 0, flexDirection: "row" }}>
        <View style={{ width: TIMELINE_GUTTER, flexShrink: 0, borderRightWidth: 1, borderRightColor: UI.line }}>
          <Corner tl={tl} />
          <If when={tl.mode() === "clips"} else={<GraphList tl={tl} />}>
            <Headers tl={tl} pointer={pointer} />
          </If>
          <View style={{ height: MINIMAP_HEIGHT, borderTopWidth: 1, borderTopColor: UI.line, backgroundColor: UI.panel }} />
        </View>
        <View style={{ flex: 1, minWidth: 0 }}>
          <View style={{ flex: 1, minHeight: 0, position: "relative" }}>
            <Ruler tl={tl} pointer={pointer} pan={(at) => panView(tl, at)} />
            <If when={tl.mode() === "clips"} else={<GraphPlot tl={tl} pointer={pointer} layout={(height) => tl.laneHeight.set(height)} />}>
              <Lanes tl={tl} pointer={pointer} />
            </If>
            <Overlay tl={tl} />
          </View>
          <Minimap tl={tl} pointer={pointer} />
        </View>
      </View>
      <ResizeHandle />
    </View>
  );
}

function ResizeHandle() {
  let from = { page: 0, height: 0 };
  const resize = (page: number): void => timelineHeight.set(Math.round(Math.max(MIN_DOCK_HEIGHT, Math.min(MOST_DOCK_HEIGHT, from.height + from.page - page))));
  return (
    <View
      testID="timeline-resize"
      accessibilityLabel="Resize the timeline"
      onTouchStart={(e) => (from = { page: e.pageY, height: untracked(timelineHeight) })}
      onTouchMove={(e) => resize(e.pageY)}
      style={{ position: "absolute", left: 0, right: 0, top: 0, height: HANDLE_HEIGHT, cursor: "ns-resize" }}
      hoverStyle={{ backgroundColor: UI.accentSoft }}
    />
  );
}

function Corner(props: { tl: Timeline }) {
  const count = () => props.tl.store.layers().length;
  return (
    <View style={{ height: RULER_HEIGHT, flexDirection: "row", alignItems: "center", paddingHorizontal: 10, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{props.tl.mode() === "graph" ? "Curves" : `${count()} ${count() === 1 ? "layer" : "layers"}`}</Text>
    </View>
  );
}

function Headers(props: { tl: Timeline; pointer: Pointer }) {
  const { tl, pointer } = props;
  return (
    <View
      testID="track-headers"
      style={{ flex: 1, minHeight: 0, position: "relative", overflow: "hidden", backgroundColor: UI.base }}
      onTouchMove={pointer.touchMove}
      onTouchEnd={pointer.release}
      onTouchCancel={pointer.cancel}
      onMouseMove={pointer.mouseMove}
      onMouseUp={pointer.release}
      onWheel={(e) => tl.scrollBy(0, e.delta.y * (e.deltaMode === "lines" ? 16 : 1))}
    >
      <View style={{ position: "absolute", left: 0, right: 0, top: -tl.scrollTop(), height: 0 }}>
        <Each of={tl.shownRows()} key={(row) => row.key}>
          {(row) => <HeaderRow tl={tl} pointer={pointer} row={row} />}
        </Each>
        <DropLine tl={tl} />
      </View>
    </View>
  );
}

function Lanes(props: { tl: Timeline; pointer: Pointer }) {
  const { tl, pointer } = props;
  return (
    <View
      testID="tracks"
      focusable={false}
      accessibilityLabel="Tracks"
      style={{ flex: 1, minHeight: 0, position: "relative", overflow: "hidden", backgroundColor: UI.base, cursor: tl.cursor() }}
      onLayout={({ bounds }) => tl.laneHeight.set(bounds.size.height)}
      onPressDown={(e) => {
        const at = pointer.press(e, e.position);
        pressLanes(tl, pointer.dragger, at, keysOf(e.modifiers), e.clickCount);
      }}
      onPress={pointer.release}
      onTouchMove={pointer.touchMove}
      onTouchEnd={pointer.release}
      onTouchCancel={pointer.cancel}
      onMouseMove={pointer.hover}
      onMouseLeave={pointer.leave}
      onMouseUp={pointer.release}
      onWheel={(e) => wheelLanes(tl, e, false)}
      onPinch={(e) => tl.zoomTo(tl.view().span / (1 + e.delta), tl.frameAt(e.position.x))}
      onContextMenu={(e) => popup(lanesMenu(tl, e.position), e.pagePosition)}
      canDrop={(value) => timelineDrop(value) !== null}
      onDragOver={(e) => dragOver(tl, e.value, e)}
      onDragLeave={() => dragLeave(tl)}
      onDrop={(e) => void dropOn(tl, e.value, e)}
    >
      <View style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: tl.laneWidth(), overflow: "hidden" }}>
        <View style={{ position: "absolute", left: 0, right: 0, top: -tl.scrollTop(), height: 0 }}>
          <Each of={tl.shownRows()} key={(row) => row.key}>
            {(row) => <LaneRow tl={tl} row={row} />}
          </Each>
          <DropLine tl={tl} />
          <Ghost tl={tl} />
        </View>
        <OutsideMarks tl={tl} />
      </View>
      <If when={tl.store.layers().length === 0}>
        <View style={{ ...FILL, alignItems: "center", justifyContent: "center", pointerEvents: "none" }}>
          <Text style={{ ...TYPE.small, color: UI.textTertiary }}>Add a layer, or drop media here.</Text>
        </View>
      </If>
      <RowScrollbar tl={tl} pointer={pointer} />
    </View>
  );
}

function OutsideMarks(props: { tl: Timeline }) {
  const { tl } = props;
  const inside = () => {
    const marks = tl.marks();
    return marks === null ? null : { left: Math.max(0, tl.x(marks.from)), right: Math.max(0, tl.laneWidth() - tl.x(marks.end)) };
  };
  const shade = (): ViewStyle => ({ position: "absolute", top: 0, bottom: 0, backgroundColor: UI.base, opacity: 0.4, pointerEvents: "none" });
  return (
    <If when={inside()}>
      {(now) => (
        <>
          <View style={{ ...shade(), left: 0, width: now().left }} />
          <View style={{ ...shade(), right: 0, width: now().right }} />
        </>
      )}
    </If>
  );
}

function DropLine(props: { tl: Timeline }) {
  return (
    <If when={props.tl.drop()}>
      {(drop) => (
        <>
          <View testID="drop-line" style={{ position: "absolute", left: drop().depth * 12, right: 0, top: drop().y - 1.5, height: 2, borderRadius: 1, backgroundColor: UI.accent, pointerEvents: "none" }} />
          <DropGroup tl={props.tl} id={() => drop().into} />
        </>
      )}
    </If>
  );
}

function DropGroup(props: { tl: Timeline; id: () => string | null }) {
  const row = () => props.tl.rows().find((item) => item.key === props.id());
  return (
    <If when={row()}>
      {(group) => <View style={{ position: "absolute", left: 0, right: 0, top: group().top, height: group().height, borderWidth: 1.5, borderColor: UI.accent, borderRadius: 3, pointerEvents: "none" }} />}
    </If>
  );
}

function Ghost(props: { tl: Timeline }) {
  const { tl } = props;
  return (
    <If when={tl.ghost()}>
      {(ghost) => (
        <View testID="drop-ghost" style={{ position: "absolute", left: tl.x(ghost().from), width: Math.max(2, ghost().duration * tl.px()), top: ghost().y, height: 22, borderRadius: 3, borderWidth: 1, borderColor: UI.accent, backgroundColor: UI.accentSoft, paddingHorizontal: 6, justifyContent: "center", overflow: "hidden", pointerEvents: "none" }}>
          <Text style={{ ...TYPE.micro, color: UI.text, numberOfLines: 1 }}>{ghost().text}</Text>
        </View>
      )}
    </If>
  );
}

function Overlay(props: { tl: Timeline }) {
  const { tl } = props;
  const marked = () => tl.rows().find((row) => row.kind === "layer" && row.layer.id === tl.dropOn());
  const boxTop = () => RULER_HEIGHT - (tl.mode() === "clips" ? tl.scrollTop() : 0);
  return (
    <View style={{ ...FILL, right: SCROLLBAR_ROOM - 1, overflow: "hidden", pointerEvents: "none" }}>
      <If when={marked()}>
        {(row) => <View testID="drop-clip" style={{ position: "absolute", left: 0, right: 0, top: boxTop() + row().top, height: row().height, borderWidth: 1.5, borderColor: UI.accent, borderRadius: 3 }} />}
      </If>
      <If when={tl.marquee()}>
        {(box) => <View testID="marquee" style={{ position: "absolute", left: box().left, width: box().right - box().left, top: boxTop() + box().top, height: box().bottom - box().top, borderWidth: 1, borderColor: UI.accent, backgroundColor: UI.accentSoft }} />}
      </If>
      <Playhead tl={tl} />
      <If when={tl.snapAt() !== null}>
        <View testID="snap-line" style={{ position: "absolute", left: Math.round(tl.x(tl.snapAt() ?? 0)), top: RULER_HEIGHT - 10, bottom: 0, width: 1, backgroundColor: UI.warning }} />
      </If>
      <If when={tl.tip()}>
        {(tip) => (
          <View testID="drag-tip" style={{ position: "absolute", left: Math.max(4, Math.min(tl.laneWidth() - TIP_WIDTH, tip().x + 10)), top: Math.max(2, RULER_HEIGHT + tip().y), height: 20, paddingHorizontal: 7, borderRadius: 4, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: UI.overlay, justifyContent: "center" }}>
            <Text style={{ ...TYPE.small, ...FIGURES, color: UI.text }}>{tip().text}</Text>
          </View>
        )}
      </If>
    </View>
  );
}

function Playhead(props: { tl: Timeline }) {
  const { tl } = props;
  const x = () => Math.round(tl.x(tl.store.frame()));
  const shown = () => (x() >= 0 && x() <= tl.laneWidth() ? 1 : 0);
  return (
    <View style={{ position: "absolute", left: x(), top: 0, bottom: 0, width: 1, opacity: shown() }}>
      <View testID="playhead" style={{ ...FILL, backgroundColor: UI.playhead }} />
      <View testID="playhead-head" style={{ position: "absolute", left: -HEAD / 2 + 0.5, top: 0, width: HEAD, height: 12, borderTopLeftRadius: 2, borderTopRightRadius: 2, borderBottomLeftRadius: 5, borderBottomRightRadius: 5, backgroundColor: UI.playhead }} />
    </View>
  );
}
