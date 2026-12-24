import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["bar", "underline", "side-rule"] as const;

export type LowerThirdBarProps = {
  name: string;
  role?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`LowerThirdBar: ${prop} must be a non-empty string`);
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

export function LowerThirdBar(props: LowerThirdBarProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const name = textOf("name", props.name);
  const role = props.role === undefined ? undefined : textOf("role", props.role);
  const variant = props.variant ?? "bar";
  if (!VARIANTS.includes(variant)) throw new Error(`LowerThirdBar: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const bottom = video.height > video.width ? Math.round(video.height * 0.18) : px(110);
  return (
    <View
      style={{
        position: "absolute",
        left: px(96),
        bottom,
        maxWidth: "82%",
        flexDirection: "row",
        opacity: ramp(frame(), 0, 8) * leave(frame(), props.durationInFrames),
        transform: `translateX(${(ramp(frame(), 0, 18) - 1) * px(70)}px)`,
      }}
    >
      <View
        style={{
          width: variant === "bar" ? px(12) : 0,
          backgroundColor: theme.accent,
          transform: `scaleY(${ramp(frame(), 4, 16)})`,
        }}
      />
      <View
        style={{
          flexShrink: 1,
          paddingHorizontal: px(36),
          paddingVertical: px(24),
          gap: px(8),
          alignItems: "flex-start",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(14)}px ${px(36)}px rgba(0, 0, 0, 0.35)`,
        }}
      >
        <Text style={{ fontFamily: theme.fontFamily, fontSize: px(54), fontWeight: 700, color: theme.foreground }}>{name}</Text>
        <View
          style={{
            alignSelf: "stretch",
            height: variant === "underline" ? px(6) : 0,
            backgroundColor: theme.accent,
            transform: `scaleX(${ramp(frame(), 8, 20)})`,
          }}
        />
        <View style={{ maxWidth: "100%", flexDirection: "row", alignItems: "center", gap: px(16), display: role === undefined ? "none" : "flex" }}>
          <View
            style={{
              width: variant === "side-rule" ? px(70) * ramp(frame(), 8, 20) : 0,
              height: px(5),
              backgroundColor: theme.accent,
              display: variant === "side-rule" ? "flex" : "none",
            }}
          />
          <Text
            style={{ flexShrink: 1, fontFamily: theme.fontFamily, fontSize: px(32), fontWeight: 500, color: theme.foreground, opacity: 0.75 }}
          >
            {role ?? ""}
          </Text>
        </View>
      </View>
    </View>
  );
}
