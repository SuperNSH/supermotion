import { Text, View, computed, effect, keymap, platform, signal, untracked, type JSX } from "nsh";
import { FileDialog } from "nsh/desktop";

import { openFile, projectRoot, reveal, startExport, type StudioApp } from "./native-studio-app";
import { extensionOf, fileName, wallTime } from "./native-studio-files";
import { Button, FIGURES, IconButton, Modal, PropertyGrid, PropertyRow, Progress, SPACE, ScrollArea, Segmented, Select, Switch, TYPE, TextField, UI, popupSurface, toast, type SelectOption } from "./native-studio-kit";
import { bytesText, messageOf, secondsText } from "./native-studio-media";
import {
  FORMATS,
  estimatedBytes,
  exportProblem,
  frameRange,
  outputSize,
  progressText,
  type ExportEncoder,
  type ExportFormat,
  type ExportJob,
  type ExportQuality,
  type ExportRange,
  type ExportScene,
  type ExportSettings,
  type ExportSize,
} from "./native-studio-render-queue";

const FORMAT_OPTIONS = (Object.keys(FORMATS) as ExportFormat[]).map((value) => ({ value, label: FORMATS[value].title }));
const FPS = ["source", "24", "25", "30", "50", "60"] as const;
const QUALITIES: readonly { value: ExportQuality; label: string }[] = [{ value: "low", label: "Low" }, { value: "medium", label: "Medium" }, { value: "high", label: "High" }, { value: "best", label: "Best" }];
const ENCODERS: readonly SelectOption<ExportEncoder>[] = [
  { value: "auto", label: "Automatic" },
  ...(platform.os === "macos" ? [{ value: "hardware" as const, label: "Hardware (VideoToolbox)" }] : []),
  { value: "software", label: "Software (slower, smaller file)" },
  { value: "native", label: "System encoder (no ffmpeg)" },
];
const BITRATES = (["128k", "192k", "256k", "320k"] as const).map((value) => ({ value, label: `${value.slice(0, -1)} kbit/s` }));

function sizeOptions(scene: Omit<ExportScene, "frame">): SelectOption<ExportSize>[] {
  const names: Record<ExportSize, string> = { source: "Same as the composition", half: "Half", "720": "720p", "1080": "1080p", "1440": "1440p", "2160": "4K" };
  return (Object.keys(names) as ExportSize[]).sort((a, b) => Object.keys(names).indexOf(a) - Object.keys(names).indexOf(b)).map((value) => {
    const { width, height } = outputSize(value, scene.comp);
    return { value, label: `${names[value]} · ${width} × ${height}` };
  });
}

export function withFormat(settings: ExportSettings, format: ExportFormat): ExportSettings {
  const { extension } = FORMATS[format];
  const stem = settings.output.replace(/-frames$/, "").replace(/\.[a-z0-9]{2,4}$/i, "");
  return { ...settings, format, range: format === "still" ? "frame" : settings.format === "still" ? "all" : settings.range, output: extension === "" ? `${stem}-frames` : `${stem}.${extension}` };
}

export function ExportDialog(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const settings = app.exportSettings;
  const set = (changes: Partial<ExportSettings>): void => settings.set({ ...untracked(settings), ...changes });
  const scene = computed(() => {
    const now = app.scene();
    return now === null ? null : { ...now, frame: 0 };
  });
  const ffmpeg = () => app.host?.status().ffmpeg ?? null;
  const problem = () => {
    const now = scene();
    if (now === null) return "There is no composition to export";
    return exportProblem(settings(), now, ffmpeg()) ?? (app.exports.writes(settings().output) ? "An export in the queue writes this file already" : null);
  };
  const replaced = signal<string | null>(null);
  effect(() => {
    const { output } = settings();
    if (app.dialog() !== "export") return;
    void app.files.modified(output).then(
      (at) => {
        if (untracked(settings).output === output) replaced.set(at === null ? null : `Replaces the file of ${wallTime(at)}`);
      },
      () => replaced.set(null),
    );
  });
  const format = () => settings().format;
  const info = () => FORMATS[format()];
  const native = () => format() === "h264" || format() === "hevc";
  const length = () => {
    const now = scene();
    if (now === null) return "";
    const { from, to } = frameRange(settings(), now);
    const frames = to - from + 1;
    const bytes = estimatedBytes(settings(), now);
    const { width, height } = outputSize(settings().size, now.comp);
    const parts = [format() === "still" ? "1 frame" : `${frames} frames, ${secondsText(frames / (settings().fps ?? now.comp.fps))}`, format() === "audio" ? null : `${width} × ${height}`, bytes === null ? null : `about ${bytesText(bytes)}`];
    return parts.filter((part) => part !== null).join(" · ");
  };
  const close = (): void => app.dialog.set(null);
  const pick = async (): Promise<void> => {
    const { output } = untracked(settings);
    const extension = extensionOf(output);
    const chosen = await FileDialog.saveFile({ title: "Export to", buttonLabel: "Choose", fileName: fileName(output), directory: projectRoot(app), filters: extension === "" ? undefined : [{ name: extension.toUpperCase(), extensions: [extension] }] }).catch((error: unknown) => {
      toast({ title: "The save dialog could not open", message: `${messageOf(error)} Type the path instead.`, tone: "danger" });
      return null;
    });
    if (chosen !== null) set({ output: chosen });
  };
  const go = (): void => {
    if (untracked(problem) !== null) return;
    close();
    void startExport(app, untracked(settings));
  };
  return (
    <Modal
      testID="export-dialog"
      open={() => app.dialog() === "export"}
      title="Export"
      onClose={close}
      footer={
        <View style={{ flexGrow: 1, flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
          <Text testID="export-summary" style={{ ...TYPE.small, ...FIGURES, color: problem() === null ? UI.textSecondary : UI.warning, flexGrow: 1, flexShrink: 1, flexBasis: 0 }}>{problem() ?? length()}</Text>
          <Button label="Cancel" onPress={close} />
          <Button testID="export-start" label="Export" tone="primary" icon="export" disabled={() => problem() !== null} onPress={go} />
        </View>
      }
    >
      <PropertyGrid labelWidth={104}>
        <PropertyRow label="Format">
          <Select testID="export-format" label="Format" options={FORMAT_OPTIONS} value={format} onChange={(value) => settings.set(withFormat(untracked(settings), value))} />
        </PropertyRow>
        <Text style={{ ...TYPE.small, color: UI.textTertiary, paddingLeft: 104, paddingBottom: SPACE.xs }}>{info().hint}</Text>
        {() => (format() === "audio" || scene() === null ? null : <PropertyRow label="Size"><Select testID="export-size" label="Size" options={() => sizeOptions(scene() ?? { comp: { id: "", width: 2, height: 2, fps: 1, duration: 1 }, marks: { in: null, out: null } })} value={() => settings().size} onChange={(size) => set({ size })} /></PropertyRow>)}
        {() =>
          info().video ? (
            <PropertyRow label="Frame rate">
              <Select label="Frame rate" options={FPS.map((value) => ({ value, label: value === "source" ? `Same as the composition · ${scene()?.comp.fps ?? 30}` : value }))} value={() => (settings().fps === null ? "source" : (String(settings().fps) as (typeof FPS)[number]))} onChange={(value) => set({ fps: value === "source" ? null : Number(value) })} />
              {() => (settings().fps === null ? null : <Text style={{ ...TYPE.small, color: UI.textTertiary }}>The same frames play at this rate, so the length changes.</Text>)}
            </PropertyRow>
          ) : null
        }
        {() =>
          format() === "still" ? null : (
            <PropertyRow label="Range">
              <Segmented
                testID="export-range"
                label="Range"
                options={[{ value: "all", label: "All" }, { value: "marks", label: "In to out", disabled: () => scene()?.marks.in === null && scene()?.marks.out === null }, { value: "frame", label: "This frame" }] satisfies { value: ExportRange; label: string; disabled?: () => boolean }[]}
                value={() => settings().range}
                onChange={(range) => set({ range })}
              />
            </PropertyRow>
          )
        }
        {() => (native() || format() === "webm" ? <PropertyRow label="Quality"><Segmented label="Quality" options={QUALITIES} value={() => settings().quality} onChange={(quality) => set({ quality })} /></PropertyRow> : null)}
        {() => (native() || format() === "prores" ? <PropertyRow label="Encoder"><Select testID="export-encoder" label="Encoder" options={format() === "prores" ? ENCODERS.filter(({ value }) => value === "auto" || value === "native") : ENCODERS} value={() => settings().encoder} onChange={(encoder) => set({ encoder })} /></PropertyRow> : null)}
        {() => (info().sound && format() !== "audio" ? <PropertyRow label="Sound"><Switch label="Include the sound" value={() => settings().sound} onChange={(sound) => set({ sound })} /></PropertyRow> : null)}
        {() => (info().sound && settings().sound && format() !== "prores" && extensionOf(settings().output) !== "wav" ? <PropertyRow label="Sound quality"><Select label="Sound quality" options={BITRATES} value={() => settings().soundBitrate} onChange={(soundBitrate) => set({ soundBitrate })} /></PropertyRow> : null)}
        {() => (format() === "gif" ? <PropertyRow label="Loop"><Switch label="Loop the GIF" value={() => settings().loopGif} onChange={(loopGif) => set({ loopGif })} /></PropertyRow> : null)}
        <PropertyRow label={format() === "png" ? "Folder" : "File"}>
          <TextField testID="export-output" label="Output path" value={() => settings().output} onChange={(output) => set({ output })} onSubmit={go} />
          <IconButton icon="folder" label="Choose where to save" onPress={() => void pick()} />
        </PropertyRow>
      </PropertyGrid>
      <Text style={{ ...TYPE.small, color: UI.textTertiary, paddingTop: SPACE.lg }}>The export uses a copy of what you see now, unsaved edits included. You can keep editing while it runs.</Text>
      {() => (replaced() === null ? null : <Text testID="export-replaces" style={{ ...TYPE.small, color: UI.warning, paddingTop: SPACE.xs }}>{replaced()}</Text>)}
    </Modal>
  );
}

function JobRow(props: { app: StudioApp; job: () => ExportJob }): JSX.Element {
  const { app, job } = props;
  const logShown = signal(false);
  const running = () => job().state === "running" || job().state === "waiting";
  const share = () => (job().state === "waiting" || job().total === 0 || job().stage === "prepare" ? null : job().done / job().total);
  return (
    <View testID={`export-job-${job().id}`} style={{ padding: SPACE.lg, gap: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>
        <Text style={{ ...TYPE.strong, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{job().title}</Text>
        {() => (running() ? <IconButton size="sm" icon="stop" label={`Cancel ${job().title}`} onPress={() => app.exports.cancel(job().id)} /> : null)}
        {() => (job().state === "done" ? <IconButton size="sm" icon="play" label={`Open ${fileName(job().output)}`} onPress={() => void openFile(job().output)} /> : null)}
        {() => (job().state === "done" ? <IconButton size="sm" icon="folder" label={`Show ${fileName(job().output)} in the file manager`} onPress={() => void reveal(job().output)} /> : null)}
        {() => (job().state === "failed" ? <IconButton size="sm" icon="loop" label={`Try ${job().title} again`} onPress={() => app.exports.retry(job().id)} /> : null)}
        {() => (job().log !== "" ? <IconButton size="sm" icon="file" label={`Log of ${job().title}`} selected={logShown} onPress={() => logShown.set(!logShown())} /> : null)}
        {() => (running() ? null : <IconButton size="sm" icon="close" label={`Remove ${job().title}`} onPress={() => app.exports.remove(job().id)} />)}
      </View>
      {() => (job().state === "running" ? <Progress label={`Progress of ${job().title}`} value={share} /> : null)}
      <Text style={{ ...TYPE.small, ...FIGURES, color: job().state === "failed" ? UI.danger : UI.textSecondary }}>{progressText(job())}</Text>
      {() => (logShown() ? <ScrollArea style={{ height: 120, backgroundColor: UI.sunken }} contentStyle={{ padding: SPACE.md }}><View selectable><Text style={{ ...TYPE.micro, color: UI.textSecondary, fontFamily: "monospace" }}>{job().log}</Text></View></ScrollArea> : null)}
    </View>
  );
}

export function ExportQueuePanel(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const empty = computed(() => app.exports.jobs().length === 0);
  return () =>
    app.queueShown() ? (
      <View testID="export-queue" role="region" accessibilityLabel="Export queue" style={{ ...popupSurface(), position: "absolute", right: SPACE.lg, top: 52, width: 340, maxHeight: 420, zIndex: 50, overflow: "hidden" }}>
        <View style={{ height: 34, flexDirection: "row", alignItems: "center", paddingLeft: SPACE.lg, paddingRight: SPACE.xs, borderBottomWidth: 1, borderBottomColor: UI.line }}>
          <Text role="header" style={{ ...TYPE.strong, color: UI.text, flexGrow: 1 }}>Exports</Text>
          <IconButton size="sm" icon="close" label="Hide the export queue" onPress={() => app.queueShown.set(false)} />
        </View>
        {() =>
          empty() ? (
            <Text style={{ ...TYPE.small, color: UI.textTertiary, padding: SPACE.lg }}>{`Nothing exported in this session. ${keymap.label("mod+e")} starts an export.`}</Text>
          ) : (
            <ScrollArea>
              <Each of={app.exports.jobs()} key={(job) => job.id}>
                {(job) => <JobRow app={app} job={job} />}
              </Each>
            </ScrollArea>
          )
        }
      </View>
    ) : null;
}

export function ExportBadge(props: { app: StudioApp; short: () => boolean }): JSX.Element {
  const { app } = props;
  const now = () => app.exports.running();
  const idle = computed(() => now() === null);
  return () => {
    if (idle()) return null;
    const percent = () => {
      const job = now();
      return job === null || job.total === 0 ? "" : ` ${Math.floor((job.done / job.total) * 100)}%`;
    };
    return <Button testID="export-badge" size="md" tone="ghost" icon={() => "export"} label={() => (props.short() ? percent().trim() || "…" : `Exporting${percent()}`)} accessibilityLabel={`Exporting${percent()}`} onPress={() => app.queueShown.set(!untracked(app.queueShown))} />;
  };
}
