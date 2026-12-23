import type { IconName } from "./native-studio-icons";
import { ANIMATION_COMMANDS, STYLE_COMMANDS } from "./native-studio-inspector-commands";
import { stageCommandList } from "./native-studio-stage-commands";
import type { StudioTool } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";
import { timelineCommands } from "./native-studio-timeline-commands";
import { timelineOf } from "./native-studio-timeline-model";
import { SCROLLBAR_ROOM } from "./native-studio-timeline-ruler";

export type BoundCommand = {
  id: string;
  title: string;
  section: string;
  run: (store: StudioStore) => void;
  icon?: IconName;
  shortcut?: string;
  otherShortcuts?: readonly string[];
  repeat?: boolean;
  keywords?: readonly string[];
  enabled?: (store: StudioStore) => boolean;
  checked?: (store: StudioStore) => boolean;
  danger?: boolean;
  needs?: string;
};

const timelineTool = (name: StudioTool, title: string, icon: IconName, shortcut: string): BoundCommand => ({
  id: `timeline.${name}`,
  title,
  section: "Tools",
  icon,
  shortcut,
  run: (store) => {
    store.endGesture();
    store.dispatch({ type: "SELECT_TOOL", tool: name });
  },
  checked: (store) => store.tool() === name,
});

const EDIT_IDS = new Set(["timeline.cut", "timeline.copy", "timeline.paste", "timeline.duplicate", "timeline.delete"]);

export const editorCommands: readonly BoundCommand[] = [
  ...stageCommandList,
  timelineTool("razor", "Razor tool", "razor", "c"),
  timelineTool("slip", "Slip tool", "slip", "y"),
  ...timelineCommands.map((command): BoundCommand => ({ ...command, section: EDIT_IDS.has(command.id) ? "Edit" : "Timeline" })),
  ...STYLE_COMMANDS,
  ...ANIMATION_COMMANDS,
];

export function timelineFrameAt(store: StudioStore, over: { x: number; width: number }): number {
  const tl = timelineOf(store);
  const x = over.x - (over.width - SCROLLBAR_ROOM - tl.laneWidth());
  return x < 0 ? store.frame() : Math.min(tl.duration() - 1, Math.max(0, Math.round(tl.frameAt(x))));
}
