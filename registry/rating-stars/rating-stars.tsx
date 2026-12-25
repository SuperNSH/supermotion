import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const STAR = "M12 2.5l2.9 6 6.6.9-4.8 4.6 1.2 6.5-5.9-3.2-5.9 3.2 1.2-6.5-4.8-4.6 6.6-.9z";

export type RatingStarsProps = {
  score: number;
  count?: number;
  label?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`RatingStars: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function countOf(prop: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 999_999_999) {
    throw new Error(`RatingStars: ${prop} must be a whole number from 0 to 999999999`);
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

export function RatingStars(props: RatingStarsProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const score = props.score;
  if (typeof score !== "number" || !(score >= 0 && score <= 5)) throw new Error("RatingStars: score must be a number from 0 to 5");
  const label = props.label === undefined ? undefined : textOf("label", props.label, 40);
  const count = props.count === undefined ? undefined : countOf("count", props.count);
  const filled = (): number => score * ramp(frame(), 8, 36);
  const star = px(video.height > video.width ? 150 : 160);
  const units = video.height > video.width ? 150 : 160;
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", gap: px(36), opacity: leave(frame(), props.durationInFrames) * ramp(frame(), 0, 10) }}>
      <Text style={{ ...font, fontSize: px(180), lineHeight: px(200), fontWeight: 800, fontVariant: "tabular-nums" }}>{filled().toFixed(1)}</Text>
      <View style={{ flexDirection: "row", gap: px(18) }}>
        {[0, 1, 2, 3, 4].map((index) => (
          <View style={{ width: star, height: star }}>
            <Icon path={STAR} size={units} strokeWidth={0} filled color="rgba(127, 127, 127, 0.35)" />
            <View style={{ position: "absolute", left: 0, top: 0, height: star, width: star * Math.min(1, Math.max(0, filled() - index)), overflow: "hidden" }}>
              <View style={{ width: star, height: star }}>
                <Icon path={STAR} size={units} strokeWidth={0} filled color={theme.accent} />
              </View>
            </View>
          </View>
        ))}
      </View>
      {label === undefined && count === undefined ? null : (
        <Text style={{ ...font, fontSize: px(40), fontWeight: 600, opacity: 0.7, textAlign: "center", maxWidth: video.width - px(120) }}>
          {[label, count === undefined ? undefined : `${String(count).replace(/\B(?=(\d{3})+$)/g, ",")} ratings`].filter(Boolean).join(" · ")}
        </Text>
      )}
    </View>
  );
}
