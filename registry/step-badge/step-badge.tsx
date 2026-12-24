import { Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_STEPS = 8;

export type StepBadgeProps = {
  steps: { x: number; y: number; label?: string }[];
  everyFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`StepBadge: ${prop} must be a non-empty string`);
  return value;
}

function fraction(prop: string, value: unknown): number {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new Error(`StepBadge: ${prop} must be a number from 0 to 1`);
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

export function StepBadge(props: StepBadgeProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  if (!Array.isArray(props.steps) || props.steps.length === 0 || props.steps.length > MAX_STEPS) {
    throw new Error(`StepBadge: steps must list 1 to ${MAX_STEPS} markers`);
  }
  const every = props.everyFrames ?? 15;
  if (!(every >= 1)) throw new Error("StepBadge: everyFrames must be at least 1");
  const ink = readableInk(theme.accent, style);
  const radius = px(40);
  const gap = px(18);
  const margin = px(32);
  return (
    <View
      style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}
    >
      {props.steps.map((step, index) => {
        const x = fraction(`steps[${index}].x`, step.x) * video.width;
        const y = fraction(`steps[${index}].y`, step.y) * video.height;
        const label = step.label === undefined ? undefined : textOf(`steps[${index}].label`, step.label);
        const before = x > video.width * 0.6;
        const at = 4 + index * every;
        const pop = (): number =>
          interpolate(frame(), [at, at + 12], [0, 1], {
            easing: Easing.out(Easing.back(2)),
            extrapolateLeft: "clamp",
            extrapolateRight: "clamp",
          });
        return (
          <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height }}>
            {label === undefined ? null : (
              <View
                style={{
                  position: "absolute",
                  left: before ? margin : x + radius + gap,
                  top: y - radius,
                  width: Math.max(1, before ? x - radius - gap - margin : video.width - x - radius - gap - margin),
                  height: radius * 2,
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: before ? "flex-end" : "flex-start",
                  opacity: ramp(frame(), at + 6, 8),
                  transform: `translateX(${(1 - ramp(frame(), at + 6, 10)) * (before ? px(24) : -px(24))}px)`,
                }}
              >
                <View
                  style={{ flexShrink: 1, paddingHorizontal: px(24), paddingVertical: px(10), borderRadius: px(14), backgroundColor: theme.background }}
                >
                  <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 600, color: theme.foreground }}>{label}</Text>
                </View>
              </View>
            )}
            <View
              style={{
                position: "absolute",
                left: x - radius,
                top: y - radius,
                width: radius * 2,
                height: radius * 2,
                borderRadius: radius,
                borderWidth: px(5),
                borderColor: "#ffffff",
                backgroundColor: theme.accent,
                boxShadow: `0 ${px(8)}px ${px(22)}px rgba(0, 0, 0, 0.4)`,
                alignItems: "center",
                justifyContent: "center",
                opacity: ramp(frame(), at, 4),
                transform: `scale(${pop()})`,
              }}
            >
              <Text style={{ fontFamily: theme.fontFamily, fontSize: px(40), fontWeight: 800, color: ink }}>{String(index + 1)}</Text>
            </View>
          </View>
        );
      })}
    </View>
  );
}
