import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHARS = 40;

export type HeadlineSlamProps = { headline: string; theme?: Partial<BlockTheme>; durationInFrames?: number };

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`HeadlineSlam: ${prop} must be a non-empty string`);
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

export function HeadlineSlam(props: HeadlineSlamProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const headline = textOf("headline", props.headline).trim();
  if (headline.length > MAX_CHARS) throw new Error(`HeadlineSlam: headline must be at most ${MAX_CHARS} characters`);
  const longest = Math.max(...headline.split(/\s+/).map((word) => word.length));
  const size = Math.min(px(190), Math.floor((video.width - 2 * px(90)) / (longest * 0.68)));
  const hit = (): number =>
    interpolate(frame(), [2, 10], [0, 1], { easing: Easing.in(Easing.cubic), extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const shake = (): number => (frame() < 10 ? 0 : Math.sin((frame() - 10) * 2.4) * px(18) * Math.max(0, 1 - (frame() - 10) / 10));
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
        gap: px(30),
      }}
    >
      <Text
        style={{
          fontFamily: theme.fontFamily,
          fontSize: size,
          fontWeight: 900,
          lineHeight: Math.round(size * 1.05),
          textAlign: "center",
          textTransform: "uppercase",
          color: theme.foreground,
          opacity: ramp(frame(), 2, 4),
          transform: `translateY(${shake()}px) scale(${2.6 - 1.6 * hit()})`,
        }}
      >
        {headline}
      </Text>
      <View
        style={{
          width: px(420),
          height: px(22),
          backgroundColor: theme.accent,
          transform: `translateY(${shake()}px) scaleX(${ramp(frame(), 10, 8)})`,
        }}
      />
    </View>
  );
}
