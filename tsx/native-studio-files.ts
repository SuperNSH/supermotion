export type StudioFiles = {
  read: (path: string) => Promise<string>;
  write: (path: string, text: string) => Promise<void>;
  modified: (path: string) => Promise<number | null>;
  names: (directory: string) => Promise<string[]>;
  remove: (path: string) => Promise<void>;
};

const WallClock = Date;

// why: the preview window replaces Date with one that follows the playhead, so real times are read from the Date this module was loaded with.
export const wallClock = (): number => WallClock.now();

export function wallTime(milliseconds: number): string {
  const at = new WallClock(milliseconds);
  const two = (value: number): string => String(value).padStart(2, "0");
  const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  return `${day} ${two(at.getHours())}:${two(at.getMinutes())}:${two(at.getSeconds())}`;
}

export function directoryOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return cut < 0 ? "" : cut === 0 ? path.slice(0, 1) : path.slice(0, cut);
}

export function fileName(path: string): string {
  return path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
}

export function extensionOf(path: string): string {
  const name = fileName(path);
  const dot = name.lastIndexOf(".");
  return dot <= 0 ? "" : name.slice(dot + 1).toLowerCase();
}

export function isMissing(error: unknown): boolean {
  return (error as { code?: unknown } | null)?.code === "ENOENT";
}

export function pathOfUri(uri: string): string | null {
  if (!uri.startsWith("file:")) return null;
  const raw = uri.replace(/^file:\/\/(localhost)?/, "");
  const path = raw.replace(/(?:%[0-9a-fA-F]{2})+/g, (run) => {
    try {
      return decodeURIComponent(run);
    } catch {
      return run;
    }
  });
  return /^\/[A-Za-z]:\//.test(path) ? path.slice(1) : path;
}

const LINKS_FOLLOWED = 40;

export async function followLinks(path: string, linkAt: (path: string) => Promise<string | null>): Promise<string> {
  let target = path;
  for (let followed = 0; followed < LINKS_FOLLOWED; followed++) {
    const link = await linkAt(target);
    if (link === null) return target;
    target = /^(?:[/\\]|[A-Za-z]:)/.test(link) ? link : `${directoryOf(target)}/${link}`;
  }
  throw new Error(`${path} is a link that leads in a circle`);
}

async function linkOnDisk(path: string): Promise<string | null> {
  const fs = await import("fs/promises");
  try {
    return (await fs.lstat(path)).isSymbolicLink() ? await fs.readlink(path) : null;
  } catch {
    return null;
  }
}

export async function writeAtomic(path: string, text: string): Promise<void> {
  const fs = await import("fs/promises");
  const target = await followLinks(path, linkOnDisk);
  const directory = directoryOf(target);
  if (directory !== "") await fs.mkdir(directory, { recursive: true });
  const temporary = `${target}.tmp-${Math.floor(Math.random() * 0xffffffff).toString(36)}`;
  try {
    await fs.writeFile(temporary, text);
    await fs.rename(temporary, target);
  } catch (error) {
    await fs.unlink(temporary).catch(() => {});
    throw error;
  }
}

export const diskFiles: StudioFiles = {
  read: async (path) => (await import("fs/promises")).readFile(path, "utf8"),
  write: writeAtomic,
  modified: async (path) => {
    try {
      return (await (await import("fs/promises")).stat(path)).mtimeMs;
    } catch (error) {
      if (isMissing(error)) return null;
      throw error;
    }
  },
  names: async (directory) => {
    try {
      return await (await import("fs/promises")).readdir(directory);
    } catch (error) {
      if (isMissing(error)) return [];
      throw error;
    }
  },
  remove: async (path) => {
    await (await import("fs/promises")).unlink(path).catch((error: unknown) => {
      if (!isMissing(error)) throw error;
    });
  },
};
