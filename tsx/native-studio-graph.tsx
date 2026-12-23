import { Canvas, Text, View, computed, signal, type ViewStyle } from "nsh";
import { Button as Pressable } from "nsh/base";

import { EASING_PRESETS, curvePoints, valueAtFrame, valueTicks, type GraphView } from "./native-studio-graph-math";
import { bendCurve, focusOf, graphHit, graphTracks, handlePoint, keyPoint, marqueeGraph, moveGraphKeys, plotY, shownHandles, trackKey, trackView, type GraphKind, type Plot, type Track } from "./native-studio-graph-drag";
import { drawDiamond } from "./native-studio-timeline-art";
import { selectedSpan, setKeyEasing } from "./native-studio-timeline-commands";
import { panView } from "./native-studio-timeline-drag";
import { propTitle, readout } from "./native-studio-timeline-headers";
import { keysOf, type Pointer } from "./native-studio-timeline-input";
import { rangeView } from "./native-studio-timeline-math";
import { keyframeMenu, popup, viewMenu } from "./native-studio-timeline-menus";
import type { Timeline } from "./native-studio-timeline-model";
import { wheelLanes } from "./native-studio-timeline-ruler";
import { FIGURES, IconButton, Segmented, TRACKS, TYPE, Button, UI, focusRing, hint, type TrackTone } from "./native-studio-kit";
import type { StudioEasing } from "./native-studio-model";

export const graphKind = signal<GraphKind>("value");

const TONES: readonly TrackTone[] = ["blue", "pink", "green", "orange", "violet", "teal", "amber"];
const LIST_ROW = 24;
const CURVE_STEP_PX = 3;
const LABEL_LEFT = 6;
const GRIP = 7;

function toolbar(): ViewStyle {
  return { position: "absolute", right: 14, bottom: 6, flexDirection: "row", alignItems: "center", gap: 2, padding: 2, borderRadius: 6, borderWidth: 1, borderColor: UI.line, backgroundColor: UI.panel };
}
const QUICK: readonly { title: string; text: string; easing: StudioEasing }[] = [
  { title: "Linear", text: "Linear", easing: "linear" },
  { title: "Ease in", text: "In", easing: "easeIn" },
  { title: "Ease out", text: "Out", easing: "easeOut" },
  { title: "Ease in and out", text: "In-out", easing: "easeInOut" },
  { title: "Hold", text: "Hold", easing: "hold" },
];

function toneAt(tracks: readonly Track[], track: Track): string {
  return TRACKS[TONES[tracks.findIndex((item) => trackKey(item) === trackKey(track)) % TONES.length] ?? "blue"].line;
}

function allKeys({ id, prop, keys }: Track) {
  return keys.map(({ frame }) => ({ id, prop, frame }));
}

export function GraphList(props: { tl: Timeline }) {
  const { tl } = props;
  const { store } = tl;
  const tracks = computed(() => graphTracks(tl));
  const focused = computed(() => new Set(focusOf(tl, tracks()).map(trackKey)));
  return (
    <View testID="graph-list" style={{ flex: 1, minHeight: 0, overflow: "hidden", backgroundColor: UI.panel, paddingTop: 4 }}>
      <Each of={tracks()} key={trackKey}>
        {(track) => (
          <Pressable
            accessibilityLabel={`Curve of ${propTitle(track().prop)} on ${track().name}`}
            selected={focused().has(trackKey(track()))}
            onPress={() => store.dispatch({ type: "SELECT_KEYFRAMES", keys: allKeys(track()) })}
            style={{ height: LIST_ROW, flexDirection: "row", alignItems: "center", gap: 7, paddingHorizontal: 10, opacity: focused().has(trackKey(track())) ? 1 : 0.5 }}
            hoverStyle={{ backgroundColor: UI.hover }}
            focusVisibleStyle={focusRing(-2)}
          >
            <View style={{ width: 9, height: 9, borderRadius: 2, backgroundColor: toneAt(tracks(), track()) }} />
            <Text style={{ ...TYPE.small, color: UI.text, numberOfLines: 1 }}>{propTitle(track().prop)}</Text>
            <Text style={{ ...TYPE.small, color: UI.textTertiary, numberOfLines: 1, flex: 1 }}>{track().name}</Text>
            <Text style={{ ...TYPE.small, ...FIGURES, color: UI.textSecondary }}>{readout(valueAtFrame(track().keys, store.frame() - track().start))}</Text>
          </Pressable>
        )}
      </Each>
    </View>
  );
}

export function GraphPlot(props: { tl: Timeline; pointer: Pointer; layout: (height: number) => void }) {
  const { tl, pointer } = props;
  const { store } = tl;
  const tracks = computed(() => graphTracks(tl));
  const focused = computed(() => focusOf(tl, tracks()));
  const views = computed<ReadonlyMap<string, GraphView>>((previous) => (previous !== undefined && tl.dragging() ? previous : new Map(tracks().map((track) => [trackKey(track), trackView(track, graphKind(), tl.fps())]))));
  const plot = computed<Plot>(() => ({ kind: graphKind(), height: tl.laneHeight(), views: views() }));
  const front = () => [...focused(), ...tracks().filter((track) => !focused().includes(track))];
  const grips = computed(() =>
    focused().flatMap((track) =>
      shownHandles(tl, track).flatMap(({ index, side }) => {
        const point = handlePoint(tl, plot(), track, index, side);
        return point === null ? [] : [{ ...point, side, frame: track.start + track.keys[index].frame, key: `${trackKey(track)}/${index}/${side}` }];
      }),
    ),
  );
  const hasKeys = () => store.ui().selectedKeyframes.length > 0;
  const fit = (): void => {
    const own = focused();
    const range = selectedSpan(store) ?? [Math.min(...own.map(({ start, keys }) => start + keys[0].frame)), Math.max(...own.map(({ start, keys }) => start + keys[keys.length - 1].frame))];
    if (Number.isFinite(range[0])) tl.show(rangeView(range[0], range[1], tl.duration(), tl.laneWidth()));
  };
  return (
    <View
      testID="graph"
      focusable={false}
      accessibilityLabel={graphKind() === "value" ? "Value graph" : "Speed graph"}
      style={{ flex: 1, minHeight: 0, position: "relative", overflow: "hidden", backgroundColor: UI.sunken, cursor: tl.cursor() }}
      onLayout={({ bounds }) => props.layout(bounds.size.height)}
      onPressDown={(e) => {
        const at = pointer.press(e, e.position);
        const keys = keysOf(e.modifiers);
        const { dragger } = pointer;
        if (store.tool() === "hand") return dragger.begin(at, panView(tl, at), null, keys);
        const hit = graphHit(tl, plot(), front(), at);
        if (hit.on === "handle") return dragger.begin(at, hit.track.locked ? null : bendCurve(tl, plot(), hit, at), null, keys);
        if (hit.on === "key") {
          const ref = { id: hit.track.id, prop: hit.track.prop, frame: hit.track.keys[hit.index].frame };
          const click = (): void => store.dispatch({ type: "SELECT_KEYFRAMES", keys: [ref], extend: keys.shift || keys.mod });
          return dragger.begin(at, hit.track.locked ? null : moveGraphKeys(tl, plot(), tracks(), hit.track, hit.index, at, keys), click, keys);
        }
        const click = (): void => {
          store.dispatch({ type: "SELECT_KEYFRAMES", keys: hit.on === "curve" ? allKeys(hit.track) : [] });
          if (hit.on === "empty") store.dispatch({ type: "SEEK", frame: Math.round(tl.frameAt(at.x)) });
        };
        dragger.begin(at, marqueeGraph(tl, plot(), tracks(), at, keys), click, keys);
      }}
      onPress={pointer.release}
      onTouchMove={pointer.touchMove}
      onTouchEnd={pointer.release}
      onTouchCancel={pointer.cancel}
      onMouseMove={(e) => {
        pointer.mouseMove(e);
        if (e.pressedButton !== null) return;
        const { on } = graphHit(tl, plot(), front(), e.position);
        tl.cursor.set(store.tool() === "hand" ? "grab" : on === "empty" ? "default" : on === "handle" ? "grab" : "pointer");
      }}
      onMouseUp={pointer.release}
      onWheel={(e) => wheelLanes(tl, e, true)}
      onPinch={(e) => tl.zoomTo(tl.view().span / (1 + e.delta), tl.frameAt(e.position.x))}
      onContextMenu={(e) => popup(hasKeys() ? keyframeMenu(store) : viewMenu(store), e.pagePosition)}
    >
      <Canvas
        testID="graph-curves"
        style={{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0, pointerEvents: "none" }}
        draw={(cx, size) => {
          const now = plot();
          const own = focused();
          const lead = own[0];
          cx.font = "10px sans-serif";
          cx.textBaseline = "middle";
          if (lead !== undefined && own.length === 1) {
            for (const value of valueTicks(now.views.get(trackKey(lead)) ?? { low: 0, high: 1 }, size.height)) {
              const y = Math.round(plotY(now, lead, value));
              cx.fillStyle = value === 0 ? UI.lineStrong : UI.line;
              cx.fillRect(0, y, size.width, 1);
              cx.fillStyle = UI.textTertiary;
              cx.fillText(now.kind === "speed" ? `${readout(value)}/s` : readout(value), LABEL_LEFT, y - 7);
            }
          }
          for (const track of [...front()].reverse()) {
            const strong = own.includes(track);
            const ink = toneAt(tracks(), track);
            cx.globalAlpha = strong ? 1 : 0.3;
            cx.strokeStyle = ink;
            cx.lineWidth = strong ? 1.75 : 1;
            cx.beginPath();
            const from = tl.frameAt(0) - track.start;
            const to = tl.frameAt(size.width) - track.start;
            for (const [frame, value] of curvePoints(track.keys, from, to, CURVE_STEP_PX / tl.px(), now.kind === "speed")) cx.lineTo(tl.x(track.start + frame), plotY(now, track, now.kind === "speed" ? value * tl.fps() : value));
            cx.stroke();
            if (strong) {
              for (const { index, side } of shownHandles(tl, track)) {
                const grip = handlePoint(tl, now, track, index, side);
                if (grip === null) continue;
                const root = keyPoint(tl, now, track, index);
                cx.strokeStyle = UI.textSecondary;
                cx.lineWidth = 1;
                cx.beginPath();
                cx.moveTo(root.x, now.kind === "speed" ? grip.y : root.y);
                cx.lineTo(grip.x, grip.y);
                cx.stroke();
              }
            }
            track.keys.forEach((keyframe, index) => {
              const { x, y } = keyPoint(tl, now, track, index);
              const on = tl.selectedKeys().has(`${track.id}/${track.prop}/${keyframe.frame}`);
              drawDiamond(cx, x, y, 4.5);
              cx.fillStyle = on ? UI.text : ink;
              cx.fill();
              cx.strokeStyle = on ? UI.accent : UI.sunken;
              cx.lineWidth = on ? 2 : 1;
              cx.stroke();
              if (!on) return;
              cx.fillStyle = UI.text;
              cx.fillText(readout(keyframe.value), x + 9, y - 10);
            });
            cx.globalAlpha = 1;
          }
        }}
      />
      <Each of={grips()} key={(grip) => grip.key}>
        {(grip) => (
          <View
            testID={`grip-${grip().key}`}
            accessibilityLabel={`Easing handle ${grip().side === "out" ? "after" : "before"} frame ${grip().frame}`}
            style={{ position: "absolute", left: grip().x - GRIP / 2, top: grip().y - GRIP / 2, width: GRIP, height: GRIP, borderRadius: GRIP / 2, backgroundColor: UI.text, pointerEvents: "none" }}
          />
        )}
      </Each>
      <If when={tracks().length === 0}>
        <View style={{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0, alignItems: "center", justifyContent: "center", pointerEvents: "none" }}>
          <Text style={{ ...TYPE.small, color: UI.textTertiary }}>Select a layer that has keyframes to see its curves.</Text>
        </View>
      </If>
      <View testID="graph-tools" style={toolbar()}>
        <If when={hasKeys()}>
          {QUICK.map(({ title, text, easing }) => (
            <Button tone="ghost" size="sm" label={text} accessibilityLabel={`${title} easing`} onPress={() => setKeyEasing(store, easing)} />
          ))}
          {EASING_PRESETS.map(({ title, easing }) => (
            <CurveChip title={title} easing={easing} onPress={() => setKeyEasing(store, easing)} />
          ))}
          <View style={{ width: 1, height: 14, marginHorizontal: 3, backgroundColor: UI.lineStrong }} />
        </If>
        <Segmented label="Graph" size="sm" options={[{ value: "value", label: "Value" }, { value: "speed", label: "Speed" }]} value={graphKind} onChange={(kind) => graphKind.set(kind)} />
        <IconButton size="sm" icon="fit" label="Fit the curves" onPress={fit} />
      </View>
    </View>
  );
}

function CurveChip(props: { title: string; easing: StudioEasing; onPress: () => void }) {
  const keys = [{ frame: 0, value: 0, easing: props.easing }, { frame: 100, value: 1, easing: "linear" as const }];
  return (
    <Pressable
      accessibilityLabel={`${props.title} easing`}
      tooltip={hint(() => props.title)}
      onPress={props.onPress}
      style={{ width: 24, height: 22, borderRadius: 4, alignItems: "center", justifyContent: "center" }}
      hoverStyle={{ backgroundColor: UI.hover }}
      focusVisibleStyle={focusRing()}
    >
      <Canvas
        style={{ width: 18, height: 18, pointerEvents: "none" }}
        draw={(cx, size) => {
          cx.strokeStyle = UI.textSecondary;
          cx.lineWidth = 1.5;
          cx.beginPath();
          for (let step = 0; step <= 20; step++) cx.lineTo(2 + (step / 20) * (size.width - 4), size.height - 5 - valueAtFrame(keys, step * 5) * (size.height - 10));
          cx.stroke();
        }}
      />
    </Pressable>
  );
}
