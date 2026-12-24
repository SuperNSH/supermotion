import { Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["block", "stacked", "kicker"] as const;

export type LowerThirdBlockProps = {
  name: string;
  role?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`LowerThirdBlock: ${prop} must be a non-empty string`);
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

export function LowerThirdBlock(props: LowerThirdBlockProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const name = textOf("name", props.name);
  const role = props.role === undefined ? undefined : textOf("role", props.role);
  const variant = props.variant ?? "block";
  if (!VARIANTS.includes(variant)) throw new Error(`LowerThirdBlock: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const ink = readableInk(theme.accent, style);
  const bottom = video.height > video.width ? Math.round(video.height * 0.18) : px(110);
  const block = (text: string, at: number, size: number, solid: boolean) => (
    <View
      style={{
        paddingHorizontal: px(28),
        paddingVertical: px(10),
        backgroundColor: solid ? theme.accent : theme.background,
        maskImage: `linear-gradient(90deg, #000 ${ramp(frame(), at, 14) * 100}%, rgba(0, 0, 0, 0) ${ramp(frame(), at, 14) * 100 + 0.1}%)`,
      }}
    >
      <Text style={{ fontFamily: theme.fontFamily, fontSize: size, fontWeight: 800, color: solid ? ink : theme.foreground }}>{text}</Text>
    </View>
  );
  const nameBlocks = () => {
    if (variant !== "stacked") return block(name, variant === "kicker" ? 6 : 0, px(62), variant === "block");
    return name.trim().split(/\s+/).map((word, index) => block(word, index * 4, px(72), true));
  };
  return (
    <View
      style={{
        position: "absolute",
        left: px(96),
        bottom,
        maxWidth: "82%",
        alignItems: "flex-start",
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      {role !== undefined && variant === "kicker" ? block(role.toUpperCase(), 0, px(28), true) : null}
      {nameBlocks()}
      {role !== undefined && variant !== "kicker" ? block(role, 10, px(32), false) : null}
    </View>
  );
}
