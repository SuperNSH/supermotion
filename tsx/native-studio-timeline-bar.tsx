import { Text, View, computed, signal, untracked, type ViewStyle } from "nsh";
import { Button as Pressable, Input } from "nsh/base";

import { rateMenu, popup, viewMenu } from "./native-studio-timeline-menus";
import { runTimelineCommand, timelineCommand } from "./native-studio-timeline-commands";
import { keysShown } from "./native-studio-prefs";
import { soundIn } from "./native-studio-timeline-hit";
import { spanAt, timeText, zoomValue } from "./native-studio-timeline-math";
import { timelineFormat, type Timeline } from "./native-studio-timeline-model";
import { framesOf } from "./native-studio-inspector-transform";
import { Button, evaluateEntry, FIGURES, focusKeys, focusRing, hint, IconButton, RADIUS, Slider, TYPE, typingIn, UI } from "./native-studio-kit";
import { clamp } from "./native-studio-model";

const BAR_HEIGHT = 36;
const GROUP: ViewStyle = { flexDirection: "row", alignItems: "center", gap: 1, flexShrink: 0 };

function Rule() {
  return <View style={{ width: 1, height: 16, backgroundColor: UI.line, marginHorizontal: 5, flexShrink: 0 }} />;
}

function CommandButton(props: { tl: Timeline; id: string; label?: string; testID?: string }) {
  const { store } = props.tl;
  const command = timelineCommand(props.id);
  return (
    <IconButton
      testID={props.testID}
      icon={command.icon ?? "more"}
      label={props.label ?? command.title}
      shortcut={keysShown(command)}
      needs={command.needs}
      disabled={computed(() => !(command.enabled?.(store) ?? true))}
      selected={command.checked === undefined ? undefined : computed(() => command.checked?.(store) ?? false)}
      onPress={() => void runTimelineCommand(store, props.id)}
    />
  );
}

export function TimelineBar(props: { tl: Timeline }) {
  const { tl } = props;
  const { store } = tl;
  const { player } = store;
  const flagged = computed(() => store.markers().some((marker) => marker.frame === store.frame()));
  const hasIn = computed(() => store.ui().inFrame !== null);
  const hasOut = computed(() => store.ui().outFrame !== null);
  const loops = computed(() => store.ui().loop);
  const rate = computed(() => `${store.ui().rate}x`);
  const heard = computed(() => player.hasAudio() || store.layers().some((layer) => soundIn(tl, layer)));
  const step = (by: number): void => {
    store.dispatch({ type: "PAUSE" });
    store.dispatch({ type: "SEEK", frame: store.frame() + by });
  };
  return (
    <View testID="transport" style={{ height: BAR_HEIGHT, flexDirection: "row", alignItems: "center", paddingHorizontal: 8, flexShrink: 0, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <View testID="transport-buttons" style={GROUP}>
        <IconButton icon="start" label="Jump to start" shortcut="home" onPress={() => store.dispatch({ type: "SEEK", frame: 0 })} />
        <IconButton icon="previousFrame" label="Previous frame" onPress={() => step(-1)} />
        <IconButton icon={() => (store.playing() ? "pause" : "play")} label={() => (store.playing() ? "Pause" : "Play")} shortcut="space" selected={store.playing} onPress={() => store.dispatch({ type: "TOGGLE_PLAY" })} />
        <IconButton icon="nextFrame" label="Next frame" onPress={() => step(1)} />
        <IconButton icon="end" label="Jump to end" shortcut="end" onPress={() => store.dispatch({ type: "SEEK", frame: tl.duration() - 1 })} />
        <IconButton icon="loop" label="Loop playback" shortcut="l" selected={loops} onPress={() => store.dispatch({ type: "TOGGLE_LOOP" })} />
        <Timecode tl={tl} />
        <Rule />
        <CommandButton tl={tl} id="timeline.split" />
        <IconButton icon="marker" label={() => (flagged() ? "Remove the marker at the playhead" : "Add a marker at the playhead")} shortcut="m" selected={flagged} onPress={() => { store.endGesture(); store.dispatch({ type: "ADD_MARKER", frame: store.frame() }); }} />
        <IconButton icon="markIn" label="Set in point at the playhead" shortcut="i" selected={hasIn} onPress={() => store.dispatch({ type: "SET_IN" })} />
        <IconButton icon="markOut" label="Set out point at the playhead" shortcut="o" selected={hasOut} onPress={() => store.dispatch({ type: "SET_OUT" })} />
        <If when={hasIn() || hasOut()}>
          <IconButton icon="close" label="Clear in and out points" onPress={() => store.dispatch({ type: "CLEAR_MARKS" })} />
        </If>
        <Rule />
        <CommandButton tl={tl} id="timeline.snapping" />
        <CommandButton tl={tl} id="timeline.ripple" />
        <CommandButton tl={tl} id="timeline.graph" />
      </View>
      <View style={{ flex: 1 }} />
      <View testID="transport-options" style={GROUP}>
        <If when={heard()}>
          <IconButton icon={() => (player.muted() ? "mute" : "sound")} label={() => (player.muted() ? "Unmute sound" : "Mute sound")} selected={player.muted} onPress={() => player.toggleMute()} />
          <View style={{ width: 64, flexDirection: "row" }}>
            <Slider
              label="Audio volume"
              min={0}
              max={1}
              step={0.05}
              value={() => (player.muted() ? 0 : player.volume())}
              onChange={(level) => {
                if (player.muted() && level > 0) player.setMuted(false);
                player.setVolume(level);
              }}
            />
          </View>
          <Rule />
        </If>
        <Button tone="ghost" size="sm" testID="playback-rate" label={rate} accessibilityLabel="Playback speed" tooltip="Playback speed" onPress={() => popup(rateMenu(store))} />
        <CommandButton tl={tl} id="timeline.zoomOut" />
        <View style={{ width: 84, flexDirection: "row" }}>
          <Slider testID="timeline-zoom" label="Timeline zoom" min={0} max={1} step={0.01} value={() => zoomValue(tl.view(), tl.duration(), tl.laneWidth())} onChange={(value) => tl.zoomTo(spanAt(value, tl.duration(), tl.laneWidth()))} />
        </View>
        <CommandButton tl={tl} id="timeline.zoomIn" />
        <CommandButton tl={tl} id="timeline.fit" label="Fit the timeline" testID="timeline-fit" />
        <MenuButton tl={tl} />
      </View>
    </View>
  );
}

const TIMECODE_WIDTH = 124;

function Timecode(props: { tl: Timeline }) {
  const { tl } = props;
  const read = (frame: number): string => timeText(frame, tl.fps(), timelineFormat());
  return (
    <If when={!tl.goingTo()} else={<TimeEntry tl={tl} from={read(untracked(tl.store.frame))} />}>
      {() => (
        <Pressable
          testID="timecode"
          accessibilityLabel="Go to a time"
          onPress={() => tl.goingTo.set(true)}
          tooltip={hint(() => "Go to a time", "mod+j")}
          style={{ flexDirection: "row", alignItems: "center", gap: 5, minWidth: TIMECODE_WIDTH, height: 26, paddingHorizontal: 8, borderRadius: RADIUS.control, flexShrink: 0 }}
          hoverStyle={{ backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing()}
        >
          <Text testID="timecode-now" style={{ ...TYPE.title, ...FIGURES, color: UI.text }}>{read(tl.store.frame())}</Text>
          <Text testID="timecode-end" style={{ ...TYPE.small, ...FIGURES, color: UI.textTertiary }}>{read(tl.duration())}</Text>
        </Pressable>
      )}
    </If>
  );
}

function TimeEntry(props: { tl: Timeline; from: string }) {
  const { tl, from } = props;
  const { store } = tl;
  const draft = signal(from);
  const unread = signal(false);
  const close = (): void => tl.goingTo.set(false);
  const go = (): void => {
    const frame = framesOf(draft(), tl.fps()) ?? evaluateEntry(draft(), store.frame());
    if (frame === null) {
      unread.set(true);
      return;
    }
    store.endGesture();
    store.dispatch({ type: "PAUSE" });
    store.dispatch({ type: "SEEK", frame: Math.round(clamp(frame, 0, tl.duration() - 1)) });
    close();
  };
  const keys = focusKeys({ escape: close });
  const focus = typingIn({
    onFocus: keys.onFocus,
    onBlur: () => {
      keys.onBlur();
      close();
    },
  });
  return (
    <Input
      testID="timecode-input"
      accessibilityLabel="Go to a time"
      accessibilityHint="A timecode, seconds such as 1.5s, or frames"
      autoFocus
      selectTextOnFocus
      autoCorrect={false}
      submitBehavior="submit"
      value={draft()}
      onChange={(e) => {
        unread.set(false);
        draft.set(e.value);
      }}
      onSubmit={go}
      onFocus={focus.onFocus}
      onBlur={focus.onBlur}
      style={{ ...TYPE.title, ...FIGURES, width: TIMECODE_WIDTH, height: 26, flexShrink: 0, paddingHorizontal: 8, paddingVertical: 0, borderRadius: RADIUS.control, borderWidth: 1, borderColor: unread() ? UI.danger : UI.focus, backgroundColor: UI.field, color: UI.text }}
    />
  );
}

function MenuButton(props: { tl: Timeline }) {
  return <IconButton icon="settings" label="Timeline options" onPress={() => popup(viewMenu(props.tl.store))} />;
}
