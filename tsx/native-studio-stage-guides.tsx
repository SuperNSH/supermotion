import { Canvas, computed, Text, View, type CanvasRenderingContext2D, type ViewStyle } from "nsh";

import { FIGURES, TYPE, UI } from "./native-studio-kit";
import type { StudioStore } from "./native-studio-store";
import { boundsOf, type Box, type StagePlacement } from "./native-studio-stage-geometry";
import { RULER, type StageGestures } from "./native-studio-stage-gestures";
import { guidesOf, placementOf, SAFE_KINDS, selectedOnStage, stageSettings, type SafeKind } from "./native-studio-stage-view";
import { selectionBounds } from "./native-studio-state";

type Insets = { top: number; right: number; bottom: number; left: number };
type SafeZone = { inset: Insets; column: { top: number; right: number } | null };

const CHECK = 8;
const TICKS = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000] as const;
const TICK_ROOM = 48;
const GRID_ROOM = 4;
const NONE: ViewStyle = { pointerEvents: "none" };
const TV = [{ share: 0.035, title: "Action safe" }, { share: 0.05, title: "Title safe" }] as const;

// why: Google's Shorts ad template, Meta's Reels margins and TikTok's In-Feed template, as fractions of a 1080 by 1920 frame.
const SOCIAL: Record<Exclude<SafeKind, "tv">, SafeZone> = {
  shorts: { inset: { top: 288 / 1920, right: 192 / 1080, bottom: 672 / 1920, left: 48 / 1080 }, column: null },
  reels: { inset: { top: 0.14, right: 0.06, bottom: 0.35, left: 0.06 }, column: null },
  tiktok: { inset: { top: 240 / 1920, right: 120 / 1080, bottom: 660 / 1920, left: 120 / 1080 }, column: { top: 840 / 1920, right: 300 / 1080 } },
};

function whole(box: Box): ViewStyle {
  return { position: "absolute", left: 0, top: 0, width: box.width, height: box.height, ...NONE };
}

function clipTo(cx: CanvasRenderingContext2D, at: StagePlacement): void {
  cx.beginPath();
  cx.rect(at.left, at.top, at.width, at.height);
  cx.clip();
}

export function Checkerboard(props: { store: StudioStore }) {
  const box = stageSettings(props.store).box;
  const placed = computed(() => placementOf(props.store));
  return (
    <Canvas
      testID="stage-checkerboard"
      style={whole(box())}
      draw={(cx) => {
        const at = placed();
        const { width, height } = box();
        const [left, top] = [Math.max(0, at.left), Math.max(0, at.top)];
        const [right, bottom] = [Math.min(width, at.left + at.width), Math.min(height, at.top + at.height)];
        if (right <= left || bottom <= top) return;
        clipTo(cx, at);
        cx.fillStyle = UI.checkerLight;
        cx.fillRect(left, top, right - left, bottom - top);
        cx.fillStyle = UI.checkerDark;
        cx.beginPath();
        for (let row = Math.floor((top - at.top) / CHECK); at.top + row * CHECK < bottom; row++) {
          const first = Math.floor((left - at.left) / CHECK);
          for (let column = first + ((first + row) & 1); at.left + column * CHECK < right; column += 2) cx.rect(at.left + column * CHECK, at.top + row * CHECK, CHECK, CHECK);
        }
        cx.fill();
      }}
    />
  );
}

export function GridMarks(props: { store: StudioStore }) {
  const { store } = props;
  const { box, gridSize } = stageSettings(store);
  return (
    <If when={store.ui().grid}>
      {() => (
        <Canvas
          testID="stage-grid"
          style={whole(box())}
          draw={(cx) => {
            const at = placementOf(store);
            const comp = store.comp();
            if (comp === null || !(at.scale > 0)) return;
            const size = gridSize();
            clipTo(cx, at);
            const stops = (extent: number): number[] => {
              if (size === "thirds") return [extent / 3, (extent * 2) / 3];
              const step = size * Math.max(1, Math.ceil(GRID_ROOM / (size * at.scale)));
              return Array.from({ length: Math.max(0, Math.ceil(extent / step) - 1) }, (_, index) => (index + 1) * step);
            };
            cx.beginPath();
            for (const x of stops(comp.width)) {
              cx.moveTo(at.left + x * at.scale, at.top);
              cx.lineTo(at.left + x * at.scale, at.top + at.height);
            }
            for (const y of stops(comp.height)) {
              cx.moveTo(at.left, at.top + y * at.scale);
              cx.lineTo(at.left + at.width, at.top + y * at.scale);
            }
            for (const [color, width] of [["#00000040", 2], ["#ffffff5c", 1]] as const) {
              cx.strokeStyle = color;
              cx.lineWidth = width;
              cx.stroke();
            }
          }}
        />
      )}
    </If>
  );
}

function frameStyle(at: StagePlacement, inset: Insets): ViewStyle {
  return { position: "absolute", left: at.left + at.width * inset.left, top: at.top + at.height * inset.top, width: at.width * (1 - inset.left - inset.right), height: at.height * (1 - inset.top - inset.bottom) };
}

export function SafeMarks(props: { store: StudioStore }) {
  const { store } = props;
  const placed = computed(() => placementOf(store));
  const kind = stageSettings(store).safeKind;
  return (
    <If when={store.ui().safeAreas && placed().scale > 0}>
      {() => (
        <View testID="stage-safe" accessibilityLabel={`Safe areas: ${kind()}`} style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, ...NONE }}>
          {() => {
            const now = kind();
            return now === "tv" ? <TvZones placed={placed} /> : <SocialZones placed={placed} zone={SOCIAL[now]} title={SAFE_KINDS.find((item) => item.kind === now)?.title ?? ""} />;
          }}
        </View>
      )}
    </If>
  );
}

function ZoneName(props: { side: "left" | "right"; above?: boolean; title: string }) {
  return <Text style={{ ...TYPE.micro, fontSize: 9, position: "absolute", [props.side]: 4, top: props.above === true ? -13 : 2, color: "#ffffffb3", textShadow: "0 0 2px #000000", numberOfLines: 1 }}>{props.title}</Text>;
}

function TvZones(props: { placed: () => StagePlacement }) {
  return (
    <>
      {TV.map(({ share, title }) => (
        <View style={{ ...frameStyle(props.placed(), { top: share, right: share, bottom: share, left: share }), borderWidth: 1, borderColor: "#ffffff66", boxShadow: "0 0 0 0.5px #00000059" }}>
          <ZoneName side={title === "Action safe" ? "left" : "right"} above={title === "Action safe"} title={title} />
        </View>
      ))}
    </>
  );
}

function SocialZones(props: { placed: () => StagePlacement; zone: SafeZone; title: string }) {
  const { inset, column } = props.zone;
  const band = (from: { left: number; top: number; right: number; bottom: number }): ViewStyle => {
    const at = props.placed();
    return { position: "absolute", left: at.left + at.width * from.left, top: at.top + at.height * from.top, width: at.width * (from.right - from.left), height: at.height * (from.bottom - from.top), backgroundColor: "#ff3b5c30" };
  };
  const middle = { top: inset.top, bottom: 1 - inset.bottom };
  return (
    <>
      <View style={band({ left: 0, right: 1, top: 0, bottom: inset.top })} />
      <View style={band({ left: 0, right: 1, top: 1 - inset.bottom, bottom: 1 })} />
      <View style={band({ left: 0, right: inset.left, ...middle })} />
      <View style={band({ left: 1 - inset.right, right: 1, ...middle })} />
      {column === null ? null : <View style={band({ left: 1 - column.right, right: 1 - inset.right, top: column.top, bottom: middle.bottom })} />}
      <View style={{ ...frameStyle(props.placed(), inset), borderWidth: 1, borderColor: "#ffffffb3" }}>
        <ZoneName side="left" title={`${props.title}: clear of the interface`} />
      </View>
    </>
  );
}

export function GuideMarks(props: { store: StudioStore; gestures: StageGestures }) {
  const { store, gestures } = props;
  const { box, guidesShown, guidesLocked } = stageSettings(store);
  const placed = computed(() => placementOf(store));
  const guides = computed(() => {
    const { x, y } = guidesShown() ? guidesOf(store) : { x: [], y: [] };
    const ghost = gestures.ghost();
    return [...x.map((at, index) => ({ id: `x-${index}`, axis: "x" as const, at })), ...y.map((at, index) => ({ id: `y-${index}`, axis: "y" as const, at })), ...(ghost === null ? [] : [{ id: "new", ...ghost }])];
  });
  const line = (axis: "x" | "y", at: number): ViewStyle => {
    const { left, top, scale } = placed();
    return axis === "x" ? { left: Math.round(left + at * scale) - 0.5, top: 0, width: 1, height: box().height } : { left: 0, top: Math.round(top + at * scale) - 0.5, width: box().width, height: 1 };
  };
  return (
    <Each of={guides()} key={(guide) => guide.id}>
      {(guide) => <View testID={`guide-${guide().id}`} style={{ position: "absolute", ...line(guide().axis, guide().at), backgroundColor: guidesLocked() ? UI.textTertiary : UI.success, ...NONE }} />}
    </Each>
  );
}

export function tickStep(scale: number): number {
  return TICKS.find((step) => step * scale >= TICK_ROOM) ?? TICKS[TICKS.length - 1];
}

export function Rulers(props: { store: StudioStore; gestures: StageGestures }) {
  const { store, gestures } = props;
  const { box } = stageSettings(store);
  const placed = computed(() => placementOf(store));
  const span = computed(() => (gestures.dragging() === "marquee" ? null : selectionBounds(selectedOnStage(store).map(boundsOf))));
  const strip = (cx: CanvasRenderingContext2D, across: boolean): void => {
    const { left, top, scale } = placed();
    const length = across ? box().width : box().height;
    const origin = across ? left : top;
    cx.fillStyle = UI.panel;
    cx.fillRect(0, 0, across ? length : RULER, across ? RULER : length);
    if (!(scale > 0)) return;
    const held = span();
    if (held !== null) {
      const [from, to] = across ? [held.left, held.right] : [held.top, held.bottom];
      cx.fillStyle = UI.accentSoft;
      if (across) cx.fillRect(origin + from * scale, 0, (to - from) * scale, RULER);
      else cx.fillRect(0, origin + from * scale, RULER, (to - from) * scale);
    }
    const step = tickStep(scale);
    const small = step / (String(step).startsWith("2") ? 4 : 5);
    cx.strokeStyle = UI.textTertiary;
    cx.fillStyle = UI.textSecondary;
    cx.lineWidth = 1;
    cx.font = "9px system-ui";
    cx.textBaseline = "top";
    cx.beginPath();
    const first = Math.floor(-origin / scale / small);
    const last = Math.ceil((length - origin) / scale / small);
    for (let index = first; index <= last; index++) {
      const value = index * small;
      const major = Math.abs(value / step - Math.round(value / step)) < 1e-6;
      const at = Math.round(origin + value * scale) + 0.5;
      const from = major ? 0 : RULER - 4;
      if (across) {
        cx.moveTo(at, from);
        cx.lineTo(at, RULER);
        if (major) cx.fillText(String(Math.round(value)), at + 3, 3);
      } else {
        cx.moveTo(from, at);
        cx.lineTo(RULER, at);
        if (major) {
          cx.save();
          cx.translate(3, at - 3);
          cx.rotate(-Math.PI / 2);
          cx.fillText(String(Math.round(value)), 0, 0);
          cx.restore();
        }
      }
    }
    cx.stroke();
  };
  const pointer = (across: boolean): ViewStyle => {
    const at = gestures.pointer();
    return at === null ? { display: "none" } : across ? { left: at.x - 0.5, top: 0, width: 1, height: RULER } : { left: 0, top: at.y - 0.5, width: RULER, height: 1 };
  };
  return (
    <>
      <Canvas testID="ruler-y" style={{ position: "absolute", left: 0, top: 0, width: RULER, height: box().height, ...NONE }} draw={(cx) => strip(cx, false)} />
      <Canvas testID="ruler-x" style={{ position: "absolute", left: 0, top: 0, width: box().width, height: RULER, ...NONE }} draw={(cx) => strip(cx, true)} />
      <View style={{ position: "absolute", backgroundColor: UI.accent, ...pointer(true), ...NONE }} />
      <View style={{ position: "absolute", backgroundColor: UI.accent, ...pointer(false), ...NONE }} />
      <View style={{ position: "absolute", left: 0, top: 0, width: RULER, height: RULER, backgroundColor: UI.panel, alignItems: "center", justifyContent: "center", ...NONE }}>
        <Text style={{ ...TYPE.micro, ...FIGURES, fontSize: 8, color: UI.textTertiary }}>px</Text>
      </View>
    </>
  );
}
