import { Canvas, Text, View, computed, type ViewStyle, type WheelEvent } from "nsh";

import type { StudioMarker } from "./native-studio-model";
import { dragMarks, moveMarker, scrub, type Keys, type Session } from "./native-studio-timeline-drag";
import { labelPaint, NameInput } from "./native-studio-timeline-headers";
import type { Point } from "./native-studio-timeline-hit";
import { keysOf, type Pointer } from "./native-studio-timeline-input";
import { clipX, frameAtX, heldView, rulerTicks, timeText, type TimelineView } from "./native-studio-timeline-math";
import { markerMenu, popup, rulerMenu } from "./native-studio-timeline-menus";
import { timelineFormat, type Timeline } from "./native-studio-timeline-model";
import { toneOf } from "./native-studio-timeline-art";
import { rowsHeight } from "./native-studio-timeline-rows";
import { TRACKS, TYPE, UI } from "./native-studio-kit";

export const RULER_HEIGHT = 30;
export const MINIMAP_HEIGHT = 16;
export const SCROLLBAR_ROOM = 8;
const MARKER_REACH = 6;
const RANGE_HEIGHT = 5;
const RANGE_REACH = 9;
const MARK_REACH = 6;
const LABEL_ROOM = 60;
const TICK_LABEL_WIDTH = 52;
const RENAME_WIDTH = 150;
const THUMB_EDGE = 7;
const LINE_POINTS = 16;
const ZOOM_RATE = 0.004;
const MOST_ZOOM_STEP = 60;

export function wheelLanes(tl: Timeline, e: WheelEvent, sideways: boolean): void {
  const scale = e.deltaMode === "lines" ? LINE_POINTS : 1;
  const [dx, dy] = [e.delta.x * scale, e.delta.y * scale];
  if (e.modifiers.platform || e.modifiers.control) {
    const by = Math.max(-MOST_ZOOM_STEP, Math.min(MOST_ZOOM_STEP, dy || dx));
    tl.zoomTo(tl.view().span * Math.exp(by * ZOOM_RATE), tl.frameAt(e.position.x));
  } else if (sideways || e.modifiers.shift) tl.scrollBy(dx || dy, 0);
  else tl.scrollBy(dx, dy);
}

type RulerHit = { on: "marker"; frame: number } | { on: "in" | "out" | "range" } | { on: "time" };

function rulerHit(tl: Timeline, { x, y }: Point): RulerHit {
  const marks = tl.marks();
  if (marks !== null && y >= RULER_HEIGHT - RANGE_REACH) {
    const [from, to] = [tl.x(marks.from), tl.x(marks.end)];
    if (Math.abs(x - from) <= MARK_REACH) return { on: "in" };
    if (Math.abs(x - to) <= MARK_REACH) return { on: "out" };
    if (x > from && x < to) return { on: "range" };
  }
  const near = tl.store.markers().filter((marker) => Math.abs(tl.x(marker.frame) - x) <= MARKER_REACH);
  if (near.length === 0) return { on: "time" };
  return { on: "marker", frame: near.reduce((a, b) => (Math.abs(tl.x(b.frame) - x) < Math.abs(tl.x(a.frame) - x) ? b : a)).frame };
}

function pressRuler(tl: Timeline, pointer: Pointer, at: Point, keys: Keys, clicks: number): void {
  const { store } = tl;
  store.endGesture();
  const hit = rulerHit(tl, at);
  const seek = (frame: number): void => store.dispatch({ type: "SEEK", frame });
  const begin = (session: Session, click: () => void): void => pointer.dragger.begin(at, session, click, keys);
  if (hit.on === "marker") {
    begin(moveMarker(tl, hit.frame, at), () => {
      if (keys.alt) store.dispatch({ type: "DELETE_MARKER", frame: hit.frame });
      else if (clicks === 2) tl.renaming.set({ kind: "marker", frame: hit.frame });
      else seek(hit.frame);
    });
    return;
  }
  const click = (): void => seek(Math.round(tl.frameAt(at.x)));
  begin(hit.on === "time" ? scrub(tl) : dragMarks(tl, hit.on, at), click);
}

export function Ruler(props: { tl: Timeline; pointer: Pointer; pan: (at: Point) => Session }) {
  const { tl, pointer } = props;
  const { store } = tl;
  const range = () => {
    const marks = tl.marks();
    if (marks === null) return null;
    const first = tl.x(marks.from);
    const last = tl.x(marks.end);
    const from = Math.max(0, first);
    return { from, width: Math.max(0, Math.min(last, tl.laneWidth()) - from), startShown: first >= 0 && first <= tl.laneWidth(), endShown: last >= 0 && last <= tl.laneWidth() + 0.5 };
  };
  const bracket = (): ViewStyle => ({ position: "absolute", bottom: 0, width: 3, height: 12, backgroundColor: UI.warning, pointerEvents: "none" });
  return (
    <View
      testID="ruler"
      role="adjustable"
      accessibilityLabel="Scrub the playhead"
      accessibilityValue={{ min: 0, max: tl.duration() - 1 }}
      focusable={false}
      style={{ height: RULER_HEIGHT, position: "relative", overflow: "hidden", backgroundColor: UI.panel, borderBottomWidth: 1, borderBottomColor: UI.line, cursor: store.tool() === "hand" ? "grab" : "default" }}
      onLayout={({ bounds }) => tl.laneWidth.set(Math.max(0, bounds.size.width - SCROLLBAR_ROOM))}
      onPressDown={(e) => {
        const at = pointer.press(e, e.position);
        if (store.tool() === "hand") pointer.dragger.begin(at, props.pan(at), null, keysOf(e.modifiers));
        else pressRuler(tl, pointer, at, keysOf(e.modifiers), e.clickCount);
      }}
      onPress={pointer.release}
      onTouchMove={pointer.touchMove}
      onTouchEnd={pointer.release}
      onTouchCancel={pointer.cancel}
      onMouseMove={pointer.mouseMove}
      onMouseUp={pointer.release}
      onWheel={(e) => wheelLanes(tl, e, true)}
      onPinch={(e) => tl.zoomTo(tl.view().span / (1 + e.delta), tl.frameAt(e.position.x))}
      onContextMenu={(e) => {
        const hit = rulerHit(tl, e.position);
        popup(hit.on === "marker" ? markerMenu(tl, hit.frame) : rulerMenu(store, Math.max(0, Math.min(tl.duration() - 1, Math.round(tl.frameAt(e.position.x))))), e.pagePosition);
      }}
    >
      <Canvas
        testID="ruler-ticks"
        style={{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0, pointerEvents: "none" }}
        draw={(cx) => {
          const { labels, minors } = rulerTicks(tl.view(), tl.laneWidth(), tl.fps(), timelineFormat());
          cx.fillStyle = UI.lineStrong;
          for (const frame of minors) cx.fillRect(tl.x(frame), RULER_HEIGHT - 6, 1, 5);
          cx.fillStyle = UI.textTertiary;
          cx.font = "10px sans-serif";
          cx.textBaseline = "middle";
          const names = store.markers().filter(isNamed).map(({ frame }) => tl.x(frame));
          for (const frame of labels) {
            const x = tl.x(frame);
            cx.fillRect(x, RULER_HEIGHT - 11, 1, 10);
            if (x + TICK_LABEL_WIDTH > tl.laneWidth() || names.some((name) => name > x - LABEL_ROOM && name < x + TICK_LABEL_WIDTH)) continue;
            cx.fillText(timeText(frame, tl.fps(), timelineFormat()), x + 4, 10);
          }
        }}
      />
      <If when={range()}>
        {(now) => (
          <>
            <View testID="inout-range" style={{ position: "absolute", left: now().from, width: now().width, bottom: 0, height: RANGE_HEIGHT, backgroundColor: `${UI.warning}b3`, pointerEvents: "none" }} />
            <If when={now().startShown}>
              <View testID="inout-start" style={{ ...bracket(), left: now().from }} />
            </If>
            <If when={now().endShown}>
              <View testID="inout-end" style={{ ...bracket(), left: now().from + now().width - 3 }} />
            </If>
          </>
        )}
      </If>
      <Each of={store.markers()} key={(marker) => marker.frame}>
        {(marker) => <Marker tl={tl} marker={marker} />}
      </Each>
    </View>
  );
}

function isNamed({ label }: StudioMarker): boolean {
  return label !== "" && !/^Marker \d+$/.test(label);
}

function Marker(props: { tl: Timeline; marker: () => StudioMarker }) {
  const { tl, marker } = props;
  const color = () => labelPaint(marker().color ?? "pink");
  const room = () => {
    const next = Math.min(...tl.store.markers().filter(({ frame }) => frame > marker().frame).map(({ frame }) => frame));
    return Math.min(160, (Number.isFinite(next) ? tl.x(next) : tl.laneWidth()) - tl.x(marker().frame) - 12);
  };
  const renaming = () => {
    const now = tl.renaming();
    return now?.kind === "marker" && now.frame === marker().frame;
  };
  const rename = (text: string | null): void => {
    tl.renaming.set(null);
    if (text === null || text === marker().label) return;
    tl.store.endGesture();
    tl.store.dispatch({ type: "UPDATE_MARKER", frame: marker().frame, patch: { label: text.trim() } });
  };
  return (
    <View testID={`marker-${marker().frame}`} accessibilityLabel={`Marker ${marker().frame} ${marker().label}`} style={{ position: "absolute", left: tl.x(marker().frame) - 4, top: 0, width: 8, height: RULER_HEIGHT - RANGE_REACH, alignItems: "center" }}>
      <View style={{ width: 8, height: 9, borderTopLeftRadius: 2, borderTopRightRadius: 2, borderBottomLeftRadius: 4, borderBottomRightRadius: 4, backgroundColor: color() }} />
      <View style={{ width: 1, flex: 1, backgroundColor: color() }} />
      <If when={!renaming() && isNamed(marker()) && room() > 24}>
        <View style={{ position: "absolute", left: 10, top: 0, maxWidth: room(), height: 13, paddingHorizontal: 4, borderRadius: 2, backgroundColor: UI.raised, justifyContent: "center", pointerEvents: "none" }}>
          <Text style={{ ...TYPE.micro, color: UI.text, numberOfLines: 1 }}>{marker().label}</Text>
        </View>
      </If>
      <If when={renaming()}>
        <NameInput label="Marker name" value={marker().label} onDone={rename} style={{ position: "absolute", left: 10, top: 1, width: RENAME_WIDTH }} />
      </If>
    </View>
  );
}

type MapPart = "start" | "end" | "thumb" | "track";

function dragMap(tl: Timeline, part: MapPart, start: Point): Session {
  const width = tl.laneWidth();
  const whole: TimelineView = { start: 0, span: tl.duration() };
  const view = tl.view();
  const origin = frameAtX(start.x, width, whole);
  return {
    cursor: part === "start" || part === "end" ? "ew-resize" : "grabbing",
    scrolls: "none",
    move: (at) => {
      const by = frameAtX(at.x, width, whole) - origin;
      const last = view.start + view.span;
      if (part === "start") {
        const { span } = heldView({ start: 0, span: Math.max(1, last - Math.max(0, view.start + by)) }, tl.duration(), width);
        tl.show({ start: last - span, span });
      } else if (part === "end") tl.show({ start: view.start, span: Math.max(1, Math.min(tl.duration() - view.start, view.span + by)) });
      else tl.show({ start: view.start + by, span: view.span });
    },
    end: () => {},
    cancel: () => tl.show(view),
  };
}

export function Minimap(props: { tl: Timeline; pointer: Pointer }) {
  const { tl, pointer } = props;
  const whole = (): TimelineView => ({ start: 0, span: tl.duration() });
  const thumb = () => {
    const left = clipX(tl.view().start, tl.laneWidth(), whole());
    return { left, width: Math.max(THUMB_EDGE * 3, clipX(tl.view().start + tl.view().span, tl.laneWidth(), whole()) - left) };
  };
  const layers = computed<ReturnType<typeof tl.store.layers>>((previous) => (previous !== undefined && tl.dragging() ? previous : tl.store.layers()));
  const partAt = (x: number): MapPart => {
    const { left, width } = thumb();
    if (x < left - 2 || x > left + width + 2) return "track";
    if (x <= left + THUMB_EDGE) return "start";
    return x >= left + width - THUMB_EDGE ? "end" : "thumb";
  };
  return (
    <View
      testID="minimap"
      focusable={false}
      accessibilityLabel="Timeline overview"
      style={{ height: MINIMAP_HEIGHT, position: "relative", overflow: "hidden", backgroundColor: UI.base, borderTopWidth: 1, borderTopColor: UI.line }}
      onPressDown={(e) => {
        const at = pointer.press(e, e.position);
        const part = partAt(at.x);
        if (part === "track") tl.show({ start: frameAtX(at.x, tl.laneWidth(), whole()) - tl.view().span / 2, span: tl.view().span });
        pointer.dragger.begin(at, dragMap(tl, part, at), null, keysOf(e.modifiers));
      }}
      onPress={pointer.release}
      onTouchMove={pointer.touchMove}
      onTouchEnd={pointer.release}
      onTouchCancel={pointer.cancel}
      onMouseMove={pointer.mouseMove}
      onMouseUp={pointer.release}
      onWheel={(e) => wheelLanes(tl, e, true)}
    >
      <Canvas
        style={{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0, pointerEvents: "none" }}
        draw={(cx, size) => {
          const shown = layers();
          const width = tl.laneWidth();
          const row = Math.max(1, (size.height - 4) / Math.max(1, shown.length));
          const origins = new Map<string, number>();
          for (let index = shown.length - 1; index >= 0; index--) {
            const layer = shown[index];
            const start = (layer.parent === null ? 0 : (origins.get(layer.parent) ?? 0)) + layer.from;
            if (layer.kind === "group") origins.set(layer.id, start);
            const y = 2 + (((shown.length - 1 - index) * row) % Math.max(1, size.height - 4));
            cx.fillStyle = `${TRACKS[toneOf(layer)].line}99`;
            cx.fillRect(clipX(start, width, whole()), y, Math.max(1, (layer.duration / tl.duration()) * width), Math.max(1, row - 0.5));
          }
        }}
      />
      <View testID="minimap-thumb" style={{ position: "absolute", top: 1, bottom: 1, left: thumb().left, width: thumb().width, borderRadius: 4, borderWidth: 1, borderColor: UI.textTertiary, backgroundColor: UI.scrollThumb, flexDirection: "row", justifyContent: "space-between", alignItems: "center", paddingHorizontal: 2, pointerEvents: "none" }}>
        <View testID="minimap-start" style={{ width: 2, height: 7, borderRadius: 1, backgroundColor: UI.text }} />
        <View testID="minimap-end" style={{ width: 2, height: 7, borderRadius: 1, backgroundColor: UI.text }} />
      </View>
    </View>
  );
}

export function RowScrollbar(props: { tl: Timeline; pointer: Pointer }) {
  const { tl, pointer } = props;
  const total = () => Math.max(1, rowsHeight(tl.rows()));
  const size = () => Math.max(18, (tl.laneHeight() / total()) * tl.laneHeight());
  const top = () => (tl.mostScroll() === 0 ? 0 : (tl.scrollTop() / tl.mostScroll()) * (tl.laneHeight() - size()));
  const session = (at: Point): Session => {
    const first = tl.scrollTop();
    const ratio = tl.mostScroll() / Math.max(1, tl.laneHeight() - size());
    const to = (y: number): void => tl.scrollTop.set(Math.max(0, Math.min(tl.mostScroll(), y)));
    return { cursor: "default", scrolls: "none", move: (now) => to(first + (now.y - at.y) * ratio), end: () => {}, cancel: () => to(first) };
  };
  return (
    <If when={tl.mostScroll() > 0}>
      <View
        testID="rows-scrollbar"
        focusable={false}
        accessibilityLabel="Scroll the tracks"
        onPressDown={(e) => {
          const at = pointer.press(e, e.position);
          pointer.dragger.begin(at, session(at), null, keysOf(e.modifiers));
        }}
        onPress={pointer.release}
        onTouchMove={pointer.touchMove}
        onTouchEnd={pointer.release}
        onMouseMove={pointer.mouseMove}
        onMouseUp={pointer.release}
        style={{ position: "absolute", right: 0, top: 0, bottom: 0, width: SCROLLBAR_ROOM }}
      >
        <View style={{ position: "absolute", right: 1.5, width: 5, borderRadius: 2.5, top: top(), height: size(), backgroundColor: UI.scrollThumb }} />
      </View>
    </If>
  );
}
