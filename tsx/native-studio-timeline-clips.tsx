import { Canvas, Text, View, cleanup, computed, effect, untracked, type ViewStyle } from "nsh";

import { baseValue, type StudioLayer } from "./native-studio-model";
import { trackOf } from "./native-studio-reducer";
import { clipAsks, drawClip, drawDiamond, toneOf, type Shown } from "./native-studio-timeline-art";
import { CLIP_HEAD, STRETCH_BAND, clipBands, fadeX, fadeY, hasFadeHandles, hasTransitionHandles, hasVolumeLine, selectedFramesOf, soundIn, transitionPx, volumeY } from "./native-studio-timeline-hit";
import { gainText } from "./native-studio-timeline-math";
import { missingFile } from "./native-studio-timeline-media";
import type { Timeline } from "./native-studio-timeline-model";
import { animatedProps, type LayerRow, type PropRow, type Row, type SequenceRow } from "./native-studio-timeline-rows";
import { FIGURES, TRACKS, TYPE, UI } from "./native-studio-kit";

const FILL: ViewStyle = { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 };
const EDGE_WIDTH = 6;
const GRIP = 8;
const KEY = 5;
const NAME_LEFT = 8;
const HIDDEN_OPACITY = 0.38;

export function LaneRow(props: { tl: Timeline; row: () => Row }) {
  const { tl, row } = props;
  const kind = row().kind;
  return (
    <View style={{ position: "absolute", left: 0, right: 0, top: row().top, height: row().height, backgroundColor: kind === "prop" ? UI.base : UI.sunken, overflow: "hidden" }}>
      {kind === "layer" ? <LayerLane tl={tl} row={row as () => LayerRow} /> : null}
      {kind === "prop" ? <PropLane tl={tl} row={row as () => PropRow} /> : null}
      {kind === "sequence" ? <SequenceBar tl={tl} row={row as () => SequenceRow} /> : null}
      {kind === "comp" ? <CompBar tl={tl} /> : null}
    </View>
  );
}

function clipLabel(layer: StudioLayer): string {
  if (layer.kind === "text" || layer.kind === "badge") return layer.text?.text.replace(/\s+/g, " ") ?? layer.name;
  return layer.src?.split("/").at(-1) ?? layer.name;
}

function keyframeLabel(layer: StudioLayer): string {
  const parts = animatedProps(layer).map((prop) => `${prop} ${trackOf(layer, prop).length}`);
  return parts.length === 0 ? `No keyframes on ${layer.name}` : `Keyframes of ${layer.name}: ${parts.join(", ")}`;
}

function LayerLane(props: { tl: Timeline; row: () => LayerRow }) {
  const { tl, row } = props;
  const layer = () => row().layer;
  const left = () => tl.x(row().origin + layer().from);
  const width = () => Math.max(2, layer().duration * tl.px());
  const selected = () => tl.selectedIds().has(layer().id);
  const active = () => selected() || tl.hovered() === layer().id;
  const colors = () => TRACKS[toneOf(layer())];
  const shown = computed<Shown>((previous) => {
    const offset = Math.max(0, -left());
    const next = { offset, width: Math.max(0, Math.min(width(), tl.laneWidth() - left()) - offset) };
    return previous !== undefined && previous.offset === next.offset && previous.width === next.width ? previous : next;
  });
  const kind = untracked(layer).kind;
  const asks = kind === "video" || kind === "audio" || kind === "image" ? computed(() => clipAsks(tl, row(), shown())) : () => ({ film: null, peaks: [] });
  if (kind === "video" || kind === "audio" || kind === "image") {
    const owner = {};
    effect(() => {
      const { film, peaks } = asks();
      const path = layer().src;
      if (path !== null) tl.strips.want(owner, [...(film === null ? [] : film.chunks.map((chunk) => tl.strips.filmAsk(path, chunk, film.height))), ...peaks.map((chunk) => tl.strips.peakAsk(path, chunk))]);
    });
    cleanup(() => tl.strips.want(owner, []));
  }
  const missing = () => {
    const { src, media, kind } = layer();
    if (src === null || (media === null && kind !== "image")) return false;
    const info = tl.strips.info(src);
    return info.status === "failed" && info.code === missingFile;
  };
  return (
    <View testID={`lane-${layer().id}`} style={{ ...FILL, backgroundColor: selected() ? UI.raised : UI.sunken }}>
      <View
        testID={`clip-${layer().id}`}
        accessibilityLabel={`Layer ${layer().name}`}
        accessibilityState={{ selected: selected() }}
        style={{ position: "absolute", left: left(), width: width(), top: 0, bottom: 0, borderRadius: 3, overflow: "hidden", backgroundColor: active() ? colors().fillHover : colors().fill, opacity: row().hidden ? HIDDEN_OPACITY : 1 }}
      >
        <Canvas testID={`keyframes-${layer().id}`} accessibilityLabel={keyframeLabel(layer())} style={{ position: "absolute", left: shown().offset, width: shown().width, top: 0, bottom: 0, pointerEvents: "none" }} draw={(cx) => drawClip(cx, tl, row(), shown(), asks(), active())} />
        <View style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: 3, backgroundColor: colors().line, pointerEvents: "none" }} />
        <ClipName tl={tl} row={row} offset={() => shown().offset} missing={missing} />
        <If when={layer().transitionIn !== null || layer().transitionOut !== null}>
          <>
            <Transition layer={layer} edge="in" px={tl.px} />
            <Transition layer={layer} edge="out" px={tl.px} />
          </>
        </If>
        <If when={active() && !row().locked}>
          <ClipHandles tl={tl} row={row} width={width} shown={shown} />
        </If>
        <ClipEdge id={layer().id} edge="start" on={selected} />
        <ClipEdge id={layer().id} edge="end" on={selected} />
        <If when={selected()}>
          <View testID={`clip-${layer().id}-ring`} style={{ ...FILL, borderWidth: 1.5, borderColor: UI.text, borderRadius: 3, pointerEvents: "none" }} />
        </If>
        <If when={missing()}>
          <View testID={`missing-${layer().id}`} style={{ ...FILL, borderWidth: 1, borderColor: UI.danger, borderRadius: 3, pointerEvents: "none" }} />
        </If>
      </View>
    </View>
  );
}

function ClipName(props: { tl: Timeline; row: () => LayerRow; offset: () => number; missing: () => boolean }) {
  const layer = () => props.row().layer;
  const rate = () => layer().media?.rate ?? 1;
  const badges = (): string[] => [...(props.missing() ? ["Missing"] : []), ...(rate() === 1 ? [] : [`${Math.round(rate() * 100) / 100}×`]), ...(layer().media?.reverse === true ? ["Reverse"] : []), ...(layer().media?.loop === true ? ["Loop"] : []), ...(layer().media?.muted === true ? ["Muted"] : [])];
  const compact = () => props.row().height < 30;
  return (
    <View style={{ position: "absolute", left: NAME_LEFT + props.offset(), right: 6, top: compact() ? 5 : 1, height: 14, flexDirection: "row", alignItems: "center", gap: 6, pointerEvents: "none", overflow: "hidden" }}>
      <Text style={{ ...TYPE.micro, color: TRACKS[toneOf(layer())].text, numberOfLines: 1, flexShrink: 1 }}>{layer().kind === "caption" && compact() ? "" : clipLabel(layer())}</Text>
      {badges().map((badge) => (
        <View style={{ height: 12, paddingHorizontal: 4, borderRadius: 3, backgroundColor: badge === "Missing" ? UI.danger : `${UI.sunken}b3`, justifyContent: "center", flexShrink: 0 }}>
          <Text style={{ fontSize: 9, lineHeight: 11, fontWeight: 600, ...FIGURES, color: badge === "Missing" ? UI.sunken : UI.text }}>{badge}</Text>
        </View>
      ))}
    </View>
  );
}

function ClipHandles(props: { tl: Timeline; row: () => LayerRow; width: () => number; shown: () => Shown }) {
  const { tl, row, width } = props;
  const layer = () => row().layer;
  const wave = () => clipBands(layer(), row().height, soundIn(tl, layer())).wave;
  const edges = ["in", "out"] as const;
  const from = (edge: "in" | "out", away: number): number => (edge === "in" ? away : width() - away);
  const faded = (edge: "in" | "out"): number => (edge === "in" ? layer().media?.fadeIn : layer().media?.fadeOut) ?? 0;
  return (
    <>
      <If when={hasFadeHandles(width()) ? wave() : null}>
        {(band) => edges.map((edge) => (
          <View
            testID={`fade-${edge}-${layer().id}`}
            accessibilityLabel={`Fade ${edge} ${faded(edge)} frames`}
            style={{ position: "absolute", left: from(edge, fadeX(faded(edge), tl.px(), width())) - GRIP / 2, top: fadeY(band()) - GRIP / 2, width: GRIP, height: GRIP, borderRadius: GRIP / 2, borderWidth: 1, borderColor: TRACKS[toneOf(layer())].fill, backgroundColor: UI.text, pointerEvents: "none" }}
          />
        ))}
      </If>
      <If when={hasVolumeLine(layer(), row().height, clipBands(layer(), row().height, soundIn(tl, layer()))) ? wave() : null}>
        {(band) => (
          <View
            testID={`volume-${layer().id}`}
            accessibilityLabel={`Volume ${gainText(baseValue(layer(), "volume"))}`}
            style={{ position: "absolute", left: props.shown().offset + props.shown().width / 2 - GRIP, top: volumeY(band(), baseValue(layer(), "volume")) - 1.5, width: GRIP * 2, height: 3, borderRadius: 1.5, backgroundColor: UI.text, pointerEvents: "none" }}
          />
        )}
      </If>
      {edges.map((edge) => (
        <If when={hasTransitionHandles(row().height) ? transitionPx(layer(), edge, tl.px()) : null}>
          {(reach) => <View testID={`transition-${edge}-${layer().id}-grip`} style={{ position: "absolute", left: from(edge, reach().far) - 1.5, top: 2, width: 3, height: CLIP_HEAD - 5, borderRadius: 1.5, backgroundColor: UI.text, pointerEvents: "none" }} />}
        </If>
      ))}
    </>
  );
}

function ClipEdge(props: { id: string; edge: "start" | "end"; on: () => boolean }) {
  const side = props.edge === "start" ? { left: 0 } : { right: 0 };
  return (
    <View testID={`clip-${props.id}-${props.edge}`} style={{ position: "absolute", top: 0, bottom: 0, width: EDGE_WIDTH, maxWidth: "25%", ...side, justifyContent: "center", alignItems: "center", backgroundColor: props.on() ? UI.text : "transparent", pointerEvents: "none" }}>
      <If when={props.on()}>
        <View style={{ width: 1.5, height: 10, borderRadius: 1, backgroundColor: UI.sunken }} />
      </If>
    </View>
  );
}

function Transition(props: { layer: () => StudioLayer; edge: "in" | "out"; px: () => number }) {
  const transition = () => (props.edge === "in" ? props.layer().transitionIn : props.layer().transitionOut);
  const reach = () => transitionPx(props.layer(), props.edge, props.px()) ?? { near: 0, far: 0 };
  return (
    <If when={transition()}>
      {(now) => (
        <View
          testID={`transition-${props.edge}-${props.layer().id}`}
          accessibilityLabel={`Transition ${props.edge} ${now().kind} ${now().duration}f${now().delay === 0 ? "" : ` after ${now().delay}f`}`}
          style={{ position: "absolute", top: 0, bottom: 0, width: reach().far - reach().near, ...(props.edge === "in" ? { left: reach().near } : { right: reach().near }), pointerEvents: "none" }}
        />
      )}
    </If>
  );
}

function PropLane(props: { tl: Timeline; row: () => PropRow }) {
  const { tl, row } = props;
  return (
    <>
      <Canvas
        testID={`keys-${row().layer.id}-${row().prop}`}
        accessibilityLabel={`${row().prop} keyframes of ${row().layer.name}: ${trackOf(row().layer, row().prop).map(({ frame }) => frame).join(", ")}`}
        style={{ ...FILL, pointerEvents: "none" }}
        draw={(cx, size) => {
          const { layer, prop, origin, locked } = row();
          const start = origin + layer.from;
          const keys = trackOf(layer, prop);
          const chosen = tl.selectedKeys();
          const middle = size.height / 2 + 1;
          const clipLeft = tl.x(start);
          cx.fillStyle = `${TRACKS[toneOf(layer)].fill}80`;
          cx.fillRect(clipLeft, 0, layer.duration * tl.px(), size.height);
          if (keys.length > 1) {
            cx.fillStyle = `${UI.keyframe}66`;
            cx.fillRect(tl.x(start + keys[0].frame), middle - 0.75, (keys[keys.length - 1].frame - keys[0].frame) * tl.px(), 1.5);
          }
          for (const { frame, value, easing } of keys) {
            const x = tl.x(start + frame);
            if (x < -KEY * 2 || x > size.width + KEY * 2) continue;
            const on = chosen.has(`${layer.id}/${prop}/${frame}`);
            if (easing === "hold") {
              cx.beginPath();
              cx.rect(x - KEY + 1, middle - KEY + 1, KEY * 2 - 2, KEY * 2 - 2);
            } else drawDiamond(cx, x, middle, KEY);
            cx.globalAlpha = locked ? 0.5 : 1;
            cx.fillStyle = typeof value === "string" ? value : on ? UI.text : UI.keyframe;
            cx.fill();
            cx.strokeStyle = on ? UI.accent : UI.sunken;
            cx.lineWidth = on ? 2 : 1;
            cx.stroke();
            cx.globalAlpha = 1;
          }
        }}
      />
      <StretchBar tl={tl} row={row} />
    </>
  );
}

function StretchBar(props: { tl: Timeline; row: () => PropRow }) {
  const { tl, row } = props;
  const reach = () => {
    const frames = selectedFramesOf(tl, row().layer.id, row().prop);
    if (frames.length < 2) return null;
    const start = row().origin + row().layer.from;
    return { left: tl.x(start + frames[0]), right: tl.x(start + frames[frames.length - 1]) };
  };
  return (
    <If when={reach()}>
      {(now) => (
        <>
          <View style={{ position: "absolute", left: now().left, width: now().right - now().left, top: STRETCH_BAND / 2 - 1, height: 2, backgroundColor: `${UI.accent}80`, pointerEvents: "none" }} />
          {(["left", "right"] as const).map((side) => (
            <View testID={`stretch-${side}-${row().layer.id}-${row().prop}`} accessibilityLabel={`Stretch the keyframes from the ${side}`} style={{ position: "absolute", left: now()[side] - 1.5, width: 3, top: 0, height: STRETCH_BAND, backgroundColor: UI.accent, pointerEvents: "none" }} />
          ))}
        </>
      )}
    </If>
  );
}

function baseClip(): ViewStyle {
  return { position: "absolute", top: 2, bottom: 2, borderRadius: 3, paddingHorizontal: 8, justifyContent: "center", overflow: "hidden", backgroundColor: TRACKS.slate.fill };
}

function SequenceBar(props: { tl: Timeline; row: () => SequenceRow }) {
  const { tl, row } = props;
  const from = () => row().sequence.from;
  const end = () => row().sequence.end ?? tl.duration();
  const name = () => row().sequence.name ?? `Sequence ${row().index + 1}`;
  return (
    <View accessibilityLabel={`Sequence ${name()}`} style={{ ...baseClip(), left: tl.x(from()), width: Math.max(2, (end() - from()) * tl.px()) }}>
      <Text style={{ ...TYPE.micro, color: TRACKS.slate.text, numberOfLines: 1 }}>{name()}</Text>
    </View>
  );
}

function CompBar(props: { tl: Timeline }) {
  const { tl } = props;
  return (
    <View accessibilityLabel="Composition track" style={{ ...baseClip(), left: tl.x(0), width: tl.duration() * tl.px() }}>
      <Text style={{ ...TYPE.micro, color: TRACKS.slate.text, numberOfLines: 1 }}>{`${tl.store.comp()?.id ?? ""} · ${tl.duration()} frames`}</Text>
    </View>
  );
}
