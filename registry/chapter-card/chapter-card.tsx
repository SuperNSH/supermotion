import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type ChapterCardProps = { number: number; title: string; theme?: Partial<BlockTheme>; durationInFrames?: number };

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`ChapterCard: ${prop} must be a non-empty string`);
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

export function ChapterCard(props: ChapterCardProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const title = textOf("title", props.title);
  if (!Number.isInteger(props.number) || props.number < 0 || props.number > 99) {
    throw new Error(`ChapterCard: number must be a whole number from 0 to 99, got ${props.number}`);
  }
  const wide = video.width > video.height;
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        alignItems: "center",
        justifyContent: "center",
        paddingHorizontal: px(90),
        backgroundColor: theme.background,
        opacity: leave(frame(), props.durationInFrames),
        flexDirection: wide ? "row" : "column",
        gap: px(54),
      }}
    >
      <Text
        style={{
          fontFamily: theme.fontFamily,
          fontSize: px(260),
          fontWeight: 800,
          lineHeight: px(280),
          fontVariant: ["tabular-nums"],
          color: theme.accent,
          opacity: ramp(frame(), 2, 14),
          transform: `translateY(${(1 - ramp(frame(), 2, 20)) * px(60)}px)`,
        }}
      >
        {String(props.number).padStart(2, "0")}
      </Text>
      <View
        style={{
          width: wide ? px(6) : px(180),
          height: wide ? px(220) : px(6),
          backgroundColor: theme.foreground,
          transform: `scale(${ramp(frame(), 10, 18)})`,
        }}
      />
      <Text
        style={{
          flexShrink: 1,
          maxWidth: px(900),
          fontFamily: theme.fontFamily,
          fontSize: px(88),
          fontWeight: 700,
          lineHeight: px(104),
          textAlign: wide ? "left" : "center",
          color: theme.foreground,
          opacity: ramp(frame(), 14, 16),
          transform: `translateX(${(1 - ramp(frame(), 14, 20)) * px(50)}px)`,
        }}
      >
        {title}
      </Text>
    </View>
  );
}
