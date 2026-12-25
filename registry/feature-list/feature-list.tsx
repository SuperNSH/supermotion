import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_FEATURES = 5;
const CHECK = "M5 12.5l4.5 4.5L19 7.5";

export type FeatureListProps = {
  features: { title: string; line?: string; icon?: string }[];
  heading?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`FeatureList: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function FeatureList(props: FeatureListProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.features) || props.features.length === 0 || props.features.length > MAX_FEATURES) {
    throw new Error(`FeatureList: features must list 1 to ${MAX_FEATURES} features`);
  }
  const features = props.features.map((feature, index) => ({
    title: textOf(`features[${index}].title`, feature.title, 40),
    line: feature.line === undefined ? undefined : textOf(`features[${index}].line`, feature.line, 90),
    icon: feature.icon === undefined ? CHECK : textOf(`features[${index}].icon`, feature.icon, 2000),
  }));
  const heading = props.heading === undefined ? undefined : textOf("heading", props.heading, 60);
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(14, (total * 0.6) / features.length);
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  const width = Math.min(video.width - px(120), px(1040));
  const inner = width - px(104);
  const top = heading === undefined ? undefined : useMeasureText({ text: heading, fontFamily: theme.fontFamily, fontSize: px(58), fontWeight: 800, maxWidth: inner });
  const texts = features.map((feature) => ({
    title: useMeasureText({ text: feature.title, fontFamily: theme.fontFamily, fontSize: px(42), fontWeight: 700, maxWidth: inner - px(138) }),
    line: feature.line === undefined ? undefined : useMeasureText({ text: feature.line, fontFamily: theme.fontFamily, fontSize: px(30), fontWeight: 500, maxWidth: inner - px(138) }),
  }));
  const fit = (): number => {
    const rows = texts.reduce((sum, row) => {
      const line = row.line === undefined ? 0 : px(6) + row.line().height;
      return sum + Math.max(px(104), row.title().height + line);
    }, 0);
    const gaps = px(34) * (features.length - (top === undefined ? 1 : 0));
    return Math.min(1, (video.height - px(60)) / (px(104) + (top === undefined ? 0 : top().height) + gaps + rows));
  };
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View
        style={{
          width,
          gap: px(34),
          padding: px(52),
          borderRadius: px(40),
          backgroundColor: theme.background,
          opacity: ramp(frame(), 0, 10),
          transform: `scale(${fit()})`,
        }}
      >
        {heading === undefined ? null : <Text style={{ ...font, fontSize: px(58), fontWeight: 800 }}>{heading}</Text>}
        {features.map((feature, index) => {
          const at = 6 + index * each;
          return (
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                gap: px(34),
                opacity: ramp(frame(), at, 10),
                transform: `translateX(${(1 - ramp(frame(), at, 16)) * px(70)}px)`,
              }}
            >
              <View style={{ width: px(104), height: px(104), borderRadius: px(28), alignItems: "center", justifyContent: "center", backgroundColor: theme.accent }}>
                <Icon path={feature.icon} size={58} strokeWidth={2.2} color={theme.background} />
              </View>
              <View style={{ flexGrow: 1, flexShrink: 1, gap: px(6) }}>
                <Text style={{ ...font, fontSize: px(42), fontWeight: 700 }}>{feature.title}</Text>
                {feature.line === undefined ? null : (
                  <Text style={{ ...font, fontSize: px(30), fontWeight: 500, opacity: 0.68 }}>{feature.line}</Text>
                )}
              </View>
            </View>
          );
        })}
      </View>
    </View>
  );
}
