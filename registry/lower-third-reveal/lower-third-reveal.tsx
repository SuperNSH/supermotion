import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type LowerThirdRevealProps = { name: string; role?: string; theme?: Partial<BlockTheme>; durationInFrames?: number };

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`LowerThirdReveal: ${prop} must be a non-empty string`);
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

export function LowerThirdReveal(props: LowerThirdRevealProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), foreground: "#ffffff", ...props.theme };
  const name = textOf("name", props.name);
  const role = props.role === undefined ? undefined : textOf("role", props.role);
  const bottom = video.height > video.width ? Math.round(video.height * 0.18) : px(110);
  const line = (text: string, size: number, weight: number, at: number) => (
    <View style={{ overflow: "hidden" }}>
      <Text
        style={{
          fontFamily: theme.fontFamily,
          fontSize: size,
          fontWeight: weight,
          lineHeight: Math.round(size * 1.3),
          color: theme.foreground,
          textShadow: `0 ${px(3)}px ${px(14)}px rgba(0, 0, 0, 0.8)`,
          transform: `translateY(${(1 - ramp(frame(), at, 18)) * size * 1.6}px)`,
        }}
      >
        {text}
      </Text>
    </View>
  );
  return (
    <View
      style={{
        position: "absolute",
        left: px(96),
        bottom,
        maxWidth: "82%",
        flexDirection: "row",
        gap: px(28),
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      <View
        style={{
          width: px(8),
          borderRadius: px(4),
          backgroundColor: theme.accent,
          transform: `scaleY(${ramp(frame(), 0, 14)})`,
        }}
      />
      <View style={{ flexShrink: 1 }}>
        {line(name, px(62), 800, 8)}
        {role === undefined ? null : line(role, px(34), 500, 15)}
      </View>
    </View>
  );
}
