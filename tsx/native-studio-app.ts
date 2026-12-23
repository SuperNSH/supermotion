import { Notifications, computed, effect, openUrl, signal, untracked, type Signal } from "nsh";
import { openPath, revealPath, type WindowRef } from "nsh/desktop";

import { directoryOf, diskFiles, fileName, wallClock, type StudioFiles } from "./native-studio-files";
import { isStaleHostAnswer, type HostFinding, type StudioHost } from "./native-studio-host";
import { MediaLibrary, messageOf, type MissingMedia } from "./native-studio-media";
import { EMPTY_DOCUMENT } from "./native-studio-model";
import { toast } from "./native-studio-panels";
import { studioPrefs } from "./native-studio-prefs";
import { DEFAULT_EXPORT, ExportQueue, exportCommand, numbered, suggestedOutput, type ExportJob, type ExportRunner, type ExportScene, type ExportSettings } from "./native-studio-render-queue";
import { StudioSafety, type SafetyOptions } from "./native-studio-safety";
import { serializeDocument } from "./native-studio-sidecar";
import { documentsText, studioHost, type StudioStore } from "./native-studio-store";

export type StudioDialog = "export" | "preferences" | "help" | "versions" | "compare" | "close" | "copyOverlay" | "system" | "revert" | "shortcuts" | "palette";
export type Problems = { state: "idle" | "checking" | "ready" | "failed"; findings: readonly HostFinding[]; error: string | null };
export type SystemCheck = { name: string; status: string; detail: string };

export type StudioApp = {
  store: StudioStore;
  host: StudioHost | null;
  media: MediaLibrary;
  exports: ExportQueue;
  safety: StudioSafety;
  dialog: Signal<StudioDialog | null>;
  exportSettings: Signal<ExportSettings>;
  relinking: Signal<MissingMedia | null>;
  problems: Signal<Problems>;
  system: Signal<readonly SystemCheck[] | null>;
  queueShown: Signal<boolean>;
  window: WindowRef | null;
  scene: () => Omit<ExportScene, "frame"> | null;
  files: StudioFiles;
  start: () => () => void;
};

export type StudioAppOptions = { files?: StudioFiles; safety?: SafetyOptions; runner?: ExportRunner };

const apps = new WeakMap<StudioStore, StudioApp>();
let frozenSerial = 0;

export function appOf(store: StudioStore, options: StudioAppOptions = {}): StudioApp {
  const known = apps.get(store);
  if (known !== undefined) return known;
  const host = studioHost(store);
  const app: StudioApp = {
    store,
    host,
    files: options.files ?? diskFiles,
    media: new MediaLibrary(store, host),
    exports: new ExportQueue(options.runner, (job) => announce(app, job)),
    safety: new StudioSafety(store, { files: options.files, ...options.safety }),
    dialog: signal<StudioDialog | null>(null),
    exportSettings: signal<ExportSettings>(DEFAULT_EXPORT),
    relinking: signal<MissingMedia | null>(null),
    problems: signal<Problems>({ state: "idle", findings: [], error: null }),
    system: signal<readonly SystemCheck[] | null>(null),
    queueShown: signal(false),
    window: null,
    scene: computed(() => sceneOf(store)),
    start: () => {
      app.media.start();
      return app.safety.start();
    },
  };
  apps.set(store, app);
  return app;
}

function sceneOf(store: StudioStore): Omit<ExportScene, "frame"> | null {
  const comp = store.comp();
  return comp === null ? null : { comp, marks: { in: store.ui().inFrame, out: store.ui().outFrame } };
}

function announce(app: StudioApp, job: ExportJob): void {
  if (job.state === "cancelled") return;
  const done = job.state === "done";
  const title = done ? `${fileName(job.output)} is ready` : `${job.title} was not exported`;
  toast({ title, message: done ? undefined : (job.message ?? undefined), tone: done ? "success" : "danger", action: done ? { label: "Show", run: () => void reveal(job.output) } : { label: "Details", run: () => app.queueShown.set(true) }, timeout: done ? 10_000 : null });
  if (untracked(studioPrefs).notifyExports) void notify(`export-${job.id}`, title, done ? undefined : (job.message ?? undefined));
}

async function notify(id: string, title: string, body?: string): Promise<void> {
  try {
    const now = await Notifications.permission();
    const allowed = now === "default" ? await Notifications.requestPermission() : now;
    if (allowed === "granted") await Notifications.show({ id, title, body });
  } catch {
    return;
  }
}

export async function reveal(path: string): Promise<void> {
  await revealPath(path).catch((error: unknown) => toast({ title: `${fileName(path)} could not be shown`, message: messageOf(error), tone: "danger" }));
}

export async function openFile(path: string): Promise<void> {
  await openPath(path).catch((error: unknown) => toast({ title: `${fileName(path)} could not be opened`, message: messageOf(error), tone: "danger" }));
}

export function projectRoot(app: StudioApp): string {
  return app.host?.projectRoot ?? directoryOf(app.store.entryPath() ?? "");
}

const EDITOR_URL = { vscode: "vscode://file", cursor: "cursor://file", zed: "zed://file" } as const;

export async function openSource(app: StudioApp, place: { file: string | null; line: number | null; column: number | null }): Promise<void> {
  const file = place.file ?? app.store.entryPath();
  if (file === null) return;
  const path = file.startsWith("/") || /^[a-z]:/i.test(file) ? file : `${projectRoot(app)}/${file}`;
  const { sourceEditor } = untracked(studioPrefs);
  if (sourceEditor !== "default") {
    const opened = await openUrl(`${EDITOR_URL[sourceEditor]}${encodeURI(path)}:${place.line ?? 1}:${place.column ?? 1}`).catch(() => null);
    if (opened?.opened === true) return;
  }
  await openFile(path);
}

export function canExport(store: StudioStore): boolean {
  const load = store.loadStatus();
  return store.comp() !== null && (load === "loaded" || load === "missing");
}

const settingsBefore = new WeakMap<StudioApp, ExportSettings>();

export function openExport(app: StudioApp, changes: Partial<ExportSettings> = {}): void {
  const scene = untracked(app.scene);
  if (scene === null) return;
  const kept = settingsBefore.get(app) ?? untracked(app.exportSettings);
  if (Object.keys(changes).length === 0) settingsBefore.delete(app);
  else settingsBefore.set(app, kept);
  const marked = scene.marks.in !== null || scene.marks.out !== null;
  const range = kept.format === "still" ? "frame" : marked ? "marks" : "all";
  const settings: ExportSettings = { ...kept, range, ...changes };
  const output = numbered(suggestedOutput(settings, scene.comp.id, `${projectRoot(app)}/out`), (path) => untracked(() => app.exports.writes(path)));
  app.exportSettings.set({ ...settings, output });
  app.dialog.set("export");
}

export async function startExport(app: StudioApp, settings: ExportSettings): Promise<void> {
  const { files } = app;
  const scene = untracked(app.scene);
  const entry = app.store.entryPath();
  if (scene === null || entry === null) {
    toast({ title: "Nothing to export", message: "This window was opened without a composition file.", tone: "danger" });
    return;
  }
  const at = { ...scene, frame: untracked(app.store.frame) };
  const sidecar = app.store.sidecarPath();
  const frozen = sidecar === null ? null : `${directoryOf(entry)}/.supermotion/exports/${wallClock()}-${++frozenSerial}.studio.json`;
  try {
    if (frozen !== null) await files.write(frozen, documentsText(app.store, untracked(app.store.ui).documents));
  } catch (error) {
    toast({ title: "The export could not start", message: messageOf(error), tone: "danger" });
    return;
  }
  app.exports.add(`${scene.comp.id} · ${fileName(settings.output)}`, {
    command: exportCommand(settings, at, entry, frozen),
    cwd: directoryOf(entry),
    clean: async () => {
      if (frozen !== null) await files.remove(frozen);
    },
  });
}

export async function checkProblems(app: StudioApp): Promise<void> {
  const { store, host, problems } = app;
  const comp = untracked(store.comp);
  if (host === null || comp === null) return;
  const now = untracked(problems);
  problems.set({ ...now, state: "checking" });
  try {
    const document = serializeDocument(untracked(store.ui).documents[comp.id] ?? EMPTY_DOCUMENT);
    const findings = await host.check({ composition: comp.id, document, props: null });
    if (untracked(store.comp)?.id === comp.id) problems.set({ state: "ready", findings, error: null });
  } catch (error) {
    if (!isStaleHostAnswer(error)) problems.set({ state: "failed", findings: [], error: messageOf(error) });
  }
}

const CHECK_AFTER_MS = 800;

export function watchProblems(app: StudioApp): void {
  effect(() => {
    app.store.ui().documents;
    app.store.comp();
    app.host?.sourcesVersion();
    if (app.host === null || app.store.gesture()) return undefined;
    const timer = setTimeout(() => void checkProblems(app), CHECK_AFTER_MS);
    return () => clearTimeout(timer);
  });
}

export async function checkSystem(app: StudioApp): Promise<void> {
  app.system.set(null);
  try {
    const process = await import("process");
    const child = process.spawn("supermotion", ["doctor", "--json"], { lines: true });
    const found: SystemCheck[] = [];
    child.on("stdout", (line) => {
      try {
        const entry = JSON.parse(line) as { type?: string; name?: unknown; status?: unknown; detail?: unknown };
        if (entry.type === "check") found.push({ name: String(entry.name), status: String(entry.status), detail: String(entry.detail ?? "") });
      } catch {
        return;
      }
    });
    await new Promise<void>((resolve) => void child.on("exit", () => resolve()));
    app.system.set(found);
  } catch (error) {
    app.system.set([{ name: "supermotion", status: "error", detail: messageOf(error) }]);
  }
}
