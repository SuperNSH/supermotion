import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_ROWS = 14;
const FOLDER = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z";
const FILE = "M7 3h7l5 5v11a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM14 3v5h5";

export type FileTreeProps = {
  paths: string[];
  highlight: string;
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

type Entry = { path: string; name: string; folder: boolean; children: Entry[] };

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`FileTree: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function ramp(frame: number, start: number, length: number): number {
  return interpolate(frame, [start, start + length], [0, 1], {
    easing: Easing.out(Easing.cubic),
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
}

function leave(frame: number, duration: number | undefined): number {
  if (duration === undefined) return 1;
  return interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

function treeOf(paths: string[]): Entry[] {
  const roots: Entry[] = [];
  for (const [index, path] of paths.entries()) {
    const parts = textOf(`paths[${index}]`, path, 200).split("/").filter((part) => part !== "");
    let level = roots;
    for (const [depth, part] of parts.entries()) {
      const full = parts.slice(0, depth + 1).join("/");
      const folder = depth < parts.length - 1 || path.endsWith("/");
      let entry = level.find((found) => found.path === full);
      if (entry === undefined) {
        entry = { path: full, name: textOf(`paths[${index}]`, part, 40), folder, children: [] };
        level.push(entry);
      }
      entry.folder ||= folder;
      level = entry.children;
    }
  }
  return roots;
}

export function FileTree(props: FileTreeProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.paths) || props.paths.length === 0) throw new Error("FileTree: paths must list at least one file");
  const highlight = textOf("highlight", props.highlight, 200);
  const title = textOf("title", props.title ?? "Files", 40);
  const total = props.durationInFrames ?? video.durationInFrames;
  const opened = highlight.split("/").length - 1;
  const each = Math.min(16, (total * 0.3) / Math.max(1, opened));
  const rows: { entry: Entry; depth: number; at: number; opensAt: number | undefined }[] = [];
  const walk = (entries: Entry[], depth: number, at: number): void => {
    for (const entry of entries) {
      const onPath = entry.folder && highlight.startsWith(`${entry.path}/`);
      const opensAt = onPath ? 6 + depth * each : undefined;
      rows.push({ entry, depth, at, opensAt });
      if (opensAt !== undefined) walk(entry.children, depth + 1, opensAt);
    }
  };
  walk(treeOf(props.paths), 0, 0);
  if (!rows.some((row) => row.entry.path === highlight)) throw new Error(`FileTree: highlight "${highlight}" is not in paths`);
  if (rows.length > MAX_ROWS) throw new Error(`FileTree: paths must show at most ${MAX_ROWS} rows, got ${rows.length}`);
  const found = 6 + Math.max(0, opened - 1) * each + 6;
  const rowHeight = px(62);
  const font = { fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(32) } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center" }}>
      <View
        style={{
          width: Math.min(video.width - px(120), px(860)),
          padding: px(36),
          borderRadius: px(36),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(30)}px ${px(80)}px rgba(0, 0, 0, 0.35)`,
          opacity: ramp(frame(), 0, 10) * leave(frame(), props.durationInFrames),
        }}
      >
        <Text style={{ ...font, fontSize: px(30), fontWeight: 700, opacity: 0.6, paddingBottom: px(18), paddingLeft: px(16) }}>{title}</Text>
        <View style={{ height: rows.length * rowHeight }}>
          {rows.map((row, index) => {
            const target = row.entry.path === highlight;
            const shown = (): number => (row.at === 0 ? 1 : ramp(frame(), row.at, 10));
            const top = (): number =>
              rows.slice(0, index).reduce((sum, above) => sum + (above.at === 0 ? 1 : ramp(frame(), above.at, 10)) * rowHeight, 0);
            return (
              <View style={{ position: "absolute", left: 0, right: 0, top: top(), height: rowHeight, opacity: shown() }}>
                <View
                  style={{
                    position: "absolute",
                    left: 0,
                    right: 0,
                    top: px(3),
                    bottom: px(3),
                    borderRadius: px(14),
                    backgroundColor: theme.accent,
                    opacity: target ? ramp(frame(), found, 8) : 0,
                  }}
                />
                <View style={{ flexDirection: "row", alignItems: "center", gap: px(16), height: rowHeight, paddingLeft: px(16) + row.depth * px(44) }}>
                  <View style={{ width: px(34), height: px(34) }}>
                    <View style={{ position: "absolute", opacity: target && frame() >= found + 4 ? 0 : 1 }}>
                      <Icon path={row.entry.folder ? FOLDER : FILE} size={34} color={theme.foreground} />
                    </View>
                    <View style={{ position: "absolute", opacity: target && frame() >= found + 4 ? 1 : 0 }}>
                      <Icon path={row.entry.folder ? FOLDER : FILE} size={34} color={theme.background} />
                    </View>
                  </View>
                  <Text
                    style={{
                      ...font,
                      fontWeight: target || row.opensAt !== undefined ? 700 : 500,
                      color: target && frame() >= found + 4 ? theme.background : theme.foreground,
                    }}
                  >
                    {row.entry.name}
                  </Text>
                </View>
              </View>
            );
          })}
        </View>
      </View>
    </View>
  );
}
