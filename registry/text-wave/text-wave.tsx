import { View } from "nsh";
import { interpolate, TextAnimator, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHARS = 24;
const VARIANTS = ["wave", "warp"] as const;

export type TextWaveProps = {
  text: string;
  variant?: (typeof VARIANTS)[number];
  periodFrames?: number;
  backdrop?: boolean;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`TextWave: ${prop} must be a string of 1 to ${max} characters`);
  }
  if (/[\r\n\u2028\u2029]/.test(value)) throw new Error(`TextWave: ${prop} must be a single line`);
  return value;
}

function presence(frame: number, duration: number | undefined): number {
  const enter = interpolate(frame, [0, 10], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (duration === undefined) return enter;
  return enter * interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function TextWave(props: TextWaveProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const text = textOf("text", props.text, MAX_CHARS);
  const variant = props.variant ?? "wave";
  if (!VARIANTS.includes(variant)) throw new Error(`TextWave: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const period = props.periodFrames ?? 30;
  if (!Number.isInteger(period) || period < 2) throw new Error(`TextWave: periodFrames must be a whole number of at least 2, got ${period}`);
  const size = px(180);
  const letterSpacing = variant === "warp" ? size * 0.14 : 0;
  const font = { fontFamily: theme.fontFamily, fontSize: size, fontWeight: 900, letterSpacing };
  const measured = useMeasureText({ text, ...font });
  const fit = (): number => Math.min(1, (video.width - 2 * px(90)) / (measured().width + size));
  const crest = (index: number, _total: number, at: number): number =>
    (1 + Math.sin((at / period) * 2 * Math.PI - index * 0.7)) / 2;
  const lift = variant === "wave" ? size * 0.5 : size * 0.15;
  const change = variant === "wave" ? { y: -lift } : { y: -lift, x: size * 0.22 };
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
          translate: [0, (lift * fit()) / 2],
        }}
      >
        <TextAnimator selectors={[crest]} change={change} color={theme.accent} {...font}>
          {text}
        </TextAnimator>
      </View>
    </View>
  );
}
