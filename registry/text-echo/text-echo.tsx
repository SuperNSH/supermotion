import { View } from "nsh";
import { Easing, interpolate, OutlineText, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHARS = 14;
const MAX_COPIES = 5;
const SPREAD = 0.42;

export type TextEchoProps = {
  text: string;
  copies?: number;
  backdrop?: boolean;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`TextEcho: ${prop} must be a string of 1 to ${max} characters`);
  }
  if (/[\r\n\u2028\u2029]/.test(value)) throw new Error(`TextEcho: ${prop} must be a single line`);
  return value;
}

function presence(frame: number, duration: number | undefined): number {
  const enter = interpolate(frame, [0, 10], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (duration === undefined) return enter;
  return enter * interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function TextEcho(props: TextEchoProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const text = textOf("text", props.text, MAX_CHARS);
  const copies = props.copies ?? 3;
  if (!Number.isInteger(copies) || copies < 1 || copies > MAX_COPIES) {
    throw new Error(`TextEcho: copies must be a whole number from 1 to ${MAX_COPIES}, got ${copies}`);
  }
  const size = px(240);
  const font = { fontFamily: theme.fontFamily, fontSize: size, fontWeight: 900 };
  const measured = useMeasureText({ text, ...font });
  const tall = (): number => measured().height + 2 * copies * size * SPREAD;
  const fit = (): number =>
    Math.min(1, ((video.width - 2 * px(90)) * 0.98) / measured().width, (video.height * 0.86) / tall());
  const open = (copy: number): number =>
    interpolate(frame(), [6 + copy * 3, 20 + copy * 3], [0, 1], {
      easing: Easing.out(Easing.cubic),
      extrapolateLeft: "clamp",
      extrapolateRight: "clamp",
    });
  const echoes = Array.from({ length: copies }, (_, at) => copies - at).flatMap((copy) => [
    { copy, side: -1 },
    { copy, side: 1 },
  ]);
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
        {echoes.map(({ copy, side }) => (
          <View
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              opacity: open(copy) * (1 - (copy - 1) / copies),
              translate: [0, side * copy * size * SPREAD * open(copy)],
            }}
          >
            <OutlineText color={theme.background} strokeColor={theme.accent} strokeWidth={px(4)} {...font}>
              {text}
            </OutlineText>
          </View>
        ))}
        <OutlineText color={theme.foreground} strokeColor={theme.background} strokeWidth={px(8)} {...font}>
          {text}
        </OutlineText>
      </View>
    </View>
  );
}
