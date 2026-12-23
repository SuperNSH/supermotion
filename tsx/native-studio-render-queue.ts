import { signal, untracked, type Signal } from "nsh";

import { directoryOf, extensionOf, fileName } from "./native-studio-files";

export type ExportFormat = "h264" | "hevc" | "prores" | "webm" | "gif" | "png" | "still" | "audio";
export type ExportQuality = "low" | "medium" | "high" | "best";
export type ExportEncoder = "auto" | "software" | "hardware" | "native";
export type ExportRange = "all" | "marks" | "frame";
export type ExportSize = "source" | "half" | "720" | "1080" | "1440" | "2160";
export type ExportSettings = {
  format: ExportFormat;
  size: ExportSize;
  fps: number | null;
  range: ExportRange;
  quality: ExportQuality;
  encoder: ExportEncoder;
  sound: boolean;
  soundBitrate: "128k" | "192k" | "256k" | "320k";
  loopGif: boolean;
  output: string;
};
export type ExportScene = {
  comp: { id: string; width: number; height: number; fps: number; duration: number };
  frame: number;
  marks: { in: number | null; out: number | null };
};
export type ExportCommand = { args: string[]; frames: number; output: string };

export const DEFAULT_EXPORT: ExportSettings = {
  format: "h264",
  size: "source",
  fps: null,
  range: "all",
  quality: "high",
  encoder: "auto",
  sound: true,
  soundBitrate: "192k",
  loopGif: true,
  output: "",
};

type FormatInfo = { title: string; hint: string; extension: string; codec?: string; video: boolean; sound: boolean };

export const FORMATS: Record<ExportFormat, FormatInfo> = {
  h264: { title: "H.264 (MP4)", hint: "Plays everywhere", extension: "mp4", codec: "h264", video: true, sound: true },
  hevc: { title: "HEVC (MP4)", hint: "Smaller than H.264, for recent devices", extension: "mp4", codec: "hevc", video: true, sound: true },
  prores: { title: "ProRes 422 HQ (MOV)", hint: "For further editing; large files", extension: "mov", codec: "prores", video: true, sound: true },
  webm: { title: "VP9 (WebM)", hint: "For web pages", extension: "webm", codec: "vp9", video: true, sound: true },
  gif: { title: "GIF", hint: "Short loops without sound", extension: "gif", video: true, sound: false },
  png: { title: "PNG sequence", hint: "One lossless picture per frame, with alpha", extension: "", video: false, sound: false },
  still: { title: "Still picture (PNG)", hint: "The frame at the playhead", extension: "png", video: false, sound: false },
  audio: { title: "Sound only (WAV)", hint: "The mix without a picture; .mp3 and .m4a work too", extension: "wav", video: false, sound: true },
};

const CRF: Partial<Record<ExportFormat, Record<ExportQuality, number>>> = {
  h264: { low: 28, medium: 23, high: 18, best: 14 },
  hevc: { low: 31, medium: 26, high: 21, best: 17 },
  webm: { low: 40, medium: 33, high: 27, best: 20 },
};
const BITS_PER_PIXEL: Record<ExportQuality, number> = { low: 0.05, medium: 0.1, high: 0.18, best: 0.3 };
const SHORT_SIDES: Partial<Record<ExportSize, number>> = { "720": 720, "1080": 1080, "1440": 1440, "2160": 2160 };

const EVEN_SEARCH = 64;

export function outputSize(size: ExportSize, comp: { width: number; height: number }): { width: number; height: number; scale: number } {
  if (size === "source") return { width: comp.width, height: comp.height, scale: 1 };
  const short = SHORT_SIDES[size];
  const wanted = Math.round((comp.width * (short === undefined ? 0.5 : short / Math.min(comp.width, comp.height))) / 2) * 2;
  const at = (width: number): { width: number; height: number; scale: number } => ({ width, height: Math.round((comp.height * width) / comp.width), scale: width / comp.width });
  // why: the video encoders take even sides only, and render scales both sides by one number.
  for (let step = 0; step <= EVEN_SEARCH; step += 2) for (const width of [wanted - step, wanted + step]) if (width >= 2 && at(width).height >= 2 && at(width).height % 2 === 0) return at(width);
  return at(Math.max(2, wanted));
}

export function frameRange(settings: ExportSettings, scene: ExportScene): { from: number; to: number } {
  const last = scene.comp.duration - 1;
  if (settings.format === "still" || settings.range === "frame") return { from: scene.frame, to: scene.frame };
  if (settings.range === "marks") return { from: scene.marks.in ?? 0, to: scene.marks.out ?? last };
  return { from: 0, to: last };
}

export function usesBitrate(settings: ExportSettings): boolean {
  return (settings.format === "h264" || settings.format === "hevc") && settings.encoder !== "software";
}

export function videoBitrate(settings: ExportSettings, scene: ExportScene): number {
  const { width, height } = outputSize(settings.size, scene.comp);
  const saving = settings.format === "hevc" ? 0.6 : 1;
  return Math.round((width * height * (settings.fps ?? scene.comp.fps) * BITS_PER_PIXEL[settings.quality] * saving) / 1000) * 1000;
}

export function estimatedBytes(settings: ExportSettings, scene: ExportScene): number | null {
  const { from, to } = frameRange(settings, scene);
  const seconds = (to - from + 1) / (settings.fps ?? scene.comp.fps);
  const sound = settings.sound ? Number(settings.soundBitrate.replace("k", "")) * 1000 : 0;
  if (usesBitrate(settings)) return ((videoBitrate(settings, scene) + sound) * seconds) / 8;
  if (settings.format === "audio" && extensionOf(settings.output) === "wav") return 48_000 * 4 * seconds;
  return settings.format === "audio" ? (sound * seconds) / 8 : null;
}

export function suggestedOutput(settings: Pick<ExportSettings, "format">, comp: string, directory: string): string {
  const { extension } = FORMATS[settings.format];
  const name = comp.replace(/[^\p{L}\p{N}_-]+/gu, "-");
  return extension === "" ? `${directory}/${name}-frames` : `${directory}/${name}.${extension}`;
}

const EXTENSIONS: Partial<Record<ExportFormat, readonly string[]>> = {
  h264: ["mp4", "mov", "mkv"],
  hevc: ["mp4", "mov", "mkv"],
  prores: ["mov"],
  webm: ["webm"],
  gif: ["gif"],
  still: ["png", "jpg", "jpeg", "webp"],
  audio: ["wav", "mp3", "m4a"],
};

export function numbered(path: string, taken: (path: string) => boolean): string {
  const dot = extensionOf(path) === "" ? path.length : path.lastIndexOf(".");
  let found = path;
  for (let index = 2; taken(found); index++) found = `${path.slice(0, dot)}-${index}${path.slice(dot)}`;
  return found;
}

export function exportProblem(settings: ExportSettings, scene: ExportScene, ffmpeg: boolean | null): string | null {
  const allowed = EXTENSIONS[settings.format];
  if (settings.output.trim() === "") return "Choose where to save the file";
  if (allowed !== undefined && !allowed.includes(extensionOf(settings.output))) return `${FORMATS[settings.format].title} is saved as .${allowed.join(", .")}`;
  if (settings.range === "marks" && scene.marks.in === null && scene.marks.out === null && settings.format !== "still") return "Set an in or out point first";
  const native = settings.format === "h264" || settings.format === "hevc" || settings.format === "prores";
  if (ffmpeg !== false || settings.format === "png" || settings.format === "still") return null;
  if (!native) return `${FORMATS[settings.format].title} needs ffmpeg, which was not found`;
  return settings.encoder === "software" || settings.encoder === "hardware" ? "This encoder needs ffmpeg, which was not found: choose the system encoder" : null;
}

export function exportCommand(settings: ExportSettings, scene: ExportScene, entry: string, sidecar: string | null): ExportCommand {
  const { comp } = scene;
  const { from, to } = frameRange(settings, scene);
  const info = FORMATS[settings.format];
  const shared = [entry, "--composition", comp.id, "--json", ...(sidecar === null ? [] : ["--studio", sidecar])];
  const size = settings.size === "source" || settings.format === "audio" ? [] : ["--scale", String(outputSize(settings.size, comp).scale)];
  const out = ["-o", settings.output];
  if (settings.format === "still") return { args: ["still", ...shared, "--frame", String(from), ...size, ...out], frames: 1, output: settings.output };
  const range = settings.range === "all" ? [] : ["--frames", `${from}-${to}`];
  if (settings.format === "png") return { args: ["frames", ...shared, ...range, ...size, ...out], frames: to - from + 1, output: settings.output };
  const args = ["render", ...shared, "--stop-with-stdin", ...range, ...size];
  if (settings.fps !== null && info.video) args.push("--fps", String(settings.fps));
  if (info.codec !== undefined) args.push("--codec", info.codec);
  const native = settings.format === "h264" || settings.format === "hevc" || settings.format === "prores";
  if (settings.encoder === "native" && native) args.push("--encoder", "native");
  if (native && settings.format !== "prores" && settings.encoder === "software") args.push("--hardware", "software");
  if (native && settings.format !== "prores" && settings.encoder === "hardware") args.push("--hardware", "videotoolbox");
  if (usesBitrate(settings)) args.push("--bitrate", String(videoBitrate(settings, scene)));
  else if (CRF[settings.format] !== undefined) args.push("--crf", String(CRF[settings.format]?.[settings.quality]));
  if (settings.format === "gif") args.push("--loop-count", settings.loopGif ? "0" : "1");
  if (info.sound && !settings.sound && settings.format !== "audio") args.push("--muted");
  if (info.sound && (settings.sound || settings.format === "audio") && settings.format !== "prores" && extensionOf(settings.output) !== "wav") args.push("--audio-bitrate", settings.soundBitrate);
  return { args: [...args, ...out], frames: to - from + 1, output: settings.output };
}

export type JobState = "waiting" | "running" | "done" | "failed" | "cancelled";
export type ExportJob = {
  id: number;
  title: string;
  output: string;
  state: JobState;
  stage: "prepare" | "render" | "finish";
  done: number;
  total: number;
  fps: number | null;
  eta: number | null;
  message: string | null;
  log: string;
};

export type RenderChild = {
  on: {
    (event: "stdout" | "stderr", handler: (text: string) => void): unknown;
    (event: "exit", handler: (result: { code: number | null; error?: string }) => void): unknown;
  };
  end: () => void;
  kill: () => void;
};
export type ExportPrepared = { command: ExportCommand; cwd: string; clean: () => Promise<void> };
export type ExportRunner = {
  spawn: (args: string[], cwd: string) => Promise<RenderChild>;
  makeDirectory: (path: string) => Promise<void>;
};

const LOG_LIMIT = 64 * 1024;

export const systemRunner: ExportRunner = {
  spawn: async (args, cwd) => {
    const process = await import("process");
    return process.spawn("supermotion", args, { cwd, stdin: "pipe", lines: true }) as unknown as RenderChild;
  },
  makeDirectory: async (path) => {
    // why: the studio may write only in the project, so mkdir also refuses an existing folder the user picked elsewhere; supermotion then reports a missing one.
    await (await import("fs/promises")).mkdir(path, { recursive: true }).catch(() => {});
  },
};

export function readableError(code: string | null, message: string): string {
  if (code === "ERR_MEDIA_FFMPEG_NOT_FOUND" || code === "ERR_MEDIA_FFPROBE_NOT_FOUND") return "ffmpeg was not found. Install it, or export with the system encoder.";
  if (/No space left/i.test(message)) return "The disk is full.";
  if (/no GPU adapter was found/.test(message)) return "This scene draws with a shader or in 3D, which needs a GPU, and none was found. Help > Check this computer shows what was found.";
  return message.replace(/^(ERR_[A-Z0-9_]+: )+/, "");
}

export class ExportQueue {
  readonly jobs: Signal<ExportJob[]> = signal<ExportJob[]>([]);
  private readonly prepared = new Map<number, ExportPrepared>();
  private child: { id: number; process: RenderChild; stoppable: boolean } | null = null;
  private busy = false;
  private nextId = 1;

  private readonly runner: ExportRunner;
  private readonly onEnd: (job: ExportJob) => void;

  constructor(runner: ExportRunner = systemRunner, onEnd: (job: ExportJob) => void = () => {}) {
    this.runner = runner;
    this.onEnd = onEnd;
  }

  add(title: string, prepared: ExportPrepared): number {
    const id = this.nextId++;
    this.prepared.set(id, prepared);
    const { output, frames } = prepared.command;
    this.jobs.set([...untracked(this.jobs), { id, title, output, state: "waiting", stage: "prepare", done: 0, total: frames, fps: null, eta: null, message: null, log: "" }]);
    void this.next();
    return id;
  }

  writes(output: string): boolean {
    return this.jobs().some((job) => job.output === output && (job.state === "waiting" || job.state === "running"));
  }

  running(): ExportJob | null {
    return this.jobs().find((job) => job.state === "running") ?? null;
  }

  private job(id: number): ExportJob | undefined {
    return untracked(this.jobs).find((job) => job.id === id);
  }

  private change(id: number, changes: Partial<ExportJob>): void {
    this.jobs.set(untracked(this.jobs).map((job) => (job.id === id ? { ...job, ...changes } : job)));
  }

  private settle(id: number, changes: Partial<ExportJob>): void {
    if (this.job(id)?.state !== "running" && this.job(id)?.state !== "waiting") return;
    this.change(id, changes);
    const job = this.job(id);
    const prepared = this.prepared.get(id);
    if (changes.state !== "failed") this.prepared.delete(id);
    if (changes.state !== "failed") void prepared?.clean().catch(() => {});
    if (this.child?.id === id) this.child = null;
    if (job !== undefined) this.onEnd(job);
  }

  private async next(): Promise<void> {
    if (this.busy) return;
    const job = untracked(this.jobs).find((candidate) => candidate.state === "waiting");
    const prepared = job === undefined ? undefined : this.prepared.get(job.id);
    if (job === undefined || prepared === undefined) return;
    this.busy = true;
    this.change(job.id, { state: "running" });
    try {
      await this.run(job.id, prepared);
    } catch (error) {
      this.settle(job.id, { state: "failed", message: `supermotion could not start: ${error instanceof Error ? error.message : String(error)}` });
    }
    this.busy = false;
    void this.next();
  }

  private async run(id: number, { command, cwd }: ExportPrepared): Promise<void> {
    const folder = command.args[0] === "frames" ? command.output : directoryOf(command.output);
    if (folder !== "") await this.runner.makeDirectory(folder);
    if (this.job(id)?.state !== "running") return;
    const child = await this.runner.spawn(command.args, cwd);
    this.child = { id, process: child, stoppable: command.args.includes("--stop-with-stdin") };
    if (this.job(id)?.state !== "running") this.stopChild();
    await new Promise<void>((resolve) => {
      let failure: string | null = null;
      child.on("stderr", (text) => this.note(id, text));
      child.on("stdout", (line) => {
        failure = this.read(id, line) ?? failure;
      });
      child.on("exit", (result) => {
        const said = failure ?? (this.job(id)?.log.trim().split("\n").at(-1) || null) ?? result.error ?? `supermotion ended with code ${String(result.code)}`;
        if (result.code === 0) this.settle(id, { state: "done", stage: "finish", done: this.job(id)?.total ?? 0, eta: 0 });
        else this.settle(id, { state: "failed", message: readableError(null, said) });
        resolve();
      });
    });
  }

  private note(id: number, text: string): void {
    this.change(id, { log: `${this.job(id)?.log ?? ""}${text}\n`.slice(-LOG_LIMIT) });
  }

  private read(id: number, line: string): string | null {
    let message: Record<string, unknown>;
    try {
      message = JSON.parse(line) as Record<string, unknown>;
    } catch {
      this.note(id, line);
      return null;
    }
    const number = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) ? value : null);
    if (message.type === "progress") {
      this.change(id, {
        stage: message.stage as ExportJob["stage"],
        done: number(message.done) ?? 0,
        total: number(message.total) ?? this.job(id)?.total ?? 0,
        fps: number(message.fps),
        eta: number(message.eta),
      });
      return null;
    }
    if (message.type !== "error") return null;
    const text = String(message.message);
    this.note(id, `${String(message.code)}: ${text}`);
    return readableError(String(message.code), text);
  }

  private stopChild(): void {
    const { child } = this;
    if (child === null) return;
    try {
      if (child.stoppable) child.process.end();
      else child.process.kill();
    } catch {
      child.process.kill();
    }
  }

  cancel(id: number): void {
    const running = this.child?.id === id;
    if (running) this.stopChild();
    this.settle(id, { state: "cancelled", message: null });
  }

  retry(id: number): void {
    const prepared = this.prepared.get(id);
    if (this.job(id)?.state !== "failed" || prepared === undefined) return;
    this.change(id, { state: "waiting", stage: "prepare", done: 0, message: null, log: "", fps: null, eta: null });
    void this.next();
  }

  remove(id: number): void {
    const job = this.job(id);
    if (job === undefined || job.state === "running" || job.state === "waiting") return;
    void this.prepared.get(id)?.clean().catch(() => {});
    this.prepared.delete(id);
    this.jobs.set(untracked(this.jobs).filter((other) => other.id !== id));
  }

  stopAll(): void {
    for (const job of untracked(this.jobs)) if (job.state === "waiting" || job.state === "running") this.cancel(job.id);
  }
}

export function progressText(job: ExportJob): string {
  if (job.state === "waiting") return "Waiting";
  if (job.state === "done") return `Saved ${fileName(job.output)}`;
  if (job.state === "cancelled") return "Cancelled";
  if (job.state === "failed") return job.message ?? "Failed";
  if (job.stage === "prepare" || job.done === 0) return "Preparing";
  if (job.stage === "finish") return "Finishing the file";
  const speed = job.fps === null ? "" : ` · ${job.fps >= 10 ? Math.round(job.fps) : job.fps.toFixed(1)} fps`;
  return `Frame ${job.done} of ${job.total}${speed}${job.eta === null ? "" : ` · ${remainingText(job.eta)}`}`;
}

export function remainingText(seconds: number): string {
  if (seconds < 1) return "almost done";
  if (seconds < 60) return `${Math.ceil(seconds)} s left`;
  const minutes = Math.ceil(seconds / 60);
  return minutes < 60 ? `${minutes} min left` : `${Math.floor(minutes / 60)} h ${minutes % 60} min left`;
}
