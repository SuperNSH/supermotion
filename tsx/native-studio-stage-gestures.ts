import { batch, signal, untracked, type Signal } from "nsh";

import type { StudioStore } from "./native-studio-store";
import { beginTextEdit, endTextEdit } from "./native-studio-stage-session";
import {
  boundsOf,
  boxFrom,
  gripCursor,
  gripPoint,
  hitsAt,
  inScope,
  rotationFor,
  stageLayers,
  targetsAt,
  turned,
  withinArea,
  type Box,
  type Cursor,
  type Grip,
  type Handle,
  type Point,
  type StageLayer,
} from "./native-studio-stage-geometry";
import { CORNERS, featherDot, featherFrom, gripAt, gripTarget, modeTarget, radiusDotAt, shownPath, type GripTarget } from "./native-studio-stage-marks";
import { maskArea } from "./native-studio-stage-look";
import { NO_MARKS, shifted, snapEdges, snapMove, snapPoint, type MovingEdges, type SnapMarks, type SnapScene } from "./native-studio-stage-snap";
import { framingFor, pictureArea } from "./native-studio-stage-picture";
import { applyResize, centredAt, isUpright, keepsRatio, moveMany, resizeLayer, resizeMany, rotateMany, transformStart, type ResizeOptions, type TransformStart } from "./native-studio-stage-transform";
import { canCrop, guidesOf, leaveMode, movableOnStage, pictureSize, placementOf, selectedOnStage, setView, stageSettings, toggleCropMode } from "./native-studio-stage-view";
import {
  ancestorsOf,
  applyAffine,
  clamp,
  CORNER_NAMES,
  DEFAULT_MASK,
  invert,
  layerById,
  lockedIn,
  matrixBounds,
  placedMatrix,
  propAt,
  selectionBounds,
  SNAP_MARGIN,
  type LayerBounds,
  type LayerPlace,
  type StudioLayer,
} from "./native-studio-state";

export type StageKeys = { shift: boolean; alt: boolean; command: boolean };
export type StagePress = { at: Point; page: Point; keys: StageKeys };
export type Readout = { at: Point; text: string };
export type GuideGhost = { axis: "x" | "y"; at: number };
export type StageDragKind = "pan" | "move" | "resize" | "rotate" | "marquee" | "draw" | "guide" | "radius" | "feather" | "dot" | "mask" | "maskMove" | "crop" | "compare";
export type StageGestures = {
  dragging: Signal<StageDragKind | null>;
  marks: Signal<SnapMarks>;
  readout: Signal<Readout | null>;
  marquee: Signal<LayerBounds | null>;
  drawing: Signal<LayerBounds | null>;
  ghost: Signal<GuideGhost | null>;
  cursor: Signal<Cursor>;
  pointer: Signal<Point | null>;
  drawn: () => StageLayer[];
  toComp: (at: Point) => Point;
  press: (press: StagePress) => void;
  move: (press: StagePress) => void;
  release: () => void;
  click: (keys: StageKeys, clicks: number) => void;
  hover: (at: Point | null) => void;
  pan: (from: StagePress) => void;
  cancel: () => boolean;
  busy: () => boolean;
  guideUnder: (at: Point) => { axis: "x" | "y"; index: number } | null;
  layersUnder: (at: Point) => string[];
};

type Drag = {
  kind: StageDragKind | "none";
  start: StagePress;
  origin: Point;
  moved: boolean;
  done: boolean;
  slop: number;
  move: (point: Point, press: StagePress) => void;
  finish: () => void;
  undo: () => void;
};

export const RULER = 18;
const CLICK_SLOP = 3;
const GUIDE_REACH = 4;
const DIVIDER_REACH = 7;
const ROTATE_STEP = 15;
const SQUARE_REACH = 2;
const MIN_DRAWN = 1;

const CURSORS: Partial<Record<StageDragKind, Cursor>> = { pan: "grabbing", rotate: "grabbing", move: "move", crop: "move", maskMove: "move" };

function near(a: Point, b: Point, reach: number): boolean {
  return Math.hypot(a.x - b.x, a.y - b.y) <= reach;
}

function sizeText(width: number, height: number): string {
  return `${Math.round(width)} × ${Math.round(height)}`;
}

function hundredths(value: number): number {
  return Math.round(value * 100) / 100;
}

function rounded(value: number): number {
  const whole = Math.round(value);
  return whole === 0 ? 0 : whole;
}

export function createStageGestures(store: StudioStore): StageGestures {
  const settings = stageSettings(store);
  const dragging = signal<StageDragKind | null>(null);
  const marks = signal<SnapMarks>(NO_MARKS);
  const readout = signal<Readout | null>(null);
  const marquee = signal<LayerBounds | null>(null);
  const drawing = signal<LayerBounds | null>(null);
  const ghost = signal<GuideGhost | null>(null);
  const cursor = signal<Cursor>("default");
  const pointer = signal<Point | null>(null);
  let drag: Drag | null = null;
  let pressed: { held: string | null; ids: string[]; repeat: boolean } | null = null;
  let lastClick: { at: Point; id: string | null } | null = null;
  let cache: { layers: readonly StudioLayer[]; frame: number; comp: object; drawn: StageLayer[] } | null = null;

  const drawn = (): StageLayer[] => {
    const comp = store.comp();
    if (comp === null) return [];
    const layers = store.layers();
    const frame = store.player.frame();
    if (cache === null || cache.layers !== layers || cache.frame !== frame || cache.comp !== comp) cache = { layers, frame, comp, drawn: stageLayers(layers, frame, comp) };
    return cache.drawn;
  };
  const toComp = (at: Point): Point => {
    const { left, top, scale } = placementOf(store);
    return { x: (at.x - left) / scale, y: (at.y - top) / scale };
  };
  const scope = (): string | null => store.ui().enteredGroup;
  const locked = (layer: StudioLayer): boolean => lockedIn(store.layers(), layer);
  const say = (press: StagePress, text: string): void => {
    readout.set({ at: press.at, text });
  };
  const bypasses = (keys: StageKeys): boolean => !settings.snapping() || keys.command;
  const margin = (): number => SNAP_MARGIN / placementOf(store).scale;

  const start = (kind: Drag["kind"], press: StagePress, parts: Partial<Pick<Drag, "move" | "finish" | "undo" | "slop">> = {}): void => {
    drag = { kind, start: press, origin: toComp(press.at), moved: false, done: false, slop: 0, move: () => {}, finish: () => {}, undo: () => {}, ...parts };
  };
  const edits = (label: string, press: StagePress, kind: StageDragKind, move: Drag["move"], finish: () => void = () => {}): void => {
    let begun = false;
    start(kind, press, {
      move: (point, next) => {
        if (!begun) {
          begun = true;
          if (store.playing()) store.dispatch({ type: "PAUSE" });
          store.dispatch({ type: "BEGIN_GESTURE", label });
        }
        move(point, next);
      },
      finish: () => {
        finish();
        if (begun) store.dispatch({ type: "END_GESTURE" });
      },
      undo: () => {
        if (begun) store.dispatch({ type: "CANCEL_GESTURE" });
      },
    });
  };

  const sceneFor = (moving: ReadonlySet<string>): SnapScene => {
    const comp = store.comp() ?? { width: 0, height: 0 };
    const [first] = moving;
    const parent = layerById(store.layers(), first ?? null)?.parent ?? null;
    const boxes = drawn().filter((item) => item.seen && item.layer.parent === parent && !moving.has(item.layer.id)).map(boundsOf);
    const size = settings.gridSize();
    return { comp, boxes, guides: settings.guidesShown() ? guidesOf(store) : { x: [], y: [] }, grid: store.ui().grid && typeof size === "number" ? size : null };
  };
  const freeItems = (): StageLayer[] => movableOnStage(store);
  const startsOf = (items: readonly StageLayer[]): TransformStart[] => items.map((item) => transformStart(store.layers(), item, store.player.frame()));
  const place = (places: LayerPlace[]): void => {
    if (places.length > 0) store.dispatch({ type: "PLACE_LAYERS", places });
  };

  const pan = (press: StagePress): void => {
    const from = { zoom: store.zoom(), pan: store.pan() };
    const { scale } = placementOf(store);
    start("pan", press, {
      move: (_, next) => {
        if (scale > 0) setView(store, { zoom: from.zoom === "fit" ? scale : from.zoom, pan: { x: from.pan.x + next.page.x - press.page.x, y: from.pan.y + next.page.y - press.page.y } });
      },
      undo: () => setView(store, from),
    });
  };

  const beginMove = (press: StagePress): void => {
    const items = freeItems();
    const union = selectionBounds(items.map(boundsOf));
    if (union === null) {
      start("none", press);
      return;
    }
    const origin = toComp(press.at);
    const starts = startsOf(items);
    const scene = sceneFor(new Set(items.map((item) => item.layer.id)));
    edits("Move", press, "move", (point, next) => {
      let dx = rounded(point.x - origin.x);
      let dy = rounded(point.y - origin.y);
      const acrossOnly = next.keys.shift && Math.abs(dx) >= Math.abs(dy);
      const downOnly = next.keys.shift && !acrossOnly;
      if (acrossOnly) dy = 0;
      if (downOnly) dx = 0;
      const free = bypasses(next.keys) || next.keys.alt;
      const snap = free ? { dx: 0, dy: 0, ...NO_MARKS } : snapMove(shifted(union, dx, dy), scene, margin());
      if (!downOnly) dx += snap.dx;
      if (!acrossOnly) dy += snap.dy;
      const kept = (vertical: boolean): boolean => (vertical ? !downOnly : !acrossOnly);
      marks.set({ lines: snap.lines.filter((line) => kept(line.vertical)), labels: snap.labels.filter((label) => kept(!label.vertical) || kept(label.vertical)) });
      place(moveMany(starts, dx, dy));
      say(next, `X ${Math.round(union.left + dx)}  Y ${Math.round(union.top + dy)}`);
    });
  };

  const beginResize = (press: StagePress, target: GripTarget, handle: Handle): void => {
    const items = freeItems();
    const starts = startsOf(items);
    const origin = toComp(press.at);
    const scene = sceneFor(new Set(items.map((item) => item.layer.id)));
    const single = target.kind === "layer" ? starts[0] : null;
    const union = single === null ? selectionBounds(items.map(boundsOf)) : null;
    const upright = single === null || isUpright(single.matrix);
    const grip = gripPoint(target.matrix, target.width, target.height, handle, 1);
    const centre = applyAffine(target.matrix, target.width / 2, target.height / 2);
    const edges: MovingEdges = {
      x: Math.abs(grip.x - centre.x) < 1e-6 ? null : grip.x > centre.x ? "right" : "left",
      y: Math.abs(grip.y - centre.y) < 1e-6 ? null : grip.y > centre.y ? "bottom" : "top",
    };
    const boxAt = (dx: number, dy: number, options: ResizeOptions): LayerBounds => {
      const whole = matrixBounds(target.matrix, target.width, target.height);
      return upright ? applyResize(whole, compHandle(edges), dx, dy, options) : whole;
    };
    edits("Resize", press, "resize", (point, next) => {
      const keep = single === null ? next.keys.shift : keepsRatio(single.kind, handle, next.keys.shift);
      const options = { keep, centre: next.keys.alt };
      let dx = upright ? rounded(point.x - origin.x) : point.x - origin.x;
      let dy = upright ? rounded(point.y - origin.y) : point.y - origin.y;
      let shown = NO_MARKS;
      if (upright && !bypasses(next.keys)) {
        const box = boxAt(dx, dy, options);
        const snap = snapEdges(box, edges, scene, margin());
        const caught = { x: snap.dx !== 0 || snap.lines.some((line) => line.vertical), y: snap.dy !== 0 || snap.lines.some((line) => !line.vertical) };
        if (!keep) {
          dx += snap.dx;
          dy += snap.dy;
          shown = snap;
        } else if (caught.x || caught.y) {
          const byX = caught.x && (!caught.y || Math.abs(snap.dx) <= Math.abs(snap.dy));
          const whole = boxAt(0, 0, { keep: false, centre: false });
          const [width, height] = [whole.right - whole.left, whole.bottom - whole.top];
          const grown = byX ? box.right - box.left + (edges.x === "left" ? -snap.dx : snap.dx) * (options.centre ? 2 : 1) : box.bottom - box.top + (edges.y === "top" ? -snap.dy : snap.dy) * (options.centre ? 2 : 1);
          const k = grown / (byX ? width : height);
          const reach = options.centre ? 2 : 1;
          dx = ((k - 1) * width * (edges.x === "left" ? -1 : 1)) / reach;
          dy = ((k - 1) * height * (edges.y === "top" ? -1 : 1)) / reach;
          shown = { lines: snap.lines.filter((line) => line.vertical === byX), labels: snap.labels.filter((label) => label.vertical !== byX) };
        }
      }
      marks.set(shown);
      const places = single !== null ? [resizeLayer(single, handle, dx, dy, options)] : union === null ? [] : resizeMany(starts, union, handle, dx, dy, options);
      place(places);
      say(next, resizeText(single, places[0], union, handle, dx, dy, options));
    });
  };

  const beginRotate = (press: StagePress): void => {
    const items = freeItems();
    const starts = startsOf(items);
    const [first] = items;
    if (first === undefined) return;
    const union = selectionBounds(items.map(boundsOf)) as LayerBounds;
    const pivot = items.length === 1 ? applyAffine(first.matrix, first.placed.width * first.placed.anchor.x, first.placed.height * first.placed.anchor.y) : { x: (union.left + union.right) / 2, y: (union.top + union.bottom) / 2 };
    const resting = items.length === 1 ? starts[0].placed.rotation : 0;
    const from = rotationFor(pivot, toComp(press.at));
    let travelled = 0;
    let previous = from;
    edits("Rotate", press, "rotate", (point, next) => {
      const angle = rotationFor(pivot, point);
      travelled += turned(angle - previous + 180) - 180;
      previous = angle;
      let degrees = travelled;
      const total = resting + degrees;
      if (next.keys.shift) degrees = Math.round(total / ROTATE_STEP) * ROTATE_STEP - resting;
      else if (!bypasses(next.keys) && Math.abs(total - Math.round(total / 90) * 90) <= SQUARE_REACH) degrees = Math.round(total / 90) * 90 - resting;
      place(rotateMany(starts, pivot, degrees));
      say(next, `${Math.round((resting + degrees) * 10) / 10}°`);
    });
  };

  const beginMarquee = (press: StagePress): void => {
    const before = press.keys.shift ? store.selection() : [];
    const initial = store.selection();
    const origin = toComp(press.at);
    start("marquee", press, {
      slop: CLICK_SLOP,
      move: (point) => {
        const area = boxFrom(origin, point);
        marquee.set(area);
        const inside = withinArea(drawn(), area, scope(), settings.encloses()).filter((id) => {
          const layer = layerById(store.layers(), id);
          return layer !== undefined && !locked(layer);
        });
        store.dispatch({ type: "SELECT_LAYERS", ids: [...before.filter((id) => !inside.includes(id)), ...inside.filter((id) => !before.includes(id))] });
      },
      undo: () => store.dispatch({ type: "SELECT_LAYERS", ids: initial }),
    });
  };

  const beginDraw = (press: StagePress): void => {
    const origin = toComp(press.at);
    const scene = sceneFor(new Set());
    const from = bypasses(press.keys) ? { x: rounded(origin.x), y: rounded(origin.y) } : snappedPoint(origin, scene, margin());
    start("draw", press, {
      slop: CLICK_SLOP,
      move: (point, next) => {
        const snap = bypasses(next.keys) ? { dx: 0, dy: 0, ...NO_MARKS } : snapPoint(point, scene, margin());
        let dx = rounded(point.x + snap.dx - from.x);
        let dy = rounded(point.y + snap.dy - from.y);
        if (next.keys.shift) {
          const side = Math.max(Math.abs(dx), Math.abs(dy));
          dx = dx < 0 ? -side : side;
          dy = dy < 0 ? -side : side;
        }
        marks.set(next.keys.shift ? NO_MARKS : snap);
        const box = next.keys.alt ? boxFrom({ x: from.x - dx, y: from.y - dy }, { x: from.x + dx, y: from.y + dy }) : boxFrom(from, { x: from.x + dx, y: from.y + dy });
        drawing.set(box);
        say(next, sizeText(box.right - box.left, box.bottom - box.top));
      },
      finish: () => {
        const box = drawing();
        if (box !== null) addWithTool({ box: { x: box.left, y: box.top, width: Math.max(MIN_DRAWN, box.right - box.left), height: Math.max(MIN_DRAWN, box.bottom - box.top) } });
      },
    });
  };

  const addWithTool = (where: { box: { x: number; y: number; width: number; height: number } } | { at: Point }): void => {
    const tool = store.tool();
    if (tool !== "text" && tool !== "shape" && tool !== "badge") return;
    if (tool === "text") store.dispatch({ type: "BEGIN_GESTURE", label: "Add text" });
    store.dispatch({ type: "ADD_LAYER", kind: tool, ...(tool === "shape" ? { shape: settings.toolShape() } : {}), ...where });
    store.dispatch({ type: "SELECT_TOOL", tool: "select" });
    const [id] = store.selection();
    if (tool === "text" && id !== undefined) beginTextEdit(store, id, true);
  };

  const beginGuide = (press: StagePress, axis: "x" | "y", index: number | null): void => {
    const extent = store.comp() ?? { width: 0, height: 0 };
    const outside = (press: StagePress): boolean => (settings.rulers() && (axis === "x" ? press.at.x < RULER : press.at.y < RULER)) || !insideStage(press.at);
    const scene: SnapScene = { ...sceneFor(new Set()), guides: { x: [], y: [] } };
    const track = (point: Point, next: StagePress): number => {
      const snap = bypasses(next.keys) ? { dx: 0, dy: 0 } : snapPoint(point, { ...scene, comp: extent, boxes: [] }, margin());
      const at = axis === "x" ? rounded(point.x + snap.dx) : rounded(point.y + snap.dy);
      say(next, outside(next) ? "Remove guide" : `${axis.toUpperCase()} ${at}`);
      return at;
    };
    if (index === null) {
      let gone = false;
      start("guide", press, {
        move: (point, next) => {
          gone = outside(next);
          ghost.set({ axis, at: track(point, next) });
        },
        finish: () => {
          const made = ghost();
          if (made !== null && !gone) store.dispatch({ type: "ADD_GUIDE", axis, at: made.at });
        },
      });
      return;
    }
    let gone = false;
    edits("Move guide", press, "guide", (point, next) => {
      gone = outside(next);
      store.dispatch({ type: "MOVE_GUIDE", axis, index, at: track(point, next) });
    }, () => {
      if (gone) store.dispatch({ type: "DELETE_GUIDE", axis, index });
    });
  };
  const insideStage = (at: Point): boolean => {
    const box = settings.box();
    return at.x >= 0 && at.y >= 0 && at.x <= box.width && at.y <= box.height;
  };

  const localOf = (item: StageLayer, point: Point): Point => {
    const back = invert(item.matrix);
    return back === null ? { x: 0, y: 0 } : applyAffine(back, point.x, point.y);
  };
  const setMask = (id: string, item: StageLayer, area: LayerBounds): void => {
    const { width, height } = item.placed;
    const patch = { x: area.left / width, y: area.top / height, width: (area.right - area.left) / width, height: (area.bottom - area.top) / height };
    store.dispatch({ type: "UPDATE_LAYER", id, patch: { mask: patch } });
  };

  const beginMask = (press: StagePress, item: StageLayer, handle: Handle, cropping: boolean): void => {
    const mask = item.layer.mask ?? DEFAULT_MASK;
    const area = maskArea(mask, item.placed.width, item.placed.height);
    const from = localOf(item, toComp(press.at));
    edits(cropping ? "Crop" : "Edit mask", press, "mask", (point, next) => {
      const at = localOf(item, point);
      let box = applyResize(area, handle, at.x - from.x, at.y - from.y, { keep: next.keys.shift, centre: next.keys.alt });
      if (cropping) box = heldWithin(box, { left: 0, top: 0, right: item.placed.width, bottom: item.placed.height });
      setMask(item.layer.id, item, box);
      say(next, sizeText(box.right - box.left, box.bottom - box.top));
    });
  };
  const beginMaskMove = (press: StagePress, item: StageLayer, cropping: boolean): void => {
    const mask = item.layer.mask ?? DEFAULT_MASK;
    const { width, height } = item.placed;
    const area = maskArea(mask, width, height);
    const from = localOf(item, toComp(press.at));
    const origin = applyAffine(item.matrix, 0, 0);
    const starts = startsOf([item]);
    edits(cropping ? "Crop" : "Edit mask", press, cropping ? "crop" : "maskMove", (point, next) => {
      const at = localOf(item, point);
      let [dx, dy] = [at.x - from.x, at.y - from.y];
      if (cropping) {
        dx = clamp(dx, area.right - width, area.left);
        dy = clamp(dy, area.bottom - height, area.top);
        const moved = applyAffine(item.matrix, dx, dy);
        batch(() => {
          place(moveMany(starts, moved.x - origin.x, moved.y - origin.y));
          setMask(item.layer.id, item, shifted(area, -dx, -dy));
        });
      } else setMask(item.layer.id, item, shifted(area, dx, dy));
      say(next, `X ${Math.round(area.left + (cropping ? -dx : dx))}  Y ${Math.round(area.top + (cropping ? -dy : dy))}`);
    });
  };

  const beginFrame = (press: StagePress, item: StageLayer, natural: Box, handle: Handle): void => {
    const [begun] = startsOf([item]);
    const { width, height } = item.placed;
    const area = { left: 0, top: 0, right: width, bottom: height };
    const picture = pictureArea(item.layer, item.placed, natural);
    const within = { left: Math.min(0, picture.left), top: Math.min(0, picture.top), right: Math.max(width, picture.right), bottom: Math.max(height, picture.bottom) };
    const from = localOf(item, toComp(press.at));
    edits("Crop", press, "mask", (point, next) => {
      const at = localOf(item, point);
      const box = heldWithin(applyResize(area, handle, at.x - from.x, at.y - from.y, { keep: next.keys.shift, centre: next.keys.alt }), within);
      const size = { width: hundredths(box.right - box.left), height: hundredths(box.bottom - box.top) };
      const middle = applyAffine(placedMatrix(item.placed), (box.left + box.right) / 2, (box.top + box.bottom) / 2);
      store.dispatch({ type: "UPDATE_LAYER", id: item.layer.id, patch: { ...centredAt(begun, middle, size), ...size, framing: framingFor(item.layer, picture, box, natural) } });
      say(next, sizeText(size.width, size.height));
    });
  };
  const beginFrameMove = (press: StagePress, item: StageLayer, natural: Box): void => {
    const { width, height } = item.placed;
    const area = { left: 0, top: 0, right: width, bottom: height };
    const picture = pictureArea(item.layer, item.placed, natural);
    const from = localOf(item, toComp(press.at));
    edits("Crop", press, "crop", (point, next) => {
      const at = localOf(item, point);
      const { x, y } = framingFor(item.layer, shifted(picture, at.x - from.x, at.y - from.y), area, natural);
      store.dispatch({ type: "UPDATE_LAYER", id: item.layer.id, patch: { framing: { x, y } } });
      say(next, `X ${Math.round(x * 100)}%  Y ${Math.round(y * 100)}%`);
    });
  };

  const beginRadius = (press: StagePress, item: StageLayer, corner: Handle): void => {
    const { width, height } = item.placed;
    const alone = press.keys.alt || (item.layer.box?.corners ?? null) !== null;
    const name = CORNER_NAMES[CORNERS.indexOf(corner)];
    edits("Corner radius", press, "radius", (point, next) => {
      const at = localOf(item, point);
      const x = corner.includes("w") ? at.x : width - at.x;
      const y = corner.includes("n") ? at.y : height - at.y;
      const radius = clamp(Math.round((x + y) / 2), 0, Math.floor(Math.min(width, height) / 2));
      store.dispatch({ type: "UPDATE_LAYER", id: item.layer.id, patch: { box: alone ? { corners: { [name]: radius } } : { radius } } });
      say(next, `Radius ${radius}`);
    });
  };
  const beginFeather = (press: StagePress, item: StageLayer): void => {
    const { scale } = placementOf(store);
    edits("Edit mask", press, "feather", (point, next) => {
      const feather = featherFrom(item, localOf(item, point), scale);
      store.dispatch({ type: "UPDATE_LAYER", id: item.layer.id, patch: { mask: { feather } } });
      say(next, `Feather ${feather}`);
    });
  };
  const beginDot = (press: StagePress, layer: StudioLayer, frame: number): void => {
    const origin = toComp(press.at);
    const [item] = startsOf(selectedOnStage(store));
    if (item === undefined) return;
    const values = { x: propAt(layer, "x", frame), y: propAt(layer, "y", frame) };
    const easingOf = (prop: "x" | "y") => [...(layer.keyframes[prop] ?? [])].reverse().find((keyframe) => keyframe.frame <= frame)?.easing ?? "linear";
    edits("Move keyframe", press, "dot", (point, next) => {
      const [moved] = moveMany([{ ...item, placed: { ...item.placed, left: values.x, top: values.y } }], rounded(point.x - origin.x), rounded(point.y - origin.y));
      batch(() => {
        for (const prop of ["x", "y"] as const) {
          if ((layer.keyframes[prop]?.length ?? 0) > 0) store.dispatch({ type: "SET_KEYFRAME", id: layer.id, prop, frame, value: moved[prop] as number, easing: easingOf(prop) });
        }
      });
      say(next, `X ${Math.round(moved.x as number)}  Y ${Math.round(moved.y as number)}`);
    });
  };

  const guideAt = (point: Point): { axis: "x" | "y"; index: number } | null => {
    if (!settings.guidesShown() || settings.guidesLocked()) return null;
    const reach = GUIDE_REACH / placementOf(store).scale;
    const guides = guidesOf(store);
    for (const axis of ["x", "y"] as const) {
      const index = guides[axis].findIndex((at) => Math.abs(at - point[axis]) <= reach);
      if (index >= 0) return { axis, index };
    }
    return null;
  };
  const rulerAt = (at: Point): "x" | "y" | null => (!settings.rulers() ? null : at.y < RULER && at.x >= RULER ? "y" : at.x < RULER && at.y >= RULER ? "x" : null);
  const dividerAt = (at: Point): boolean => {
    const { left, width } = placementOf(store);
    return settings.compare() && Math.abs(at.x - (left + width * settings.comparePosition())) <= DIVIDER_REACH;
  };
  const beginCompare = (press: StagePress): void => {
    const from = settings.comparePosition();
    start("compare", press, {
      move: (_, next) => {
        const { left, width } = placementOf(store);
        settings.comparePosition.set(clamp((next.at.x - left) / width, 0, 1));
      },
      undo: () => settings.comparePosition.set(from),
    });
  };

  const pressMode = (press: StagePress, point: Point, scale: number): boolean => {
    const mode = settings.mode();
    if (mode === null) return false;
    const item = selectedOnStage(store).find((candidate) => candidate.layer.id === mode.id);
    const target = item === undefined ? null : modeTarget(store, item);
    if (item === undefined || target === null || locked(item.layer)) {
      settings.mode.set(null);
      return false;
    }
    const grip = gripAt(target, point, scale);
    const feather = mode.kind === "mask" ? featherDot(item, scale) : null;
    const natural = target.kind === "crop" ? pictureSize(store, item.layer) : undefined;
    if (natural !== undefined && grip !== null && grip !== "rotate") beginFrame(press, item, natural, grip);
    else if (natural !== undefined && insideTarget(target, point)) beginFrameMove(press, item, natural);
    else if (feather !== null && near(feather, point, 7 / scale)) beginFeather(press, item);
    else if (grip !== null && grip !== "rotate") beginMask(press, item, grip, mode.kind === "crop");
    else if (insideTarget(target, point)) beginMaskMove(press, item, mode.kind === "crop");
    else {
      leaveMode(store);
      return false;
    }
    return true;
  };

  const press = (event: StagePress): void => {
    endTextEdit(store);
    store.endGesture();
    pressed = null;
    const { scale } = placementOf(store);
    start("none", event);
    if (store.tool() === "hand" || settings.spaceHeld()) {
      pan(event);
      return;
    }
    if (!(scale > 0)) return;
    if (dividerAt(event.at)) {
      beginCompare(event);
      return;
    }
    const ruler = rulerAt(event.at);
    if (ruler !== null) {
      beginGuide(event, ruler, null);
      return;
    }
    const tool = store.tool();
    if (tool === "text" || tool === "shape" || tool === "badge") {
      beginDraw(event);
      return;
    }
    if (tool !== "select") return;
    const point = toComp(event.at);
    if (pressMode(event, point, scale)) return;
    const items = selectedOnStage(store);
    const [only] = items;
    const alone = items.length === 1 && only !== undefined && !locked(only.layer) ? only : null;
    const corner = alone === null ? null : radiusDotAt(alone, point, scale);
    const target = gripTarget(store, items);
    const grip = gripAt(target, point, scale);
    if (grip === "rotate") {
      beginRotate(event);
      return;
    }
    if (grip !== null && target !== null) {
      beginResize(event, target, grip);
      return;
    }
    if (alone !== null && corner !== null) {
      beginRadius(event, alone, corner);
      return;
    }
    const dot = alone === null ? undefined : shownPath(store)?.dots.find(({ at }) => near(at, point, 6 / scale));
    if (alone !== null && dot !== undefined) {
      beginDot(event, alone.layer, dot.frame);
      return;
    }
    const guide = guideAt(point);
    if (guide !== null) {
      beginGuide(event, guide.axis, guide.index);
      return;
    }
    pressLayer(event, point);
  };

  const pressLayer = (event: StagePress, point: Point): void => {
    const all = drawn();
    if (event.keys.command) {
      const [deepest] = hitsAt(all, point);
      if (deepest !== undefined) {
        store.dispatch(event.keys.shift ? { type: "TOGGLE_SELECT_LAYER", id: deepest.layer.id } : { type: "SELECT_LAYER", id: deepest.layer.id });
        lastClick = { at: event.at, id: deepest.layer.id };
        settings.reached.set(deepest.layer.id);
        beginMove({ ...event, keys: { ...event.keys, command: false } });
        return;
      }
    }
    const ids = targetsAt(all, point, scope());
    if (ids.length === 0) {
      if (!event.keys.shift && store.selection().length > 0) store.dispatch({ type: "CLEAR_SELECTION" });
      beginMarquee(event);
      return;
    }
    const selection = store.selection();
    const reached = settings.reached();
    const held = selection.includes(ids[0]) ? ids[0] : reached !== null && ids.includes(reached) && selection.includes(reached) ? reached : null;
    if (held === null) store.dispatch(event.keys.shift ? { type: "TOGGLE_SELECT_LAYER", id: ids[0] } : { type: "SELECT_LAYER", id: ids[0] });
    pressed = { held, ids, repeat: lastClick !== null && near(lastClick.at, event.at, CLICK_SLOP) && selection.length === 1 && lastClick.id === selection[0] };
    beginMove(event);
  };

  const settle = (): void => {
    dragging.set(null);
    marks.set(NO_MARKS);
    readout.set(null);
    marquee.set(null);
    drawing.set(null);
    ghost.set(null);
  };
  const release = (): void => {
    if (drag === null || drag.done) return;
    drag.done = true;
    batch(() => {
      if (drag?.moved === true) drag.finish();
      settle();
    });
  };
  const move = (event: StagePress): void => {
    const current = drag;
    if (current === null || current.done || current.kind === "none") return;
    if (!current.moved) {
      const travelled = Math.hypot(event.page.x - current.start.page.x, event.page.y - current.start.page.y);
      if (travelled <= current.slop) return;
      current.moved = true;
      dragging.set(current.kind);
      lastClick = null;
    }
    batch(() => {
      pointer.set(event.at);
      current.move(toComp(event.at), event);
    });
  };
  const click = (keys: StageKeys, clicks: number): void => {
    const current = drag;
    const hit = pressed;
    drag = null;
    pressed = null;
    if (current === null || current.moved || current.kind === "pan") return;
    if (current.kind === "draw") {
      addWithTool({ at: { x: Math.round(current.origin.x), y: Math.round(current.origin.y) } });
      return;
    }
    if (current.kind === "marquee") {
      lastClick = null;
      if (scope() !== null && clicks > 0) {
        store.dispatch({ type: "LEAVE_GROUP" });
        store.dispatch({ type: "CLEAR_SELECTION" });
      }
      return;
    }
    if (store.tool() !== "select") return;
    if (clicks === 2) {
      open(current.origin);
      return;
    }
    if (hit === null) return;
    if (hit.held === null) {
      lastClick = { at: current.start.at, id: hit.ids[0] };
      return;
    }
    if (keys.shift) {
      store.dispatch({ type: "TOGGLE_SELECT_LAYER", id: hit.held });
      return;
    }
    const next = hit.repeat ? hit.ids[(hit.ids.indexOf(hit.held) + 1) % hit.ids.length] : store.selection().length > 1 ? hit.held : hit.ids[0];
    store.dispatch({ type: "SELECT_LAYER", id: next });
    settings.reached.set(next);
    lastClick = { at: current.start.at, id: next };
  };
  const open = (point: Point): void => {
    const layer = store.selected()[0];
    if (layer === undefined || store.selected().length > 1 || locked(layer)) return;
    if (layer.kind === "group") {
      const inner = hitsAt(drawn(), point).find((item) => item.groups.includes(layer.id));
      store.dispatch({ type: "ENTER_GROUP", id: layer.id, ...(inner === undefined ? {} : { select: inScope(inner, layer.id) }) });
      return;
    }
    if (layer.text !== null) {
      beginTextEdit(store, layer.id, false);
      return;
    }
    if (canCrop(store)) {
      toggleCropMode(store);
      return;
    }
    store.dispatch({ type: "SET_TAB", tab: "inspector" });
  };

  const hover = (at: Point | null): void => {
    pointer.set(at);
    if (at === null || !(placementOf(store).scale > 0)) {
      settings.hovered.set(null);
      cursor.set("default");
      return;
    }
    const { scale } = placementOf(store);
    const point = toComp(at);
    if (dividerAt(at)) {
      cursor.set("ew-resize");
      return;
    }
    const ruler = rulerAt(at);
    if (ruler !== null) {
      settings.hovered.set(null);
      cursor.set(ruler === "x" ? "ew-resize" : "ns-resize");
      return;
    }
    if (store.tool() !== "select" || store.playing()) {
      settings.hovered.set(null);
      return;
    }
    const items = selectedOnStage(store);
    const target = gripTarget(store, items);
    const grip: Grip | null = gripAt(target, point, scale);
    if (target !== null && grip !== null) {
      settings.hovered.set(null);
      cursor.set(gripCursor(target.matrix, target.width, target.height, grip));
      return;
    }
    if (settings.mode() !== null && target !== null && insideTarget(target, point)) {
      cursor.set("move");
      return;
    }
    const alone = items.length === 1 && !locked(items[0].layer) ? items[0] : null;
    if (alone !== null && (radiusDotAt(alone, point, scale) !== null || shownPath(store)?.dots.some((dot) => near(dot.at, point, 6 / scale)) === true)) {
      settings.hovered.set(null);
      cursor.set("pointer");
      return;
    }
    const guide = guideAt(point);
    if (guide !== null) {
      settings.hovered.set(null);
      cursor.set(guide.axis === "x" ? "ew-resize" : "ns-resize");
      return;
    }
    const ids = targetsAt(drawn(), point, scope());
    settings.hovered.set(ids[0] ?? null);
    cursor.set(ids.length === 0 ? "default" : "move");
  };

  const cancel = (): boolean => {
    if (drag === null || drag.done || !drag.moved) return false;
    drag.done = true;
    batch(() => {
      drag?.undo();
      settle();
    });
    return true;
  };

  return {
    dragging,
    marks,
    readout,
    marquee,
    drawing,
    ghost,
    cursor,
    pointer,
    drawn,
    toComp,
    press: (event) => untracked(() => press(event)),
    move: (event) => untracked(() => move(event)),
    release: () => untracked(release),
    click: (keys, clicks) => untracked(() => click(keys, clicks)),
    hover: (at) => untracked(() => hover(at)),
    pan: (event) => untracked(() => pan(event)),
    cancel: () => untracked(cancel),
    busy: () => drag !== null && !drag.done,
    guideUnder: (at) => untracked(() => guideAt(toComp(at))),
    layersUnder: (at) => untracked(() => targetsAt(drawn(), toComp(at), scope())),
  };
}

export function dragCursor(kind: StageDragKind): Cursor | undefined {
  return CURSORS[kind];
}

function insideTarget(target: GripTarget, point: Point): boolean {
  const back = invert(target.matrix);
  if (back === null) return false;
  const local = applyAffine(back, point.x, point.y);
  return local.x >= 0 && local.x <= target.width && local.y >= 0 && local.y <= target.height;
}

function compHandle(edges: MovingEdges): Handle {
  const down = edges.y === "top" ? "n" : edges.y === "bottom" ? "s" : "";
  const across = edges.x === "left" ? "w" : edges.x === "right" ? "e" : "";
  return `${down}${across}` as Handle;
}

function heldWithin(box: LayerBounds, area: LayerBounds): LayerBounds {
  const left = clamp(box.left, area.left, area.right - 1);
  const top = clamp(box.top, area.top, area.bottom - 1);
  return { left, top, right: clamp(box.right, left + 1, area.right), bottom: clamp(box.bottom, top + 1, area.bottom) };
}

function snappedPoint(point: Point, scene: SnapScene, margin: number): Point {
  const snap = snapPoint(point, scene, margin);
  return { x: rounded(point.x + snap.dx), y: rounded(point.y + snap.dy) };
}

function resizeText(single: TransformStart | null, place: LayerPlace | undefined, union: LayerBounds | null, handle: Handle, dx: number, dy: number, options: ResizeOptions): string {
  if (single === null || place === undefined) {
    const box = union === null ? { left: 0, top: 0, right: 0, bottom: 0 } : applyResize(union, handle, dx, dy, options);
    return sizeText(box.right - box.left, box.bottom - box.top);
  }
  if (place.scale !== undefined) return `${Math.round(place.scale * 100)}%`;
  if (place.scaleX !== undefined) return `${Math.round(Math.abs(place.scaleX) * 100)}% × ${Math.round(Math.abs(place.scaleY ?? 1) * 100)}%`;
  return sizeText(place.width ?? single.placed.width, place.height ?? single.placed.height);
}
