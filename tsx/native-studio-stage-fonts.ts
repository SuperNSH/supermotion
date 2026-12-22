import { registerFont, signal } from "nsh";

export type FontRegistration = { registered: string[]; failed: string[] };
type FontsStatus = { ok: true; registered: number } | { ok: false; reason: string };

export const fontsStatus = signal<FontsStatus | null>(null);

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export async function registerStudioFonts(dir: string): Promise<FontRegistration> {
  const fs = await import("fs/promises");
  const names = (await fs.readdir(dir)).filter((name) => name.endsWith(".ttf"));
  const out: FontRegistration = { registered: [], failed: [] };
  for (const name of names) {
    try {
      const { family } = await registerFont(await fs.readFile(`${dir}/${name}`));
      out.registered.push(family);
    } catch (error) {
      out.failed.push(`${name}: ${messageOf(error)}`);
    }
  }
  return out;
}

export function loadStudioFonts(): void {
  const record = (globalThis as { __superMotionStudioPaths?: { fontsDir?: unknown } }).__superMotionStudioPaths;
  const dir = record?.fontsDir;
  if (typeof dir !== "string" || dir.length === 0) {
    fontsStatus.set({ ok: false, reason: "no fonts directory was published" });
    return;
  }
  void registerStudioFonts(dir).then(
    (result) => {
      if (result.failed.length > 0) fontsStatus.set({ ok: false, reason: result.failed.join(", ") });
      else if (result.registered.length === 0) fontsStatus.set({ ok: false, reason: `no .ttf in ${dir}` });
      else fontsStatus.set({ ok: true, registered: result.registered.length });
    },
    (error: unknown) => fontsStatus.set({ ok: false, reason: messageOf(error) }),
  );
}
