import { computed, effect, signal, Text, untracked, View, type JSX, type Signal, type ViewStyle } from "nsh";

import { FrameContext, type FrameInfo } from "./host";
import { CueText, MotionText, type MotionTextStyle } from "./motion-text";
import type { PlayerState } from "./player";
import { Ellipse, Path } from "./shapes";
import { isStillLayer, momentOf, placedAt, stillBounds, type Box } from "./native-studio-stage-geometry";
import { DropShadows, LookBox, needsLook } from "./native-studio-stage-mask";
import { StageImage, StageVideo } from "./native-studio-stage-media";
import {
  arrowPath,
  badgeItemAlign,
  blendStyle,
  boxEffects,
  boxShadowCss,
  dropShadowStyle,
  edgeClip,
  fillStyle,
  filterStyle,
  imageBoxStyle,
  insetShadowStyle,
  lineBarStyle,
  lineStyle,
  outlineOf,
  outlineOfText,
  overlayTransform,
  paintOf,
  percentages,
  radiusStyle,
  shadowCss,
  shapeKey,
  shapePath,
  stepOf,
  textStyle,
  VERTICAL,
} from "./native-studio-stage-style";
import { CENTRE, isCentre, isVisual, layerAtFrame, ownShadow, type PlacedLayer, type StudioBoxStyle, type StudioLayer, type StudioTextStyle } from "./native-studio-state";

export type StageComp = Box & { fps: number };
export type LayerScene = { layers: () => StudioLayer[]; size: () => StageComp | null; player: PlayerState; frame: () => number; editing: () => string | null; audible: (layer: StudioLayer) => boolean; measured?: (src: string, size: Box) => void; unread?: (id: string) => () => void };

type Tree = ReadonlyMap<string | null, StudioLayer[]>;
type Look = { source: StudioLayer; layer: StudioLayer; key: string };

const FULL: ViewStyle = { width: "100%", height: "100%" };
const PREROLL_SECONDS = 1.5;

function SolidShape(props: { layer: () => StudioLayer; children: (key: string) => JSX.Element }) {
  return (
    <Each of={[shapeKey(props.layer())]} key={(key) => key}>
      {(key) => (
        <View testID={`shape-mount-${key()}`} accessibilityLabel={`mount ${key()}`} style={FULL}>
          {props.children(key())}
        </View>
      )}
    </Each>
  );
}

export function OverlayBody(props: { layer: StudioLayer; local?: () => number; active?: () => boolean; scene?: LayerScene; children?: JSX.Element }) {
  const layer = () => props.layer;
  const kind = untracked(layer).kind;
  if (kind === "group") return <>{props.children}</>;
  const text = () => layer().text as StudioTextStyle;
  const box = () => layer().box as StudioBoxStyle;
  const measured = (size: Box): void => props.scene?.measured?.(layer().src ?? "", size);
  const unread = () => props.scene?.unread?.(layer().id) ?? (() => {});
  const hidden = (): ViewStyle => (props.scene?.editing() === layer().id ? { opacity: 0 } : {});
  if (kind === "video") {
    const videos = () => (props.scene !== undefined && props.local !== undefined ? [{ scene: props.scene, local: props.local, src: layer().src ?? "" }] : []);
    return (
      <Each of={videos()} key={(item) => item.src}>
        {(item) => (
          <View testID={`overlay-video-${layer().id}`} style={imageBoxStyle(layer())}>
            <StageVideo layer={layer} measured={measured} unread={unread} playhead={{ local: item().local, fps: () => item().scene.size()?.fps ?? 30, player: item().scene.player, audible: () => item().scene.audible(layer()), active: props.active ?? (() => true) }} />
            <InsetShadow layer={layer} />
          </View>
        )}
      </Each>
    );
  }
  if (kind === "image") {
    return (
      <View testID={`overlay-image-${layer().id}`} style={imageBoxStyle(layer())}>
        <Each of={[layer().src ?? ""]} key={(src) => src}>{() => <StageImage layer={layer} measured={measured} unread={unread} />}</Each>
        <InsetShadow layer={layer} />
      </View>
    );
  }
  if (kind === "caption") {
    const textWidth = (): number => Math.min(layer().width, text().maxWidth ?? layer().width);
    const textShadow = () => {
      const shadow = ownShadow(layer());
      return shadow === null ? undefined : shadowCss(shadow);
    };
    const wrapped = (): MotionTextStyle => ({ ...(textStyle(text(), textShadow(), text().align) as MotionTextStyle), width: textWidth() });
    return (
      <View testID={`overlay-caption-${layer().id}`} style={hidden()}>
        <CueText cues={layer().caption?.cues ?? []} mode={layer().caption?.style} activeColor={layer().caption?.activeColor} style={wrapped()} outline={outlineOfText(layer())} />
      </View>
    );
  }
  if (kind === "text") {
    const textShadow = () => {
      const shadow = ownShadow(layer());
      return shadow === null ? undefined : shadowCss(shadow);
    };
    const styledText = () => outlineOfText(layer()) !== undefined || layer().textAnimation !== null;
    const textWidth = (): number => Math.min(layer().width, text().maxWidth ?? layer().width);
    const wrapped = (): MotionTextStyle => ({ ...(textStyle(text(), textShadow(), text().align) as MotionTextStyle), width: textWidth() });
    return (
      <If
        when={styledText()}
        else={
          <Text testID={`overlay-text-${layer().id}`} style={{ width: text().maxWidth === null ? "100%" : textWidth(), textAlignVertical: "top", ...textStyle(text(), textShadow(), text().align), ...hidden() }}>
            {text().text}
          </Text>
        }
      >
        {() => (
          <View testID={`overlay-text-${layer().id}`} style={hidden()}>
            <MotionText style={wrapped()} outline={outlineOfText(layer())} enter={stepOf(layer().textAnimation?.in)} leave={stepOf(layer().textAnimation?.out)} durationInFrames={layer().duration}>
              {text().text}
            </MotionText>
          </View>
        )}
      </If>
    );
  }
  if (kind === "badge") {
    return (
      <View
        testID={`overlay-badge-${layer().id}`}
        style={{
          minWidth: layer().width,
          minHeight: layer().height,
          ...fillStyle(box()),
          ...outlineOf(box()),
          ...radiusStyle(layer()),
          padding: layer().padding ?? 0,
          maxWidth: text().maxWidth ?? undefined,
          boxShadow: boxShadowCss(layer().shadows),
          ...boxEffects(layer()),
          alignItems: badgeItemAlign(text().align),
          justifyContent: "center",
        }}
      >
        <Text testID={`overlay-badge-label-${layer().id}`} style={{ ...textStyle(text(), undefined, text().align), flexShrink: 0, ...hidden() }}>
          {text().text}
        </Text>
      </View>
    );
  }
  const shape = () => layer().shape ?? "rect";
  const line = () => lineStyle(box());
  const dropShadow = (): ViewStyle => dropShadowStyle(layer());
  return (
    <>
      <If when={shape() === "rect"}>
        {() => <View testID={`shape-${layer().id}`} style={{ ...FULL, ...fillStyle(box()), ...outlineOf(box()), ...radiusStyle(layer()), boxShadow: boxShadowCss(layer().shadows), ...boxEffects(layer()) }} />}
      </If>
      <If when={shape() === "ellipse"}>
        {() => <SolidShape layer={layer}>{() => <Ellipse cx={layer().width / 2} cy={layer().height / 2} radiusX={layer().width / 2} radiusY={layer().height / 2} {...paintOf(box())} style={dropShadow()} />}</SolidShape>}
      </If>
      <If when={shape() === "line"}>{() => <View testID={`line-${layer().id}`} style={lineBarStyle(layer())} />}</If>
      <If when={shape() === "arrow"}>
        {() => <Path d={arrowPath(layer().width, layer().height, layer().headLength, layer().headAngle)} stroke={line().color} strokeWidth={line().width} cap="round" join="round" fill="none" style={dropShadow()} />}
      </If>
      <If when={shape() === "triangle" || shape() === "star"}>
        {() => <SolidShape layer={layer}>{() => <Path d={shapePath(layer())} {...paintOf(box())} style={dropShadow()} />}</SolidShape>}
      </If>
    </>
  );
}

function InsetShadow(props: { layer: () => StudioLayer }) {
  return <If when={insetShadowStyle(props.layer())}>{(style) => <View testID={`overlay-inset-${props.layer().id}`} style={style()} />}</If>;
}

function Wrapped(props: { testID: string; style: () => ViewStyle | undefined; children: JSX.Element }) {
  return (
    <If when={props.style() !== undefined} else={props.children}>
      {() => (
        <View testID={props.testID} style={{ ...FULL, ...props.style() }}>
          {props.children}
        </View>
      )}
    </If>
  );
}

function samePlace(a: PlacedLayer | null, b: PlacedLayer | null): boolean {
  if (a === null || b === null) return a === b;
  return (Object.keys(b) as (keyof PlacedLayer)[]).every((key) => key === "local" || a[key] === b[key]);
}

function childrenByParent(layers: readonly StudioLayer[]): Tree {
  const out = new Map<string | null, StudioLayer[]>();
  for (const layer of layers) {
    if (!isVisual(layer.kind)) continue;
    const list = out.get(layer.parent);
    if (list === undefined) out.set(layer.parent, [layer]);
    else list.push(layer);
  }
  return out;
}

const EMPTY: StudioLayer[] = [];

export function OverlayLayers(props: { scene: LayerScene }) {
  const tree = computed(() => childrenByParent(props.scene.layers()));
  return <OverlayRows scene={props.scene} tree={tree} parent={null} frame={props.scene.frame} captured={false} />;
}

type Clock = { frame: () => number; wakes: Map<string, Signal<number>> };

function wakeOf({ wakes }: Clock, id: string): Signal<number> {
  let wake = wakes.get(id);
  if (wake === undefined) wakes.set(id, (wake = signal(Number.NaN)));
  return wake;
}

type StillItem = { wake: Signal<number>; from: number; settled: number; leaves: number; end: number };
type WakeEdge = { frame: number; item: StillItem };
type WakeSchedule = { dynamic: { wake: Signal<number>; layer: StudioLayer }[]; still: StillItem[]; fading: StillItem[]; edges: WakeEdge[] };

function stillMoment(item: StillItem, now: number): number {
  const local = now - item.from;
  if (local < 0) return Number.NEGATIVE_INFINITY;
  if (now >= item.end) return Number.POSITIVE_INFINITY;
  return now < item.settled || now >= item.leaves ? local : item.settled - item.from;
}

function firstEdgeAfter(edges: readonly WakeEdge[], frame: number): number {
  let low = 0;
  let high = edges.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (edges[mid].frame <= frame) low = mid + 1;
    else high = mid;
  }
  return low;
}

function OverlayRows(props: { scene: LayerScene; tree: () => Tree; parent: string | null; frame: () => number; captured: boolean }) {
  const { scene } = props;
  const rows = computed(() => props.tree().get(props.parent) ?? EMPTY);
  const clock: Clock = { frame: props.frame, wakes: new Map() };
  const schedule = computed<WakeSchedule>(() => {
    const layers = rows();
    const keep = new Set<string>();
    const dynamic: WakeSchedule["dynamic"] = [];
    const still: StillItem[] = [];
    const fading: StillItem[] = [];
    const edges: WakeEdge[] = [];
    for (const layer of layers) {
      keep.add(layer.id);
      const wake = wakeOf(clock, layer.id);
      if (!isStillLayer(layer)) {
        dynamic.push({ wake, layer });
        continue;
      }
      const item: StillItem = { wake, ...stillBounds(layer) };
      still.push(item);
      edges.push({ frame: item.from, item }, { frame: item.end, item });
      if (item.settled > item.from) edges.push({ frame: item.settled, item });
      if (item.leaves < item.end) edges.push({ frame: item.leaves, item });
      if (item.settled > item.from || item.leaves < item.end) fading.push(item);
    }
    for (const id of clock.wakes.keys()) if (!keep.has(id)) clock.wakes.delete(id);
    edges.sort((a, b) => a.frame - b.frame);
    return { dynamic, still, fading, edges };
  });
  let lastPlan: WakeSchedule | null = null;
  let lastFrame = Number.NaN;
  effect(() => {
    const plan = schedule();
    const now = props.frame();
    const preroll = PREROLL_SECONDS * (scene.size()?.fps ?? 30);
    for (const entry of plan.dynamic) entry.wake.set(momentOf(entry.layer, now - entry.layer.from, preroll));
    if (plan !== lastPlan || Number.isNaN(lastFrame)) {
      for (const item of plan.still) item.wake.set(stillMoment(item, now));
    } else if (now !== lastFrame) {
      const lo = Math.min(lastFrame, now);
      const hi = Math.max(lastFrame, now);
      for (const item of plan.fading) {
        if ((item.settled > item.from && hi >= item.from && lo <= item.settled) || (item.leaves < item.end && hi >= item.leaves && lo <= item.end)) {
          item.wake.set(stillMoment(item, now));
        }
      }
      for (let index = firstEdgeAfter(plan.edges, lo); index < plan.edges.length && plan.edges[index].frame <= hi; index++) {
        const { item } = plan.edges[index];
        item.wake.set(stillMoment(item, now));
      }
    }
    lastPlan = plan;
    lastFrame = now;
  });
  return (
    <Each of={rows()} key={(layer) => layer.id}>
      {(layer) => <OverlayRow scene={scene} tree={props.tree} layer={layer} clock={clock} captured={props.captured} />}
    </Each>
  );
}

export const rowRenders = { rows: 0, places: 0 };

function OverlayRow(props: { scene: LayerScene; tree: () => Tree; layer: () => StudioLayer; clock: Clock; captured: boolean }) {
  rowRenders.rows += 1;
  const { scene } = props;
  const layer = () => props.layer();
  const wake = wakeOf(props.clock, untracked(layer).id);
  const frame = (): number => {
    wake();
    return untracked(props.clock.frame);
  };
  const local = () => frame() - layer().from;
  const placed = computed<PlacedLayer | null>((previous) => {
    const size = scene.size();
    const next = size === null ? null : placedAt(layer(), frame(), size);
    if (previous !== undefined && samePlace(previous, next)) return previous;
    rowRenders.places += 1;
    return next;
  });
  const waiting = computed(() => {
    const fps = scene.size()?.fps ?? 30;
    return layer().kind === "video" && layer().visible && placed() === null && local() < 0 && local() >= -PREROLL_SECONDS * fps;
  });
  const mounted = computed(() => placed() !== null || waiting());
  const inside = computed(() => Math.min(Math.max(local(), 0), layer().duration - 1));
  return <If when={mounted()}>{() => <OverlayFrame scene={scene} tree={props.tree} layer={layer} local={inside} placed={placed} captured={props.captured} />}</If>;
}

const RESTING: PlacedLayer = { local: 0, left: 0, top: 0, width: 1, height: 1, rotation: 0, scale: 1, scaleX: 1, scaleY: 1, anchor: CENTRE, opacity: 0, blur: 0, wipe: null, iris: null };

function OverlayFrame(props: { scene: LayerScene; tree: () => Tree; layer: () => StudioLayer; local: () => number; placed: () => PlacedLayer | null; captured: boolean }) {
  const { scene } = props;
  const layer = () => props.layer();
  const p = (): PlacedLayer => props.placed() ?? { ...RESTING, width: layer().width, height: layer().height, anchor: layer().anchor };
  const look = computed<Look>((previous) => {
    const shown = layerAtFrame(layer(), props.local());
    if (shown === layer()) return { source: shown, layer: shown, key: "" };
    const key = JSON.stringify([shown.text, shown.box, shown.framing, shown.filters, shown.mask, shown.blur, shown.backdropBlur, shown.width, shown.height, shown.padding]);
    return previous !== undefined && previous.source === layer() && previous.key === key ? previous : { source: layer(), layer: shown, key };
  });
  const shown = () => look().layer;
  const kind = untracked(layer).kind;
  const shadowless = computed(() => (shown().shadows.every(({ inset }) => inset) ? shown() : { ...shown(), shadows: shown().shadows.filter(({ inset }) => inset) }));
  const video = kind === "video" || kind === "group" ? computed(() => hasVideo(props.tree(), layer())) : () => false;
  const info: FrameInfo = { frame: props.local, start: 0, end: Infinity, rate: 1, trimBefore: 0, toAbsolute: (frame) => frame, looped: false, nonAffine: true };
  const badge = kind === "badge";
  const align = () => (badge ? "center" : VERTICAL[layer().text?.verticalAlign ?? "middle"]);
  const blur = () => shown().blur + p().blur;
  const boxed = computed(() => needsLook(shown(), blur(), props.captured));
  const hasClips = computed(() => clips(layer().transitionIn) || clips(layer().transitionOut));
  const looked = computed(() => hasClips() || boxed());
  const clip = (edge: "in" | "out") => (): ViewStyle | undefined => {
    const path = props.placed() === null ? undefined : edgeClip(layer(), { ...p(), local: props.local() }, edge);
    return path === undefined ? undefined : { clipPath: path, justifyContent: align() };
  };
  const body = (captured: boolean) => (
    <FrameContext.Provider value={info}>
      <OverlayBody layer={captured ? shadowless() : shown()} local={props.local} active={() => props.placed() !== null} scene={scene}>
        {kind === "group" ? <OverlayRows scene={scene} tree={props.tree} parent={layer().id} frame={props.local} captured={captured} /> : undefined}
      </OverlayBody>
    </FrameContext.Provider>
  );
  const plain = () => (
    <DropShadows layer={shown} align={align}>
      {body(props.captured)}
    </DropShadows>
  );
  const inner = () => (
    <If when={looked()} else={plain()}>
      {() => (
        <LookBox layer={shown} placed={p} hasVideo={video} captured={props.captured} align={align}>
          {body}
        </LookBox>
      )}
    </If>
  );
  const sized = () => !badge || boxed();
  return (
    <View
      testID={`overlay-${layer().id}`}
      accessibilityLabel={`Overlay ${layer().name}`}
      role="button"
      style={{
        position: "absolute",
        left: p().left,
        top: p().top,
        ...(sized() ? { width: p().width, height: p().height } : {}),
        opacity: p().opacity,
        transform: overlayTransform(p()),
        transformOrigin: isCentre(p().anchor) ? "center" : percentages(p().anchor),
        ...(looked() ? {} : filterStyle(shown(), blur())),
        ...blendStyle(shown()),
        justifyContent: align(),
        pointerEvents: "none",
      }}
    >
      <If when={hasClips()} else={inner()}>
        {() => (
          <Wrapped testID={`overlay-clip-in-${layer().id}`} style={clip("in")}>
            <Wrapped testID={`overlay-clip-out-${layer().id}`} style={clip("out")}>
              {inner()}
            </Wrapped>
          </Wrapped>
        )}
      </If>
    </View>
  );
}

function clips(transition: StudioLayer["transitionIn"]): boolean {
  return transition?.kind === "wipe" || transition?.kind === "circleIris";
}

function hasVideo(tree: Tree, layer: StudioLayer): boolean {
  return layer.kind === "video" || (layer.kind === "group" && (tree.get(layer.id) ?? EMPTY).some((child) => hasVideo(tree, child)));
}
