import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const UP = "M12 20V5M5 11l7-7 7 7";
const DOWN = "M12 4v15M5 13l7 7 7-7";

export type BigStatProps = {
  value: number;
  label: string;
  prefix?: string;
  suffix?: string;
  decimals?: number;
  change?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`BigStat: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function BigStat(props: BigStatProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (typeof props.value !== "number" || !(Math.abs(props.value) <= 999_999_999)) {
    throw new Error("BigStat: value must be a number from -999999999 to 999999999");
  }
  const decimals = props.decimals ?? 0;
  if (!Number.isInteger(decimals) || decimals < 0 || decimals > 2) throw new Error("BigStat: decimals must be 0, 1 or 2");
  if (props.change !== undefined && !(Math.abs(props.change) <= 9999)) {
    throw new Error("BigStat: change must be a percentage from -9999 to 9999");
  }
  const label = textOf("label", props.label, 40);
  const prefix = props.prefix === undefined ? "" : textOf("prefix", props.prefix, 4);
  const suffix = props.suffix === undefined ? "" : textOf("suffix", props.suffix, 6);
  const show = (value: number): string => {
    const [whole, part] = value.toFixed(decimals).split(".");
    return `${prefix}${whole.replace(/\B(?=(\d{3})+$)/g, ",")}${part === undefined ? "" : `.${part}`}${suffix}`;
  };
  const size = Math.min(px(340), (video.width - px(120)) / (show(props.value).length * 0.64));
  const font = { fontFamily: theme.fontFamily, color: theme.foreground, textAlign: "center" } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", gap: px(28), opacity: leave(frame(), props.durationInFrames) * ramp(frame(), 0, 10) }}>
      <Text style={{ ...font, fontSize: size, lineHeight: size * 1.05, fontWeight: 800, fontVariant: "tabular-nums" }}>
        {show(props.value * ramp(frame(), 4, 36))}
      </Text>
      <Text style={{ ...font, fontSize: px(56), fontWeight: 600, maxWidth: video.width - px(120), opacity: 0.75 }}>{label}</Text>
      {props.change === undefined ? null : (
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: px(14),
            paddingHorizontal: px(36),
            paddingVertical: px(18),
            borderRadius: px(60),
            backgroundColor: theme.accent,
            opacity: ramp(frame(), 18, 10),
            transform: `translateY(${(1 - ramp(frame(), 18, 14)) * px(30)}px)`,
          }}
        >
          <Icon path={props.change < 0 ? DOWN : UP} size={44} strokeWidth={3} color={theme.background} />
          <Text style={{ ...font, color: theme.background, fontSize: px(44), fontWeight: 800 }}>{`${Math.abs(props.change)}%`}</Text>
        </View>
      )}
    </View>
  );
}
