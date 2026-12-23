import { expect, test } from "nsh/test";

import {
  fileUrl,
  isStaleHostAnswer,
  StudioHost,
  StudioHostError,
  type HostChild,
  type HostFrameParams,
  type HostTransport,
} from "../../../../tsx/native-studio-host.ts";

type Sent = { id?: number; method: string; params?: Record<string, unknown>; paramsFile?: string };
type Exit = { code: number | null; error?: string };

class FakeChild implements HostChild {
  sent: Sent[] = [];
  ended = false;
  killed = false;
  private stdout: (text: string) => void = () => {};
  private stderr: (text: string) => void = () => {};
  private exited: (result: Exit) => void = () => {};

  on(event: string, handler: unknown): void {
    if (event === "stdout") this.stdout = handler as (text: string) => void;
    if (event === "stderr") this.stderr = handler as (text: string) => void;
    if (event === "exit") this.exited = handler as (result: Exit) => void;
  }

  write(text: string): void {
    this.sent.push(JSON.parse(text) as Sent);
  }

  end(): void {
    this.ended = true;
  }

  kill(): void {
    this.killed = true;
  }

  say(message: object): void {
    this.stdout(JSON.stringify(message));
  }

  answer(request: Sent, result: object): void {
    this.say({ id: request.id, result });
  }

  crash(stderr: string): void {
    this.stderr(stderr);
    this.exited({ code: 101 });
  }

  asked(method: string): Sent[] {
    return this.sent.filter((request) => request.method === method);
  }
}

class FakeTransport implements HostTransport {
  children: FakeChild[] = [];
  files = new Map<string, string>();
  timers: { milliseconds: number; run: () => void }[] = [];
  refuses: Error | null = null;

  spawn(): Promise<HostChild> {
    if (this.refuses !== null) return Promise.reject(this.refuses);
    const child = new FakeChild();
    this.children.push(child);
    return Promise.resolve(child);
  }

  writeFile(path: string, content: string): Promise<void> {
    this.files.set(path, content);
    return Promise.resolve();
  }

  writeBytes(path: string, bytes: Uint8Array): Promise<void> {
    this.files.set(path, String.fromCharCode(...bytes));
    return Promise.resolve();
  }

  after(milliseconds: number, run: () => void): () => void {
    const timer = { milliseconds, run };
    this.timers.push(timer);
    return () => {
      this.timers = this.timers.filter((other) => other !== timer);
    };
  }

  fire(): number {
    const timer = this.timers.shift();
    if (timer === undefined) throw new Error("no timer is set");
    timer.run();
    return timer.milliseconds;
  }

  get child(): FakeChild {
    const child = this.children[this.children.length - 1];
    if (child === undefined) throw new Error("no host was started");
    return child;
  }
}

async function settle(): Promise<void> {
  for (let turn = 0; turn < 12; turn++) await Promise.resolve();
}

async function greet(transport: FakeTransport): Promise<FakeChild> {
  await settle();
  transport.child.say({ id: 0, result: { version: "1.0.0", ffmpeg: true, root: "/my app" } });
  await settle();
  return transport.child;
}

async function errorOf(promise: Promise<unknown>): Promise<StudioHostError> {
  try {
    await promise;
  } catch (error) {
    if (error instanceof StudioHostError) return error;
    throw error;
  }
  throw new Error("the request was answered");
}

function create(): { host: StudioHost; transport: FakeTransport } {
  const transport = new FakeTransport();
  return { host: new StudioHost("/my app/video.tsx", transport), transport };
}

function frameAt(frame: number, composition = "main"): HostFrameParams {
  return { composition, frame, scale: 0.5, document: null, props: null };
}

test("the host starts with the first request and says what it can do", async () => {
  const { host, transport } = create();
  expect(host.status().state).toBe("idle");
  expect(transport.children.length).toBe(0);
  const files = host.listMedia();
  expect(host.status().state).toBe("starting");
  const child = await greet(transport);
  expect(host.status()).toEqual({ state: "ready", message: null, ffmpeg: true });
  child.answer(child.asked("listMedia")[0], { files: [{ path: "a.png", kind: "image", bytes: 1, modified: 2 }] });
  expect((await files)[0].path).toBe("a.png");
  expect(transport.children.length).toBe(1);
});

test("equal requests share one answer, and the answer is kept", async () => {
  const { host, transport } = create();
  const both = [host.thumbnail("a b.png", 100), host.thumbnail("a b.png", 100)];
  const child = await greet(transport);
  expect(child.asked("thumbnail").length).toBe(1);
  child.answer(child.asked("thumbnail")[0], { image: ".supermotion/studio/media/1.jpg" });
  const [first, second] = await Promise.all(both);
  expect(first.url).toBe("file:///my%20app/.supermotion/studio/media/1.jpg");
  expect(second).toEqual(first);
  expect(await host.thumbnail("a b.png", 100)).toEqual(first);
  expect(child.asked("thumbnail").length).toBe(1);
  child.say({ event: "evicted", files: [".supermotion/studio/media/1.jpg"] });
  void host.thumbnail("a b.png", 100);
  expect(child.asked("thumbnail").length, "a file the host removed is asked for again").toBe(2);
});

test("a request is cancelled once nobody waits for it", async () => {
  const { host, transport } = create();
  const [first, second] = [new AbortController(), new AbortController()];
  const range = { path: "a.wav", from: 0, to: 1, buckets: 4 };
  const waiting = [
    errorOf(host.waveform(range, { signal: first.signal })),
    errorOf(host.waveform(range, { signal: second.signal })),
  ];
  const child = await greet(transport);
  first.abort();
  expect(isStaleHostAnswer(await waiting[0])).toBe(true);
  expect(child.asked("cancel").length).toBe(0);
  second.abort();
  await waiting[1];
  expect(child.asked("cancel")[0].params).toEqual({ id: child.asked("waveform")[0].id });
  void host.waveform(range);
  expect(child.asked("waveform").length, "a new request starts over").toBe(2);
});

test("only the newest frame waits behind the one being drawn", async () => {
  const { host, transport } = create();
  const first = host.frame(frameAt(1));
  const child = await greet(transport);
  const skipped = errorOf(host.frame(frameAt(2)));
  const newest = host.frame(frameAt(3));
  void host.frame(frameAt(9, "other"));
  expect((await skipped).code).toBe("ERR_HOST_SUPERSEDED");
  expect(child.asked("frame").map((sent) => sent.params?.frame), "another composition does not wait").toEqual([1, 9]);
  child.answer(child.asked("frame")[0], { image: "1.png", width: 2, height: 1 });
  expect((await first).width).toBe(2);
  expect(child.asked("frame").map((sent) => sent.params?.frame)).toEqual([1, 9, 3]);
  child.answer(child.asked("frame")[2], { image: "3.png", width: 2, height: 1 });
  expect((await newest).image).toBe("3.png");
});

test("a frame that takes long gives way to the newest", async () => {
  const { host, transport } = create();
  const slow = errorOf(host.frame(frameAt(1)));
  const child = await greet(transport);
  void host.frame(frameAt(2));
  expect(child.asked("frame").length).toBe(1);
  transport.fire();
  expect(child.asked("frame").length).toBe(2);
  child.say({ id: child.asked("frame")[0].id, error: { code: "ERR_HOST_SUPERSEDED", message: "newer" } });
  expect(isStaleHostAnswer(await slow)).toBe(true);
});

test("a crash is retried once with a growing delay and then reported", async () => {
  const { host, transport } = create();
  const imported = errorOf(host.importFile("/x/a.png", "a.png"));
  const probed = errorOf(host.probe("a.png"));
  (await greet(transport)).crash("thread panicked");
  expect((await imported).code, "an import is not run twice").toBe("ERR_HOST_CRASHED");
  expect(host.status().state).toBe("restarting");
  const delay = transport.fire();
  (await greet(transport)).crash("thread panicked again");
  const error = await probed;
  expect([error.code, error.message]).toEqual(["ERR_HOST_CRASHED", "thread panicked again"]);
  const later = host.probe("b.png");
  const child = await greet(transport);
  child.crash("once more");
  expect(transport.fire()).toBe(delay * 4);
  const last = await greet(transport);
  last.answer(last.asked("probe")[0], { kind: "image" });
  expect((await later).kind).toBe("image");
});

test("a host that cannot start says why and can be tried again", async () => {
  const { host, transport } = create();
  transport.refuses = new Error("supermotion was not found");
  const error = await errorOf(host.listMedia());
  expect(error.code).toBe("ERR_HOST_UNAVAILABLE");
  expect(host.status().state).toBe("unavailable");
  expect(host.status().message?.includes("not found")).toBe(true);
  expect((await errorOf(host.listMedia())).code).toBe("ERR_HOST_UNAVAILABLE");
  transport.refuses = null;
  host.retry();
  void host.listMedia();
  await greet(transport);
  expect(host.status().state).toBe("ready");
});

test("a host that ends before it greets is not started over and over", async () => {
  const { host, transport } = create();
  const files = errorOf(host.listMedia());
  await settle();
  transport.child.crash("error: unrecognized subcommand 'studio-host'");
  expect((await files).message.includes("unrecognized")).toBe(true);
  expect(host.status().state).toBe("unavailable");
  expect(transport.timers.length).toBe(0);
});

test("changed sources drop drawn frames and keep media, and name the broken line", async () => {
  const { host, transport } = create();
  const frame = host.frame(frameAt(1));
  const info = host.probe("a.png");
  const child = await greet(transport);
  child.answer(child.asked("probe")[0], { kind: "image" });
  await info;
  child.say({
    event: "sources",
    version: 2,
    error: { code: "ERR_MOTION_BUNDLE", message: "bad", file: "video.tsx", line: 5, column: 3 },
  });
  expect(host.sourcesVersion()).toBe(1);
  const error = host.sourceError();
  expect([error?.file, error?.line, error?.column]).toEqual(["video.tsx", 5, 3]);
  child.answer(child.asked("frame")[0], { image: "1.png", width: 2, height: 1 });
  await frame;
  void host.frame(frameAt(1));
  void host.probe("a.png");
  expect(child.asked("frame").length, "a frame asked for before the change is not kept").toBe(2);
  expect(child.asked("probe").length).toBe(1);
  child.say({ event: "sources", version: 3 });
  expect(host.sourceError()).toBe(null);
});

test("large params go through a file in the project", async () => {
  const { host, transport } = create();
  const document = { layers: [{ text: "é".repeat(400_000) }] };
  void host.check({ composition: "main", document, props: null });
  const child = await greet(transport);
  const [sent] = child.asked("check");
  expect(sent.params).toBe(undefined);
  const content = transport.files.get(`/my app/${sent.paramsFile}`);
  expect(JSON.parse(content ?? "{}").document).toEqual(document);
});

test("progress reaches every caller", async () => {
  const { host, transport } = create();
  const seen: string[] = [];
  const range = { path: "a.mp4", from: 0, to: 1, count: 4, height: 40 };
  void host.filmstrip(range, { onProgress: ({ done, total }) => seen.push(`a${done}/${total}`) });
  void host.filmstrip(range, { onProgress: ({ done, total }) => seen.push(`b${done}/${total}`) });
  const child = await greet(transport);
  child.say({ id: child.asked("filmstrip")[0].id, progress: { done: 1, total: 4 } });
  expect(seen).toEqual(["a1/4", "b1/4"]);
});

test("closing the studio ends the host and its requests", async () => {
  const { host, transport } = create();
  const files = errorOf(host.listMedia());
  const child = await greet(transport);
  host.dispose();
  expect((await files).code).toBe("ERR_HOST_CANCELLED");
  expect(child.ended).toBe(true);
  expect((await errorOf(host.listMedia())).code).toBe("ERR_HOST_CANCELLED");
});

test("a file url escapes its path", () => {
  expect(fileUrl("/a b/#1/é.png")).toBe("file:///a%20b/%231/%C3%A9.png");
  expect(fileUrl("C:\\x\\a.png")).toBe("file:///C:/x/a.png");
});

test("crashing with a waiting frame supersedes the stale frame and retries only the newest after restart", async () => {
  const { host, transport } = create();
  const first = errorOf(host.frame(frameAt(1)));
  const child = await greet(transport);
  const newest = host.frame(frameAt(2));
  child.crash("segfault");
  expect((await first).code).toBe("ERR_HOST_SUPERSEDED");
  expect(host.status().state).toBe("restarting");
  transport.fire();
  const next = await greet(transport);
  expect(next.asked("frame").map((request) => request.params?.frame)).toEqual([2]);
  next.answer(next.asked("frame")[0], { image: "2.png", width: 2, height: 1 });
  expect((await newest).image).toBe("2.png");
});

test("a crash during restart before greeting retries with backoff instead of giving up", async () => {
  const { host, transport } = create();
  const pending = host.probe("a.png");
  const first = await greet(transport);
  first.crash("crash 1");
  transport.fire();
  await settle();
  transport.child.crash("killed during restart");
  expect(host.status().state).toBe("restarting");
  transport.fire();
  const recovered = await greet(transport);
  recovered.answer(recovered.asked("probe")[0], { kind: "image" });
  expect((await pending).kind).toBe("image");
});

test("malformed stdout lines and thousands of frame requests stay healthy and bounded", async () => {
  const { host, transport } = create();
  const first = host.frame(frameAt(0));
  const child = await greet(transport);
  (child as unknown as { stdout: (line: string) => void }).stdout("not json at all");
  child.say({ id: 999999, result: { ok: true } });
  child.answer(child.asked("frame")[0], { image: "0.png", width: 10, height: 10 });
  expect((await first).width).toBe(10);

  for (let frame = 1; frame <= 1000; frame += 1) {
    const req = host.frame(frameAt(frame));
    const sent = child.asked("frame").at(-1)!;
    child.answer(sent, { image: `${frame}.png`, width: 10, height: 10 });
    expect((await req).image).toBe(`${frame}.png`);
  }
  const cacheSize = (host as unknown as { results: Map<string, unknown> }).results.size;
  expect(cacheSize).toBeLessThanOrEqual(600);
});
