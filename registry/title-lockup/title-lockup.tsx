import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type TitleLockupProps = {
  headline: string;
  label?: string;
  subline?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`TitleLockup: ${prop} must be a non-empty string`);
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

export function TitleLockup(props: TitleLockupProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const headline = textOf("headline", props.headline);
  const label = props.label === undefined ? undefined : textOf("label", props.label);
  const subline = props.subline === undefined ? undefined : textOf("subline", props.subline);
  const longest = Math.max(...headline.trim().split(/\s+/).map((word) => word.length));
  const size = Math.min(px(124), Math.floor((video.width - 2 * px(90)) / (longest * 0.62)));
  const rise = (at: number) => ({
    opacity: ramp(frame(), at, 14),
    transform: `translateY(${(1 - ramp(frame(), at, 18)) * px(44)}px)`,
  });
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
        gap: px(28),
      }}
    >
      {label === undefined ? null : (
        <Text
          style={{
            ...rise(2),
            fontFamily: theme.fontFamily,
            fontSize: px(34),
            fontWeight: 700,
            letterSpacing: px(6),
            textTransform: "uppercase",
            textAlign: "center",
            color: theme.accent,
          }}
        >
          {label}
        </Text>
      )}
      <Text
        style={{
          ...rise(8),
          fontFamily: theme.fontFamily,
          fontSize: size,
          fontWeight: 800,
          lineHeight: Math.round(size * 1.12),
          textAlign: "center",
          color: theme.foreground,
        }}
      >
        {headline}
      </Text>
      <View style={{ width: px(150) * ramp(frame(), 14, 20), height: px(8), backgroundColor: theme.accent }} />
      {subline === undefined ? null : (
        <Text
          style={{
            ...rise(20),
            fontFamily: theme.fontFamily,
            fontSize: px(46),
            fontWeight: 500,
            textAlign: "center",
            color: theme.foreground,
          }}
        >
          {subline}
        </Text>
      )}
    </View>
  );
}
