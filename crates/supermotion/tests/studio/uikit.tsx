import { mount, Text, View, signal, type JSX } from "nsh";

import {
  AngleField,
  applicationMenu,
  Button,
  ColorField,
  CommandContextMenu,
  CommandMenu,
  CommandMenuBar,
  CommandPalette,
  CurveEditor,
  EmptyState,
  GradientEditor,
  ICON_NAMES,
  Icon,
  IconButton,
  KeyframeToggle,
  Modal,
  NumberField,
  NumberRow,
  Pane,
  Panel,
  PanelHeader,
  Progress,
  PropertyGrid,
  PropertyRow,
  RADIUS,
  ScrollArea,
  SearchField,
  Section,
  Segmented,
  Select,
  SliderRow,
  SPACE,
  SplitPane,
  Switch,
  TRACKS,
  TRACK_TONES,
  TYPE,
  TabBar,
  TextField,
  ToastHost,
  UI,
  bindCommands,
  studioTheme,
  toast,
  type Bezier,
  type Gradient,
  type KeyframeState,
  type MenuEntry,
  type StudioCommand,
} from "../../../../tsx/native-studio-kit";

const events = signal<readonly string[]>([]);
const note = (text: string): void => events.update((all) => [...all, text]);
const gesture = (name: string) => ({ onBegin: () => note(`${name}:begin`), onEnd: () => note(`${name}:end`) });

const reads: Record<string, number> = {};
const readings = signal("");
function counted<T>(name: string, read: () => T): () => T {
  return () => {
    reads[name] = (reads[name] ?? 0) + 1;
    return read();
  };
}

const x = signal<number | null>(120);
const y = signal<number | null>(64);
const mixed = signal<number | null>(null);
const opacity = signal(0.8);
const exposure = signal(-20);
const rotation = signal(45);
const blend = signal<string | null>("normal");
const font = signal<string | null>("Inter");
const align = signal<"left" | "center" | "right">("left");
const visible = signal(true);
const snapping = signal(true);
const locked = signal(false);
const color = signal<string | null>("#3b82f6cc");
const gradient = signal<Gradient>({ angle: 90, stops: [{ at: 0, color: "#ff5f6d" }, { at: 0.55, color: "#ffc371" }, { at: 1, color: "#3b82f6" }] });
const curve = signal<Bezier>([0.42, 0, 0.58, 1]);
const keyframe = signal<KeyframeState>("animated");
const title = signal("Lower third");
const query = signal("");
const tab = signal<"style" | "motion" | "audio">("style");
const progress = signal<number | null>(0.42);
const palette = signal(false);
const modal = signal(false);
const unrelated = signal(0);

const BLENDS = ["Normal", "Multiply", "Screen", "Overlay", "Darken", "Lighten", "Colour dodge", "Colour burn", "Hard light", "Soft light", "Difference", "Exclusion"].map((label, index) => ({
  value: label.toLowerCase().replace(" ", "-"),
  label,
  group: index === 0 ? "Basic" : index < 8 ? "Tone" : "Contrast",
}));
const FONTS = ["Inter", "Helvetica Neue", "Georgia", "Menlo", "Avenir Next"].map((name) => ({ value: name, label: name, labelStyle: { fontFamily: name } }));
const SWATCHES = ["#ffffff", "#0f172a", "#3b82f6", "#ff5f6d", "#ffc371", "#34d39980"];

const TEXT_KEYS = [["all", "mod+a"], ["cut", "mod+x"], ["copy", "mod+c"], ["paste", "mod+v"], ["other", "mod+b"]].map(([id, shortcut]): StudioCommand => ({ id, title: id, shortcut, run: () => {} }));

function menuRoles(): string {
  const [edit] = applicationMenu(TEXT_KEYS, [{ title: "Edit", items: TEXT_KEYS.map(({ id }) => id) }]);
  return ("submenu" in edit ? (edit.submenu ?? []) : []).map((item) => (item && "label" in item ? (item.role ?? item.shortcut ?? "") : "")).join(" ");
}

const commands: readonly StudioCommand[] = [
  { id: "save", title: "Save", icon: "save", shortcut: "mod+s", section: "File", run: () => note("save") },
  { id: "export", title: "Export video", icon: "export", shortcut: "mod+e", section: "File", keywords: ["render", "mp4"], run: () => note("export") },
  { id: "import", title: "Import media", icon: "import", shortcut: "mod+i", section: "File", run: () => note("import") },
  { id: "undo", title: "Undo", icon: "undo", shortcut: "mod+z", section: "Edit", enabled: () => !locked(), run: () => note("undo") },
  { id: "split", title: "Split at the playhead", icon: "split", shortcut: "mod+b", section: "Edit", run: () => note("split") },
  { id: "snap", title: "Snap to edges", icon: "snap", shortcut: "n", section: "View", checked: snapping, run: () => snapping.set(!snapping()) },
  { id: "palette", title: "Search commands", icon: "command", shortcut: "mod+k", section: "View", run: () => palette.set(true) },
  { id: "theme", title: () => (studioTheme() === "dark" ? "Use the light theme" : "Use the dark theme"), icon: "theme", section: "View", run: () => studioTheme.set(studioTheme() === "dark" ? "light" : "dark") },
  { id: "delete", title: "Delete", icon: "trash", shortcut: "backspace", section: "Edit", danger: true, run: () => note("delete") },
];
const ALIGN: readonly MenuEntry[] = ["snap", "theme"];
const CLIP_MENU: readonly MenuEntry[] = ["split", "undo", "-", { title: "View", icon: "eye", items: ALIGN }, "-", "delete"];

function Group(props: { title: string; children?: JSX.Element }) {
  return (
    <View style={{ gap: SPACE.md }}>
      <Text style={{ ...TYPE.strong, color: UI.text }}>{props.title}</Text>
      {props.children}
    </View>
  );
}

function Line(props: { children?: JSX.Element }) {
  return <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: SPACE.md }}>{props.children}</View>;
}

function Specimens() {
  return (
    <ScrollArea testID="specimens" contentStyle={{ padding: SPACE.xl, gap: SPACE.xxl }}>
      <Group title="Buttons">
        <Line>
          <Button label="Export" tone="primary" disabled={locked} icon="export" onPress={() => note("primary")} testID="primary" />
          <Button label="Duplicate" icon="duplicate" onPress={() => note("neutral")} />
          <Button label="Cancel" tone="ghost" onPress={() => note("ghost")} />
          <Button label="Delete" tone="danger" onPress={() => note("danger")} />
          <Button label="Selected" selected onPress={() => {}} />
          <Button label="Disabled" disabled={() => true} onPress={() => note("disabled")} testID="disabled-button" />
        </Line>
        <Line>
          <Button label="Small" size="sm" onPress={() => {}} />
          <Button label="Medium" onPress={() => {}} />
          <Button label="Large" size="lg" onPress={() => {}} />
          <IconButton icon="undo" label="Undo" shortcut="mod+z" onPress={() => note("icon-undo")} testID="icon-undo" />
          <IconButton icon="redo" label="Redo" disabled={() => true} onPress={() => {}} />
          <IconButton icon="snap" label="Snap" disabled={locked} selected={snapping} onPress={() => snapping.set(!snapping())} testID="icon-snap" />
          <IconButton icon={() => (visible() ? "eye" : "eyeOff")} label={() => (visible() ? "Hide" : "Show")} onPress={() => visible.set(!visible())} testID="icon-eye" />
          <IconButton icon="trash" label="Delete" tone="danger" onPress={() => {}} />
        </Line>
        <Line>
          <Segmented testID="align" label="Align" disabled={locked} options={[{ value: "left", label: "Left", icon: "textLeft" }, { value: "center", label: "Centre", icon: "textCenter" }, { value: "right", label: "Right", icon: "textRight" }]} value={align} onChange={(next) => { note(`align:${next}`); align.set(next); }} />
          <Segmented label="Speed" size="sm" options={[{ value: "0.5", label: "0.5×" }, { value: "1", label: "1×" }, { value: "2", label: "2×" }]} value={() => "1"} onChange={() => {}} />
          <Switch testID="switch" label="Visible" disabled={locked} value={visible} onChange={(on) => visible.set(on)} />
          <Switch label="Off" value={false} onChange={() => {}} />
          <Switch label="Disabled" value={true} disabled={true} onChange={() => {}} />
          <KeyframeToggle testID="keyframe" label="Opacity" disabled={locked} state={keyframe} onToggle={() => keyframe.set(keyframe() === "key" ? "none" : "key")} onPrevious={() => note("previous-key")} onNext={() => note("next-key")} />
        </Line>
      </Group>
      <Group title="Fields">
        <Line>
          <NumberField testID="mixed" label="Mixed" value={mixed} onChange={(value) => mixed.set(value)} unit="px" />
          <NumberField testID="locked-number" label="Locked" value={12} disabled={() => true} onChange={() => note("locked-number")} />
          <AngleField testID="angle" label="Angle" disabled={locked} value={rotation} {...gesture("angle")} onChange={(value) => rotation.set(value)} />
          <ColorField compact label="Compact" value={color} onChange={(value) => color.set(value)} />
        </Line>
        <View style={{ flexDirection: "row", gap: SPACE.md }}>
          <SearchField testID="search" label="media" placeholder="Search media" value={query} onChange={(value) => query.set(value)} />
          <TextField testID="title" label="Title" disabled={locked} value={title} {...gesture("title")} onChange={(value) => title.set(value)} />
        </View>
      </Group>
      <Group title="Icons">
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 2 }}>
          {ICON_NAMES.map((name) => (
            <View accessibilityLabel={`icon ${name}`} style={{ width: 28, height: 28, alignItems: "center", justifyContent: "center", borderRadius: RADIUS.control }} hoverStyle={{ backgroundColor: UI.hover }}>
              <Icon name={name} color={() => UI.text} />
            </View>
          ))}
        </View>
      </Group>
      <Group title="Tracks">
        <CommandContextMenu
          testID="tracks"
          commands={commands}
          items={CLIP_MENU}
          trigger={
            <View testID="clips" style={{ gap: SPACE.xs, padding: SPACE.sm, borderRadius: RADIUS.control, backgroundColor: UI.sunken }}>
              {TRACK_TONES.map((tone) => (
                <View style={{ height: 24, borderRadius: RADIUS.sm, overflow: "hidden", backgroundColor: TRACKS[tone].fill, flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
                  <View style={{ width: 3, height: 24, backgroundColor: TRACKS[tone].line }} />
                  <Text style={{ ...TYPE.small, color: TRACKS[tone].text }}>{tone}</Text>
                </View>
              ))}
            </View>
          }
        />
      </Group>
      <Group title="Feedback">
        <Progress testID="progress" label="Export" value={progress} />
        <Progress label="Preparing" value={null} />
        <Line>
          <Button size="sm" label="Info toast" onPress={() => toast({ title: "Marker added", message: "Frame 48" })} />
          <Button size="sm" label="Success toast" onPress={() => toast({ title: "Exported", tone: "success", message: "out/reel.mp4", action: { label: "Show", run: () => note("show") } })} />
          <Button size="sm" label="Error toast" onPress={() => toast({ title: "The export failed", tone: "danger", message: "ffmpeg is not installed. Install it and export again." })} />
          <Button size="sm" label="Open modal" onPress={() => modal.set(true)} />
        </Line>
        <View style={{ height: 160, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line }}>
          <EmptyState icon="image" title="No media yet" message="Drop files here, or import them from a folder." action={<Button size="sm" icon="import" label="Import media" onPress={() => note("empty-import")} />} />
        </View>
      </Group>
    </ScrollArea>
  );
}

function Inspector() {
  return (
    <Panel testID="inspector" label="Inspector" style={{ flex: 1 }}>
      <PanelHeader actions={<IconButton size="sm" icon="more" label="More" onPress={() => {}} />}>
        <TabBar label="Inspector" tabs={[{ value: "style", label: "Style" }, { value: "motion", label: "Motion" }, { value: "audio", label: "Audio" }]} value={tab} onChange={(next) => tab.set(next)} />
      </PanelHeader>
      <ScrollArea testID="inspector-scroll">
        <Section id="transform" title="Transform" actions={<IconButton size="sm" icon="reset" label="Reset the transform" onPress={() => note("reset-transform")} />}>
          <PropertyGrid keyframes>
            <NumberRow testID="x" label="X" disabled={locked} value={counted("x", x)} unit="px" defaultValue={0} {...gesture("x")} onChange={(value) => { note(`x=${value}`); x.set(value); }} keyframe={{ state: keyframe, onToggle: () => {}, onPrevious: () => {}, onNext: () => {} }} />
            <NumberRow testID="y" label="Y" value={y} unit="px" min={0} max={100} defaultValue={64} onChange={(value) => y.set(value)} keyframe={{ state: "none", onToggle: () => {} }} />
            <PropertyRow label="Size">
              <NumberField testID="width" label="Width" prefix="W" value={640} grow onChange={() => {}} />
              <NumberField testID="height" label="Height" prefix="H" value={360} grow onChange={() => {}} />
            </PropertyRow>
            <SliderRow testID="opacity" label="Opacity" disabled={locked} value={opacity} min={0} max={1} step={0.01} factor={100} unit="%" defaultValue={1} {...gesture("opacity")} onChange={(value) => opacity.set(value)} keyframe={{ state: "key", onToggle: () => {} }} />
            <SliderRow testID="exposure" label="Exposure" value={exposure} min={-100} max={100} origin={0} defaultValue={0} onChange={(value) => exposure.set(value)} />
            <PropertyRow label="Blend">
              <Select testID="blend" label="Blend" disabled={locked} options={BLENDS} value={blend} onChange={(value) => { note(`blend=${value}`); blend.set(value); }} />
            </PropertyRow>
            <PropertyRow label="Font">
              <Select testID="font" label="Font" options={FONTS} value={font} onChange={(value) => font.set(value)} />
            </PropertyRow>
            <PropertyRow label="Fill">
              <ColorField testID="fill" label="Fill" disabled={locked} value={color} swatches={SWATCHES} {...gesture("fill")} onChange={(value) => color.set(value)} />
            </PropertyRow>
          </PropertyGrid>
        </Section>
        <Section id="gradient" title="Gradient">
          <GradientEditor testID="gradient" label="Gradient" disabled={locked} value={gradient} swatches={SWATCHES} {...gesture("gradient")} onChange={(value) => gradient.set(value)} />
        </Section>
        <Section id="easing" title="Easing">
          <CurveEditor testID="curve" label="Easing" disabled={locked} value={curve} {...gesture("curve")} onChange={(value) => curve.set(value)} />
        </Section>
        <Section id="advanced" title="Advanced" defaultOpen={false}>
          <Text testID="advanced-body" style={{ ...TYPE.small, color: UI.textSecondary }}>Nothing to set for this layer.</Text>
        </Section>
      </ScrollArea>
    </Panel>
  );
}

function Gallery() {
  bindCommands(commands);
  return (
    <View testID="gallery" style={{ flex: 1, backgroundColor: UI.base }}>
      <Panel style={{ flexDirection: "row", alignItems: "center", height: 40, gap: SPACE.sm, paddingHorizontal: SPACE.lg, borderBottomWidth: 1, borderBottomColor: UI.line }}>
        <CommandMenuBar commands={commands} menus={[{ title: "File", items: ["save", "export", "import"] }, { title: "Edit", items: ["undo", "split", "-", "delete"] }, { title: "View", items: ["snap", "palette", "theme"] }]} />
        <CommandMenu testID="file-menu" commands={commands} items={["save", "export", "import", "-", { title: "View", icon: "eye", items: ALIGN }]} trigger={<Button label="File" tone="ghost" onPress={() => {}} />} />
        <IconButton icon="command" label="Search commands" shortcut="mod+k" onPress={() => palette.set(true)} />
        <IconButton icon="theme" label="Theme" testID="theme" onPress={() => studioTheme.set(studioTheme() === "dark" ? "light" : "dark")} />
        <Switch testID="lock" label="Lock the controls" value={locked} onChange={(on) => locked.set(on)} />
        <Button testID="unrelated" size="sm" tone="ghost" label={() => `Tick ${unrelated()}`} onPress={() => unrelated.set(unrelated() + 1)} />
        <Button testID="count-reads" size="sm" tone="ghost" label="Count reads" onPress={() => readings.set(JSON.stringify(reads))} />
        <Text testID="menu-roles" style={{ ...TYPE.micro, color: UI.textTertiary, width: 60, numberOfLines: 1 }}>{menuRoles()}</Text>
        <Text testID="reads" style={{ ...TYPE.micro, color: UI.textTertiary, width: 60, numberOfLines: 1 }}>{readings()}</Text>
        <Text testID="log" style={{ ...TYPE.micro, color: UI.textTertiary, flexGrow: 1, flexShrink: 1, flexBasis: 0, numberOfLines: 1 }}>{events().join(" ")}</Text>
      </Panel>
      <View style={{ flex: 1, minHeight: 0 }}>
        <SplitPane label="Resize the inspector">
          <Pane minSize={300}>
            <Specimens />
          </Pane>
          <Pane size={320} minSize={260} maxSize={420} fixed>
            <Inspector />
          </Pane>
        </SplitPane>
      </View>
      <ToastHost />
      <CommandPalette commands={commands} open={palette} onClose={() => palette.set(false)} />
      <Modal testID="modal" open={modal} title="Delete the project?" size="sm" onClose={() => modal.set(false)} footer={<><Button label="Cancel" tone="ghost" onPress={() => modal.set(false)} /><Button label="Delete project" tone="danger" onPress={() => { note("deleted"); modal.set(false); }} /></>}>
        <Text style={{ ...TYPE.body, color: UI.textSecondary }}>The sidecar and its history are removed. The media files stay where they are.</Text>
      </Modal>
    </View>
  );
}

mount(() => <Gallery />);
