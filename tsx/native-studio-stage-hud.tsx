import { Text, View, type JSX, type Point, type ViewStyle } from "nsh";
import { Button as Pressable } from "nsh/base";

import { Button, FIGURES, Icon, RADIUS, SPACE, TYPE, UI, focusRing } from "./native-studio-kit";
import type { StudioStore } from "./native-studio-store";
import { pictureMenu, popup, zoomMenu } from "./native-studio-stage-commands";
import { middleOf, REPLACE_ZONE, type StageDrop } from "./native-studio-stage-drop";
import type { ExactPhase, ExactView } from "./native-studio-stage-exact";
import { fontsStatus } from "./native-studio-stage-fonts";
import type { StageGestures } from "./native-studio-stage-gestures";
import { leaveMode, placementOf, stageSettings } from "./native-studio-stage-view";
import { ancestorsOf, layerById, type StudioLayer, type StudioTool } from "./native-studio-state";

const PILL_HEIGHT = 22;
const EDGE = 8;
const NONE: ViewStyle = { pointerEvents: "none" };

function plate(): ViewStyle {
  return { height: PILL_HEIGHT, paddingHorizontal: SPACE.md, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line, backgroundColor: UI.overlay, flexDirection: "row", alignItems: "center", gap: SPACE.sm };
}

function Pill(props: { testID: string; label: string; onPress: (at: Point) => void; children: JSX.Element }) {
  return (
    <View testID={props.testID} role="button" accessibilityLabel={props.label} onPress={(e) => props.onPress(e.pagePosition)} hoverStyle={{ backgroundColor: UI.hover }} focusVisibleStyle={focusRing()} style={{ ...plate(), cursor: "pointer" }}>
      {props.children}
    </View>
  );
}

const PHASE_TITLES: Record<ExactPhase, string> = { live: "Live", waiting: "Live", rendering: "Rendering", exact: "Exact", missing: "Media missing", error: "Error", off: "Live" };

function phaseColor(phase: ExactPhase): string {
  if (phase === "exact") return UI.success;
  if (phase === "rendering" || phase === "missing") return UI.warning;
  return phase === "error" ? UI.danger : UI.textTertiary;
}

export function StageHud(props: { store: StudioStore; exact: ExactView }) {
  const { store, exact } = props;
  const settings = stageSettings(store);
  const always = () => settings.exact() === "live" && !settings.compare();
  const title = () => (always() ? "Always live" : PHASE_TITLES[exact.status().phase]);
  const zoom = () => `${Math.round(placementOf(store).scale * 100)}%`;
  return (
    <View style={{ position: "absolute", right: EDGE, bottom: EDGE, flexDirection: "row", gap: SPACE.xs }}>
      <Pill testID="stage-exact" label={`Picture: ${title()}`} onPress={(at) => popup(pictureMenu(store), at)}>
        <View style={{ width: 6, height: 6, borderRadius: 3, backgroundColor: phaseColor(always() ? "live" : exact.status().phase) }} />
        <Text testID="stage-exact-text" style={{ ...TYPE.small, color: UI.text, numberOfLines: 1 }}>{title()}</Text>
        <If when={settings.quality() < 1}>{() => <Text style={{ ...TYPE.small, color: UI.textSecondary }}>{settings.quality() === 0.5 ? "1/2" : "1/4"}</Text>}</If>
      </Pill>
      <Pill testID="stage-zoom" label="Zoom" onPress={(at) => popup(zoomMenu(store), at)}>
        <Text testID="stage-zoom-text" style={{ ...TYPE.small, ...FIGURES, color: UI.text, numberOfLines: 1 }}>{zoom()}</Text>
        <Icon name="chevronDown" size={12} color={() => UI.textTertiary} />
      </Pill>
    </View>
  );
}

export function ExactError(props: { exact: ExactView }) {
  const message = () => (props.exact.status().phase === "error" ? props.exact.status().message : null);
  return (
    <If when={message()}>
      {(text) => (
        <View style={{ position: "absolute", left: EDGE, right: EDGE, top: EDGE, alignItems: "center", ...NONE }}>
          <View testID="stage-exact-error" role="alert" style={{ maxWidth: 720, flexDirection: "row", gap: SPACE.md, paddingHorizontal: SPACE.lg, paddingVertical: SPACE.md, borderRadius: RADIUS.panel, borderWidth: 1, borderColor: UI.danger, backgroundColor: UI.overlay }}>
            <Icon name="warning" size={14} color={() => UI.danger} />
            <Text style={{ ...TYPE.small, flexShrink: 1, color: UI.text, numberOfLines: 6 }}>{text()}</Text>
          </View>
        </View>
      )}
    </If>
  );
}

export function Breadcrumb(props: { store: StudioStore }) {
  const { store } = props;
  const trail = (): StudioLayer[] => {
    const group = layerById(store.layers(), store.ui().enteredGroup);
    return group === undefined ? [] : [...ancestorsOf(store.layers(), group).reverse(), group];
  };
  const go = (id: string | null): void => {
    store.dispatch({ type: "LEAVE_GROUP" });
    while (store.ui().enteredGroup !== null && store.ui().enteredGroup !== id) store.dispatch({ type: "LEAVE_GROUP" });
  };
  return (
    <If when={trail().length > 0}>
      {() => (
        <View testID="stage-breadcrumb" style={{ position: "absolute", left: EDGE, top: EDGE, ...plate() }}>
          <Pressable accessibilityLabel="Return to stage" onPress={() => go(null)} style={{ borderRadius: RADIUS.sm, paddingHorizontal: 2 }} focusVisibleStyle={focusRing()}>
            <Text style={{ ...TYPE.small, color: UI.textSecondary, cursor: "pointer" }}>Stage</Text>
          </Pressable>
          <Each of={trail()} key={(group) => group.id}>
            {(group) => {
              const last = () => group().id === store.ui().enteredGroup;
              return (
                <>
                  <Icon name="chevronRight" size={12} color={() => UI.textTertiary} />
                  <If
                    when={last()}
                    else={
                      <Pressable testID={`crumb-${group().id}`} accessibilityLabel={`Return to ${group().name}`} onPress={() => go(group().id)} style={{ borderRadius: RADIUS.sm, paddingHorizontal: 2 }} focusVisibleStyle={focusRing()}>
                        <Text style={{ ...TYPE.small, color: UI.textSecondary, cursor: "pointer", numberOfLines: 1 }}>{group().name}</Text>
                      </Pressable>
                    }
                  >
                    <Text testID={`crumb-${group().id}`} style={{ ...TYPE.small, color: UI.text, numberOfLines: 1 }}>{group().name}</Text>
                  </If>
                </>
              );
            }}
          </Each>
        </View>
      )}
    </If>
  );
}

export function ModeBar(props: { store: StudioStore }) {
  const { store } = props;
  const { mode } = stageSettings(store);
  return (
    <If when={mode()}>
      {(now) => (
        <View style={{ position: "absolute", left: 0, right: 0, bottom: EDGE + PILL_HEIGHT + SPACE.md, alignItems: "center", pointerEvents: "box-none" }}>
          <View testID="stage-mode" style={{ ...plate(), height: 34, gap: SPACE.lg, borderRadius: RADIUS.panel }}>
            <Text style={{ ...TYPE.small, color: UI.textSecondary }}>{now().kind === "crop" ? "Drag the frame to crop, or the picture to move it inside" : "Drag the mask or its handles; the gold dot feathers it"}</Text>
            <Button label="Done" size="sm" tone="primary" testID="stage-mode-done" onPress={() => leaveMode(store)} />
          </View>
        </View>
      )}
    </If>
  );
}

const TOOL_NAMES: Record<StudioTool, string> = { select: "Select", text: "Text", shape: "Shape", badge: "Badge", hand: "Hand", razor: "Razor", slip: "Slip" };

export function PointerCaption(props: { store: StudioStore; gestures: StageGestures }) {
  const { store, gestures } = props;
  const at = () => {
    const pointer = gestures.pointer();
    return pointer === null || !(placementOf(store).scale > 0) || store.player.playing() ? null : gestures.toComp(pointer);
  };
  return (
    <If when={at()}>
      {(point) => (
        <View testID="stage-caption" style={{ position: "absolute", left: EDGE, bottom: EDGE, ...plate(), ...NONE }}>
          <Text style={{ ...TYPE.small, ...FIGURES, color: UI.textSecondary, numberOfLines: 1 }}>{`${TOOL_NAMES[store.tool()]} · ${Math.round(point().x)}, ${Math.round(point().y)}`}</Text>
        </View>
      )}
    </If>
  );
}

export function FontsNotice() {
  return (
    <If when={fontsStatus()}>
      {(status) => {
        const reason = () => {
          const now = status();
          return now.ok ? null : now.reason;
        };
        return (
          <If when={reason()}>
            {(text) => (
              <View testID="stage-fonts" style={{ position: "absolute", right: EDGE, bottom: EDGE + PILL_HEIGHT + SPACE.xs, ...plate(), ...NONE }}>
                <Text style={{ ...TYPE.small, color: UI.danger, numberOfLines: 1 }}>{`Fonts: system fallback (${text()})`}</Text>
              </View>
            )}
          </If>
        );
      }}
    </If>
  );
}

export function DropMark(props: { store: StudioStore; drop: StageDrop }) {
  const { store, drop } = props;
  const zone = () => {
    const target = drop.target();
    if (target === null || target.layer === null) return null;
    const { left, top, scale } = placementOf(store);
    const middle = middleOf(target.layer);
    return { left: left + middle.x * scale - REPLACE_ZONE.width / 2, top: top + middle.y * scale - REPLACE_ZONE.height / 2, on: target.replaces };
  };
  return (
    <>
      <If when={drop.target()}>{() => <View testID="stage-drop" style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: 2, borderColor: UI.accent, ...NONE }} />}</If>
      <If when={zone()}>
        {(at) => (
          <View testID="stage-replace" style={{ position: "absolute", left: at().left, top: at().top, ...REPLACE_ZONE, borderRadius: RADIUS.panel, borderWidth: 1, borderColor: UI.accent, backgroundColor: at().on ? UI.accentFill : UI.overlay, alignItems: "center", justifyContent: "center", ...NONE }}>
            <Text style={{ ...TYPE.strong, color: at().on ? UI.onAccent : UI.text }}>Replace</Text>
          </View>
        )}
      </If>
    </>
  );
}
