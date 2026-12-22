import type { IconName } from "./native-studio-icons";
import { animationOf, applyStyle, clearedAnimation, isAnimated, pastedAnimation, styleOf } from "./native-studio-inspector-animation";
import { inspectorSession } from "./native-studio-inspector-session";
import { isVisual, lockedIn, type StudioAlignEdge, type StudioAxis, type StudioLayer } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export type InspectorCommand = { id: string; title: string; icon: IconName; run: (store: StudioStore) => void; enabled: (store: StudioStore) => boolean };

function movable(store: StudioStore): StudioLayer[] {
  return store.selected().filter((layer) => isVisual(layer.kind) && !lockedIn(layer.parent === null ? [] : store.layers(), layer));
}

const atLeast = (count: number) => (store: StudioStore): boolean => movable(store).length >= count;
const several = (store: StudioStore): boolean => store.selected().length > 1;

function align(edge: StudioAlignEdge, title: string, icon: IconName): InspectorCommand {
  return {
    id: `align-${edge}`,
    title,
    icon,
    enabled: atLeast(1),
    run: (store) => {
      const session = inspectorSession(store);
      session.act({ type: "ALIGN_SELECTED", edge, to: several(store) ? session.alignTo() : "stage" });
    },
  };
}

function distribute(axis: StudioAxis, title: string, icon: IconName): InspectorCommand {
  return {
    id: `distribute-${axis}`,
    title,
    icon,
    enabled: (store) => atLeast(inspectorSession(store).alignTo() === "stage" ? 2 : 3)(store),
    run: (store) => {
      const session = inspectorSession(store);
      session.act({ type: "DISTRIBUTE_SELECTED", axis, to: session.alignTo() });
    },
  };
}

export const ALIGN_COMMANDS: readonly InspectorCommand[] = [
  align("left", "Align left", "alignLeft"),
  align("centerH", "Align center horizontally", "alignCenterX"),
  align("right", "Align right", "alignRight"),
  align("top", "Align top", "alignTop"),
  align("centerV", "Align center vertically", "alignCenterY"),
  align("bottom", "Align bottom", "alignBottom"),
];

export const DISTRIBUTE_COMMANDS: readonly InspectorCommand[] = [distribute("horizontal", "Distribute horizontally", "distributeX"), distribute("vertical", "Distribute vertically", "distributeY")];

export const FLIP_COMMANDS: readonly InspectorCommand[] = [
  { id: "flip-horizontal", title: "Flip horizontally", icon: "flipX", enabled: atLeast(1), run: (store) => inspectorSession(store).act({ type: "FLIP", axis: "horizontal" }) },
  { id: "flip-vertical", title: "Flip vertically", icon: "flipY", enabled: atLeast(1), run: (store) => inspectorSession(store).act({ type: "FLIP", axis: "vertical" }) },
];

export const MATCH_COMMANDS: readonly InspectorCommand[] = [
  { id: "match-width", title: "Match width", icon: "matchWidth", enabled: atLeast(2), run: (store) => inspectorSession(store).act({ type: "MATCH_SIZE", dimension: "width" }) },
  { id: "match-height", title: "Match height", icon: "matchHeight", enabled: atLeast(2), run: (store) => inspectorSession(store).act({ type: "MATCH_SIZE", dimension: "height" }) },
];

const editable = (store: StudioStore): boolean => !inspectorSession(store).locked();

export const STYLE_COMMANDS: readonly InspectorCommand[] = [
  {
    id: "copy-style",
    title: "Copy style",
    icon: "copy",
    enabled: (store) => store.selected().length === 1,
    run: (store) => inspectorSession(store).copiedStyle.set(styleOf(store.selected()[0])),
  },
  {
    id: "paste-style",
    title: "Paste style",
    icon: "paste",
    enabled: (store) => inspectorSession(store).copiedStyle() !== null && editable(store),
    run: (store) => {
      const session = inspectorSession(store);
      const style = session.copiedStyle();
      if (style !== null) applyStyle(session, style, "Paste style");
    },
  },
];

export const ANIMATION_COMMANDS: readonly InspectorCommand[] = [
  {
    id: "copy-animation",
    title: "Copy animation",
    icon: "copy",
    enabled: (store) => store.selected().length === 1 && isAnimated(store.selected()[0]),
    run: (store) => inspectorSession(store).copiedAnimation.set(animationOf(store.selected()[0])),
  },
  {
    id: "paste-animation",
    title: "Paste animation",
    icon: "paste",
    enabled: (store) => inspectorSession(store).copiedAnimation() !== null && editable(store),
    run: (store) => {
      const session = inspectorSession(store);
      const animation = session.copiedAnimation();
      if (animation !== null) session.once("Paste animation", () => session.patch((layer) => pastedAnimation(animation, layer, session.local(layer)), ({ kind }) => isVisual(kind)));
    },
  },
  {
    id: "remove-animation",
    title: "Remove animation",
    icon: "trash",
    enabled: (store) => editable(store) && store.selected().some(isAnimated),
    run: (store) => {
      const session = inspectorSession(store);
      session.once("Remove animation", () => session.patch(clearedAnimation));
    },
  },
];

export const INSPECTOR_COMMANDS: readonly InspectorCommand[] = [...ALIGN_COMMANDS, ...DISTRIBUTE_COMMANDS, ...FLIP_COMMANDS, ...MATCH_COMMANDS, ...STYLE_COMMANDS, ...ANIMATION_COMMANDS];
