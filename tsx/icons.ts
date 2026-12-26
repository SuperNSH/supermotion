import { isLive } from "./host";
import { useKit } from "./kit";

export type IconDot = readonly [x: number, y: number, radius: number];

export type IconDrawing = { readonly path: string; readonly dots: readonly IconDot[] };

type PackedIcon = { readonly path: string; readonly dots: string };

let previewIcons: ReadonlyMap<string, PackedIcon> | null = null;

export function setPreviewIcons(packed: string): void {
  previewIcons = new Map(
    packed.split("\n").flatMap((line) => {
      const [names, path, dots] = line.split("\t");
      return names.split(",").map((name) => [name, { path, dots }] as const);
    }),
  );
}

function unpacked(icon: PackedIcon): IconDrawing {
  const dots = icon.dots === "" ? [] : icon.dots.split(" ").map((dot) => dot.split(",").map(Number) as unknown as IconDot);
  return { path: icon.path, dots };
}

export function useIcon(name: string): () => IconDrawing | null {
  if (!isLive()) {
    const answer = useKit<PackedIcon | null>("icon", { name }, null);
    let last: PackedIcon | null = null;
    let parsed: IconDrawing | null = null;
    return () => {
      const icon = answer();
      if (icon === null) return null;
      if (icon !== last) {
        last = icon;
        parsed = unpacked(icon);
      }
      return parsed;
    };
  }
  if (previewIcons === null) {
    throw new Error(`Icon: name="${name}" works in a render and in supermotion preview; in an app with a <Player>, give path or svg`);
  }
  const icon = previewIcons.get(name);
  if (icon === undefined) throw new Error(`Icon: no icon ${JSON.stringify(name)}; the names are at https://lucide.dev/icons`);
  const drawing = unpacked(icon);
  return () => drawing;
}
