import { isLive } from "./host";
import { useKit } from "./kit";

export type IconDrawing = { readonly path: string; readonly dots: string };

let previewIcons: ReadonlyMap<string, IconDrawing> | null = null;

export function setPreviewIcons(packed: string): void {
  previewIcons = new Map(
    packed.split("\n").flatMap((line) => {
      const [names, path, dots] = line.split("\t");
      return names.split(",").map((name) => [name, { path, dots }] as const);
    }),
  );
}

export function useIcon(name: string): () => IconDrawing | null {
  if (!isLive()) return useKit<IconDrawing | null>("icon", { name }, null);
  if (previewIcons === null) {
    throw new Error(`Icon: name="${name}" works in a render and in supermotion preview; in an app with a <Player>, give path or svg`);
  }
  const drawing = previewIcons.get(name);
  if (drawing === undefined) throw new Error(`Icon: no icon ${JSON.stringify(name)}; the names are at https://lucide.dev/icons`);
  return () => drawing;
}
