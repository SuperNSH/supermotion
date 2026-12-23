import { graphKind } from "./native-studio-graph";
import type { GraphKind } from "./native-studio-graph-drag";
import { isBoolean, keepSignals, oneOf, readKept, readStored, within, writeKept, type Checks, type Kept } from "./native-studio-prefs";
import { FOLLOW_TITLES, ROW_TITLES } from "./native-studio-timeline-commands";
import type { TimeFormat } from "./native-studio-timeline-math";
import { DEFAULT_DOCK_HEIGHT, MIN_DOCK_HEIGHT, timelineFollow, timelineFormat, timelineHeight, timelineRipple, timelineRowSize, timelineSnapping, type FollowMode } from "./native-studio-timeline-model";
import type { RowSize } from "./native-studio-timeline-rows";

export type TimelineSettings = { height: number; rowSize: RowSize; snapping: boolean; ripple: boolean; follow: FollowMode; format: TimeFormat; graph: GraphKind };

export const TIME_FORMATS: readonly TimeFormat[] = ["timecode", "frames", "seconds"];
const STORAGE_KEY = "supermotion.studio.timeline";
const MOST_STORED_HEIGHT = 900;

export const DEFAULT_TIMELINE: TimelineSettings = { height: DEFAULT_DOCK_HEIGHT, rowSize: "normal", snapping: true, ripple: false, follow: "page", format: "timecode", graph: "value" };

const CHECKS: Checks<TimelineSettings> = {
  height: within(MIN_DOCK_HEIGHT, MOST_STORED_HEIGHT),
  rowSize: oneOf(...(Object.keys(ROW_TITLES) as RowSize[])),
  snapping: isBoolean,
  ripple: isBoolean,
  follow: oneOf(...(Object.keys(FOLLOW_TITLES) as FollowMode[])),
  format: oneOf(...TIME_FORMATS),
  graph: oneOf<GraphKind>("value", "speed"),
};

const SIGNALS: Kept<TimelineSettings> = {
  height: timelineHeight,
  rowSize: timelineRowSize,
  snapping: timelineSnapping,
  ripple: timelineRipple,
  follow: timelineFollow,
  format: timelineFormat,
  graph: graphKind,
};

export const parseTimeline = (text: string | null): TimelineSettings => readStored(text, CHECKS, DEFAULT_TIMELINE);

export const readTimeline = (): TimelineSettings => readKept(SIGNALS);
export const setTimeline = (settings: TimelineSettings): void => writeKept(SIGNALS, settings);
export const keepTimelineSettings = (): void => keepSignals(STORAGE_KEY, SIGNALS, CHECKS, DEFAULT_TIMELINE);
