import { ARROW_HEAD, type StudioComp, type StudioFilters, type StudioLayer, type StudioLayerPatch, type StudioShape, type StudioTextStyle, type StudioTransition, type TransitionKind } from "./native-studio-model";
import type { StudioAction } from "./native-studio-reducer";
import type { IconName } from "./native-studio-icons";
import { lockedIn, originOf, textMotionAt, transitionSpan } from "./native-studio-eval";
import { stageSettings } from "./native-studio-stage-view";
import type { StudioStore } from "./native-studio-store";

type Size = { width: number; height: number };
type Box = { x: number; y: number; width: number; height: number };
type Scene = Size & { duration: number };
type NewLayer = { kind: "text" | "shape" | "badge"; name?: string; shape?: StudioShape; patch: StudioLayerPatch };

export type LibraryGroup = "text" | "shapes" | "elements";
export type LibraryItem = { id: string; group: LibraryGroup; title: string; label: string; icon: IconName; section: string; make: (comp: Size) => NewLayer[] };
export type LibraryDrag = { kind: "library"; id: string };
export type TransitionDrag = { kind: "transition"; transition: TransitionKind; duration: number; easing: StudioTransition["easing"] };
export type EffectDrag = { kind: "effect"; patch: StudioLayerPatch };
export type Effect = { id: string; title: string; section: "Filters" | "Looks" | "Motion"; patch: StudioLayerPatch; only?: "text" };

const shortSide = (comp: Size): number => Math.min(comp.width, comp.height);
const WHOLE_CLIP = Number.POSITIVE_INFINITY;

function place(comp: Size, x: number, y: number, width: number, height: number): Box {
  return { x: Math.min(Math.max(0, x), comp.width - width), y: Math.min(Math.max(0, y), comp.height - height), width, height };
}

function line(comp: Size, top: number, size: number, least: number, text: Partial<StudioTextStyle> & { text: string }, more: StudioLayerPatch = {}, lineHeight = 1.25): NewLayer[] {
  const fontSize = Math.max(least, Math.round(shortSide(comp) * size));
  const lines = text.text.split("\n").length;
  return [
    {
      kind: "text",
      patch: {
        text: { fontSize, align: "center", color: "#ffffff", ...text },
        ...place(comp, Math.round(comp.width * 0.1), Math.round(comp.height * top), Math.round(comp.width * 0.8), Math.round(fontSize * lineHeight * lines)),
        ...more,
      },
    },
  ];
}

export function pillMetrics(comp: Size): Box & { fontSize: number; padding: number; radius: number } {
  const fontSize = Math.max(10, Math.round(shortSide(comp) * 0.028));
  const padding = Math.max(4, Math.round(shortSide(comp) * 0.013));
  // why: Inter's N, E and W advance 0.80, 0.60 and 1.00 em, so NEW needs 2.4 em of label; the extra tenth keeps the W off the edge.
  const width = Math.round(fontSize * 2.5 + 2 * padding);
  const height = Math.round(fontSize * 1.5 + 2 * padding);
  return { ...place(comp, Math.round(comp.width / 2 - width / 2), Math.round(comp.height * 0.2 - height / 2), width, height), fontSize, padding, radius: height / 2 };
}

export function arrowMetrics(comp: Size): Box & { strokeWidth: number } {
  const width = Math.round(comp.width * 0.15);
  const strokeWidth = Math.max(3, Math.round(shortSide(comp) / 135));
  const height = ARROW_HEAD + strokeWidth;
  return { ...place(comp, Math.round(comp.width / 2 - width / 2), Math.round(comp.height / 2 - height / 2), width, height), strokeWidth };
}

function pill(comp: Size, text: string, fill: string, color: string): NewLayer[] {
  const { fontSize, padding, radius, ...box } = pillMetrics(comp);
  const width = Math.max(box.width, Math.round(fontSize * (0.7 * text.length + 0.4) + 2 * padding));
  return [
    {
      kind: "badge",
      patch: {
        ...box,
        ...place(comp, Math.round(comp.width / 2 - width / 2), box.y, width, box.height),
        text: { text, fontWeight: 800, color, fontSize },
        box: { fill, stroke: null, radius },
        padding,
      },
    },
  ];
}

function lowerThird(comp: Size): NewLayer[] {
  const barHeight = Math.max(24, Math.round(shortSide(comp) * 0.065));
  const barWidth = Math.round(Math.max(comp.width * 0.34, shortSide(comp) * 0.5));
  const barX = Math.round(comp.width * 0.05);
  const barY = Math.round(comp.height * 0.8);
  const inset = Math.round(barHeight * 0.3);
  const fontSize = Math.round(barHeight * 0.45);
  const lineHeight = Math.round(fontSize * 1.2);
  const transitionIn: StudioTransition = { kind: "slideRight", duration: 10, delay: 0, easing: "easeOut" };
  return [
    { kind: "shape", name: "Lower third bar", shape: "rect", patch: { box: { fill: "#4f8cff", stroke: null, radius: 6 }, ...place(comp, barX, barY, barWidth, barHeight), transitionIn } },
    {
      kind: "text",
      name: "Lower third name",
      patch: {
        text: { text: "Your name", fontSize, fontWeight: 700, color: "#0b0d11", align: "left" },
        ...place(comp, barX + inset, barY + Math.round((barHeight - lineHeight) / 2), barWidth - 2 * inset, lineHeight),
        transitionIn,
      },
    },
  ];
}

function shape(kind: StudioShape, patch: StudioLayerPatch = {}): (comp: Size) => NewLayer[] {
  return () => [{ kind: "shape", shape: kind, patch }];
}

function arrow(comp: Size): NewLayer[] {
  const { strokeWidth, ...box } = arrowMetrics(comp);
  return [{ kind: "shape", shape: "arrow", patch: { ...box, box: { fill: null, stroke: "#a78bfa", strokeWidth } } }];
}

function progressBar(comp: Size): NewLayer[] {
  const height = Math.max(4, Math.round(shortSide(comp) * 0.012));
  return [
    {
      kind: "shape",
      shape: "rect",
      patch: { ...place(comp, 0, comp.height - height, comp.width, height), box: { fill: "#4f8cff", stroke: null, radius: 0 }, transitionIn: { kind: "wipe", duration: WHOLE_CLIP, delay: 0, easing: "linear" } },
    },
  ];
}

function quote(comp: Size): NewLayer[] {
  const [text] = line(comp, 0.36, 0.055, 12, { text: "“A line worth\nremembering.”", fontWeight: 500, fontStyle: "italic" }, {}, 1.3);
  const [from] = line(comp, 0.56, 0.026, 9, { text: "Who said it", fontWeight: 600, color: "#94a3b8" });
  return [{ ...text, name: "Quote" }, { ...from, name: "Quote source" }];
}

export const LIBRARY: readonly LibraryItem[] = [
  { id: "title", group: "text", section: "Styles", title: "Title", label: "Add a text layer", icon: "text", make: (comp) => line(comp, 0.4, 0.088, 12, { text: "Title", fontWeight: 800 }) },
  { id: "subtitle", group: "text", section: "Styles", title: "Subtitle", label: "Add a Subtitle", icon: "text", make: (comp) => line(comp, 0.52, 0.04, 10, { text: "Subtitle", fontWeight: 500, color: "#cbd5e1" }, {}, 1.4) },
  { id: "body", group: "text", section: "Styles", title: "Body", label: "Add body text", icon: "text", make: (comp) => line(comp, 0.42, 0.032, 9, { text: "Write a short paragraph here.\nTwo lines read best.", fontWeight: 400, align: "left", color: "#e2e8f0" }, {}, 1.4) },
  { id: "outline", group: "text", section: "Styles", title: "Outline", label: "Add outlined text", icon: "text", make: (comp) => line(comp, 0.4, 0.1, 14, { text: "OUTLINE", fontWeight: 900, stroke: "#0b0d11", strokeWidth: Math.max(1, Math.round(shortSide(comp) * 0.006)), color: "#ffd54a" }) },
  { id: "neon", group: "text", section: "Styles", title: "Glow", label: "Add glowing text", icon: "text", make: (comp) => line(comp, 0.4, 0.09, 13, { text: "Glow", fontWeight: 700, color: "#e0f2fe" }, { shadows: [{ color: "#38bdf8", x: 0, y: 0, blur: Math.max(8, Math.round(shortSide(comp) * 0.03)), inset: false }] }) },
  { id: "typewriter", group: "text", section: "Animated", title: "Typewriter", label: "Add typewriter text", icon: "text", make: (comp) => line(comp, 0.42, 0.055, 11, { text: "Typed as you watch", fontWeight: 600 }, { textAnimation: { in: { kind: "typewriter", unit: "character", duration: 1, stagger: 2, easing: "linear" } } }) },
  { id: "rise", group: "text", section: "Animated", title: "Rising words", label: "Add rising words", icon: "text", make: (comp) => line(comp, 0.42, 0.07, 12, { text: "Words rise in", fontWeight: 800 }, { textAnimation: { in: { kind: "rise", unit: "word", duration: 14, stagger: 5, easing: "easeOut" } } }) },
  { id: "pop", group: "text", section: "Animated", title: "Popping letters", label: "Add popping letters", icon: "text", make: (comp) => line(comp, 0.42, 0.09, 13, { text: "Pop!", fontWeight: 900, color: "#fda4af" }, { textAnimation: { in: { kind: "pop", unit: "character", duration: 12, stagger: 3, easing: "spring" } } }) },
  { id: "blur-in", group: "text", section: "Animated", title: "Focus in", label: "Add text that comes into focus", icon: "text", make: (comp) => line(comp, 0.42, 0.075, 12, { text: "Into focus", fontWeight: 600 }, { textAnimation: { in: { kind: "blur", unit: "word", duration: 18, stagger: 6, easing: "easeOut" }, out: { kind: "fade", unit: "line", duration: 10, stagger: 0, easing: "easeIn" } } }) },
  { id: "rect", group: "shapes", section: "Shapes", title: "Rectangle", label: "Add a shape layer", icon: "shape", make: shape("rect") },
  { id: "ellipse", group: "shapes", section: "Shapes", title: "Ellipse", label: "Add an ellipse", icon: "shape", make: shape("ellipse") },
  { id: "triangle", group: "shapes", section: "Shapes", title: "Triangle", label: "Add a triangle", icon: "shape", make: shape("triangle") },
  { id: "star", group: "shapes", section: "Shapes", title: "Star", label: "Add a star", icon: "shape", make: shape("star", { box: { fill: "#ffd54a" } }) },
  { id: "line", group: "shapes", section: "Shapes", title: "Line", label: "Add a line", icon: "shape", make: (comp) => [{ kind: "shape", shape: "line", patch: { ...place(comp, Math.round(comp.width * 0.3), Math.round(comp.height * 0.5), Math.round(comp.width * 0.4), Math.max(2, Math.round(shortSide(comp) * 0.02))), box: { fill: null, stroke: "#ffffff", strokeWidth: Math.max(2, Math.round(shortSide(comp) / 180)) } } }] },
  { id: "arrow", group: "shapes", section: "Shapes", title: "Arrow", label: "Add an Arrow", icon: "shape", make: arrow },
  { id: "frame", group: "shapes", section: "Shapes", title: "Outline box", label: "Add an outline box", icon: "shape", make: shape("rect", { box: { fill: null, stroke: "#ffffff", strokeWidth: 3, radius: 8 } }) },
  { id: "lower-third", group: "elements", section: "Titles", title: "Lower third", label: "Add a Lower third", icon: "layers", make: lowerThird },
  { id: "quote", group: "elements", section: "Titles", title: "Quote", label: "Add a quote", icon: "text", make: quote },
  { id: "badge", group: "elements", section: "Badges", title: "New badge", label: "Add a badge layer", icon: "badge", make: (comp) => pill(comp, "NEW", "#34d399", "#06281c") },
  { id: "badge-live", group: "elements", section: "Badges", title: "Live badge", label: "Add a live badge", icon: "badge", make: (comp) => pill(comp, "LIVE", "#ef4444", "#ffffff") },
  { id: "badge-sale", group: "elements", section: "Badges", title: "Sale badge", label: "Add a sale badge", icon: "badge", make: (comp) => pill(comp, "-20%", "#ffd54a", "#3b2f00") },
  { id: "progress", group: "elements", section: "Motion", title: "Progress bar", label: "Add a progress bar", icon: "minus", make: progressBar },
];

export const TRANSITIONS: readonly { kind: TransitionKind; title: string }[] = [
  { kind: "fade", title: "Fade" },
  { kind: "slideUp", title: "Slide up" },
  { kind: "slideDown", title: "Slide down" },
  { kind: "slideLeft", title: "Slide left" },
  { kind: "slideRight", title: "Slide right" },
  { kind: "scalePop", title: "Pop" },
  { kind: "blur", title: "Blur" },
  { kind: "wipe", title: "Wipe" },
  { kind: "circleIris", title: "Iris" },
];

const look = (id: string, title: string, filters: Partial<StudioFilters>): Effect => ({
  id,
  title,
  section: "Filters",
  patch: { filters: { brightness: 1, contrast: 1, saturate: 1, hue: 0, grayscale: 0, sepia: 0, invert: 0, ...filters } },
});

export const EFFECTS: readonly Effect[] = [
  { id: "none", title: "No filter", section: "Filters", patch: { filters: null } },
  look("vivid", "Vivid", { contrast: 1.15, saturate: 1.45 }),
  look("warm", "Warm", { sepia: 0.28, saturate: 1.2, brightness: 1.03 }),
  look("cool", "Cool", { hue: 14, saturate: 0.9, contrast: 1.05 }),
  look("faded", "Faded", { contrast: 0.82, saturate: 0.75, brightness: 1.08 }),
  look("noir", "Black and white", { grayscale: 1, contrast: 1.25 }),
  look("sepia", "Sepia", { sepia: 0.85, contrast: 0.95 }),
  look("night", "Night", { brightness: 0.65, saturate: 0.7, hue: 16 }),
  look("negative", "Negative", { invert: 1 }),
  { id: "soft-shadow", title: "Soft shadow", section: "Looks", patch: { shadows: [{ color: "#00000099", x: 0, y: 8, blur: 24, inset: false }] } },
  { id: "hard-shadow", title: "Hard shadow", section: "Looks", patch: { shadows: [{ color: "#000000", x: 6, y: 6, blur: 0, inset: false }] } },
  { id: "glow", title: "Glow", section: "Looks", patch: { shadows: [{ color: "#60a5fa", x: 0, y: 0, blur: 32, inset: false }] } },
  { id: "blur", title: "Blur", section: "Looks", patch: { blur: 8 } },
  { id: "ghost", title: "Half clear", section: "Looks", patch: { opacity: 0.5 } },
  { id: "screen", title: "Screen", section: "Looks", patch: { blend: "screen" } },
  { id: "multiply", title: "Multiply", section: "Looks", patch: { blend: "multiply" } },
  { id: "plain", title: "Clear effects", section: "Looks", patch: { shadows: [], blur: 0, opacity: 1, blend: "normal" } },
  { id: "text-type", title: "Typewriter", section: "Motion", only: "text", patch: { textAnimation: { in: { kind: "typewriter", unit: "character", duration: 1, stagger: 2, easing: "linear" } } } },
  { id: "text-rise", title: "Rise by word", section: "Motion", only: "text", patch: { textAnimation: { in: { kind: "rise", unit: "word", duration: 14, stagger: 5, easing: "easeOut" } } } },
  { id: "text-drop", title: "Drop by letter", section: "Motion", only: "text", patch: { textAnimation: { in: { kind: "drop", unit: "character", duration: 12, stagger: 2, easing: "bounceOut" } } } },
  { id: "text-none", title: "No text motion", section: "Motion", only: "text", patch: { textAnimation: null } },
];

export function libraryItem(id: string): LibraryItem | undefined {
  return LIBRARY.find((item) => item.id === id);
}

export const isLibraryDrag = (value: unknown): value is LibraryDrag =>
  typeof value === "object" && value !== null && (value as LibraryDrag).kind === "library" && libraryItem((value as LibraryDrag).id) !== undefined;

function fitting(patch: StudioLayerPatch, duration: number): StudioLayerPatch {
  const { transitionIn, transitionOut, ...rest } = patch;
  const fitted = (transition: StudioTransition | null | undefined): StudioTransition | null => {
    if (transition === null || transition === undefined) return null;
    if (transition.duration === WHOLE_CLIP) return { ...transition, duration };
    return duration >= transition.duration ? transition : null;
  };
  const [start, end] = [fitted(transitionIn), fitted(transitionOut)];
  return { ...rest, ...(start === null ? {} : { transitionIn: start }), ...(end === null ? {} : { transitionOut: end }) };
}

export function entranceOf(layer: StudioLayer): number {
  const motion = layer.textAnimation?.in ?? null;
  const units = textMotionAt(layer, 0).in?.poses.length ?? 0;
  const span = layer.transitionIn === null ? null : transitionSpan(layer.transitionIn, layer.duration, false);
  return Math.max(span === null ? 0 : span.start + span.length, motion === null ? 0 : motion.duration + Math.max(0, units - 1) * motion.stagger);
}

function showArrived(store: StudioStore, ids: readonly string[]): void {
  const layers = store.layers();
  const now = store.frame();
  const arrivals = ids.flatMap((id) => {
    const layer = layers.find((candidate) => candidate.id === id);
    if (layer === undefined) return [];
    const start = originOf(layers, layer) + layer.from;
    const arrival = start + Math.min(entranceOf(layer), Math.floor(layer.duration / 2));
    return now >= start && now < arrival ? [arrival] : [];
  });
  if (arrivals.length > 0) store.dispatch({ type: "SEEK", frame: Math.max(...arrivals) });
}

export function addFromLibrary(store: StudioStore, item: LibraryItem, at: { x?: number; y?: number; frame?: number } = {}): void {
  const comp: StudioComp | null = store.comp();
  if (comp === null) return;
  const scene: Scene = comp;
  const layers = item.make(scene);
  const left = Math.min(...layers.map(({ patch }) => patch.x ?? Number.POSITIVE_INFINITY));
  const top = Math.min(...layers.map(({ patch }) => patch.y ?? Number.POSITIVE_INFINITY));
  const right = Math.max(...layers.map(({ patch }) => (patch.x ?? 0) + (patch.width ?? 0)));
  const bottom = Math.max(...layers.map(({ patch }) => (patch.y ?? 0) + (patch.height ?? 0)));
  const moved = at.x !== undefined && at.y !== undefined && Number.isFinite(left) ? { x: at.x - (left + right) / 2, y: at.y - (top + bottom) / 2 } : { x: 0, y: 0 };
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label: `Add ${item.title.toLowerCase()}` });
  const added: string[] = [];
  for (const { kind, name, shape: form, patch } of layers) {
    const id = `layer-${store.ui().nextId}`;
    const point = at.x !== undefined && at.y !== undefined && patch.x === undefined ? { x: at.x, y: at.y } : undefined;
    store.dispatch({ type: "ADD_LAYER", kind, ...(form === undefined ? {} : { shape: form }), ...(point === undefined ? {} : { at: point }), ...(at.frame === undefined ? {} : { from: at.frame }) });
    const layer = store.layers().find((candidate) => candidate.id === id);
    if (layer === undefined) continue;
    added.push(id);
    const box = patch.x === undefined || patch.y === undefined ? {} : { x: Math.round(patch.x + moved.x), y: Math.round(patch.y + moved.y) };
    store.dispatch({ type: "UPDATE_LAYER", id, patch: { ...fitting(patch, layer.duration), ...box, ...(name === undefined ? {} : { name }) } });
  }
  added.forEach((id, index) => store.dispatch({ type: "SELECT_LAYER", id, extend: index > 0 }));
  store.dispatch({ type: "END_GESTURE" });
  stageSettings(store).lastPressed.set("stage");
  if (at.frame === undefined) showArrived(store, added);
}

function editable(store: StudioStore): StudioLayer[] {
  const layers = store.layers();
  return store.selected().filter((layer) => layer.kind !== "audio" && !lockedIn(layers, layer));
}

export function effectTargets(store: StudioStore, effect?: Effect): StudioLayer[] {
  return editable(store).filter((layer) => effect?.only === undefined || layer.kind === effect.only);
}

function oneStep(store: StudioStore, label: string, actions: readonly StudioAction[]): void {
  if (actions.length === 0) return;
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label });
  for (const action of actions) store.dispatch(action);
  store.dispatch({ type: "END_GESTURE" });
}

export function applyEffect(store: StudioStore, effect: { title: string; patch: StudioLayerPatch }, targets: readonly StudioLayer[]): void {
  oneStep(store, effect.title, targets.map(({ id }) => ({ type: "UPDATE_LAYER", id, patch: effect.patch })));
  if (effect.patch.textAnimation?.in != null) showArrived(store, targets.map(({ id }) => id));
}

export function applyTransition(store: StudioStore, kind: TransitionKind, edge: "in" | "out" | "both", targets: readonly StudioLayer[], duration = 12): void {
  const edges = edge === "both" ? (["in", "out"] as const) : [edge];
  const actions = targets.flatMap((layer) =>
    edges.map((side): StudioAction => ({
      type: "SET_TRANSITION",
      id: layer.id,
      edge: side,
      transition: { kind, duration: Math.max(1, Math.min(duration, Math.floor(layer.duration / edges.length))), delay: (side === "in" ? layer.transitionIn : layer.transitionOut)?.delay ?? 0, easing: side === "in" ? "easeOut" : "easeIn" },
    })),
  );
  oneStep(store, "Change transition", actions);
  if (edge !== "out") showArrived(store, targets.map(({ id }) => id));
}

export function clearTransitions(store: StudioStore, targets: readonly StudioLayer[]): void {
  oneStep(store, "Remove transitions", targets.flatMap(({ id }) => (["in", "out"] as const).map((edge): StudioAction => ({ type: "SET_TRANSITION", id, edge, transition: null }))));
}
