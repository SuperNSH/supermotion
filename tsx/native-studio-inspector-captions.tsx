import { List, Text, View, computed, effect, signal, untracked, type ListRef, type ViewRef } from "nsh";

import { addCue, mergeCues, NEW_CUE_SECONDS, removeCue, setCueSpan, setCueText, splitCue } from "./native-studio-inspector-cues";
import { reasonOf, useProjectFiles } from "./native-studio-inspector-files";
import { FieldSection } from "./native-studio-inspector-rows";
import type { InspectorSession } from "./native-studio-inspector-session";
import { framesOf } from "./native-studio-inspector-transform";
import { arrowKeys, Button, FIGURES, focusKeys, focusRing, IconButton, NumberField, RADIUS, Select, SPACE, TextField, toast, TYPE, UI } from "./native-studio-kit";
import { cap, type StudioLayer } from "./native-studio-state";
import { timecode } from "./playback";
import { cueAt, type Cue } from "./text-motion";

const CUE_HEIGHT = 40;
const LIST_HEIGHT = 200;
const NO_CUES: readonly Cue[] = [];

function CueEditor(props: { session: InspectorSession; layer: () => StudioLayer }) {
  const { session, layer } = props;
  const { store } = session;
  const chosen = signal(0);
  let box: ViewRef | undefined;
  let list: ListRef | undefined;
  const files = useProjectFiles(store);
  const cues = computed<readonly Cue[]>(() => layer().caption?.cues ?? NO_CUES);
  const fps = () => store.comp()?.fps ?? 30;
  const start = computed(() => session.origin(layer()) + layer().from);
  const playing = computed(() => cueAt(cues(), store.frame() - start()));
  const index = () => Math.min(chosen(), cues().length - 1);
  const cue = computed(() => cues()[index()]);
  const write = (label: string, next: readonly Cue[] | null, select = index()): void => {
    if (next === null) return;
    session.once(label, () => session.patch({ caption: { cues: [...next] } }));
    chosen.set(Math.max(0, select));
  };
  const local = (): number => untracked(store.frame) - untracked(start);
  const choose = (next: number): void => {
    const target = cues()[next];
    if (target === undefined) return;
    chosen.set(next);
    store.dispatch({ type: "SEEK", frame: start() + target.from });
  };
  const reveal = (next: number): void => {
    chosen.set(next);
    list?.scrollToIndex({ index: next, viewPosition: 0.5, animated: false });
  };
  effect(() => {
    if (store.playing()) return;
    const current = playing();
    if (current >= 0 && current !== untracked(chosen)) reveal(current);
  });
  const keys = focusKeys(
    arrowKeys("y", (_, up) => {
      reveal(Math.min(cues().length - 1, Math.max(0, index() - up)));
      choose(index());
    }),
  );
  const typing = session.step("Caption text", "typing");
  const span = session.step("Caption time");
  const importCues = (path: string): void => {
    const id = layer().id;
    files.host?.captions(path, fps()).then(
      (next) => {
        if (layer().id !== id) return;
        write("Import captions", next, 0);
        toast({ title: `${next.length} captions imported`, message: path, tone: "success" });
      },
      (error: unknown) => toast({ title: `${path} was not imported`, message: reasonOf(error), tone: "danger" }),
    );
  };
  const time = (edge: "from" | "to") => (
    <NumberField
      label={edge === "from" ? "Caption start" : "Caption end"}
      testID={`inspector-cue-${edge}`}
      size="sm"
      grow
      decimals={0}
      value={() => (cue() === undefined ? 0 : start() + cue()[edge])}
      format={(value) => timecode(value, fps())}
      parse={(text) => framesOf(text, fps())}
      disabled={session.locked}
      onBegin={span.onBegin}
      onEnd={span.onEnd}
      onChange={(value) => span.run(() => session.patch({ caption: { cues: setCueSpan(cues(), index(), edge, value - start()) } }))}
    />
  );
  return (
    <View style={{ gap: SPACE.sm, paddingRight: SPACE.sm }}>
      <View style={{ flexDirection: "row", gap: SPACE.xs }}>
        <Button
          label="Add caption"
          icon="plus"
          size="sm"
          disabled={session.locked}
          onPress={() => {
            const added = addCue(cues(), Math.max(0, local()), Math.round(NEW_CUE_SECONDS * fps()), layer().duration);
            if (added === null) toast({ title: "No room for a caption here", message: "Move the playhead to a gap, or make the layer longer." });
            else write("Add caption", added.cues, added.index);
          }}
        />
        <Select
          label="Import captions"
          testID="inspector-import-captions"
          placeholder="Import SRT or VTT"
          size="sm"
          options={() => files.of("captions").map((path) => ({ value: path, label: path }))}
          value={null}
          disabled={() => session.locked() || files.of("captions").length === 0}
          onChange={importCues}
        />
      </View>
      <If when={cues().length > 0} else={<Text style={{ ...TYPE.small, color: UI.textTertiary }}>{files.of("captions").length === 0 ? "Add a caption, or put an .srt or .vtt file in the project to import it." : "Add a caption at the playhead, or import a file."}</Text>}>
        {() => (
          <>
            <View ref={(node: ViewRef) => (box = node)} {...keys} testID="inspector-cues" focusable role="listbox" accessibilityLabel="Captions" style={{ height: LIST_HEIGHT, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.fieldLine, backgroundColor: UI.field, overflow: "hidden" }} focusVisibleStyle={focusRing()}>
              <List ref={(node: ListRef) => (list = node)} each={cues()} keyExtractor={(_, at) => String(at)} estimatedItemSize={CUE_HEIGHT} style={{ flex: 1 }}>
                {(item, at) => {
                  const on = () => at() === index();
                  return (
                    <View
                      role="option"
                      accessible
                      focusable={false}
                      accessibilityLabel={`Caption ${at() + 1}: ${item().text}`}
                      accessibilityState={{ selected: on() }}
                      onPress={() => {
                        box?.focus();
                        choose(at());
                      }}
                      style={{ height: CUE_HEIGHT, paddingHorizontal: SPACE.md, justifyContent: "center", backgroundColor: on() ? UI.selection : "transparent" }}
                      hoverStyle={on() ? null : { backgroundColor: UI.hover }}
                    >
                      <Text style={{ ...TYPE.micro, ...FIGURES, color: at() === playing() ? UI.accent : UI.textSecondary }}>{`${timecode(start() + item().from, fps())} – ${timecode(start() + item().to, fps())}`}</Text>
                      <Text style={{ ...TYPE.small, color: UI.text, numberOfLines: 1 }}>{item().text === "" ? "Empty" : item().text.replaceAll("\n", " ")}</Text>
                    </View>
                  );
                }}
              </List>
            </View>
            <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>
              {time("from")}
              {time("to")}
              <IconButton label="Split caption at the playhead" icon="split" size="sm" disabled={session.locked} onPress={() => {
                const next = splitCue(cues(), index(), local());
                if (next === null) toast({ title: "Move the playhead inside the caption to split it" });
                else write("Split caption", next);
              }} />
              <IconButton label="Merge with the next caption" icon="link" size="sm" disabled={() => session.locked() || index() >= cues().length - 1} onPress={() => write("Merge captions", mergeCues(cues(), index()))} />
              <IconButton label="Delete caption" icon="trash" size="sm" disabled={session.locked} onPress={() => write("Delete caption", removeCue(cues(), index()), index() - 1)} />
            </View>
            <View style={{ flexDirection: "row" }}>
              <TextField
                label="Caption text"
                testID="inspector-cue-text"
                lines={2}
                value={() => cue()?.text ?? ""}
                disabled={session.locked}
                onBegin={typing.onBegin}
                onEnd={typing.onEnd}
                onChange={(text) => typing.run(() => session.patch({ caption: { cues: setCueText(cues(), index(), text) } }))}
              />
            </View>
          </>
        )}
      </If>
      <If when={files.error()}>{(message) => <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{`The project's files could not be read: ${cap(message())}`}</Text>}</If>
    </View>
  );
}

export function CaptionSections(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const only = computed(() => {
    const layers = store.selected();
    return layers.length === 1 && layers[0].kind === "caption" ? layers : [];
  });
  return (
    <>
      <FieldSection
        session={session}
        id="cues"
        title="Captions"
        rows={[]}
        words="cue subtitle srt vtt import split merge"
        when={() => only().length === 1}
        before={() => <Each of={only()} key={(layer) => layer.id}>{(layer) => <CueEditor session={session} layer={layer} />}</Each>}
      />
      <FieldSection session={session} id="caption-style" title="Word highlight" />
    </>
  );
}
