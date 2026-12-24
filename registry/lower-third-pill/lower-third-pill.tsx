import { Image, Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["soft", "glass", "outline"] as const;

export type LowerThirdPillProps = {
  name: string;
  role?: string;
  avatar?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`LowerThirdPill: ${prop} must be a non-empty string`);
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

export function LowerThirdPill(props: LowerThirdPillProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const name = textOf("name", props.name);
  const role = props.role === undefined ? undefined : textOf("role", props.role);
  const avatar = props.avatar === undefined ? undefined : textOf("avatar", props.avatar);
  const variant = props.variant ?? "soft";
  if (!VARIANTS.includes(variant)) throw new Error(`LowerThirdPill: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const color = variant === "soft" ? theme.foreground : "#ffffff";
  const fill = variant === "soft" ? theme.background : variant === "glass" ? "rgba(16, 20, 28, 0.55)" : "rgba(0, 0, 0, 0.25)";
  const edge = variant === "outline" ? theme.accent : variant === "glass" ? "rgba(255, 255, 255, 0.35)" : theme.background;
  const bottom = video.height > video.width ? Math.round(video.height * 0.18) : px(110);
  return (
    <View
      style={{
        position: "absolute",
        left: px(96),
        bottom,
        maxWidth: "82%",
        flexDirection: "row",
        alignItems: "center",
        gap: px(26),
        paddingLeft: px(22),
        paddingRight: px(54),
        paddingVertical: px(18),
        borderRadius: px(100),
        borderWidth: px(3),
        borderColor: edge,
        backgroundColor: fill,
        boxShadow: `0 ${px(14)}px ${px(36)}px rgba(0, 0, 0, 0.35)`,
        opacity: ramp(frame(), 0, 10) * leave(frame(), props.durationInFrames),
        transform: `translateY(${(1 - ramp(frame(), 0, 18)) * px(60)}px)`,
      }}
    >
      {avatar === undefined ? (
        <View style={{ width: px(26), height: px(26), marginLeft: px(14), borderRadius: px(13), backgroundColor: theme.accent }} />
      ) : (
        <Image
          src={avatar}
          style={{ width: px(100), height: px(100), borderRadius: px(50), borderWidth: px(4), borderColor: theme.accent }}
        />
      )}
      <View style={{ flexShrink: 1, gap: px(2) }}>
        <Text style={{ fontFamily: theme.fontFamily, fontSize: px(46), fontWeight: 700, color }}>{name}</Text>
        {role === undefined ? null : (
          <Text style={{ fontFamily: theme.fontFamily, fontSize: px(28), fontWeight: 500, color, opacity: 0.78 }}>{role}</Text>
        )}
      </View>
    </View>
  );
}
