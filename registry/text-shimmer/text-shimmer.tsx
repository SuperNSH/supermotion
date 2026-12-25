import { Text, View } from "nsh";
import { interpolate, TextAnimator, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHARS = 24;

export type TextShimmerProps = {
  text: string;
  everyFrames?: number;
  backdrop?: boolean;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`TextShimmer: ${prop} must be a string of 1 to ${max} characters`);
  }
  if (/[\r\n\u2028\u2029]/.test(value)) throw new Error(`TextShimmer: ${prop} must be a single line`);
  return value;
}

function presence(frame: number, duration: number | undefined): number {
  const enter = interpolate(frame, [0, 10], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (duration === undefined) return enter;
  return enter * interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function TextShimmer(props: TextShimmerProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const text = textOf("text", props.text, MAX_CHARS);
  const every = props.everyFrames ?? 45;
  if (!Number.isInteger(every) || every < 12) throw new Error(`TextShimmer: everyFrames must be a whole number of at least 12, got ${every}`);
  const font = { fontFamily: theme.fontFamily, fontSize: px(180), fontWeight: 900 };
  const measured = useMeasureText({ text, ...font });
  const fit = (): number => Math.min(1, (video.width - 2 * px(90)) / (measured().width + font.fontSize));
  const light = (index: number, total: number, at: number): number => {
    if (at < 8) return 0;
    const progress = ((at - 8) % every) / (every * 0.75);
    return Math.min(1, Math.max(0, 1.5 - Math.abs(index + 0.5 - (progress * (total + 6) - 3)) / 2));
  };
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        alignItems: "center",
        justifyContent: "center",
        backgroundColor: props.backdrop ? theme.background : "transparent",
      }}
    >
      <View
        style={{
          position: "absolute",
          left: (video.width - measured().width) / 2,
          top: (video.height - measured().height) / 2,
          opacity: presence(frame(), props.durationInFrames),
          transform: `scale(${fit()})`,
        }}
      >
        <TextAnimator selectors={[light]} change={{ color: theme.accent }} color={theme.foreground} {...font}>
          {text}
        </TextAnimator>
      </View>
    </View>
  );
}
