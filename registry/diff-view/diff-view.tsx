import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_LINES = 14;
const MARKS: Record<string, "same" | "add" | "remove"> = { " ": "same", "+": "add", "-": "remove" };

export type DiffViewProps = {
  lines: string[];
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`DiffView: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function DiffView(props: DiffViewProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const mono = useTheme().typography.monoFamily;
  if (!Array.isArray(props.lines) || props.lines.length === 0 || props.lines.length > MAX_LINES) {
    throw new Error(`DiffView: lines must list 1 to ${MAX_LINES} lines`);
  }
  const lines = props.lines.map((line, index) => {
    const kind = typeof line === "string" ? MARKS[line.slice(0, 1)] : undefined;
    if (kind === undefined || line.length > 45) {
      throw new Error(`DiffView: lines[${index}] must start with "+", "-" or a space and have at most 45 characters`);
    }
    return { kind, text: line.slice(1) };
  });
  const title = textOf("title", props.title ?? "Changes", 36);
  const total = props.durationInFrames ?? video.durationInFrames;
  const removed = Math.min(20, total * 0.25);
  const added = removed + Math.min(12, total * 0.12);
  const adds = lines.filter((line) => line.kind === "add").length;
  const removes = lines.length - lines.filter((line) => line.kind !== "remove").length;
  const each = Math.min(6, (total * 0.35) / Math.max(1, adds));
  const row = px(58);
  const code = { fontFamily: mono, fontSize: px(32), color: theme.foreground, whiteSpace: "pre" } as const;
  const count = { fontFamily: mono, fontSize: px(30), fontWeight: 700 } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View
        style={{
          width: Math.min(video.width - px(80), px(1200)),
          paddingBottom: px(24),
          overflow: "hidden",
          borderRadius: px(36),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(30)}px ${px(80)}px rgba(0, 0, 0, 0.35)`,
          opacity: ramp(frame(), 0, 10),
          transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(50)}px)`,
        }}
      >
        <View style={{ height: px(100), flexDirection: "row", alignItems: "center", gap: px(20), paddingHorizontal: px(36), borderBottomWidth: px(2), borderColor: "rgba(127, 127, 127, 0.25)", marginBottom: px(20) }}>
          <View style={{ width: px(24), height: px(24), borderRadius: px(12), backgroundColor: theme.accent }} />
          <View style={{ flexGrow: 1, flexShrink: 1 }}>
            <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(34), fontWeight: 700 }}>{title}</Text>
          </View>
          <Text style={{ ...count, color: "#3fb950" }}>+{adds}</Text>
          <Text style={{ ...count, color: "#f85149" }}>-{removes}</Text>
        </View>
        <View style={{ height: lines.length * row }}>
          {lines.map((line, index) => {
            const order = lines.slice(0, index).filter((other) => other.kind === "add").length;
            const open = (at: number): number => (lines[at].kind === "add" ? ramp(frame(), added + lines.slice(0, at).filter((other) => other.kind === "add").length * each, 8) : 1);
            const marked = (): number => (line.kind === "remove" ? ramp(frame(), removed, 8) : line.kind === "add" ? 1 : 0);
            return (
              <View
                style={{
                  position: "absolute",
                  left: 0,
                  right: 0,
                  top: lines.slice(0, index).reduce((sum, _, at) => sum + open(at) * row, 0),
                  height: row,
                  opacity: line.kind === "add" ? ramp(frame(), added + order * each, 8) : 1,
                }}
              >
                <View
                  style={{
                    position: "absolute",
                    left: 0,
                    right: 0,
                    top: 0,
                    height: row,
                    backgroundColor: line.kind === "remove" ? "rgba(248, 81, 73, 0.24)" : line.kind === "add" ? "rgba(63, 185, 80, 0.24)" : "rgba(0, 0, 0, 0)",
                    opacity: marked(),
                  }}
                />
                <View style={{ height: row, flexDirection: "row", alignItems: "center", paddingHorizontal: px(36), gap: px(24) }}>
                  <View style={{ width: px(22) }}>
                    <Text style={{ ...code, opacity: marked() }}>{line.kind === "add" ? "+" : line.kind === "remove" ? "-" : " "}</Text>
                  </View>
                  <Text style={{ ...code, opacity: line.kind === "remove" ? 1 - ramp(frame(), removed, 8) * 0.35 : 1 }}>{line.text}</Text>
                </View>
              </View>
            );
          })}
        </View>
      </View>
    </View>
  );
}
