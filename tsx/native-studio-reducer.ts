import {
  CENTRE,
  cap,
  clamp,
  CLAMPED_PROPS,
  DEFAULT_LAYER_DURATION,
  DEFAULT_MEDIA,
  defaultLayer,
  EMPTY_DOCUMENT,
  finite,
  isColorProp,
  isEasing,
  isKeyframeProp,
  isKind,
  isLabel,
  isPrintableText,
  isRecord,
  isShape,
  isSourceFor,
  isVisual,
  keyframeFits,
  keyframeRange,
  MAX_COORDINATE,
  MAX_GROUP_DEPTH,
  MAX_GUIDES,
  MAX_LAYERS,
  MAX_MARKER_LABEL,
  MAX_SIZE,
  MAX_TRIM,
  MAX_UNDO,
  MAX_ZOOM,
  MIN_ZOOM,
  normalizeColor,
  sameData,
  takesColorKeyframes,
  takesKeyframes,
  type ColorKeyframe,
  type ColorProp,
  type Keyframe,
  type KeyframeProp,
  type StudioComp,
  type StudioDocument,
  type StudioDocuments,
  type StudioEasing,
  type StudioKind,
  type StudioLabel,
  type StudioLayer,
  type StudioLayerPatch,
  type StudioMarker,
  type StudioMedia,
  type StudioProps,
  type StudioShape,
  type StudioTextStyle,
  type StudioTool,
  type StudioTransition,
} from "./native-studio-model";
import {
  ancestorsOf,
  anchoredAt,
  blockOf,
  invert,
  layerById,
  lockedIn,
  multiply,
  originOf,
  parentMatrix,
  propAt,
  rotatedBounds,
  samplePlaced,
  selectionBounds,
  type LayerBounds,
} from "./native-studio-eval";
import {
  applyPatch,
  canSplit,
  cutTo,
  drawnBounds,
  liftedOut,
  mapAnimated,
  mappedOnce,
  mergeMedia,
  movedBy,
  normalizeTransition,
  setAnimated,
  setAnimatedColor,
  splitBlock,
  trimBlockStart,
  trimEnd,
  upsertKeyframe,
  withLayer,
  withRoot,
} from "./native-studio-edits";
import { fail, parseCueList, parseStudioSidecar, RICH_SIDECAR_FORMAT, SIDECAR_FORMAT, unlistedDocuments } from "./native-studio-sidecar";
import { closeGaps, rippleTrim, rollTrim, scaledFrames, type ClipEdge, type ClipTrims } from "./native-studio-timeline-edits";
import { clampFrame, clampMarks, PLAYBACK_RATES } from "./playback";
import type { Cue } from "./text-motion";

export type StudioTab = "inspector" | "animate" | "markers" | "history" | "problems";
export type StudioAlignEdge = "left" | "centerH" | "right" | "top" | "centerV" | "bottom";
export type StudioAlignTarget = "stage" | "selection";
export type StudioAxis = "horizontal" | "vertical";
export type TrackProp = KeyframeProp | ColorProp;
export type KeyframeRef = { id: string; prop: TrackProp; frame: number };
export type CopiedKeyframe = { id: string; prop: TrackProp; offset: number; value: number | string; easing: StudioEasing };
export type StudioSnapshot = StudioDocument & { compId: string; selectedIds: string[]; label: string };
export type StudioGesture = { pushed: boolean; label?: string; redo?: StudioSnapshot[] };
export type LayerPatch = { id: string; patch: StudioLayerPatch };
export type LayerValue = { id: string; prop: TrackProp; value: number | string };
export type LayerPlace = { id: string; x?: number; y?: number; width?: number; height?: number; rotation?: number; scale?: number; scaleX?: number; scaleY?: number };
export type GestureBase = Pick<StudioState, "activeCompId" | "documents" | "selectedIds" | "selectedKeyframes" | "undoStack" | "redoStack" | "nextId" | "copies" | "inFrame" | "outFrame">;
export type StudioState = {
  comps: StudioComp[];
  activeCompId: string | null;
  documents: Record<string, StudioDocument>;
  tool: StudioTool;
  selectedIds: string[];
  enteredGroup: string | null;
  frame: number;
  playing: boolean;
  loop: boolean;
  rate: number;
  inFrame: number | null;
  outFrame: number | null;
  marksByComp: Record<string, { in: number | null; out: number | null }>;
  zoom: "fit" | number;
  pan: { x: number; y: number };
  safeAreas: boolean;
  grid: boolean;
  activeTab: StudioTab;
  clipboard: StudioLayer[];
  selectedKeyframes: KeyframeRef[];
  keyframeClipboard: CopiedKeyframe[];
  undoStack: StudioSnapshot[];
  redoStack: StudioSnapshot[];
  dirty: boolean;
  saved: StudioDocuments | null;
  nextId: number;
  gesture: StudioGesture | null;
  copies: number;
};
export type StudioAction =
  | { type: "SELECT_TOOL"; tool: StudioTool }
  | { type: "ADD_LAYER"; kind: StudioKind; shape?: StudioShape; at?: { x: number; y: number }; src?: string; size?: { width: number; height: number }; box?: { x: number; y: number; width: number; height: number }; duration?: number; cues?: Cue[]; from?: number; index?: number; parent?: string | null }
  | { type: "UPDATE_LAYER"; id: string; patch: StudioLayerPatch }
  | { type: "UPDATE_LAYERS"; patches: LayerPatch[]; label?: string }
  | { type: "SET_VALUES"; values: LayerValue[]; label?: string }
  | { type: "DELETE_SELECTED" }
  | { type: "DUPLICATE_SELECTED"; delta?: number }
  | { type: "COPY_SELECTED" }
  | { type: "PASTE_CLIPBOARD"; frame?: number }
  | { type: "SELECT_LAYER"; id: string; extend?: boolean }
  | { type: "TOGGLE_SELECT_LAYER"; id: string }
  | { type: "CLEAR_SELECTION" }
  | { type: "MOVE_SELECTED"; dx: number; dy: number }
  | { type: "PLACE_LAYERS"; places: LayerPlace[] }
  | { type: "RESIZE_LAYER"; id: string; x: number; y: number; width: number; height: number }
  | { type: "ROTATE_LAYER"; id: string; rotation: number }
  | { type: "NUDGE_SELECTED"; dx: number; dy: number }
  | { type: "ALIGN_SELECTED"; edge: StudioAlignEdge; to?: StudioAlignTarget }
  | { type: "REORDER_LAYER"; id: string; dir: "up" | "down" | "front" | "back" }
  | { type: "TOGGLE_VISIBLE"; id: string }
  | { type: "TOGGLE_LOCK"; id: string }
  | { type: "SPLIT_CLIP_AT"; id: string; frame: number }
  | { type: "TRIM_CLIP_START"; id: string; from: number }
  | { type: "TRIM_CLIP_END"; id: string; end: number }
  | { type: "MOVE_CLIP"; id: string; from: number }
  | { type: "SET_KEYFRAME"; id: string; prop: KeyframeProp; frame: number; value: number; easing?: StudioEasing }
  | { type: "DELETE_KEYFRAME"; id: string; prop: KeyframeProp; frame: number }
  | { type: "SET_KEYFRAME_EASING"; id: string; prop: KeyframeProp; frame: number; easing: StudioEasing }
  | { type: "SET_TRANSITION"; id: string; edge: "in" | "out"; transition: StudioTransition | null }
  | { type: "ADD_MARKER"; frame: number; label?: string }
  | { type: "DELETE_MARKER"; frame: number }
  | { type: "SEEK"; frame: number }
  | { type: "SET_IN" }
  | { type: "SET_OUT" }
  | { type: "CLEAR_MARKS" }
  | { type: "TOGGLE_PLAY" }
  | { type: "PLAY" }
  | { type: "PAUSE" }
  | { type: "TOGGLE_LOOP" }
  | { type: "SET_RATE"; rate: number }
  | { type: "SET_ZOOM"; zoom: "fit" | number }
  | { type: "SET_PAN"; x: number; y: number }
  | { type: "UNDO" }
  | { type: "REDO" }
  | { type: "SWITCH_COMP"; id: string }
  | { type: "SET_TAB"; tab: StudioTab }
  | { type: "TOGGLE_SAFE" }
  | { type: "TOGGLE_GRID" }
  | { type: "LOAD_SIDECAR"; json: unknown; documents?: never; format?: never }
  | { type: "LOAD_SIDECAR"; documents: StudioDocuments; format: number; json?: never }
  | { type: "MARK_SAVED"; documents?: StudioDocuments }
  | { type: "RESTORE_DOCUMENTS"; documents: StudioDocuments }
  | { type: "COPY_DOCUMENT"; from: string }
  | { type: "SYNC_PLAYBACK"; frame?: number; playing?: boolean; loop?: boolean; rate?: number; inFrame?: number | null; outFrame?: number | null; compId?: string }
  | { type: "LOAD_COMPS"; comps: StudioComp[] }
  | { type: "SELECT_LAYERS"; ids: string[]; extend?: boolean }
  | { type: "SELECT_ALL" }
  | { type: "INVERT_SELECTION" }
  | { type: "ENTER_GROUP"; id: string; select?: string }
  | { type: "LEAVE_GROUP" }
  | { type: "GROUP_SELECTED" }
  | { type: "UNGROUP_SELECTED" }
  | { type: "MOVE_LAYER_TO"; id: string; index: number; parent: string | null }
  | { type: "MOVE_LAYERS_TO"; ids: string[]; index: number; parent: string | null }
  | { type: "MOVE_CLIPS"; ids: string[]; delta: number }
  | { type: "RIPPLE_TRIM"; id: string; edge: ClipEdge; to: number }
  | { type: "ROLL_CLIPS"; left: string; right: string; to: number }
  | { type: "CLOSE_GAPS"; ids: string[] }
  | { type: "RIPPLE_DELETE" }
  | { type: "SLIP_CLIP"; id: string; seconds: number }
  | { type: "SET_MEDIA"; id: string; patch: Partial<StudioMedia> }
  | { type: "REPLACE_MEDIA"; id: string; src: string }
  | { type: "SET_COLOR_KEYFRAME"; id: string; prop: ColorProp; frame: number; value: string; easing?: StudioEasing }
  | { type: "DELETE_COLOR_KEYFRAME"; id: string; prop: ColorProp; frame: number }
  | { type: "SET_COLOR_KEYFRAME_EASING"; id: string; prop: ColorProp; frame: number; easing: StudioEasing }
  | { type: "SELECT_KEYFRAMES"; keys: KeyframeRef[]; extend?: boolean }
  | { type: "MOVE_KEYFRAMES"; keys: KeyframeRef[]; delta: number }
  | { type: "DELETE_KEYFRAMES"; keys: KeyframeRef[] }
  | { type: "DUPLICATE_KEYFRAMES"; keys: KeyframeRef[]; delta: number }
  | { type: "SCALE_KEYFRAMES"; keys: KeyframeRef[]; pivot: number; factor: number }
  | { type: "SET_KEYFRAMES_EASING"; keys: KeyframeRef[]; easing: StudioEasing }
  | { type: "COPY_KEYFRAMES" }
  | { type: "PASTE_KEYFRAMES"; frame: number }
  | { type: "DISTRIBUTE_SELECTED"; axis: StudioAxis; to?: StudioAlignTarget }
  | { type: "MATCH_SIZE"; dimension: "width" | "height" | "both" }
  | { type: "FLIP"; axis: StudioAxis }
  | { type: "ADD_GUIDE"; axis: "x" | "y"; at: number }
  | { type: "MOVE_GUIDE"; axis: "x" | "y"; index: number; at: number }
  | { type: "DELETE_GUIDE"; axis: "x" | "y"; index: number }
  | { type: "UPDATE_MARKER"; frame: number; patch: { frame?: number; label?: string; color?: StudioLabel | null } }
  | { type: "SET_PROPS"; props: StudioProps | null }
  | { type: "JUMP_TO_HISTORY"; index: number }
  | { type: "SET_MARKS"; inFrame: number | null; outFrame: number | null }
  | { type: "REPLAY_GESTURE"; base: GestureBase; actions: StudioAction[]; label?: string }
  | { type: "BEGIN_GESTURE"; label?: string }
  | { type: "END_GESTURE" }
  | { type: "CANCEL_GESTURE" };

const COPY_OFFSET = 16;
const TOOLS: readonly StudioTool[] = ["select", "text", "shape", "badge", "hand", "razor", "slip"];
export const STUDIO_TABS: readonly StudioTab[] = ["inspector", "animate", "markers", "history", "problems"];
const EDGES: readonly StudioAlignEdge[] = ["left", "centerH", "right", "top", "centerV", "bottom"];
const AXES: readonly StudioAxis[] = ["horizontal", "vertical"];
const DIRECTIONS: readonly ("up" | "down" | "front" | "back")[] = ["up", "down", "front", "back"];

const HISTORY_LABELS: Partial<Record<StudioAction["type"], string>> = {
  UPDATE_LAYER: "Edit layer",
  UPDATE_LAYERS: "Edit layers",
  SET_VALUES: "Edit layers",
  DELETE_SELECTED: "Delete",
  DUPLICATE_SELECTED: "Duplicate",
  PASTE_CLIPBOARD: "Paste",
  MOVE_SELECTED: "Move",
  PLACE_LAYERS: "Transform",
  RESIZE_LAYER: "Resize",
  ROTATE_LAYER: "Rotate",
  NUDGE_SELECTED: "Nudge",
  ALIGN_SELECTED: "Align",
  REORDER_LAYER: "Reorder",
  TOGGLE_VISIBLE: "Show or hide",
  TOGGLE_LOCK: "Lock or unlock",
  SPLIT_CLIP_AT: "Split clip",
  TRIM_CLIP_START: "Trim start",
  TRIM_CLIP_END: "Trim end",
  MOVE_CLIP: "Move clip",
  SET_KEYFRAME: "Set keyframe",
  DELETE_KEYFRAME: "Delete keyframe",
  SET_KEYFRAME_EASING: "Change easing",
  SET_TRANSITION: "Change transition",
  ADD_MARKER: "Toggle marker",
  DELETE_MARKER: "Delete marker",
  GROUP_SELECTED: "Group",
  UNGROUP_SELECTED: "Ungroup",
  MOVE_LAYER_TO: "Reorder",
  MOVE_LAYERS_TO: "Reorder",
  MOVE_CLIPS: "Move clips",
  RIPPLE_TRIM: "Ripple trim",
  ROLL_CLIPS: "Roll edit",
  CLOSE_GAPS: "Close gaps",
  DUPLICATE_KEYFRAMES: "Duplicate keyframes",
  SCALE_KEYFRAMES: "Stretch keyframes",
  SET_KEYFRAMES_EASING: "Change easing",
  RIPPLE_DELETE: "Ripple delete",
  SLIP_CLIP: "Slip clip",
  SET_MEDIA: "Edit media",
  REPLACE_MEDIA: "Replace media",
  SET_COLOR_KEYFRAME: "Set colour keyframe",
  DELETE_COLOR_KEYFRAME: "Delete keyframe",
  SET_COLOR_KEYFRAME_EASING: "Change easing",
  MOVE_KEYFRAMES: "Move keyframes",
  DELETE_KEYFRAMES: "Delete keyframes",
  PASTE_KEYFRAMES: "Paste keyframes",
  DISTRIBUTE_SELECTED: "Distribute",
  MATCH_SIZE: "Match size",
  FLIP: "Flip",
  ADD_GUIDE: "Add guide",
  MOVE_GUIDE: "Move guide",
  DELETE_GUIDE: "Delete guide",
  UPDATE_MARKER: "Edit marker",
  SET_PROPS: "Edit props",
  COPY_DOCUMENT: "Copy overlay",
};

function historyLabel(action: StudioAction): string {
  if ((action.type === "UPDATE_LAYERS" || action.type === "SET_VALUES") && action.label !== undefined) return action.label;
  return action.type === "ADD_LAYER" ? `Add ${action.kind}` : (HISTORY_LABELS[action.type] ?? "Edit");
}

export type StudioHistory = { labels: string[]; index: number };

export function historyOf(state: Pick<StudioState, "undoStack" | "redoStack">): StudioHistory {
  const labels = [...state.undoStack, ...state.redoStack.slice().reverse()].map((snapshot) => snapshot.label);
  return { labels, index: state.undoStack.length };
}

export function sameDocuments(a: StudioDocuments, b: StudioDocuments): boolean {
  return documentsEqual(a, b);
}

export function initialStudioState(overrides: Partial<StudioState> = {}): StudioState {
  return {
    comps: [],
    activeCompId: null,
    documents: {},
    tool: "select",
    selectedIds: [],
    enteredGroup: null,
    frame: 0,
    playing: false,
    loop: false,
    rate: 1,
    inFrame: null,
    outFrame: null,
    marksByComp: {},
    zoom: "fit",
    pan: { x: 0, y: 0 },
    safeAreas: false,
    grid: false,
    activeTab: "inspector",
    clipboard: [],
    selectedKeyframes: [],
    keyframeClipboard: [],
    undoStack: [],
    redoStack: [],
    dirty: false,
    saved: null,
    nextId: 1,
    gesture: null,
    copies: 0,
    ...overrides,
  };
}

type FieldKind = "string" | "number" | "number|string" | "number|null" | "string|null" | "boolean" | "object" | "array" | "object|null" | "any";
type ActionFields = { required: [string, FieldKind][]; optional: [string, FieldKind][]; either?: readonly (readonly string[])[] };
const ACTION_FIELDS: Record<StudioAction["type"], ActionFields> = {
  SELECT_TOOL: { required: [["tool", "string"]], optional: [] },
  ADD_LAYER: { required: [["kind", "string"]], optional: [["shape", "string"], ["at", "object"], ["src", "string"], ["size", "object"], ["box", "object"], ["duration", "number"], ["cues", "array"], ["from", "number"], ["index", "number"], ["parent", "string|null"]] },
  UPDATE_LAYER: { required: [["id", "string"], ["patch", "object"]], optional: [] },
  UPDATE_LAYERS: { required: [["patches", "array"]], optional: [["label", "string"]] },
  SET_VALUES: { required: [["values", "array"]], optional: [["label", "string"]] },
  DELETE_SELECTED: { required: [], optional: [] },
  DUPLICATE_SELECTED: { required: [], optional: [["delta", "number"]] },
  COPY_SELECTED: { required: [], optional: [] },
  PASTE_CLIPBOARD: { required: [], optional: [["frame", "number"]] },
  SELECT_LAYER: { required: [["id", "string"]], optional: [["extend", "boolean"]] },
  TOGGLE_SELECT_LAYER: { required: [["id", "string"]], optional: [] },
  CLEAR_SELECTION: { required: [], optional: [] },
  MOVE_SELECTED: { required: [["dx", "number"], ["dy", "number"]], optional: [] },
  PLACE_LAYERS: { required: [["places", "array"]], optional: [] },
  RESIZE_LAYER: { required: [["id", "string"], ["x", "number"], ["y", "number"], ["width", "number"], ["height", "number"]], optional: [] },
  ROTATE_LAYER: { required: [["id", "string"], ["rotation", "number"]], optional: [] },
  NUDGE_SELECTED: { required: [["dx", "number"], ["dy", "number"]], optional: [] },
  ALIGN_SELECTED: { required: [["edge", "string"]], optional: [["to", "string"]] },
  REORDER_LAYER: { required: [["id", "string"], ["dir", "string"]], optional: [] },
  TOGGLE_VISIBLE: { required: [["id", "string"]], optional: [] },
  TOGGLE_LOCK: { required: [["id", "string"]], optional: [] },
  SPLIT_CLIP_AT: { required: [["id", "string"], ["frame", "number"]], optional: [] },
  TRIM_CLIP_START: { required: [["id", "string"], ["from", "number"]], optional: [] },
  TRIM_CLIP_END: { required: [["id", "string"], ["end", "number"]], optional: [] },
  MOVE_CLIP: { required: [["id", "string"], ["from", "number"]], optional: [] },
  SET_KEYFRAME: { required: [["id", "string"], ["prop", "string"], ["frame", "number"], ["value", "number"]], optional: [["easing", "string"]] },
  DELETE_KEYFRAME: { required: [["id", "string"], ["prop", "string"], ["frame", "number"]], optional: [] },
  SET_KEYFRAME_EASING: { required: [["id", "string"], ["prop", "string"], ["frame", "number"], ["easing", "string"]], optional: [] },
  SET_TRANSITION: { required: [["id", "string"], ["edge", "string"]], optional: [["transition", "object|null"]] },
  ADD_MARKER: { required: [["frame", "number"]], optional: [["label", "string"]] },
  DELETE_MARKER: { required: [["frame", "number"]], optional: [] },
  SEEK: { required: [["frame", "number"]], optional: [] },
  SET_IN: { required: [], optional: [] },
  SET_OUT: { required: [], optional: [] },
  CLEAR_MARKS: { required: [], optional: [] },
  TOGGLE_PLAY: { required: [], optional: [] },
  PLAY: { required: [], optional: [] },
  PAUSE: { required: [], optional: [] },
  TOGGLE_LOOP: { required: [], optional: [] },
  SET_RATE: { required: [["rate", "number"]], optional: [] },
  SET_ZOOM: { required: [["zoom", "number|string"]], optional: [] },
  SET_PAN: { required: [["x", "number"], ["y", "number"]], optional: [] },
  UNDO: { required: [], optional: [] },
  REDO: { required: [], optional: [] },
  SWITCH_COMP: { required: [["id", "string"]], optional: [] },
  SET_TAB: { required: [["tab", "string"]], optional: [] },
  TOGGLE_SAFE: { required: [], optional: [] },
  TOGGLE_GRID: { required: [], optional: [] },
  // why: the store hands LOAD_SIDECAR documents it parsed between macrotasks; json stays for one-call callers such as the model-checker mirror and the tests.
  LOAD_SIDECAR: { required: [], optional: [["json", "any"], ["documents", "object"], ["format", "number"]], either: [["json"], ["documents", "format"]] },
  MARK_SAVED: { required: [], optional: [["documents", "object"]] },
  RESTORE_DOCUMENTS: { required: [["documents", "object"]], optional: [] },
  COPY_DOCUMENT: { required: [["from", "string"]], optional: [] },
  SYNC_PLAYBACK: {
    required: [],
    optional: [["frame", "number"], ["playing", "boolean"], ["loop", "boolean"], ["rate", "number"], ["inFrame", "number|null"], ["outFrame", "number|null"], ["compId", "string"]],
  },
  LOAD_COMPS: { required: [["comps", "array"]], optional: [] },
  SELECT_LAYERS: { required: [["ids", "array"]], optional: [["extend", "boolean"]] },
  SELECT_ALL: { required: [], optional: [] },
  INVERT_SELECTION: { required: [], optional: [] },
  ENTER_GROUP: { required: [["id", "string"]], optional: [["select", "string"]] },
  LEAVE_GROUP: { required: [], optional: [] },
  GROUP_SELECTED: { required: [], optional: [] },
  UNGROUP_SELECTED: { required: [], optional: [] },
  MOVE_LAYER_TO: { required: [["id", "string"], ["index", "number"], ["parent", "string|null"]], optional: [] },
  MOVE_LAYERS_TO: { required: [["ids", "array"], ["index", "number"], ["parent", "string|null"]], optional: [] },
  RIPPLE_TRIM: { required: [["id", "string"], ["edge", "string"], ["to", "number"]], optional: [] },
  ROLL_CLIPS: { required: [["left", "string"], ["right", "string"], ["to", "number"]], optional: [] },
  CLOSE_GAPS: { required: [["ids", "array"]], optional: [] },
  DUPLICATE_KEYFRAMES: { required: [["keys", "array"], ["delta", "number"]], optional: [] },
  SCALE_KEYFRAMES: { required: [["keys", "array"], ["pivot", "number"], ["factor", "number"]], optional: [] },
  SET_KEYFRAMES_EASING: { required: [["keys", "array"], ["easing", "string"]], optional: [] },
  SET_MARKS: { required: [["inFrame", "number|null"], ["outFrame", "number|null"]], optional: [] },
  REPLAY_GESTURE: { required: [["base", "object"], ["actions", "array"]], optional: [["label", "string"]] },
  MOVE_CLIPS: { required: [["ids", "array"], ["delta", "number"]], optional: [] },
  RIPPLE_DELETE: { required: [], optional: [] },
  SLIP_CLIP: { required: [["id", "string"], ["seconds", "number"]], optional: [] },
  SET_MEDIA: { required: [["id", "string"], ["patch", "object"]], optional: [] },
  REPLACE_MEDIA: { required: [["id", "string"], ["src", "string"]], optional: [] },
  SET_COLOR_KEYFRAME: { required: [["id", "string"], ["prop", "string"], ["frame", "number"], ["value", "string"]], optional: [["easing", "string"]] },
  DELETE_COLOR_KEYFRAME: { required: [["id", "string"], ["prop", "string"], ["frame", "number"]], optional: [] },
  SET_COLOR_KEYFRAME_EASING: { required: [["id", "string"], ["prop", "string"], ["frame", "number"], ["easing", "string"]], optional: [] },
  SELECT_KEYFRAMES: { required: [["keys", "array"]], optional: [["extend", "boolean"]] },
  MOVE_KEYFRAMES: { required: [["keys", "array"], ["delta", "number"]], optional: [] },
  DELETE_KEYFRAMES: { required: [["keys", "array"]], optional: [] },
  COPY_KEYFRAMES: { required: [], optional: [] },
  PASTE_KEYFRAMES: { required: [["frame", "number"]], optional: [] },
  DISTRIBUTE_SELECTED: { required: [["axis", "string"]], optional: [["to", "string"]] },
  MATCH_SIZE: { required: [["dimension", "string"]], optional: [] },
  FLIP: { required: [["axis", "string"]], optional: [] },
  ADD_GUIDE: { required: [["axis", "string"], ["at", "number"]], optional: [] },
  MOVE_GUIDE: { required: [["axis", "string"], ["index", "number"], ["at", "number"]], optional: [] },
  DELETE_GUIDE: { required: [["axis", "string"], ["index", "number"]], optional: [] },
  UPDATE_MARKER: { required: [["frame", "number"], ["patch", "object"]], optional: [] },
  SET_PROPS: { required: [["props", "object|null"]], optional: [] },
  JUMP_TO_HISTORY: { required: [["index", "number"]], optional: [] },
  BEGIN_GESTURE: { required: [], optional: [["label", "string"]] },
  END_GESTURE: { required: [], optional: [] },
  CANCEL_GESTURE: { required: [], optional: [] },
};

function fieldMatches(value: unknown, kind: FieldKind): boolean {
  switch (kind) {
    case "string":
      return typeof value === "string";
    case "number":
      return typeof value === "number";
    case "number|string":
      return typeof value === "number" || typeof value === "string";
    case "number|null":
      return typeof value === "number" || value === null;
    case "string|null":
      return typeof value === "string" || value === null;
    case "boolean":
      return typeof value === "boolean";
    case "object":
      return isRecord(value);
    case "array":
      return Array.isArray(value);
    case "object|null":
      return value === null || isRecord(value);
    case "any":
      return true;
  }
}

function payloadProblem(action: Record<string, unknown>, fields: ActionFields): string | null {
  for (const [key, kind] of [...fields.required, ...fields.optional]) {
    if (!(key in action)) {
      if (fields.required.some(([name]) => name === key)) return `${key} is required`;
      continue;
    }
    if (!fieldMatches(action[key], kind)) return `${key} must be ${describeKind(kind)}`;
  }
  const groups = fields.either ?? [];
  const complete = groups.filter((keys) => keys.every((key) => key in action));
  const touched = groups.filter((keys) => keys.some((key) => key in action));
  if (groups.length > 0 && (complete.length !== 1 || touched.length !== 1)) return `exactly one of ${groups.map((keys) => keys.join(" and ")).join(" or ")} is required`;
  return null;
}

function describeKind(kind: FieldKind): string {
  switch (kind) {
    case "string":
      return "a string";
    case "number":
      return "a number";
    case "number|string":
      return "a number or a string";
    case "number|null":
      return "a number or null";
    case "string|null":
      return "a string or null";
    case "boolean":
      return "a boolean";
    case "object":
      return "an object";
    case "array":
      return "an array";
    case "object|null":
      return "an object or null";
    case "any":
      return "given";
  }
}

export function isStudioAction(value: unknown): value is StudioAction {
  if (!isRecord(value) || typeof value.type !== "string") return false;
  const fields = ACTION_FIELDS[value.type as StudioAction["type"]];
  return fields !== undefined && payloadProblem(value, fields) === null;
}

function activeComp(state: StudioState): StudioComp | null {
  return state.comps.find((comp) => comp.id === state.activeCompId) ?? null;
}

function documentOf(state: StudioState): StudioDocument {
  const id = state.activeCompId;
  return (id !== null && state.documents[id]) || EMPTY_DOCUMENT;
}

function sameStrings(a: readonly string[], b: readonly string[]): boolean {
  return a === b || (a.length === b.length && a.every((item, index) => item === b[index]));
}

const knownTwins = new WeakMap<StudioLayer, StudioLayer>();

function sameLayer(a: StudioLayer, b: StudioLayer): boolean {
  if (a === b || knownTwins.get(b) === a) return true;
  if (!sameData(a, b)) return false;
  knownTwins.set(b, a);
  return true;
}

function sameDocument(a: StudioDocument, b: StudioDocument): boolean {
  if (a === b) return true;
  const { layers, ...rest } = a;
  const { layers: others, ...otherRest } = b;
  return layers.length === others.length && sameData(rest, otherRest) && (layers === others || layers.every((layer, index) => sameLayer(layer, others[index])));
}

function documentsEqual(a: StudioDocuments, b: StudioDocuments): boolean {
  if (a === b) return true;
  for (const id of new Set([...Object.keys(a), ...Object.keys(b)])) if (!sameDocument(a[id] ?? EMPTY_DOCUMENT, b[id] ?? EMPTY_DOCUMENT)) return false;
  return true;
}

function documentsDirty(state: StudioState): boolean {
  if (state.saved !== null) return !documentsEqual(state.documents, state.saved);
  return Object.values(state.documents).some((doc) => !sameData(doc, EMPTY_DOCUMENT));
}

function defined(values: object): object {
  return Object.fromEntries(Object.entries(values).filter(([, value]) => value !== undefined));
}

function apply(state: StudioState, changes: Partial<StudioState>): StudioState {
  const next = defined(changes) as Partial<StudioState>;
  const keys = Object.keys(next) as (keyof StudioState)[];
  return keys.some((key) => !Object.is(state[key], next[key])) ? { ...state, ...next } : state;
}

function replaceLayer(layers: StudioLayer[], id: string, make: (layer: StudioLayer) => StudioLayer): StudioLayer[] {
  for (let index = 0; index < layers.length; index++) {
    const layer = layers[index];
    if (layer.id !== id) continue;
    const next = make(layer);
    if (next === layer) return layers;
    const out = layers.slice();
    out[index] = next;
    return out;
  }
  return layers;
}

function unlockedRoots(layers: readonly StudioLayer[], ids: readonly string[]): StudioLayer[] {
  const chosen = new Set(ids);
  return layers.filter((layer) => {
    if (!chosen.has(layer.id) || layer.locked) return false;
    return layer.parent === null || ancestorsOf(layers, layer).every((group) => !group.locked && !chosen.has(group.id));
  });
}

function unlockedBlocks(layers: readonly StudioLayer[], ids: readonly string[]): StudioLayer[][] {
  return unlockedRoots(layers, ids)
    .map((root) => blockOf(layers, root))
    .filter((block) => block.every((layer) => !layer.locked));
}

function mapLayers(layers: StudioLayer[], targets: readonly StudioLayer[], make: (layer: StudioLayer) => StudioLayer): StudioLayer[] {
  const chosen = new Set(targets.map((layer) => layer.id));
  let out: StudioLayer[] | null = null;
  for (let index = 0; index < layers.length; index++) {
    if (!chosen.has(layers[index].id)) continue;
    const next = make(layers[index]);
    if (next === layers[index]) continue;
    if (out === null) out = layers.slice();
    out[index] = next;
  }
  return out ?? layers;
}

function snapshotOf(state: StudioState, doc: StudioDocument, label: string): StudioSnapshot {
  return { ...doc, compId: state.activeCompId ?? "", selectedIds: state.selectedIds, label };
}

function push(stack: StudioSnapshot[], snapshot: StudioSnapshot): StudioSnapshot[] {
  const next = [...stack, snapshot];
  return next.length > MAX_UNDO ? next.slice(next.length - MAX_UNDO) : next;
}

type Change = Partial<Omit<StudioDocument, "layers">> & { selection?: string[]; extra?: Partial<StudioState> };

function commit(state: StudioState, label: string, edit: (layers: StudioLayer[]) => StudioLayer[], { selection, extra = {}, ...fields }: Change): StudioState {
  if (state.activeCompId === null) return state;
  const doc = documentOf(state);
  const next: StudioDocument = { ...doc, ...fields, layers: edit(doc.layers) };
  if (sameData(next.markers, doc.markers)) next.markers = doc.markers;
  if (sameData(next.guides, doc.guides)) next.guides = doc.guides;
  if (sameData(next.props, doc.props)) next.props = doc.props;
  if (next.guides === undefined) delete next.guides;
  if (next.props === undefined) delete next.props;
  const chosen = selection ?? (next.layers.length < doc.layers.length ? state.selectedIds.filter((id) => layerById(next.layers, id) !== undefined) : state.selectedIds);
  const selectedIds = sameStrings(chosen, state.selectedIds) ? state.selectedIds : chosen;
  const edited = next.layers !== doc.layers || next.markers !== doc.markers || next.guides !== doc.guides || next.props !== doc.props;
  if (!edited && selectedIds === state.selectedIds) return apply(state, extra);
  const { gesture } = state;
  const pushes = gesture === null || !gesture.pushed;
  return {
    ...state,
    ...defined(extra),
    documents: { ...state.documents, [state.activeCompId]: next },
    selectedIds,
    undoStack: pushes ? push(state.undoStack, snapshotOf(state, doc, gesture?.label ?? label)) : state.undoStack,
    redoStack: pushes ? [] : state.redoStack,
    gesture: pushes && gesture !== null ? { ...gesture, pushed: true, ...(state.redoStack.length === 0 ? {} : { redo: state.redoStack }) } : gesture,
  };
}

function restore(state: StudioState, snapshot: StudioSnapshot, undoStack: StudioSnapshot[], redoStack: StudioSnapshot[]): StudioState {
  const { compId, selectedIds, label: _label, ...document } = snapshot;
  return { ...state, activeCompId: compId, documents: { ...state.documents, [compId]: document }, selectedIds, selectedKeyframes: [], undoStack, redoStack, gesture: null };
}

function undo(state: StudioState): StudioState {
  const snapshot = state.undoStack[state.undoStack.length - 1];
  if (snapshot === undefined) return state;
  return restore(state, snapshot, state.undoStack.slice(0, -1), push(state.redoStack, snapshotOf(state, documentOf(state), snapshot.label)));
}

function redo(state: StudioState): StudioState {
  const snapshot = state.redoStack[state.redoStack.length - 1];
  if (snapshot === undefined) return state;
  return restore(state, snapshot, push(state.undoStack, snapshotOf(state, documentOf(state), snapshot.label)), state.redoStack.slice(0, -1));
}

function cancelGesture(state: StudioState): StudioState {
  const { gesture } = state;
  const before = state.undoStack[state.undoStack.length - 1];
  if (gesture === null) return state;
  if (!gesture.pushed || before === undefined) return apply(state, { gesture: null });
  return restore(state, before, state.undoStack.slice(0, -1), gesture.redo ?? []);
}

type AddLayer = Extract<StudioAction, { type: "ADD_LAYER" }>;
type Box = { x: number; y: number; width: number; height: number };

function centred(width: number, height: number, comp: StudioComp): Box {
  return { x: (comp.width - width) / 2, y: (comp.height - height) / 2, width, height };
}

function contained(size: unknown, comp: StudioComp, largest: number): Box {
  const given = isRecord(size) && finite(size.width) && finite(size.height) && size.width > 0 && size.height > 0 ? { width: size.width, height: size.height } : { width: comp.width, height: comp.height };
  const fit = Math.min(largest, comp.width / given.width, comp.height / given.height);
  return centred(Math.max(1, Math.round(given.width * fit)), Math.max(1, Math.round(given.height * fit)), comp);
}

function newBox(kind: StudioKind, comp: StudioComp, size: unknown): Box {
  switch (kind) {
    case "text":
      return { x: comp.width * 0.1, y: comp.height * 0.44, width: comp.width * 0.8, height: comp.height * 0.12 };
    case "shape":
      return centred(comp.width * 0.28, Math.min(comp.height * 0.4, comp.width * 0.28), comp);
    case "caption":
      return { x: comp.width * 0.1, y: comp.height * 0.76, width: comp.width * 0.8, height: comp.height * 0.18 };
    case "image":
      return contained(size, comp, 1);
    case "video":
      return contained(size, comp, Infinity);
    case "audio":
      return { x: 0, y: 0, width: 1, height: 1 };
    default:
      return { x: comp.width * 0.4, y: comp.height * 0.1, width: 180, height: 40 };
  }
}

const shortSide = (comp: StudioComp): number => Math.min(comp.width, comp.height);

function newStyle(base: StudioLayer, comp: StudioComp): Partial<StudioLayer> {
  if (base.kind === "text") return { text: { ...(base.text as StudioTextStyle), text: "Title", fontSize: Math.round(shortSide(comp) / 11) } };
  if (base.kind === "caption") return { text: { ...(base.text as StudioTextStyle), fontSize: Math.round(shortSide(comp) / 15) } };
  if (base.kind === "image") return { fit: "contain", box: { fill: null, stroke: null, strokeWidth: 0, radius: 0, corners: null } };
  if (base.kind === "video") return { fit: "contain" };
  if (base.kind !== "shape") return {};
  return { box: { fill: "#86aaff", stroke: null, strokeWidth: Math.max(2, Math.round(shortSide(comp) / 90)), radius: base.shape === "rect" ? Math.round(shortSide(comp) * 0.04) : null, corners: null } };
}

function boxAround(layer: StudioLayer, at: { x: number; y: number }, comp: StudioComp): Partial<StudioLayer> {
  let { width, height } = layer;
  const changes: Partial<StudioLayer> = {};
  if (layer.kind === "text") {
    const fontSize = Math.round(shortSide(comp) / 11);
    [width, height] = [Math.min(comp.width * 0.5, 480), Math.round(fontSize * 1.3)];
    changes.text = { ...(layer.text as StudioTextStyle), fontSize, align: "center" };
  } else if (layer.kind === "shape") {
    width = height = Math.min(240, comp.width / 2, comp.height / 2);
  }
  return { ...changes, width, height, x: clamp(at.x - width / 2, 0, comp.width - width), y: clamp(at.y - height / 2, 0, comp.height - height) };
}

function isBox(value: unknown): value is Box {
  return isRecord(value) && [value.x, value.y, value.width, value.height].every(finite) && (value.width as number) >= 1 && (value.height as number) >= 1;
}

function heldBox({ x, y, width, height }: Box): Box {
  return { x: clamp(x, -MAX_COORDINATE, MAX_COORDINATE), y: clamp(y, -MAX_COORDINATE, MAX_COORDINATE), width: Math.min(width, MAX_SIZE), height: Math.min(height, MAX_SIZE) };
}

function newLayer(state: StudioState, comp: StudioComp, action: AddLayer): StudioLayer | null {
  const { kind, src, at } = action;
  if (kind === "group") return null;
  const sourced = kind === "image" || kind === "video" || kind === "audio";
  if (sourced && (src === undefined || !isSourceFor(kind, src))) return null;
  const base = defaultLayer(kind, isShape(action.shape) ? action.shape : "rect", comp.fps);
  let layer: StudioLayer = { ...base, ...newStyle(base, comp), ...newBox(kind, comp, action.size) };
  if (sourced) layer.src = src ?? null;
  if (layer.caption !== null && action.cues !== undefined) layer.caption = { ...layer.caption, cues: parseCueList(action.cues) ?? [] };
  if (at !== undefined && finite(at.x) && finite(at.y) && isVisual(kind)) layer = { ...layer, ...boxAround(layer, at, comp) };
  if (isBox(action.box) && isVisual(kind)) layer = { ...layer, ...heldBox(action.box) };
  const from = clampFrame(finite(action.from) ? action.from : state.frame, comp.duration);
  const wanted = finite(action.duration) ? Math.round(action.duration) : DEFAULT_LAYER_DURATION;
  return { ...layer, id: `layer-${state.nextId}`, name: `${cap(kind)} ${state.nextId}`, from, duration: Math.max(1, Math.min(wanted, comp.duration - from)) };
}

function siblingRoots(layers: readonly StudioLayer[], parent: string | null): StudioLayer[] {
  return layers.filter((layer) => layer.parent === parent);
}

function insertBlock(layers: readonly StudioLayer[], block: readonly StudioLayer[], parent: string | null, index: number): StudioLayer[] {
  const next = siblingRoots(layers, parent)[Math.max(0, index)];
  const group = layerById(layers, parent);
  const before = next !== undefined ? layers.indexOf(blockOf(layers, next)[0]) : group !== undefined ? layers.indexOf(group) : layers.length;
  return [...layers.slice(0, before), ...block, ...layers.slice(before)];
}

function without(layers: readonly StudioLayer[], block: readonly StudioLayer[]): StudioLayer[] {
  const gone = new Set(block);
  return layers.filter((layer) => !gone.has(layer));
}

function reordered(layers: StudioLayer[], block: readonly StudioLayer[], index: number): StudioLayer[] {
  const { parent } = block[block.length - 1];
  const next = insertBlock(without(layers, block), block, parent, index);
  return next.every((layer, at) => layer === layers[at]) ? layers : next;
}

function depthBelow(block: readonly StudioLayer[]): number {
  const root = block[block.length - 1];
  return Math.max(0, ...block.map((layer) => ancestorsOf(block, layer).filter((group) => group !== root).length + (layer === root ? 0 : 1)));
}

function depthOf(layers: readonly StudioLayer[], parent: string | null): number {
  const group = layerById(layers, parent);
  return group === undefined ? 0 : ancestorsOf(layers, group).length + 1;
}

function spaceLength(layers: readonly StudioLayer[], layer: StudioLayer, total: number): number {
  return layerById(layers, layer.parent)?.duration ?? total;
}

type Copies = { blocks: StudioLayer[][]; nextId: number };

type CopyPlace = { offset: number; shift: number };

function copiesOf(state: StudioState, sources: readonly StudioLayer[][], comp: StudioComp | null, total: number, { offset, shift }: CopyPlace): Copies {
  const { layers } = documentOf(state);
  let n = state.nextId;
  let room = MAX_LAYERS - layers.length;
  const used = new Set(layers.map((layer) => layer.name));
  const blocks: StudioLayer[][] = [];
  for (const block of sources) {
    if (block.length > room) break;
    room -= block.length;
    const ids = new Map(block.map((layer, index) => [layer.id, `layer-${n + index}`]));
    const renamed = block.map((source) => {
      let name = `${cap(source.kind)} ${n}`;
      while (used.has(name)) name = `${cap(source.kind)} ${Number(name.slice(name.lastIndexOf(" ") + 1)) + 1}`;
      used.add(name);
      n += 1;
      return { ...source, id: ids.get(source.id) ?? source.id, name, parent: ids.get(source.parent ?? "") ?? source.parent };
    });
    const root = renamed[renamed.length - 1];
    const length = spaceLength(layers, root, total);
    const from = clamp(root.from + shift, 0, Math.max(0, length - 1));
    const duration = Math.min(root.duration, Math.max(1, length - from));
    const cut = { ...root, ...cutTo(root, duration, comp), from, duration, locked: false };
    const moved = mapAnimated(mapAnimated(cut, "x", (x) => x + offset), "y", (y) => y + offset);
    blocks.push([...renamed.slice(0, -1), moved]);
  }
  return { blocks, nextId: n };
}

function clipboardBlocks(clipboard: readonly StudioLayer[]): StudioLayer[][] {
  const blocks: StudioLayer[][] = [];
  let open: StudioLayer[] = [];
  for (const layer of clipboard) {
    open.push(layer);
    if (layer.parent !== null) continue;
    blocks.push(open);
    open = [];
  }
  return blocks;
}

function copyBlocks(state: StudioState, sources: readonly StudioLayer[][], label: string, comp: StudioComp | null, total: number, shift = 0): StudioState {
  const { blocks, nextId } = copiesOf(state, sources, comp, total, { offset: shift === 0 ? COPY_OFFSET * (state.copies + 1) : 0, shift });
  if (blocks.length === 0) return state;
  return commit(state, label, (layers) => blocks.reduce((all, block) => insertBlock(all, block, block[block.length - 1].parent, Number.MAX_SAFE_INTEGER), layers), {
    selection: blocks.map((block) => block[block.length - 1].id),
    extra: { nextId, copies: state.copies + 1 },
  });
}

function duplicateClips(state: StudioState, delta: number, label: string, comp: StudioComp, total: number): StudioState {
  const { layers } = documentOf(state);
  const roots = unlockedRoots(layers, state.selectedIds);
  if (roots.length === 0) return state;
  const shift = heldShift(layers, roots, delta, total);
  const { blocks, nextId } = copiesOf(state, roots.map((root) => blockOf(layers, root)), comp, total, { offset: 0, shift });
  if (blocks.length === 0) return state;
  const place = (all: StudioLayer[], block: StudioLayer[], index: number): StudioLayer[] => {
    const source = roots[index];
    return insertBlock(all, block, source.parent, siblingRoots(all, source.parent).indexOf(source) + 1);
  };
  return commit(state, label, (all) => blocks.reduce(place, all), { selection: blocks.map((block) => block[block.length - 1].id), extra: { nextId } });
}

function heldShift(layers: readonly StudioLayer[], roots: readonly StudioLayer[], delta: number, total: number): number {
  const least = Math.max(...roots.map((root) => -root.from));
  const most = Math.min(...roots.map((root) => Math.max(0, spaceLength(layers, root, total) - root.duration - root.from)));
  return clamp(Math.round(delta), least, most);
}

function alignLayers(layers: StudioLayer[], targets: StudioLayer[], edge: StudioAlignEdge, comp: StudioComp, frame: number, to: StudioAlignTarget): StudioLayer[] {
  const drawn = new Map(targets.map((layer) => [layer.id, drawnBounds(layers, layer, frame)]));
  const box = to === "stage" ? { left: 0, top: 0, right: comp.width, bottom: comp.height } : selectionBounds([...drawn.values()]);
  if (box === null) return layers;
  const shift = (bounds: LayerBounds): [dx: number, dy: number] => {
    switch (edge) {
      case "left":
        return [box.left - bounds.left, 0];
      case "centerH":
        return [box.left + (box.right - box.left) / 2 - (bounds.right - bounds.left) / 2 - bounds.left, 0];
      case "right":
        return [box.right - (bounds.right - bounds.left) - bounds.left, 0];
      case "top":
        return [0, box.top - bounds.top];
      case "centerV":
        return [0, box.top + (box.bottom - box.top) / 2 - (bounds.bottom - bounds.top) / 2 - bounds.top];
      case "bottom":
        return [0, box.bottom - (bounds.bottom - bounds.top) - bounds.top];
    }
  };
  return mapLayers(layers, targets, (layer) => {
    const bounds = drawn.get(layer.id);
    return bounds === undefined ? layer : movedBy(layers, layer, ...shift(bounds), frame);
  });
}

function distributeLayers(layers: StudioLayer[], targets: StudioLayer[], axis: StudioAxis, frame: number, stage: StudioComp | null): StudioLayer[] {
  const [near, far] = axis === "horizontal" ? (["left", "right"] as const) : (["top", "bottom"] as const);
  const spans = targets.map((layer) => ({ layer, bounds: drawnBounds(layers, layer, frame) })).sort((a, b) => a.bounds[near] + a.bounds[far] - b.bounds[near] - b.bounds[far]);
  const first = stage === null ? spans[0].bounds[near] : 0;
  const last = stage === null ? spans[spans.length - 1].bounds[far] : axis === "horizontal" ? stage.width : stage.height;
  const used = spans.reduce((sum, { bounds }) => sum + bounds[far] - bounds[near], 0);
  const gap = (last - first - used) / (spans.length - 1);
  const shifts = new Map<string, number>();
  let cursor = first;
  for (const { layer, bounds } of spans) {
    shifts.set(layer.id, cursor - bounds[near]);
    cursor += bounds[far] - bounds[near] + gap;
  }
  return mapLayers(layers, (stage === null ? spans.slice(1, -1) : spans).map(({ layer }) => layer), (layer) => {
    const by = shifts.get(layer.id) ?? 0;
    return axis === "horizontal" ? movedBy(layers, layer, by, 0, frame) : movedBy(layers, layer, 0, by, frame);
  });
}

function drawnScale(layer: StudioLayer, local: number): { x: number; y: number } {
  const scale = propAt(layer, "scale", local);
  return { x: Math.abs(scale * propAt(layer, "scaleX", local)), y: Math.abs(scale * propAt(layer, "scaleY", local)) };
}

function localOf(layers: readonly StudioLayer[], layer: StudioLayer, frame: number): number {
  return frame - originOf(layers, layer) - layer.from;
}

function matchSize(layers: StudioLayer[], targets: StudioLayer[], reference: StudioLayer, dimension: "width" | "height" | "both", frame: number): StudioLayer[] {
  const from = localOf(layers, reference, frame);
  const scale = drawnScale(reference, from);
  const width = propAt(reference, "width", from) * scale.x;
  const height = propAt(reference, "height", from) * scale.y;
  return mapLayers(layers, targets.filter((layer) => layer !== reference && isVisual(layer.kind)), (layer) => {
    const local = localOf(layers, layer, frame);
    const own = drawnScale(layer, local);
    const wide = dimension === "height" || own.x === 0 ? layer : setAnimated(layer, "width", Math.max(1, width / own.x), local);
    return dimension === "width" || own.y === 0 ? wide : setAnimated(wide, "height", Math.max(1, height / own.y), local);
  });
}

function groupSelected(state: StudioState, comp: StudioComp, label: string): StudioState {
  const { layers } = documentOf(state);
  const blocks = unlockedBlocks(layers, state.selectedIds);
  if (blocks.length === 0 || layers.length >= MAX_LAYERS) return state;
  const roots = blocks.map((block) => block[block.length - 1]);
  const { parent } = roots[0];
  if (roots.some((root) => root.parent !== parent)) return state;
  if (depthOf(layers, parent) + 1 + Math.max(...blocks.map(depthBelow)) > MAX_GROUP_DEPTH) return state;
  const frame = state.frame - (parent === null ? 0 : originOf(layers, roots[0]));
  const seen = roots.filter((root) => isVisual(root.kind)).map((root) => rotatedBounds(samplePlaced(root, frame)));
  const bounds = selectionBounds(seen) ?? { left: 0, top: 0, right: comp.width, bottom: comp.height };
  const { x: left, y: top, width, height } = heldBox({ x: Math.floor(bounds.left), y: Math.floor(bounds.top), width: Math.max(1, Math.ceil(bounds.right) - Math.floor(bounds.left)), height: Math.max(1, Math.ceil(bounds.bottom) - Math.floor(bounds.top)) });
  const from = Math.min(...roots.map((root) => root.from));
  const end = Math.max(...roots.map((root) => root.from + root.duration));
  const id = `layer-${state.nextId}`;
  const group: StudioLayer = {
    ...defaultLayer("group", "rect", comp.fps),
    id,
    name: `Group ${state.nextId}`,
    parent,
    from,
    duration: end - from,
    x: left,
    y: top,
    width,
    height,
  };
  const inside = blocks.flatMap((block, index) => withRoot(block, { ...mappedOnce(roots[index], [1, 0, 0, 1, -left, -top], 0), parent: id, from: roots[index].from - from }));
  const siblings = siblingRoots(layers, parent);
  const above = siblings.indexOf(roots[roots.length - 1]) + 1 - roots.length;
  const rest = without(layers, blocks.flat());
  return commit(state, label, () => insertBlock(rest, [...inside, group], parent, above), { selection: [id], extra: { nextId: state.nextId + 1 } });
}

function ungroup(layers: StudioLayer[], group: StudioLayer, frame: number, comp: StudioComp): StudioLayer[] {
  const local = clamp(Math.round(localOf(layers, group, frame)), 0, group.duration - 1);
  const freed = childrenOf(layers, group).map((child) => {
    const outlives = child.from + child.duration > group.duration;
    const never = child.from >= group.duration;
    const cut = outlives && !never ? trimEnd(child, group.duration - child.from, comp) : child;
    const lifted = liftedOut(cut, group, local, comp);
    return { ...lifted, parent: group.parent, from: group.from + child.from, visible: child.visible && group.visible && !never };
  });
  const byId = new Map(freed.map((layer) => [layer.id, layer]));
  return layers.flatMap((layer) => (layer === group ? [] : [byId.get(layer.id) ?? layer]));
}

function childrenOf(layers: readonly StudioLayer[], group: StudioLayer): StudioLayer[] {
  return layers.filter((layer) => layer.parent === group.id);
}

function moveLayerTo(state: StudioState, action: Extract<StudioAction, { type: "MOVE_LAYER_TO" }>, comp: StudioComp, label: string): StudioState {
  const { layers } = documentOf(state);
  const root = layerById(layers, action.id);
  if (root === undefined || !Number.isInteger(action.index) || lockedIn(layers, root)) return state;
  const block = blockOf(layers, root);
  if (action.parent === root.parent) return commit(state, label, (all) => reordered(all, block, action.index), {});
  const moved = reparented(layers, root, action.parent, state.frame, comp);
  return moved === null ? state : commit(state, label, (all) => insertBlock(without(all, block), moved, action.parent, action.index), {});
}

function reparented(layers: readonly StudioLayer[], root: StudioLayer, parent: string | null, frame: number, comp: StudioComp): StudioLayer[] | null {
  const block = blockOf(layers, root);
  const target = layerById(layers, parent);
  if (parent !== null && (target === undefined || target.kind !== "group" || lockedIn(layers, target) || block.includes(target))) return null;
  if (parent === root.parent) return block;
  if (block.some((layer) => layer.locked) || depthOf(layers, parent) + depthBelow(block) > MAX_GROUP_DEPTH) return null;
  const child = { ...root, parent };
  const back = invert(parentMatrix(layers, child, frame));
  if (back === null) return null;
  const from = originOf(layers, root) + root.from - originOf(layers, child);
  const placed = mappedOnce(root, multiply(back, parentMatrix(layers, root, frame)), localOf(layers, root, frame));
  const moved = withRoot(block, { ...placed, parent, from });
  if (from >= 0) return moved;
  return from + root.duration <= 0 ? withRoot(moved, { from: 0 }) : trimBlockStart(moved, -from, comp);
}

function moveLayersTo(state: StudioState, action: Extract<StudioAction, { type: "MOVE_LAYERS_TO" }>, comp: StudioComp, label: string): StudioState {
  const { layers } = documentOf(state);
  const roots = unlockedRoots(layers, action.ids);
  if (roots.length === 0 || !Number.isInteger(action.index)) return state;
  const moved = roots.map((root) => reparented(layers, root, action.parent, state.frame, comp));
  if (moved.some((block) => block === null)) return state;
  const rest = without(layers, roots.flatMap((root) => blockOf(layers, root)));
  const next = insertBlock(rest, moved.flatMap((block) => block ?? []), action.parent, action.index);
  return next.every((layer, index) => layer === layers[index]) ? state : commit(state, label, () => next, {});
}

function addLayer(state: StudioState, action: AddLayer, comp: StudioComp, label: string): StudioState {
  const layer = newLayer(state, comp, action);
  if (layer === null) return state;
  const { layers } = documentOf(state);
  const parent = action.parent ?? null;
  const block = parent === null ? [layer] : reparented([...layers, layer], layer, parent, state.frame, comp);
  if (block === null) return state;
  const index = finite(action.index) ? Math.round(action.index) : Number.MAX_SAFE_INTEGER;
  return commit(state, label, (all) => insertBlock(all, block, parent, index), { selection: [layer.id], extra: { nextId: state.nextId + 1, activeTab: "inspector" } });
}

function clipTrims(comp: StudioComp): ClipTrims {
  return { start: (layers, id, to) => trimClipStart(layers, id, to, comp), end: (layers, id, to) => trimClipEnd(layers, id, to, comp) };
}

function rippleClip(layers: StudioLayer[], action: Extract<StudioAction, { type: "RIPPLE_TRIM" }>, comp: StudioComp): StudioLayer[] {
  const clip = layerById(layers, action.id);
  if (clip === undefined || (action.edge !== "start" && action.edge !== "end")) return layers;
  return rippleTrim(layers, action.id, action.edge, action.to, spaceLength(layers, clip, comp.duration), clipTrims(comp));
}

function moveClips(layers: StudioLayer[], ids: readonly string[], delta: number, total: number): StudioLayer[] {
  const roots = unlockedRoots(layers, ids);
  const by = roots.length === 0 ? 0 : heldShift(layers, roots, delta, total);
  return by === 0 ? layers : mapLayers(layers, roots, (layer) => ({ ...layer, from: layer.from + by }));
}

function rippleDelete(layers: StudioLayer[], blocks: readonly StudioLayer[][]): StudioLayer[] {
  const removed = new Map<string | null, [from: number, to: number][]>();
  for (const block of blocks) {
    const { parent, from, duration } = block[block.length - 1];
    removed.set(parent, [...(removed.get(parent) ?? []), [from, from + duration]]);
  }
  for (const spans of removed.values()) spans.sort((a, b) => a[0] - b[0]);
  const closedBefore = (parent: string | null, frame: number): number => {
    let total = 0;
    let reached = 0;
    for (const [from, to] of removed.get(parent) ?? []) {
      const start = Math.max(from, reached);
      const end = Math.min(to, frame);
      if (end > start) total += end - start;
      reached = Math.max(reached, to);
    }
    return total;
  };
  return without(layers, blocks.flat()).map((layer) => (lockedIn(layers, layer) ? layer : withLayer(layer, { from: layer.from - closedBefore(layer.parent, layer.from) })));
}

function splitClip(state: StudioState, id: string, frame: number, comp: StudioComp, label: string): StudioState {
  const { layers } = documentOf(state);
  const root = layerById(layers, id);
  if (root === undefined || lockedIn(layers, root)) return state;
  const cut = localOf(layers, root, frame);
  const block = blockOf(layers, root);
  if (!Number.isInteger(cut) || cut <= 0 || cut >= root.duration || !canSplit(block, cut)) return state;
  let nextId = state.nextId;
  const used = new Set(layers.map((layer) => layer.name));
  const name = (layer: StudioLayer): { id: string; name: string } => ({ id: `layer-${nextId++}`, name: uniquePieceName(used, layer.name) });
  const pieces = splitBlock(block, cut, name, comp).flat();
  if (layers.length + pieces.length - block.length > MAX_LAYERS) return state;
  const start = layers.indexOf(block[0]);
  return commit(state, label, () => [...layers.slice(0, start), ...pieces, ...layers.slice(start + block.length)], { selection: [`layer-${state.nextId}`], extra: { nextId } });
}

function uniquePieceName(used: Set<string>, name: string): string {
  const base = name.replace(/ \d+$/, "");
  for (let n = 2; ; n++) {
    const candidate = `${[...base].slice(0, 80 - 1 - String(n).length).join("")} ${n}`;
    if (used.has(candidate)) continue;
    used.add(candidate);
    return candidate;
  }
}

function trimClipStart(layers: StudioLayer[], id: string, to: number, comp: StudioComp): StudioLayer[] {
  const root = layerById(layers, id);
  if (root === undefined || lockedIn(layers, root)) return layers;
  const block = blockOf(layers, root);
  if (block.some((layer) => layer.locked)) return layers;
  const { media } = root;
  const spare = media === null || media.loop || media.reverse ? root.from : Math.floor((media.trim * comp.fps) / media.rate + 1e-6);
  const from = clamp(Math.round(to) - originOf(layers, root), Math.max(0, root.from - spare), root.from + root.duration - 1);
  if (from === root.from) return layers;
  const start = layers.indexOf(block[0]);
  return [...layers.slice(0, start), ...trimBlockStart(block, from - root.from, comp), ...layers.slice(start + block.length)];
}

function trimClipEnd(layers: StudioLayer[], id: string, to: number, comp: StudioComp): StudioLayer[] {
  return replaceLayer(layers, id, (layer) => {
    if (lockedIn(layers, layer)) return layer;
    const { media } = layer;
    const spare = media !== null && media.reverse && !media.loop ? Math.floor((media.trim * comp.fps) / media.rate + 1e-6) : Infinity;
    const latest = Math.min(spaceLength(layers, layer, comp.duration), layer.from + layer.duration + spare);
    const until = clamp(Math.round(to) - originOf(layers, layer), layer.from + 1, Math.max(layer.from + 1, latest));
    return until === layer.from + layer.duration ? layer : trimEnd(layer, until - layer.from, comp);
  });
}

type AnyTrack = Keyframe[] | ColorKeyframe[];

export function trackOf(layer: StudioLayer, prop: TrackProp): readonly (Keyframe | ColorKeyframe)[] {
  return (isColorProp(prop) ? layer.colorKeyframes[prop] : layer.keyframes[prop]) ?? [];
}

function withTrack(layer: StudioLayer, prop: TrackProp, list: readonly (Keyframe | ColorKeyframe)[]): StudioLayer {
  const key = isColorProp(prop) ? "colorKeyframes" : "keyframes";
  const { [prop]: _replaced, ...rest } = layer[key] as Partial<Record<TrackProp, AnyTrack>>;
  return { ...layer, [key]: list.length === 0 ? rest : { ...rest, [prop]: list } };
}

function isTrackProp(value: unknown): value is TrackProp {
  return isKeyframeProp(value) || isColorProp(value);
}

function takesTrack(layer: StudioLayer, prop: TrackProp): boolean {
  return isColorProp(prop) ? takesColorKeyframes(layer.kind, prop) : takesKeyframes(layer, prop);
}

function refsIn(keys: readonly unknown[]): KeyframeRef[] {
  return keys.filter((key): key is KeyframeRef => isRecord(key) && typeof key.id === "string" && isTrackProp(key.prop) && finite(key.frame));
}

function framesByTrack(keys: readonly KeyframeRef[]): Map<string, Map<TrackProp, Set<number>>> {
  const out = new Map<string, Map<TrackProp, Set<number>>>();
  for (const { id, prop, frame } of keys) {
    const tracks = out.get(id) ?? new Map<TrackProp, Set<number>>();
    out.set(id, tracks.set(prop, (tracks.get(prop) ?? new Set<number>()).add(frame)));
  }
  return out;
}

function mapTracks(layers: StudioLayer[], keys: readonly KeyframeRef[], map: (list: readonly (Keyframe | ColorKeyframe)[], frames: Set<number>) => (Keyframe | ColorKeyframe)[]): StudioLayer[] {
  const chosen = framesByTrack(keys);
  return mapLayers(layers, unlockedLayers(layers, [...chosen.keys()]), (layer) => {
    let out = layer;
    for (const [prop, frames] of chosen.get(layer.id) ?? []) {
      const list = trackOf(layer, prop);
      if (list.some((keyframe) => frames.has(keyframe.frame))) out = withTrack(out, prop, map(list, frames));
    }
    return out;
  });
}

function unlockedLayers(layers: readonly StudioLayer[], ids: readonly string[]): StudioLayer[] {
  return ids.map((id) => layerById(layers, id)).filter((layer): layer is StudioLayer => layer !== undefined && !lockedIn(layers, layer));
}

function moveKeyframes(state: StudioState, keys: readonly KeyframeRef[], delta: number, label: string): StudioState {
  const { layers } = documentOf(state);
  const held = heldKeys(state, keys);
  if (held.length === 0) return state;
  const least = Math.max(...held.map(({ frame }) => -frame));
  const most = Math.min(...held.map(({ id, frame }) => (layerById(layers, id)?.duration ?? 1) - 1 - frame));
  const by = clamp(Math.round(delta), least, most);
  if (by === 0) return state;
  const moved = new Set(held.map(keyOf));
  const selectedKeyframes = state.selectedKeyframes.map((key) => (moved.has(keyOf(key)) ? { ...key, frame: key.frame + by } : key));
  const edit = (all: StudioLayer[]): StudioLayer[] =>
    mapTracks(all, held, (list, frames) => {
      const landed = new Set([...frames].map((frame) => frame + by));
      const stay = list.filter((keyframe) => !frames.has(keyframe.frame) && !landed.has(keyframe.frame));
      return [...stay, ...list.filter((keyframe) => frames.has(keyframe.frame)).map((keyframe) => ({ ...keyframe, frame: keyframe.frame + by }))].sort((a, b) => a.frame - b.frame);
    });
  return commit(state, label, edit, { extra: { selectedKeyframes } });
}

function heldKeys(state: StudioState, keys: readonly KeyframeRef[]): KeyframeRef[] {
  const { layers } = documentOf(state);
  return keys.filter(({ id, prop, frame }) => {
    const layer = layerById(layers, id);
    return layer !== undefined && !lockedIn(layers, layer) && trackOf(layer, prop).some((keyframe) => keyframe.frame === frame);
  });
}

function duplicateKeyframes(state: StudioState, keys: readonly KeyframeRef[], delta: number, label: string): StudioState {
  const { layers } = documentOf(state);
  const held = heldKeys(state, keys);
  if (held.length === 0) return state;
  const least = Math.max(...held.map(({ frame }) => -frame));
  const most = Math.min(...held.map(({ id, frame }) => (layerById(layers, id)?.duration ?? 1) - 1 - frame));
  const by = clamp(Math.round(delta), least, most);
  if (by === 0) return state;
  const copies: KeyframeRef[] = [];
  const edit = (all: StudioLayer[]): StudioLayer[] =>
    mapLayers(all, unlockedLayers(all, [...new Set(held.map(({ id }) => id))]), (layer) => {
      let out = layer;
      for (const { prop, frame } of held.filter(({ id }) => id === layer.id)) {
        const source = trackOf(layer, prop).find((keyframe) => keyframe.frame === frame);
        if (source === undefined) continue;
        const track = trackOf(out, prop) as (Keyframe | ColorKeyframe)[];
        const merged = upsertKeyframe<number | string>(track, frame + by, source.value, source.easing) as (Keyframe | ColorKeyframe)[] | null;
        if (merged === null) continue;
        if (merged !== track) out = withTrack(out, prop, merged);
        copies.push({ id: layer.id, prop, frame: frame + by });
      }
      return out;
    });
  const next = commit(state, label, edit, {});
  return next === state ? state : apply(next, { selectedKeyframes: copies });
}

function scaleKeyframes(state: StudioState, keys: readonly KeyframeRef[], pivot: number, factor: number, label: string): StudioState {
  const { layers } = documentOf(state);
  const held = heldKeys(state, keys);
  if (held.length === 0 || !(factor > 0) || !finite(pivot)) return state;
  const landing = new Map<string, number>();
  for (const [id, tracks] of framesByTrack(held)) {
    const layer = layerById(layers, id);
    if (layer === undefined) continue;
    for (const [prop, frames] of tracks) {
      const placed = scaledFrames([...frames], localOf(layers, layer, pivot), factor, layer.duration);
      if (placed === null) return state;
      for (const [frame, next] of placed) landing.set(keyOf({ id, prop, frame }), next);
    }
  }
  const land = (key: KeyframeRef): number => landing.get(keyOf(key)) ?? key.frame;
  const edit = (all: StudioLayer[]): StudioLayer[] =>
    mapLayers(all, unlockedLayers(all, [...new Set(held.map(({ id }) => id))]), (layer) => {
      let out = layer;
      for (const [prop, frames] of framesByTrack(held.filter(({ id }) => id === layer.id)).get(layer.id) ?? []) {
        const list = trackOf(layer, prop);
        const moved = list.filter((keyframe) => frames.has(keyframe.frame)).map((keyframe) => ({ ...keyframe, frame: land({ id: layer.id, prop, frame: keyframe.frame }) }));
        const taken = new Set(moved.map((keyframe) => keyframe.frame));
        const stay = list.filter((keyframe) => !frames.has(keyframe.frame) && !taken.has(keyframe.frame));
        const merged = [...stay, ...moved].sort((a, b) => a.frame - b.frame);
        if (!sameData(merged, list)) out = withTrack(out, prop, merged);
      }
      return out;
    });
  return commit(state, label, edit, { extra: { selectedKeyframes: state.selectedKeyframes.map((key) => ({ ...key, frame: land(key) })) } });
}

function keyOf({ id, prop, frame }: KeyframeRef): string {
  return `${id}/${prop}/${frame}`;
}

function copyKeyframes(state: StudioState): StudioState {
  const { layers } = documentOf(state);
  const copied: { frame: number; key: Omit<CopiedKeyframe, "offset"> }[] = [];
  for (const { id, prop, frame } of state.selectedKeyframes) {
    const layer = layerById(layers, id);
    const keyframe = layer === undefined ? undefined : trackOf(layer, prop).find((item) => item.frame === frame);
    if (layer === undefined || keyframe === undefined) continue;
    copied.push({ frame: originOf(layers, layer) + layer.from + frame, key: { id, prop, value: keyframe.value, easing: keyframe.easing } });
  }
  if (copied.length === 0) return state;
  const first = Math.min(...copied.map(({ frame }) => frame));
  return apply(state, { keyframeClipboard: copied.map(({ frame, key }) => ({ ...key, offset: frame - first })) });
}

function pasteKeyframes(state: StudioState, frame: number, label: string): StudioState {
  const { layers } = documentOf(state);
  const sources = [...new Set(state.keyframeClipboard.map(({ id }) => id))];
  const targets = unlockedLayers(layers, sources.length === 1 && state.selectedIds.length > 0 ? state.selectedIds : sources);
  const pasted: KeyframeRef[] = [];
  const edit = (all: StudioLayer[]): StudioLayer[] =>
    mapLayers(all, targets, (layer) => {
      let out = layer;
      for (const { id, prop, offset, value, easing } of state.keyframeClipboard) {
        const at = Math.round(localOf(all, layer, frame)) + offset;
        if ((sources.length > 1 && id !== layer.id) || at < 0 || at >= layer.duration || !takesTrack(layer, prop)) continue;
        if (typeof value === "number" && isKeyframeProp(prop) && !keyframeFits(layer.kind, prop, value)) continue;
        const list = trackOf(out, prop);
        const merged = upsertKeyframe<number | string>(list.slice(), at, value, easing) as (Keyframe | ColorKeyframe)[] | null;
        if (merged === null) continue;
        pasted.push({ id: layer.id, prop, frame: at });
        if (!sameData(merged, list)) out = withTrack(out, prop, merged);
      }
      return out;
    });
  const next = commit(state, label, edit, {});
  return pasted.length === 0 ? state : apply(next, { selectedKeyframes: pasted });
}

function setKeyframe(layers: StudioLayer[], id: string, prop: TrackProp, at: number, value: number | string, easing: StudioEasing): StudioLayer[] {
  return replaceLayer(layers, id, (layer) => {
    if (lockedIn(layers, layer) || !takesTrack(layer, prop)) return layer;
    const list = trackOf(layer, prop).slice();
    const merged = upsertKeyframe<number | string>(list, clamp(Math.round(at), 0, layer.duration - 1), value, easing) as (Keyframe | ColorKeyframe)[] | null;
    return merged === null || merged === list ? layer : withTrack(layer, prop, merged);
  });
}

function dropKeyframe(layers: StudioLayer[], id: string, prop: TrackProp, at: number): StudioLayer[] {
  return mapTracks(layers, [{ id, prop, frame: at }], (list, frames) => list.filter((keyframe) => !frames.has(keyframe.frame)));
}

function easeKeyframe(layers: StudioLayer[], id: string, prop: TrackProp, at: number, easing: StudioEasing): StudioLayer[] {
  const layer = layerById(layers, id);
  if (layer === undefined || trackOf(layer, prop).find((keyframe) => keyframe.frame === at)?.easing === easing) return layers;
  return mapTracks(layers, [{ id, prop, frame: at }], (list, frames) => list.map((keyframe) => (frames.has(keyframe.frame) ? { ...keyframe, easing } : keyframe)));
}

function replacedMedia(layer: StudioLayer, src: string): StudioLayer {
  if (isSourceFor(layer.kind, src)) return withLayer(layer, { src });
  if (layer.kind === "image" && isSourceFor("video", src)) return { ...layer, kind: "video", src, media: DEFAULT_MEDIA, box: layer.box === null ? null : { ...layer.box, fill: null } };
  if (layer.kind !== "video" || !isSourceFor("image", src)) return layer;
  const { volume: _volume, ...keyframes } = layer.keyframes;
  return { ...layer, kind: "image", src, media: null, keyframes };
}

function editGuides(doc: StudioDocument, axis: "x" | "y", edit: (list: number[]) => number[]): StudioDocument["guides"] {
  const guides = { ...(doc.guides ?? { x: [], y: [] }) };
  guides[axis] = edit(guides[axis]);
  return guides.x.length + guides.y.length === 0 ? undefined : guides;
}

function updatedMarkers(markers: StudioMarker[], action: Extract<StudioAction, { type: "UPDATE_MARKER" }>, total: number): StudioMarker[] {
  const current = markers.find((marker) => marker.frame === action.frame);
  if (current === undefined) return markers;
  const { frame, label, color } = action.patch;
  const next: StudioMarker = { ...current };
  if (finite(frame)) next.frame = clampFrame(frame, total);
  if (typeof label === "string" && label.trim().length > 0 && isPrintableText(label)) next.label = [...label].slice(0, MAX_MARKER_LABEL).join("");
  if (color === null) delete next.color;
  else if (isLabel(color)) next.color = color;
  if (markers.some((marker) => marker !== current && marker.frame === next.frame)) return markers;
  return markers.map((marker) => (marker === current ? next : marker)).sort((a, b) => a.frame - b.frame);
}

function jsonObject(props: StudioProps): StudioProps | null {
  const copy: unknown = JSON.parse(JSON.stringify(props));
  return isRecord(copy) ? copy : null;
}

function withSelection(state: StudioState, selected: string[]): StudioState {
  return sameStrings(selected, state.selectedIds) ? state : { ...state, selectedIds: selected, selectedKeyframes: [] };
}

function toggleMembership(selected: readonly string[], id: string): string[] {
  return selected.includes(id) ? selected.filter((item) => item !== id) : [...selected, id];
}

function jumpTo(state: StudioState, index: number): StudioState {
  const last = state.undoStack.length + state.redoStack.length;
  const target = clamp(Math.round(index), 0, last);
  let next = state;
  while (next.undoStack.length > target) next = undo(next);
  while (next.undoStack.length < target && next.redoStack.length > 0) next = redo(next);
  return next;
}

function normalizeRotation(rotation: number): number {
  const turn = 360;
  const wrapped = rotation - turn * Math.floor(rotation / turn);
  return wrapped === 0 && rotation !== 0 ? turn : wrapped;
}

export function reduceStudio(state: StudioState, action: StudioAction): StudioState {
  if (!isStudioAction(action)) {
    const raw: unknown = action;
    const record = isRecord(raw) ? raw : null;
    const type = record !== null && typeof record.type === "string" ? record.type : String(raw);
    const spec = record !== null && Object.hasOwn(ACTION_FIELDS, type) ? ACTION_FIELDS[type as StudioAction["type"]] : null;
    const problem = record !== null && spec !== null ? payloadProblem(record, spec) : null;
    throw new Error(problem === null ? `unknown studio action "${type}"` : `invalid studio action "${type}": ${problem}`);
  }
  const next = withScope(state, withLiveKeyframes(state, step(state, action)));
  if (next.documents === state.documents && next.saved === state.saved) return next;
  const dirty = documentsDirty(next);
  return dirty === next.dirty ? next : { ...next, dirty };
}

function withScope(before: StudioState, next: StudioState): StudioState {
  if (next.selectedIds === before.selectedIds && next.documents === before.documents && next.activeCompId === before.activeCompId) return next;
  const { layers } = documentOf(next);
  const parents = new Set(next.selectedIds.map((id) => layerById(layers, id)?.parent ?? null));
  const kept = layerById(layers, next.enteredGroup)?.kind === "group" ? next.enteredGroup : null;
  const [parent] = parents;
  const scope = parents.size === 0 ? kept : parents.size === 1 ? parent : null;
  return scope === next.enteredGroup ? next : { ...next, enteredGroup: scope };
}

const PLACE_KEYS = ["x", "y", "width", "height", "rotation", "scale", "scaleX", "scaleY"] as const;

function placeLayers(layers: StudioLayer[], places: readonly unknown[], frame: number): StudioLayer[] {
  const wanted = new Map(places.filter(isRecord).map((place) => [place.id, place]));
  const targets = layers.filter((layer) => wanted.has(layer.id) && !lockedIn(layers, layer) && isVisual(layer.kind));
  return mapLayers(layers, targets, (layer) => {
    const place = wanted.get(layer.id) ?? {};
    const local = localOf(layers, layer, frame);
    return PLACE_KEYS.reduce((next, key) => {
      const value = place[key];
      if (!finite(value) || value === propAt(layer, key, clamp(Math.round(local), 0, layer.duration - 1))) return next;
      return setAnimated(next, key, key === "width" || key === "height" ? Math.max(1, value) : value, local);
    }, layer);
  });
}

export function gestureBase(state: StudioState): GestureBase {
  const { activeCompId, documents, selectedIds, selectedKeyframes, undoStack, redoStack, nextId, copies, inFrame, outFrame } = state;
  return { activeCompId, documents, selectedIds, selectedKeyframes, undoStack, redoStack, nextId, copies, inFrame, outFrame };
}

function replayGesture(state: StudioState, { base, actions, label }: Extract<StudioAction, { type: "REPLAY_GESTURE" }>): StudioState {
  if (base.activeCompId !== state.activeCompId) return state;
  const start: StudioState = { ...state, ...base, gesture: { pushed: false, ...(label === undefined ? {} : { label }) } };
  return actions.reduce((before, action) => {
    if (!isStudioAction(action)) throw new Error("REPLAY_GESTURE takes studio actions");
    return withLiveKeyframes(before, step(before, action));
  }, start);
}

function withLiveKeyframes(before: StudioState, next: StudioState): StudioState {
  if (next.selectedKeyframes.length === 0 || (next.documents === before.documents && next.activeCompId === before.activeCompId)) return next;
  const { layers } = documentOf(next);
  const live = next.selectedKeyframes.filter(({ id, prop, frame }) => {
    const layer = layerById(layers, id);
    return layer !== undefined && trackOf(layer, prop).some((keyframe) => keyframe.frame === frame);
  });
  return live.length === next.selectedKeyframes.length ? next : { ...next, selectedKeyframes: live };
}

function setValues(layers: StudioLayer[], values: readonly LayerValue[], frame: number): StudioLayer[] {
  const wanted = new Map<string, LayerValue[]>();
  for (const entry of values) if (isRecord(entry)) wanted.set(entry.id, [...(wanted.get(entry.id) ?? []), entry]);
  const targets = layers.filter((layer) => wanted.has(layer.id) && !lockedIn(layers, layer));
  return mapLayers(layers, targets, (layer) => {
    const local = localOf(layers, layer, frame);
    return (wanted.get(layer.id) ?? []).reduce((next, { prop, value }) => {
      if (isKeyframeProp(prop)) return finite(value) && takesKeyframes(layer, prop) ? setAnimated(next, prop, value, local) : next;
      const color = typeof value === "string" ? normalizeColor(value) : null;
      return color !== null && isColorProp(prop) && takesColorKeyframes(layer.kind, prop) ? setAnimatedColor(next, prop, color, local) : next;
    }, layer);
  });
}

function step(state: StudioState, action: StudioAction): StudioState {
  const comp = activeComp(state);
  const doc = documentOf(state);
  const total = comp?.duration ?? 0;
  const ids = state.selectedIds;
  const change = (edit: (layers: StudioLayer[]) => StudioLayer[], options: Change = {}): StudioState => commit(state, historyLabel(action), edit, options);
  const keep = (layers: StudioLayer[]): StudioLayer[] => layers;
  switch (action.type) {
    case "SELECT_TOOL":
      return TOOLS.includes(action.tool) ? apply(state, { tool: action.tool }) : state;
    case "ADD_LAYER": {
      return comp === null || doc.layers.length >= MAX_LAYERS || !isKind(action.kind) ? state : addLayer(state, action, comp, historyLabel(action));
    }
    case "UPDATE_LAYER":
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => (lockedIn(layers, layer) ? layer : applyPatch(layer, action.patch, spaceLength(layers, layer, total), state.frame - originOf(layers, layer), comp))),
      );
    case "UPDATE_LAYERS":
      return change((layers) => {
        const patches = new Map(action.patches.filter((entry) => isRecord(entry) && isRecord(entry.patch)).map((entry) => [entry.id, entry.patch]));
        const targets = layers.filter((layer) => patches.has(layer.id) && !lockedIn(layers, layer));
        return mapLayers(layers, targets, (layer) => applyPatch(layer, patches.get(layer.id) ?? {}, spaceLength(layers, layer, total), state.frame - originOf(layers, layer), comp));
      });
    case "SET_VALUES":
      return change((layers) => setValues(layers, action.values, state.frame));
    case "DELETE_SELECTED": {
      const doomed = unlockedBlocks(doc.layers, ids).flat();
      return doomed.length === 0 ? state : change((layers) => without(layers, doomed), { selection: [] });
    }
    case "RIPPLE_DELETE": {
      const doomed = unlockedBlocks(doc.layers, ids);
      return doomed.length === 0 ? state : change((layers) => rippleDelete(layers, doomed), { selection: [] });
    }
    case "DUPLICATE_SELECTED":
      if (action.delta !== undefined) return finite(action.delta) && comp !== null ? duplicateClips(state, action.delta, historyLabel(action), comp, total) : state;
      return copyBlocks(state, unlockedRoots(doc.layers, ids).map((root) => blockOf(doc.layers, root)), historyLabel(action), comp, total);
    case "PASTE_CLIPBOARD": {
      const blocks = clipboardBlocks(state.clipboard);
      const first = Math.min(...blocks.map((block) => block[block.length - 1].from));
      return copyBlocks(state, blocks, historyLabel(action), comp, total, finite(action.frame) && blocks.length > 0 ? Math.round(action.frame) - first : 0);
    }
    case "COPY_SELECTED": {
      const sources = unlockedRoots(doc.layers, ids).flatMap((root) => (root.parent === null ? blockOf(doc.layers, root) : withRoot(blockOf(doc.layers, root), { parent: null, from: originOf(doc.layers, root) + root.from })));
      return apply(state, { clipboard: sameData(state.clipboard, sources) ? state.clipboard : sources, copies: 0 });
    }
    case "SELECT_LAYER":
      if (layerById(doc.layers, action.id) === undefined) return state;
      return withSelection(state, action.extend === true ? toggleMembership(ids, action.id) : [action.id]);
    case "SELECT_LAYERS": {
      const known = action.ids.filter((id) => layerById(doc.layers, id) !== undefined);
      return withSelection(state, [...new Set(action.extend === true ? [...ids, ...known] : known)]);
    }
    case "SELECT_ALL":
      return withSelection(state, doc.layers.filter((layer) => layer.parent === state.enteredGroup).map((layer) => layer.id));
    case "INVERT_SELECTION":
      return withSelection(state, doc.layers.filter((layer) => layer.parent === state.enteredGroup && !ids.includes(layer.id)).map((layer) => layer.id));
    case "ENTER_GROUP": {
      if (layerById(doc.layers, action.id)?.kind !== "group") return state;
      const inside = layerById(doc.layers, action.select ?? null)?.parent === action.id;
      return { ...withSelection(state, inside && action.select !== undefined ? [action.select] : []), enteredGroup: action.id };
    }
    case "LEAVE_GROUP": {
      const group = layerById(doc.layers, state.enteredGroup);
      return group === undefined ? state : withSelection(state, [group.id]);
    }
    case "TOGGLE_SELECT_LAYER":
      if (layerById(doc.layers, action.id) === undefined) return state;
      return withSelection(state, toggleMembership(ids, action.id));
    case "CLEAR_SELECTION":
      return withSelection(state, []);
    case "MOVE_SELECTED":
    case "NUDGE_SELECTED":
      if (!finite(action.dx) || !finite(action.dy)) return state;
      return change((layers) => mapLayers(layers, unlockedRoots(layers, ids), (layer) => movedBy(layers, layer, action.dx, action.dy, state.frame)));
    case "PLACE_LAYERS":
      return change((layers) => placeLayers(layers, action.places, state.frame));
    case "RESIZE_LAYER": {
      const { x, y, width, height } = action;
      if (![x, y, width, height].every(finite)) return state;
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => {
          if (lockedIn(layers, layer)) return layer;
          const local = localOf(layers, layer, state.frame);
          const scale = drawnScale(layer, local);
          const drawnWidth = Math.max(1, width);
          const drawnHeight = Math.max(1, height);
          const baseWidth = Math.max(1, drawnWidth / scale.x);
          const baseHeight = Math.max(1, drawnHeight / scale.y);
          const drawn = { ...samplePlaced(layer, layer.from + local), width: baseWidth, height: baseHeight };
          const { left, top } = anchoredAt({ ...drawn, left: x - (baseWidth - drawnWidth) / 2, top: y - (baseHeight - drawnHeight) / 2, anchor: CENTRE }, layer.anchor);
          const moved = setAnimated(layer, "x", left, local);
          const placed = setAnimated(moved, "y", top, local);
          return setAnimated(setAnimated(placed, "width", baseWidth, local), "height", baseHeight, local);
        }),
      );
    }
    case "ROTATE_LAYER": {
      if (!finite(action.rotation)) return state;
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => {
          if (lockedIn(layers, layer)) return layer;
          const local = localOf(layers, layer, state.frame);
          const current = propAt(layer, "rotation", local);
          const target = normalizeRotation(action.rotation);
          const delta = ((((target - current + 540) % 360) + 360) % 360) - 180;
          return setAnimated(layer, "rotation", current + delta, local);
        }),
      );
    }
    case "ALIGN_SELECTED": {
      if (comp === null || !EDGES.includes(action.edge)) return state;
      const targets = unlockedRoots(doc.layers, ids).filter((layer) => isVisual(layer.kind));
      return targets.length === 0 ? state : change((layers) => alignLayers(layers, targets, action.edge, comp, state.frame, action.to ?? (targets.length === 1 ? "stage" : "selection")));
    }
    case "DISTRIBUTE_SELECTED": {
      const targets = unlockedRoots(doc.layers, ids).filter((layer) => isVisual(layer.kind));
      const onStage = action.to === "stage" && comp !== null;
      if (targets.length < (onStage ? 2 : 3) || !AXES.includes(action.axis)) return state;
      return change((layers) => distributeLayers(layers, targets, action.axis, state.frame, onStage ? comp : null));
    }
    case "MATCH_SIZE": {
      const reference = layerById(doc.layers, ids[0] ?? null);
      if (reference === undefined || !isVisual(reference.kind) || !["width", "height", "both"].includes(action.dimension)) return state;
      return change((layers) => matchSize(layers, unlockedRoots(layers, ids), reference, action.dimension, state.frame));
    }
    case "FLIP":
      if (!AXES.includes(action.axis)) return state;
      return change((layers) => mapLayers(layers, unlockedRoots(layers, ids).filter((layer) => isVisual(layer.kind)), (layer) => mapAnimated(layer, action.axis === "horizontal" ? "scaleX" : "scaleY", (scale) => -scale)));
    case "REORDER_LAYER": {
      const layer = layerById(doc.layers, action.id);
      if (layer === undefined || lockedIn(doc.layers, layer) || !DIRECTIONS.includes(action.dir)) return state;
      const siblings = siblingRoots(doc.layers, layer.parent);
      const index = siblings.indexOf(layer);
      const target = { up: index + 1, down: index - 1, front: siblings.length, back: 0 }[action.dir];
      return change((layers) => reordered(layers, blockOf(layers, layer), target));
    }
    case "MOVE_LAYER_TO":
      return comp === null ? state : moveLayerTo(state, action, comp, historyLabel(action));
    case "MOVE_LAYERS_TO":
      return comp === null ? state : moveLayersTo(state, action, comp, historyLabel(action));
    case "GROUP_SELECTED":
      return comp === null ? state : groupSelected(state, comp, historyLabel(action));
    case "UNGROUP_SELECTED": {
      const groups = unlockedBlocks(doc.layers, ids).map((block) => block[block.length - 1]).filter((layer) => layer.kind === "group");
      if (groups.length === 0 || comp === null) return state;
      const freed = new Set(groups.map((group) => group.id));
      return change((layers) => groups.reduce((all, group) => ungroup(all, group, state.frame, comp), layers), {
        selection: doc.layers.filter((layer) => (layer.parent !== null && freed.has(layer.parent)) || (ids.includes(layer.id) && !freed.has(layer.id))).map((layer) => layer.id),
      });
    }
    case "TOGGLE_VISIBLE":
      return change((layers) => replaceLayer(layers, action.id, (layer) => withLayer(layer, { visible: !layer.visible })));
    case "TOGGLE_LOCK":
      return change((layers) => replaceLayer(layers, action.id, (layer) => withLayer(layer, { locked: !layer.locked })));
    case "SPLIT_CLIP_AT":
      return comp === null ? state : splitClip(state, action.id, action.frame, comp, historyLabel(action));
    case "TRIM_CLIP_START":
      return !finite(action.from) || comp === null ? state : change((layers) => trimClipStart(layers, action.id, action.from, comp));
    case "TRIM_CLIP_END":
      return !finite(action.end) || comp === null ? state : change((layers) => trimClipEnd(layers, action.id, action.end, comp));
    case "MOVE_CLIP":
      if (!finite(action.from) || comp === null) return state;
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => {
          if (lockedIn(layers, layer)) return layer;
          return withLayer(layer, { from: clamp(Math.round(action.from) - originOf(layers, layer), 0, Math.max(0, spaceLength(layers, layer, total) - layer.duration)) });
        }),
      );
    case "MOVE_CLIPS":
      return !finite(action.delta) || comp === null ? state : change((layers) => moveClips(layers, action.ids, action.delta, total));
    case "RIPPLE_TRIM":
      return !finite(action.to) || comp === null ? state : change((layers) => rippleClip(layers, action, comp));
    case "ROLL_CLIPS":
      return !finite(action.to) || comp === null ? state : change((layers) => rollTrim(layers, action.left, action.right, action.to, clipTrims(comp)));
    case "CLOSE_GAPS":
      return change((layers) => closeGaps(layers, action.ids));
    case "SLIP_CLIP":
      if (!finite(action.seconds)) return state;
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => {
          if (layer.media === null || lockedIn(layers, layer)) return layer;
          const trim = clamp(layer.media.trim + action.seconds, 0, MAX_TRIM);
          return trim === layer.media.trim ? layer : { ...layer, media: { ...layer.media, trim } };
        }),
      );
    case "SET_MEDIA":
      return change((layers) =>
        replaceLayer(layers, action.id, (layer) => {
          if (layer.media === null || lockedIn(layers, layer)) return layer;
          const media = mergeMedia(layer.kind, layer.media, action.patch);
          const { volume } = action.patch;
          const voiced = finite(volume) && (layer.keyframes.volume?.length ?? 0) > 0 ? setAnimated(layer, "volume", volume, localOf(layers, layer, state.frame)) : layer;
          return sameData(media, voiced.media) ? voiced : { ...voiced, media };
        }),
      );
    case "REPLACE_MEDIA":
      return change((layers) => replaceLayer(layers, action.id, (layer) => (lockedIn(layers, layer) ? layer : replacedMedia(layer, action.src))));
    case "SET_KEYFRAME": {
      const { prop, value, easing } = action;
      if (!isKeyframeProp(prop) || !finite(value) || !finite(action.frame) || (easing !== undefined && !isEasing(easing))) return state;
      const kind = layerById(doc.layers, action.id)?.kind;
      if (kind === undefined) return state;
      const held = CLAMPED_PROPS.includes(prop) ? clamp(value, ...keyframeRange(kind, prop)) : value;
      if (!keyframeFits(kind, prop, held)) return state;
      return change((layers) => setKeyframe(layers, action.id, prop, action.frame, held, easing ?? "linear"));
    }
    case "SET_COLOR_KEYFRAME": {
      const { prop, easing } = action;
      const color = normalizeColor(action.value);
      if (!isColorProp(prop) || color === null || !finite(action.frame) || (easing !== undefined && !isEasing(easing))) return state;
      return change((layers) => setKeyframe(layers, action.id, prop, action.frame, color, easing ?? "linear"));
    }
    case "DELETE_KEYFRAME":
    case "DELETE_COLOR_KEYFRAME":
      return isTrackProp(action.prop) ? change((layers) => dropKeyframe(layers, action.id, action.prop, action.frame)) : state;
    case "SET_KEYFRAME_EASING":
    case "SET_COLOR_KEYFRAME_EASING":
      return isTrackProp(action.prop) && isEasing(action.easing) ? change((layers) => easeKeyframe(layers, action.id, action.prop, action.frame, action.easing)) : state;
    case "SELECT_KEYFRAMES": {
      const keys = new Map((action.extend === true ? [...state.selectedKeyframes, ...refsIn(action.keys)] : refsIn(action.keys)).map((key) => [keyOf(key), key]));
      return apply(state, { selectedKeyframes: sameData([...keys.values()], state.selectedKeyframes) ? state.selectedKeyframes : [...keys.values()] });
    }
    case "MOVE_KEYFRAMES":
      return finite(action.delta) ? moveKeyframes(state, refsIn(action.keys), action.delta, historyLabel(action)) : state;
    case "DELETE_KEYFRAMES": {
      const gone = new Set(refsIn(action.keys).map(keyOf));
      const left = state.selectedKeyframes.filter((key) => !gone.has(keyOf(key)));
      const next = change((layers) => mapTracks(layers, refsIn(action.keys), (list, frames) => list.filter((keyframe) => !frames.has(keyframe.frame))));
      return next === state ? state : apply(next, { selectedKeyframes: left });
    }
    case "DUPLICATE_KEYFRAMES":
      return finite(action.delta) ? duplicateKeyframes(state, refsIn(action.keys), action.delta, historyLabel(action)) : state;
    case "SCALE_KEYFRAMES":
      return finite(action.factor) ? scaleKeyframes(state, refsIn(action.keys), action.pivot, action.factor, historyLabel(action)) : state;
    case "SET_KEYFRAMES_EASING":
      if (!isEasing(action.easing)) return state;
      return change((layers) => refsIn(action.keys).reduce((all, { id, prop, frame }) => easeKeyframe(all, id, prop, frame, action.easing), layers));
    case "COPY_KEYFRAMES":
      return copyKeyframes(state);
    case "PASTE_KEYFRAMES":
      return finite(action.frame) ? pasteKeyframes(state, action.frame, historyLabel(action)) : state;
    case "SET_TRANSITION": {
      const transition = action.transition === null ? null : normalizeTransition(action.transition);
      if (transition === undefined) return state;
      const edge = action.edge === "in" ? "transitionIn" : "transitionOut";
      return change((layers) => replaceLayer(layers, action.id, (layer) => (lockedIn(layers, layer) || !isVisual(layer.kind) || sameData(layer[edge], transition) ? layer : { ...layer, [edge]: transition })));
    }
    case "ADD_MARKER": {
      if (comp === null) return state;
      const frame = clampFrame(action.frame, total);
      const existing = doc.markers.findIndex((marker) => marker.frame === frame);
      if (existing >= 0) return change(keep, { markers: doc.markers.filter((_, index) => index !== existing) });
      const given = typeof action.label === "string" ? [...action.label].slice(0, MAX_MARKER_LABEL).join("") : "";
      const label = given.trim().length > 0 && isPrintableText(given) ? given : `Marker ${nextMarkerNumber(doc.markers)}`;
      return change(keep, { markers: [...doc.markers, { frame, label }].sort((a, b) => a.frame - b.frame) });
    }
    case "DELETE_MARKER":
      return change(keep, { markers: doc.markers.filter((marker) => marker.frame !== action.frame) });
    case "UPDATE_MARKER":
      return change(keep, { markers: updatedMarkers(doc.markers, action, total) });
    case "ADD_GUIDE":
      if (!finite(action.at) || (action.axis !== "x" && action.axis !== "y") || (doc.guides?.[action.axis].length ?? 0) >= MAX_GUIDES) return state;
      return change(keep, { guides: editGuides(doc, action.axis, (list) => [...list, clamp(action.at, -MAX_COORDINATE, MAX_COORDINATE)]) });
    case "MOVE_GUIDE":
      if (!finite(action.at) || doc.guides?.[action.axis]?.[action.index] === undefined) return state;
      return change(keep, { guides: editGuides(doc, action.axis, (list) => list.map((at, index) => (index === action.index ? clamp(action.at, -MAX_COORDINATE, MAX_COORDINATE) : at))) });
    case "DELETE_GUIDE":
      if (doc.guides?.[action.axis]?.[action.index] === undefined) return state;
      return change(keep, { guides: editGuides(doc, action.axis, (list) => list.filter((_, index) => index !== action.index)) });
    case "SET_PROPS":
      return change(keep, { props: action.props === null ? undefined : (jsonObject(action.props) ?? undefined) });
    case "SEEK":
      return apply(state, { frame: clampFrame(action.frame, total) });
    case "SET_IN": {
      const at = clampFrame(state.frame, total);
      return apply(state, { inFrame: at, outFrame: state.outFrame !== null && state.outFrame < at ? at : state.outFrame });
    }
    case "SET_OUT": {
      const at = clampFrame(state.frame, total);
      return apply(state, { outFrame: at, inFrame: state.inFrame !== null && state.inFrame > at ? at : state.inFrame });
    }
    case "SET_MARKS": {
      const marks = clampMarks(action.inFrame, action.outFrame, total);
      return apply(state, { inFrame: marks.inPoint, outFrame: marks.outPoint });
    }
    case "CLEAR_MARKS":
      return apply(state, { inFrame: null, outFrame: null });
    case "TOGGLE_PLAY": {
      const playing = !state.playing;
      if (!playing) return apply(state, { playing: false });
      return startPlaying(state, total);
    }
    case "PLAY":
      return startPlaying(state, total);
    case "PAUSE":
      return apply(state, { playing: false });
    case "TOGGLE_LOOP":
      return apply(state, { loop: !state.loop });
    case "SET_RATE":
      return PLAYBACK_RATES.includes(action.rate) ? apply(state, { rate: action.rate }) : state;
    case "SET_ZOOM": {
      const zoom = action.zoom;
      if (zoom === "fit") return apply(state, { zoom: "fit" });
      return finite(zoom) && zoom >= MIN_ZOOM && zoom <= MAX_ZOOM ? apply(state, { zoom }) : state;
    }
    case "SET_PAN": {
      const { x, y } = action;
      if (!finite(x) || !finite(y)) return state;
      return apply(state, { pan: state.pan.x === x && state.pan.y === y ? state.pan : { x, y } });
    }
    case "SET_TAB":
      return STUDIO_TABS.includes(action.tab) ? apply(state, { activeTab: action.tab }) : state;
    case "TOGGLE_SAFE":
      return apply(state, { safeAreas: !state.safeAreas });
    case "TOGGLE_GRID":
      return apply(state, { grid: !state.grid });
    case "UNDO":
      return undo(state);
    case "REDO":
      return redo(state);
    case "JUMP_TO_HISTORY":
      return finite(action.index) ? jumpTo(state, action.index) : state;
    case "SWITCH_COMP": {
      if (state.activeCompId === action.id || !state.comps.some((item) => item.id === action.id)) return state;
      return withActiveComp(state, action.id, state.comps.find((item) => item.id === action.id) ?? null, true);
    }
    case "LOAD_SIDECAR":
      if (action.documents !== undefined) {
        if (action.format !== SIDECAR_FORMAT && action.format !== RICH_SIDECAR_FORMAT) fail(`the sidecar's format must be ${SIDECAR_FORMAT} or ${RICH_SIDECAR_FORMAT}`);
        return loadSidecar(state, action.documents);
      }
      return loadSidecar(state, parseStudioSidecar(action.json, (id) => state.comps.find((item) => item.id === id)?.fps ?? 30));
    case "MARK_SAVED": {
      const written = action.documents ?? state.documents;
      return state.saved !== null && documentsEqual(written, state.saved) ? state : apply(state, { saved: written });
    }
    case "RESTORE_DOCUMENTS":
      return { ...loadSidecar(state, action.documents), saved: state.saved };
    case "COPY_DOCUMENT": {
      const source = state.documents[action.from];
      if (source === undefined || action.from === state.activeCompId || sameData(source, documentOf(state))) return state;
      return commit(state, historyLabel(action), () => source.layers, { selection: [], markers: source.markers, guides: source.guides, props: source.props });
    }
    case "SYNC_PLAYBACK": {
      const compId = action.compId === undefined ? state.activeCompId : state.comps.some((item) => item.id === action.compId) ? action.compId : state.activeCompId;
      const target = state.comps.find((item) => item.id === compId) ?? null;
      const switched = compId !== state.activeCompId;
      const length = target?.duration ?? 0;
      const frame = action.frame !== undefined ? clampFrame(action.frame, length) : switched ? clampFrame(state.frame, length) : state.frame;
      const remembered = switched && compId !== null ? switchMarks(state, compId, length) : null;
      const marks = clampMarks(
        action.inFrame !== undefined ? action.inFrame : remembered === null ? state.inFrame : remembered.inFrame,
        action.outFrame !== undefined ? action.outFrame : remembered === null ? state.outFrame : remembered.outFrame,
        length,
      );
      const marksChanged = switched || action.inFrame !== undefined || action.outFrame !== undefined;
      const rate = action.rate !== undefined && PLAYBACK_RATES.includes(action.rate) ? action.rate : state.rate;
      return apply(state, {
        activeCompId: compId,
        frame,
        playing: action.playing !== undefined ? action.playing && length >= 1 : state.playing,
        loop: action.loop ?? state.loop,
        rate,
        inFrame: marksChanged ? marks.inPoint : state.inFrame,
        outFrame: marksChanged ? marks.outPoint : state.outFrame,
        selectedIds: switched ? [] : state.selectedIds,
        undoStack: switched ? [] : state.undoStack,
        redoStack: switched ? [] : state.redoStack,
        gesture: switched ? null : state.gesture,
        marksByComp: remembered === null ? state.marksByComp : remembered.marksByComp,
      });
    }
    case "LOAD_COMPS": {
      const comps = action.comps.filter((item) => isRecord(item) && typeof item.id === "string").map((item) => ({ id: item.id, width: item.width, height: item.height, fps: item.fps, duration: item.duration }));
      if (sameComps(comps, state.comps)) return state;
      const documents = documentsFor(comps, state.documents);
      const active = state.activeCompId !== null && comps.some((item) => item.id === state.activeCompId) ? state.activeCompId : (comps[0]?.id ?? null);
      const known = new Set(comps.map((item) => item.id));
      const next = withActiveComp({ ...state, comps, documents }, active, comps.find((item) => item.id === active) ?? null, active !== state.activeCompId);
      return { ...next, undoStack: next.undoStack.filter((snapshot) => known.has(snapshot.compId)), redoStack: next.redoStack.filter((snapshot) => known.has(snapshot.compId)) };
    }
    case "REPLAY_GESTURE":
      return replayGesture(state, action);
    case "BEGIN_GESTURE":
      return state.gesture !== null && !state.gesture.pushed ? state : apply(state, { gesture: { pushed: false, ...(action.label === undefined ? {} : { label: action.label }) } });
    case "END_GESTURE":
      return apply(state, { gesture: null });
    case "CANCEL_GESTURE":
      return cancelGesture(state);
  }
}

function sameComps(a: readonly StudioComp[], b: readonly StudioComp[]): boolean {
  return (
    a === b ||
    (a.length === b.length && a.every((comp, index) => {
      const other = b[index];
      return comp.id === other.id && comp.width === other.width && comp.height === other.height && comp.fps === other.fps && comp.duration === other.duration;
    }))
  );
}

function documentsFor(comps: readonly StudioComp[], held: StudioDocuments): StudioDocuments {
  const documents: StudioDocuments = {};
  for (const item of comps) documents[item.id] = held[item.id] ?? { layers: [], markers: [] };
  for (const id of unlistedDocuments(comps, held)) documents[id] = held[id];
  return documents;
}

// why: both LOAD_SIDECAR payloads share this tail, so LoadSidecar in docs/specs/native_studio.tla stays one step.
function loadSidecar(state: StudioState, parsed: StudioDocuments): StudioState {
  const documents = documentsFor(state.comps, parsed);
  let highest = 0;
  for (const document of Object.values(documents)) {
    for (const layer of document.layers) {
      const match = /^layer-(\d+)$/.exec(layer.id);
      if (match !== null) highest = Math.max(highest, Number(match[1]));
    }
  }
  return { ...state, documents, saved: documents, undoStack: [], redoStack: [], selectedIds: [], gesture: null, copies: 0, nextId: Math.max(1, highest + 1) };
}

function nextMarkerNumber(markers: readonly StudioMarker[]): number {
  let highest = 0;
  for (const marker of markers) {
    const match = /^Marker (\d+)$/.exec(marker.label);
    if (match !== null) highest = Math.max(highest, Number(match[1]));
  }
  return highest + 1;
}

function switchMarks(state: StudioState, compId: string, duration: number): { inFrame: number | null; outFrame: number | null; marksByComp: Record<string, { in: number | null; out: number | null }> } {
  const marksByComp = state.activeCompId === null ? state.marksByComp : { ...state.marksByComp, [state.activeCompId]: { in: state.inFrame, out: state.outFrame } };
  const remembered = marksByComp[compId] ?? { in: state.inFrame, out: state.outFrame };
  const marks = clampMarks(remembered.in, remembered.out, duration);
  return { inFrame: marks.inPoint, outFrame: marks.outPoint, marksByComp };
}

function withActiveComp(state: StudioState, compId: string | null, comp: StudioComp | null, switched: boolean): StudioState {
  const duration = comp?.duration ?? 0;
  const marks = switched && compId !== null ? switchMarks(state, compId, duration) : null;
  const clamped = marks === null && comp !== null ? clampMarks(state.inFrame, state.outFrame, duration) : null;
  return {
    ...state,
    activeCompId: compId,
    frame: comp !== null || switched ? clampFrame(state.frame, duration) : state.frame,
    inFrame: marks !== null ? marks.inFrame : clamped !== null ? clamped.inPoint : state.inFrame,
    outFrame: marks !== null ? marks.outFrame : clamped !== null ? clamped.outPoint : state.outFrame,
    marksByComp: marks === null ? state.marksByComp : marks.marksByComp,
    selectedIds: switched ? [] : state.selectedIds,
    undoStack: switched ? [] : state.undoStack,
    redoStack: switched ? [] : state.redoStack,
    gesture: switched ? null : state.gesture,
  };
}

function startPlaying(state: StudioState, total: number): StudioState {
  if (total < 1) return apply(state, { playing: false });
  const end = state.outFrame ?? total - 1;
  const rewind = !state.loop && state.frame >= end;
  return apply(state, { playing: true, frame: rewind ? (state.inFrame ?? 0) : state.frame });
}
