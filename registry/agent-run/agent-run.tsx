import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_STEPS = 6;

export type AgentRunProps = {
  steps: { label: string; detail?: string }[];
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`AgentRun: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function AgentRun(props: AgentRunProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.steps) || props.steps.length === 0 || props.steps.length > MAX_STEPS) {
    throw new Error(`AgentRun: steps must list 1 to ${MAX_STEPS} steps`);
  }
  const steps = props.steps.map((step, index) => ({
    label: textOf(`steps[${index}].label`, step.label, 48),
    detail: step.detail === undefined ? undefined : textOf(`steps[${index}].detail`, step.detail, 64),
  }));
  const title = textOf("title", props.title ?? "Running task", 40);
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(36, (total * 0.8 - 8) / steps.length);
  const startOf = (index: number): number => 8 + index * each;
  const running = (index: number): boolean => frame() >= startOf(index) && frame() < startOf(index + 1);
  const done = (index: number): boolean => frame() >= startOf(index + 1);
  const count = (): number => steps.filter((_, index) => done(index)).length;
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  const width = Math.min(video.width - px(120), px(1000));
  const inner = width - px(92);
  const heading = useMeasureText({ text: title, fontFamily: theme.fontFamily, fontSize: px(46), fontWeight: 800, maxWidth: inner - px(110) });
  const texts = steps.map((step) => ({
    label: useMeasureText({ text: step.label, fontFamily: theme.fontFamily, fontSize: px(38), fontWeight: 600, maxWidth: inner - px(84) }),
    detail: step.detail === undefined ? undefined : useMeasureText({ text: step.detail, fontFamily: theme.fontFamily, fontSize: px(28), fontWeight: 500, maxWidth: inner - px(84) }),
  }));
  const fit = (): number => {
    const rows = texts.reduce((sum, row) => {
      const detail = row.detail === undefined ? 0 : px(4) + row.detail().height;
      return sum + Math.max(px(56), row.label().height + detail) + px(42);
    }, 0);
    return Math.min(1, (video.height - px(60)) / (px(110) + heading().height + rows));
  };
  const mark = { position: "absolute", left: 0, top: 0, width: px(56), height: px(56), borderRadius: px(28) } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center" }}>
      <View
        style={{
          width,
          gap: px(14),
          padding: px(44),
          borderRadius: px(40),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(30)}px ${px(80)}px rgba(0, 0, 0, 0.35)`,
          opacity: ramp(frame(), 0, 10) * leave(frame(), props.durationInFrames),
          transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(50)}px) scale(${fit()})`,
        }}
      >
        <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center", paddingBottom: px(18) }}>
          <View style={{ flexShrink: 1 }}>
            <Text style={{ ...font, fontSize: px(46), fontWeight: 800 }}>{title}</Text>
          </View>
          <Text style={{ ...font, fontSize: px(32), fontWeight: 600, opacity: 0.6 }}>{`${count()}/${steps.length}`}</Text>
        </View>
        {steps.map((step, index) => (
          <View style={{ flexDirection: "row", alignItems: "center", gap: px(28), paddingVertical: px(14) }}>
            <View style={{ width: px(56), height: px(56) }}>
              <View style={{ ...mark, borderWidth: px(4), borderColor: "rgba(127, 127, 127, 0.45)" }} />
              <View style={{ ...mark, borderWidth: px(6), borderColor: theme.accent, opacity: running(index) ? 1 : 0 }} />
              <View
                style={{
                  ...mark,
                  alignItems: "center",
                  justifyContent: "center",
                  backgroundColor: theme.accent,
                  opacity: done(index) ? 1 : 0,
                  transform: `scale(${0.6 + 0.4 * ramp(frame(), startOf(index + 1), 8)})`,
                }}
              >
                <Icon path="M5 12.5l4.5 4.5L19 7.5" size={34} strokeWidth={3} color={theme.background} />
              </View>
              <View
                style={{
                  position: "absolute",
                  left: px(18),
                  top: px(18),
                  width: px(20),
                  height: px(20),
                  borderRadius: px(10),
                  backgroundColor: theme.accent,
                  opacity: running(index) ? 0.55 + 0.45 * Math.cos((frame() - startOf(index)) / 3) : 0,
                }}
              />
            </View>
            <View style={{ flexShrink: 1, gap: px(4), opacity: frame() >= startOf(index) ? 1 : 0.4 }}>
              <Text style={{ ...font, fontSize: px(38), fontWeight: 600 }}>{step.label}</Text>
              {step.detail === undefined ? null : (
                <Text style={{ ...font, fontSize: px(28), fontWeight: 500, opacity: 0.6 }}>{step.detail}</Text>
              )}
            </View>
          </View>
        ))}
      </View>
    </View>
  );
}
