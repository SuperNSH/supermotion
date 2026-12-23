import type { IconName } from "./native-studio-icons";
import { animationOf, applyStyle, clearedAnimation, isAnimated, pastedAnimation, styleOf } from "./native-studio-inspector-animation";
import { inspectorSession } from "./native-studio-inspector-session";
import { isVisual, lockedIn, type StudioAlignEdge, type StudioAxis, type StudioLayer } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

export type InspectorCommand = { id: string; title: string; section: string; icon: IconName; shortcut?: string; run: (store: StudioStore) => void; enabled: (store: StudioStore) => boolean; needs: string };

function movable(store: StudioStore): StudioLayer[] {
  return store.selected().filter((layer) => isVisual(layer.kind) && !lockedIn(layer.parent === null ? [] : store.layers(), layer));
}

const atLeast = (count: number) => (store: StudioStore): boolean => movable(store).length >= count;
const LAYER = "Select a layer that is not locked";
const several = (store: StudioStore): boolean => store.selected().length > 1;

function align(edge: StudioAlignEdge, title: string, icon: IconName): InspectorCommand {
  return {
    id: `stage.align.${edge}`,
    title,
    section: "Arrange",
    icon,
    enabled: atLeast(1),
    needs: LAYER,
    run: (store) => {
      const session = inspectorSession(store);
      session.act({ type: "ALIGN_SELECTED", edge, to: several(store) ? session.alignTo() : "stage" });
    },
  };
}

function distribute(axis: StudioAxis, title: string, icon: IconName): InspectorCommand {
  return {
    id: `stage.distribute.${axis}`,
    title,
    section: "Arrange",
    icon,
    enabled: (store) => atLeast(inspectorSession(store).alignTo() === "stage" ? 2 : 3)(store),
    needs: "Select three unlocked layers, or two when aligning to the stage",
    run: (store) => {
      const session = inspectorSession(store);
      session.act({ type: "DISTRIBUTE_SELECTED", axis, to: session.alignTo() });
    },
  };
}

export const ALIGN_COMMANDS: readonly InspectorCommand[] = [
  align("left", "Align left", "alignLeft"),
  align("centerH", "Align centres across", "alignCenterX"),
  align("right", "Align right", "alignRight"),
  align("top", "Align top", "alignTop"),
  align("centerV", "Align centres down", "alignCenterY"),
  align("bottom", "Align bottom", "alignBottom"),
];

export const DISTRIBUTE_COMMANDS: readonly InspectorCommand[] = [distribute("horizontal", "Distribute across", "distributeX"), distribute("vertical", "Distribute down", "distributeY")];

export const FLIP_COMMANDS: readonly InspectorCommand[] = [
  { id: "stage.flipHorizontal", title: "Flip horizontally", section: "Arrange", shortcut: "shift+h", icon: "flipX", enabled: atLeast(1), needs: LAYER, run: (store) => inspectorSession(store).act({ type: "FLIP", axis: "horizontal" }) },
  { id: "stage.flipVertical", title: "Flip vertically", section: "Arrange", shortcut: "shift+v", icon: "flipY", enabled: atLeast(1), needs: LAYER, run: (store) => inspectorSession(store).act({ type: "FLIP", axis: "vertical" }) },
];

export const MATCH_COMMANDS: readonly InspectorCommand[] = [
  { id: "stage.matchWidth", title: "Match width", section: "Arrange", icon: "matchWidth", enabled: atLeast(2), needs: "Select two unlocked layers", run: (store) => inspectorSession(store).act({ type: "MATCH_SIZE", dimension: "width" }) },
  { id: "stage.matchHeight", title: "Match height", section: "Arrange", icon: "matchHeight", enabled: atLeast(2), needs: "Select two unlocked layers", run: (store) => inspectorSession(store).act({ type: "MATCH_SIZE", dimension: "height" }) },
];

const editable = (store: StudioStore): boolean => !inspectorSession(store).locked();

export const STYLE_COMMANDS: readonly InspectorCommand[] = [
  {
    id: "style.copy",
    title: "Copy style",
    section: "Edit",
    shortcut: "mod+alt+c",
    icon: "copy",
    enabled: (store) => store.selected().length === 1,
    needs: "Select one layer",
    run: (store) => inspectorSession(store).copiedStyle.set(styleOf(store.selected()[0])),
  },
  {
    id: "style.paste",
    title: "Paste style",
    section: "Edit",
    shortcut: "mod+alt+v",
    icon: "paste",
    enabled: (store) => inspectorSession(store).copiedStyle() !== null && editable(store),
    needs: "Copy a style, then select an unlocked layer",
    run: (store) => {
      const session = inspectorSession(store);
      const style = session.copiedStyle();
      if (style !== null) applyStyle(session, style, "Paste style");
    },
  },
];

export const ANIMATION_COMMANDS: readonly InspectorCommand[] = [
  {
    id: "animation.copy",
    title: "Copy animation",
    section: "Edit",
    icon: "copy",
    enabled: (store) => store.selected().length === 1 && isAnimated(store.selected()[0]),
    needs: "Select one layer that is animated",
    run: (store) => inspectorSession(store).copiedAnimation.set(animationOf(store.selected()[0])),
  },
  {
    id: "animation.paste",
    title: "Paste animation",
    section: "Edit",
    icon: "paste",
    enabled: (store) => inspectorSession(store).copiedAnimation() !== null && editable(store),
    needs: "Copy an animation, then select an unlocked layer",
    run: (store) => {
      const session = inspectorSession(store);
      const animation = session.copiedAnimation();
      if (animation !== null) session.once("Paste animation", () => session.patch((layer) => pastedAnimation(animation, layer, session.local(layer)), ({ kind }) => isVisual(kind)));
    },
  },
  {
    id: "animation.remove",
    title: "Remove animation",
    section: "Edit",
    icon: "trash",
    enabled: (store) => editable(store) && store.selected().some(isAnimated),
    needs: "Select an unlocked layer that is animated",
    run: (store) => {
      const session = inspectorSession(store);
      session.once("Remove animation", () => session.patch(clearedAnimation));
    },
  },
];

export const INSPECTOR_COMMANDS: readonly InspectorCommand[] = [...ALIGN_COMMANDS, ...DISTRIBUTE_COMMANDS, ...FLIP_COMMANDS, ...MATCH_COMMANDS, ...STYLE_COMMANDS, ...ANIMATION_COMMANDS];
