import { View, computed, effect, signal, untracked } from "nsh";

import { FONT_FAMILY, rowsOf, type CustomSpec } from "./native-studio-inspector-fields";
import { FieldSection } from "./native-studio-inspector-rows";
import type { InspectorSession } from "./native-studio-inspector-session";
import { PropertyRow, Select, SPACE, TextField, type SelectOption } from "./native-studio-kit";
import { STUDIO_FONT_FAMILIES, takesText, type StudioKind } from "./native-studio-state";

const CONTENT_LINES = 3;
const written = ({ kind }: { kind: StudioKind }): boolean => kind === "text" || kind === "badge";

function TextContent(props: { session: InspectorSession }) {
  const { session } = props;
  const text = computed(() => session.common((layer) => layer.text?.text ?? "", written));
  const cleared = signal(false);
  const step = session.step("Text", "typing");
  effect(() => {
    text();
    session.store.selection();
    untracked(() => cleared.set(false));
  });
  return (
    <View style={{ paddingRight: SPACE.sm, paddingBottom: SPACE.xs, flexDirection: "row" }}>
      <TextField
        label="Text"
        testID="inspector-text"
        lines={CONTENT_LINES}
        placeholder={text() === null ? "Mixed" : "Text"}
        value={() => (cleared() ? "" : (text() ?? ""))}
        disabled={session.locked}
        onBegin={step.onBegin}
        onEnd={() => {
          cleared.set(false);
          step.onEnd?.();
        }}
        onChange={(next) => {
          cleared.set(next === "");
          if (next !== "") step.run(() => session.patch({ text: { text: next } }, written));
        }}
      />
    </View>
  );
}

function FontRow(props: { session: InspectorSession }) {
  const { session } = props;
  const family = session.value(FONT_FAMILY);
  const options = computed<readonly SelectOption<string>[]>(() => {
    const own = family();
    const names = own === null || own === "" || STUDIO_FONT_FAMILIES.includes(own) ? STUDIO_FONT_FAMILIES : [own, ...STUDIO_FONT_FAMILIES];
    return names.map((name) => ({ value: name, label: name, labelStyle: { fontFamily: name } }));
  });
  return (
    <PropertyRow label="Font" disabled={session.locked}>
      <Select label="Font" testID="inspector-font-family" searchable options={options} value={family} disabled={session.locked} onChange={(next) => session.once("Font", () => session.set(FONT_FAMILY, next))} />
    </PropertyRow>
  );
}

export function TextSection(props: { session: InspectorSession }) {
  const { session } = props;
  const font: CustomSpec = { type: "custom", id: "font-family", label: "Font", section: "text", words: "typeface family", takes: ({ kind }) => takesText(kind), render: () => <FontRow session={session} /> };
  const content: CustomSpec = { type: "custom", id: "text", label: "Text", section: "text", words: "content words", takes: written, render: () => <TextContent session={session} /> };
  return <FieldSection session={session} id="text" title="Text" rows={[content, ...rowsOf("text", [font])]} />;
}
