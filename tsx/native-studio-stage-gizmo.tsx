import { Canvas, computed, Image, Text, View, type ViewStyle } from "nsh";

import { FIGURES, RADIUS, TRACKS, TYPE, UI } from "./native-studio-kit";
import type { StudioStore } from "./native-studio-store";
import { gripCursor, gripPoint, quadOf, ROTATE_OFFSET, stageLayer, type Grip, type Point, type StageLayer } from "./native-studio-stage-geometry";
import type { StageGestures } from "./native-studio-stage-gestures";
import { featherDot, gripTarget, handlesOf, radiusDots, shownPath, wholePicture, type GripTarget } from "./native-studio-stage-marks";
import type { SnapLabel, SnapLine } from "./native-studio-stage-snap";
import { placementOf, selectedOnStage, stageSettings } from "./native-studio-stage-view";
import { applyAffine, DEFAULT_MASK, layerById, lockedIn, type LayerBounds } from "./native-studio-state";

const HANDLE_SIZE = 8;
const ROTATE_SIZE = 10;
const DOT_SIZE = 8;
const LOCK_BADGE = 14;
const LINE = 1.5;
const NONE: ViewStyle = { pointerEvents: "none" };

type Screen = { at: (point: Point) => Point; scale: () => number };

function useScreen(store: StudioStore): Screen {
  const placement = computed(() => placementOf(store));
  return {
    at: (point) => {
      const { left, top, scale } = placement();
      return { x: left + point.x * scale, y: top + point.y * scale };
    },
    scale: () => placement().scale,
  };
}

function outlineStyle(matrix: StageLayer["matrix"], width: number, height: number, screen: Screen): ViewStyle {
  const quad = quadOf(matrix, width, height);
  const scale = screen.scale();
  const centre = screen.at(quad.centre);
  const turn = [...(quad.rotation === 0 ? [] : [`rotate(${quad.rotation}deg)`]), ...(quad.skew === 0 ? [] : [`skewX(${quad.skew}deg)`])];
  return {
    position: "absolute",
    left: centre.x - (quad.width * scale) / 2,
    top: centre.y - (quad.height * scale) / 2,
    width: quad.width * scale,
    height: quad.height * scale,
    transform: turn.length === 0 ? undefined : turn.join(" "),
    transformOrigin: "center",
    pointerEvents: "none",
  };
}

function dotStyle(at: Point, size: number, round: boolean): ViewStyle {
  return {
    position: "absolute",
    left: at.x - size / 2,
    top: at.y - size / 2,
    width: size,
    height: size,
    borderRadius: round ? size / 2 : 1.5,
    backgroundColor: "#ffffff",
    borderWidth: 1,
    borderColor: UI.accent,
    boxShadow: "0px 1px 2px #00000066",
    pointerEvents: "none",
  };
}

function Outline(props: { store: StudioStore; screen: Screen; item: () => StageLayer; thin: () => boolean }) {
  const layer = () => props.item().layer;
  const locked = () => lockedIn(props.store.layers(), layer());
  const topLeft = () => props.screen.at(applyAffine(props.item().matrix, 0, 0));
  const pivot = () => {
    const { matrix, placed } = props.item();
    return props.screen.at(applyAffine(matrix, placed.width * placed.anchor.x, placed.height * placed.anchor.y));
  };
  return (
    <>
      <View testID={`gizmo-${layer().id}`} style={outlineStyle(props.item().matrix, props.item().placed.width, props.item().placed.height, props.screen)}>
        <View style={{ position: "absolute", left: -LINE / 2, top: -LINE / 2, right: -LINE / 2, bottom: -LINE / 2, borderWidth: props.thin() ? 1 : LINE, borderColor: locked() ? UI.keyframe : UI.accent, borderStyle: layer().kind === "group" ? "dashed" : "solid" }} />
      </View>
      <If when={!props.thin() && !locked()}>
        {() => (
          <View testID={`anchor-${layer().id}`} style={{ position: "absolute", left: pivot().x - 5, top: pivot().y - 5, width: 10, height: 10, ...NONE }}>
            <View style={{ position: "absolute", left: 4.5, top: 0, width: 1, height: 10, backgroundColor: UI.accent }} />
            <View style={{ position: "absolute", left: 0, top: 4.5, width: 10, height: 1, backgroundColor: UI.accent }} />
            <View style={{ position: "absolute", left: 2.5, top: 2.5, width: 5, height: 5, borderRadius: 2.5, borderWidth: 1, borderColor: "#ffffff", backgroundColor: UI.accent }} />
          </View>
        )}
      </If>
      <If when={locked()}>
        {() => (
          <View testID={`locked-${layer().id}`} style={{ position: "absolute", left: topLeft().x - LOCK_BADGE, top: topLeft().y - LOCK_BADGE, width: LOCK_BADGE, height: LOCK_BADGE, borderRadius: 3, backgroundColor: UI.keyframe, alignItems: "center", ...NONE }}>
            <View style={{ position: "absolute", top: 2.5, width: 6, height: 6, borderRadius: 3, borderWidth: 1.5, borderColor: "#101011" }} />
            <View style={{ position: "absolute", top: 6, width: 8, height: 6, borderRadius: 1, backgroundColor: "#101011" }} />
          </View>
        )}
      </If>
    </>
  );
}

function Grips(props: { screen: Screen; target: () => GripTarget }) {
  const target = () => props.target();
  const at = (grip: Grip): Point => props.screen.at(gripPoint(target().matrix, target().width, target().height, grip, props.screen.scale()));
  const turn = () => quadOf(target().matrix, target().width, target().height).rotation;
  const stem = () => {
    const [from, to] = [at("n"), at("rotate")];
    return { left: (from.x + to.x) / 2 - 0.5, top: (from.y + to.y) / 2 - ROTATE_OFFSET / 2, angle: (Math.atan2(to.y - from.y, to.x - from.x) * 180) / Math.PI + 90 };
  };
  return (
    <>
      <If when={target().rotates}>
        {() => (
          <>
            <View style={{ position: "absolute", left: stem().left, top: stem().top, width: 1, height: ROTATE_OFFSET, backgroundColor: UI.accent, transform: `rotate(${stem().angle}deg)`, transformOrigin: "center", ...NONE }} />
            <View testID={`rotate-${target().id}`} style={dotStyle(at("rotate"), ROTATE_SIZE, true)} />
          </>
        )}
      </If>
      <Each of={[...handlesOf(target(), props.screen.scale())]} key={(handle) => handle}>
        {(handle) => (
          <View
            testID={`handle-${target().id}-${handle()}`}
            style={{ ...dotStyle(at(handle()), HANDLE_SIZE, false), transform: turn() === 0 ? undefined : `rotate(${turn()}deg)`, transformOrigin: "center", cursor: gripCursor(target().matrix, target().width, target().height, handle()) }}
          />
        )}
      </Each>
    </>
  );
}

function MaskOutline(props: { screen: Screen; target: () => GripTarget; ellipse: () => boolean; radius: () => number }) {
  const style = () => outlineStyle(props.target().matrix, props.target().width, props.target().height, props.screen);
  return (
    <View testID="gizmo-mask" style={style()}>
      <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: LINE, borderColor: UI.keyframe, borderRadius: props.ellipse() ? Math.max(Number(style().width), Number(style().height)) : props.radius() * props.screen.scale() }} />
    </View>
  );
}

function CroppedPicture(props: { screen: Screen; picture: () => GripTarget; src: () => string | null }) {
  return (
    <View testID="gizmo-picture" style={outlineStyle(props.picture().matrix, props.picture().width, props.picture().height, props.screen)}>
      <If when={props.src()}>{(src) => <Image src={`asset:/${src()}`} style={{ width: "100%", height: "100%", objectFit: "fill", opacity: 0.35 }} />}</If>
      <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: 1, borderColor: "#ffffffaa", borderStyle: "dashed" }} />
    </View>
  );
}

export function SelectionMarks(props: { store: StudioStore; gestures: StageGestures }) {
  const { store, gestures } = props;
  const settings = stageSettings(store);
  const screen = useScreen(store);
  const showing = computed(() => !store.player.playing() && settings.editing() === null);
  const items = computed(() => (showing() ? selectedOnStage(store) : []));
  const target = computed(() => gripTarget(store, items()));
  const still = () => {
    const kind = gestures.dragging();
    return kind !== "move" && kind !== "crop" && kind !== "maskMove" && kind !== "marquee";
  };
  const alone = computed(() => (items().length === 1 && !lockedIn(store.layers(), items()[0].layer) && settings.mode() === null ? items()[0] : null));
  const picture = computed(() => (items().length === 1 ? wholePicture(store, items()[0]) : null));
  const masked = computed(() => {
    const mode = settings.mode();
    const [item] = items();
    return mode === null || item === undefined || item.layer.id !== mode.id || picture() !== null ? null : { item, mask: item.layer.mask ?? DEFAULT_MASK, feather: mode.kind === "mask" ? featherDot(item, screen.scale()) : null };
  });
  return (
    <View testID="stage-marks" style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, ...NONE }}>
      <MotionPathMarks store={store} screen={screen} />
      <Each of={items()} key={(item) => item.layer.id}>
        {(item) => <Outline store={store} screen={screen} item={item} thin={() => items().length > 1} />}
      </Each>
      <If when={target()?.kind === "selection" ? target() : null}>
        {(box) => (
          <View testID="gizmo-selection" style={outlineStyle(box().matrix, box().width, box().height, screen)}>
            <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: 1, borderColor: "#ffffff", borderStyle: "dashed" }} />
          </View>
        )}
      </If>
      <If when={picture()}>
        {(whole) => (
          <>
            <CroppedPicture screen={screen} picture={whole} src={() => (items()[0]?.layer.kind === "image" ? items()[0].layer.src : null)} />
            <If when={target()}>{(box) => <MaskOutline screen={screen} target={box} ellipse={() => false} radius={() => 0} />}</If>
          </>
        )}
      </If>
      <If when={masked()}>
        {(now) => (
          <>
            <If when={target()}>{(box) => <MaskOutline screen={screen} target={box} ellipse={() => now().mask.shape === "ellipse"} radius={() => now().mask.radius} />}</If>
            <If when={still() ? now().feather : null}>{(at) => <View testID="mask-feather" style={{ ...dotStyle(screen.at(at()), DOT_SIZE, true), backgroundColor: UI.keyframe, borderColor: "#101011" }} />}</If>
          </>
        )}
      </If>
      <If when={still() ? target() : null}>{(box) => <Grips screen={screen} target={box} />}</If>
      <If when={still() && gestures.dragging() !== "resize" ? alone() : null}>
        {(item) => (
          <Each of={radiusDots(item(), screen.scale())} key={(dot) => dot.corner}>
            {(dot) => <View testID={`radius-${item().layer.id}-${dot().corner}`} style={{ ...dotStyle(screen.at(dot().at), DOT_SIZE, true), backgroundColor: "#ffffff66" }} />}
          </Each>
        )}
      </If>
    </View>
  );
}

function MotionPathMarks(props: { store: StudioStore; screen: Screen }) {
  const { store, screen } = props;
  const box = stageSettings(store).box;
  const path = computed(() => (store.player.playing() ? null : shownPath(store)));
  return (
    <If when={path()}>
      {(shown) => (
        <>
          <Canvas
            testID="motion-path"
            style={{ position: "absolute", left: 0, top: 0, width: box().width, height: box().height, ...NONE }}
            draw={(cx) => {
              const points = shown().curve.map(screen.at);
              const trace = (): void => {
                cx.beginPath();
                points.forEach((point, index) => (index === 0 ? cx.moveTo(point.x, point.y) : cx.lineTo(point.x, point.y)));
              };
              cx.lineJoin = "round";
              cx.lineCap = "round";
              cx.strokeStyle = "#00000088";
              cx.lineWidth = 3.5;
              trace();
              cx.stroke();
              cx.strokeStyle = UI.keyframe;
              cx.lineWidth = 1.5;
              cx.setLineDash([5, 4]);
              trace();
              cx.stroke();
            }}
          />
          <Each of={shown().dots} key={(dot) => String(dot.frame)}>
            {(dot) => <View testID={`motion-dot-${dot().frame}`} style={{ ...dotStyle(screen.at(dot().at), DOT_SIZE, false), backgroundColor: UI.keyframe, borderColor: "#101011", transform: "rotate(45deg)", transformOrigin: "center" }} />}
          </Each>
        </>
      )}
    </If>
  );
}

export function HoverMark(props: { store: StudioStore; gestures: StageGestures }) {
  const { store } = props;
  const settings = stageSettings(store);
  const screen = useScreen(store);
  const item = computed(() => {
    const id = props.gestures.dragging() === null && !store.player.playing() && settings.editing() === null && settings.mode() === null ? settings.hovered() : null;
    const layer = layerById(store.layers(), id);
    const comp = store.comp();
    return layer === undefined || comp === null || store.selection().includes(layer.id) ? null : stageLayer(store.layers(), layer, store.player.frame(), comp);
  });
  return (
    <If when={item()}>
      {(hovered) => {
        const corner = () => screen.at(applyAffine(hovered().matrix, 0, 0));
        return (
          <View testID="stage-hover" style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, ...NONE }}>
            <View style={outlineStyle(hovered().matrix, hovered().placed.width, hovered().placed.height, screen)}>
              <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: 1, borderColor: UI.accent }} />
            </View>
            <View style={{ position: "absolute", left: corner().x, top: corner().y - 19, height: 16, paddingHorizontal: 5, borderRadius: 3, backgroundColor: UI.accent, justifyContent: "center" }}>
              <Text testID="stage-hover-name" style={{ color: "#ffffff", fontSize: 10, fontWeight: 600, numberOfLines: 1 }}>{hovered().layer.name}</Text>
            </View>
          </View>
        );
      }}
    </If>
  );
}

function AreaMark(props: { screen: Screen; testID: string; area: () => LayerBounds; fill: string }) {
  const from = () => props.screen.at({ x: props.area().left, y: props.area().top });
  const to = () => props.screen.at({ x: props.area().right, y: props.area().bottom });
  return <View testID={props.testID} style={{ position: "absolute", left: from().x, top: from().y, width: to().x - from().x, height: to().y - from().y, borderWidth: 1, borderColor: UI.accent, backgroundColor: props.fill, ...NONE }} />;
}

export function DragMarks(props: { store: StudioStore; gestures: StageGestures }) {
  const { store, gestures } = props;
  const screen = useScreen(store);
  const box = stageSettings(store).box;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, ...NONE }}>
      <If when={gestures.marquee()}>{(area) => <AreaMark testID="stage-marquee" screen={screen} area={area} fill={UI.accentSoft} />}</If>
      <If when={gestures.drawing()}>{(area) => <AreaMark testID="stage-drawing" screen={screen} area={area} fill={UI.accentSoft} />}</If>
      <Each of={gestures.marks().lines} key={(line) => `${line.vertical}/${line.at}`}>
        {(line) => <SmartLine line={line} screen={screen} />}
      </Each>
      <Each of={gestures.marks().labels.map((label, index) => ({ label, index }))} key={(item) => String(item.index)}>
        {(item) => <Distance label={() => item().label} screen={screen} />}
      </Each>
      <If when={gestures.readout()}>
        {(readout) => (
          <View
            testID="stage-readout"
            style={{ position: "absolute", left: Math.min(readout().at.x + 14, box().width - 110), top: Math.min(readout().at.y + 16, box().height - 28), height: 20, paddingHorizontal: 7, borderRadius: RADIUS.control, backgroundColor: UI.overlay, borderWidth: 1, borderColor: UI.lineStrong, justifyContent: "center" }}
          >
            <Text testID="stage-readout-text" style={{ ...TYPE.small, ...FIGURES, color: UI.text, numberOfLines: 1 }}>{readout().text}</Text>
          </View>
        )}
      </If>
    </View>
  );
}

function SmartLine(props: { line: () => SnapLine; screen: Screen }) {
  const color = () => (props.line().kind === "layer" ? TRACKS.pink.line : UI.accent);
  const style = (): ViewStyle => {
    const { vertical, at, from, to } = props.line();
    const a = props.screen.at(vertical ? { x: at, y: from } : { x: from, y: at });
    const b = props.screen.at(vertical ? { x: at, y: to } : { x: to, y: at });
    return vertical ? { left: a.x - 0.5, top: a.y, width: 1, height: b.y - a.y } : { left: a.x, top: a.y - 0.5, width: b.x - a.x, height: 1 };
  };
  return <View testID="snap-guide" style={{ position: "absolute", backgroundColor: color(), ...style(), ...NONE }} />;
}

function Distance(props: { label: () => SnapLabel; screen: Screen }) {
  const ends = (): [Point, Point] => {
    const { vertical, at, from, to } = props.label();
    return [props.screen.at(vertical ? { x: at, y: from } : { x: from, y: at }), props.screen.at(vertical ? { x: at, y: to } : { x: to, y: at })];
  };
  const down = () => props.label().vertical;
  const line = (): ViewStyle => {
    const [a, b] = ends();
    return down() ? { left: a.x - 0.5, top: a.y, width: 1, height: b.y - a.y } : { left: a.x, top: a.y - 0.5, width: b.x - a.x, height: 1 };
  };
  const cap = (end: 0 | 1): ViewStyle => {
    const at = ends()[end];
    return down() ? { left: at.x - 4, top: at.y - 0.5, width: 8, height: 1 } : { left: at.x - 0.5, top: at.y - 4, width: 1, height: 8 };
  };
  const middle = () => ({ x: (ends()[0].x + ends()[1].x) / 2, y: (ends()[0].y + ends()[1].y) / 2 });
  return (
    <>
      <View style={{ position: "absolute", backgroundColor: TRACKS.pink.line, ...line(), ...NONE }} />
      <View style={{ position: "absolute", backgroundColor: TRACKS.pink.line, ...cap(0), ...NONE }} />
      <View style={{ position: "absolute", backgroundColor: TRACKS.pink.line, ...cap(1), ...NONE }} />
      <View style={{ position: "absolute", left: middle().x - 20, top: middle().y - 8, width: 40, height: 16, alignItems: "center", justifyContent: "center", ...NONE }}>
        <View style={{ paddingHorizontal: 4, height: 14, borderRadius: 3, backgroundColor: TRACKS.pink.line, justifyContent: "center" }}>
          <Text testID="snap-label" style={{ color: "#ffffff", fontSize: 9.5, fontWeight: 700, fontVariant: ["tabular-nums"], numberOfLines: 1 }}>{props.label().text}</Text>
        </View>
      </View>
    </>
  );
}
