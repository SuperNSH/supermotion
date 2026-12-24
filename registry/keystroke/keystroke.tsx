import { Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_KEYS = 5;
const MAX_CHARS = 10;

export type KeystrokeProps = {
  keys: string[];
  label?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`Keystroke: ${prop} must be a non-empty string`);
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

export function Keystroke(props: KeystrokeProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  if (!Array.isArray(props.keys) || props.keys.length === 0 || props.keys.length > MAX_KEYS) {
    throw new Error(`Keystroke: keys must list 1 to ${MAX_KEYS} keys`);
  }
  const keys = props.keys.map((key, index) => {
    const text = textOf(`keys[${index}]`, key);
    if (text.length > MAX_CHARS) throw new Error(`Keystroke: keys[${index}] must be at most ${MAX_CHARS} characters`);
    return text;
  });
  const label = props.label === undefined ? undefined : textOf("label", props.label);
  const ink = readableInk(theme.accent, style);
  const chars = keys.reduce((sum, key) => sum + Math.max(3, key.length + 1), 0);
  const size = Math.min(px(58), Math.floor((video.width - px(120)) / (chars * 0.75 + keys.length)));
  const unit = size / 58;
  const bottom = video.height > video.width ? Math.round(video.height * 0.18) : px(96);
  return (
    <View
      style={{
        position: "absolute",
        left: 0,
        bottom,
        width: video.width,
        alignItems: "center",
        opacity: ramp(frame(), 0, 8) * leave(frame(), props.durationInFrames),
        transform: `translateY(${(1 - ramp(frame(), 0, 14)) * px(50)}px)`,
      }}
    >
      <View style={{ alignItems: "center", gap: 22 * unit, padding: 30 * unit, borderRadius: 40 * unit, backgroundColor: "rgba(10, 12, 18, 0.82)" }}>
        {label === undefined ? null : (
          <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 600, color: "#ffffff" }}>{label}</Text>
        )}
        <View style={{ flexDirection: "row", alignItems: "center", gap: 20 * unit, paddingBottom: 14 * unit }}>
          {keys.map((key, index) => {
            const down = (): number =>
              interpolate(frame(), [14 + index * 6, 18 + index * 6], [0, 1], {
                easing: Easing.out(Easing.quad),
                extrapolateLeft: "clamp",
                extrapolateRight: "clamp",
              });
            const hit = (): boolean => frame() >= 16 + index * 6;
            return (
              <View style={{ flexDirection: "row", alignItems: "center", gap: 20 * unit }}>
                {index === 0 ? null : (
                  <Text style={{ fontFamily: theme.fontFamily, fontSize: 44 * unit, fontWeight: 700, color: "#ffffff" }}>+</Text>
                )}
                <View
                  style={{
                    minWidth: 128 * unit,
                    height: 124 * unit,
                    paddingHorizontal: 30 * unit,
                    alignItems: "center",
                    justifyContent: "center",
                    borderRadius: 24 * unit,
                    backgroundColor: hit() ? theme.accent : "#f8fafc",
                    boxShadow: `0 ${(14 - down() * 10) * unit}px 0 #64748b`,
                    transform: `translateY(${down() * 10 * unit}px)`,
                  }}
                >
                  <Text style={{ fontFamily: theme.fontFamily, fontSize: size, fontWeight: 700, color: hit() ? ink : "#0f172a" }}>{key}</Text>
                </View>
              </View>
            );
          })}
        </View>
      </View>
    </View>
  );
}
