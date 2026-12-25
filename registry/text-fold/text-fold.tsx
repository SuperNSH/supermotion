import { Text, View } from "nsh";
import { Easing, interpolate, measureTextUnits, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHARS = 24;

export type TextFoldProps = {
  text: string;
  stagger?: number;
  backdrop?: boolean;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`TextFold: ${prop} must be a string of 1 to ${max} characters`);
  }
  if (/[\r\n\u2028\u2029]/.test(value)) throw new Error(`TextFold: ${prop} must be a single line`);
  return value;
}

function presence(frame: number, duration: number | undefined): number {
  const enter = interpolate(frame, [0, 10], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (duration === undefined) return enter;
  return enter * interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function TextFold(props: TextFoldProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const text = textOf("text", props.text, MAX_CHARS);
  const stagger = props.stagger ?? 2;
  if (!Number.isFinite(stagger) || stagger < 0) throw new Error(`TextFold: stagger must be a number from 0, got ${stagger}`);
  const size = px(180);
  const font = { fontFamily: theme.fontFamily, fontSize: size, fontWeight: 900 };
  const measured = useMeasureText({ text, ...font });
  const layout = measureTextUnits("TextFold", font, text, "char");
  const fit = (): number => Math.min(1, (video.width - 2 * px(90)) / (measured().width + size));
  const open = (index: number): number =>
    interpolate(frame(), [2 + index * stagger, 18 + index * stagger], [0, 1], {
      easing: Easing.out(Easing.back(1.6)),
      extrapolateLeft: "clamp",
      extrapolateRight: "clamp",
    });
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
          left: (video.width - layout().width) / 2,
          top: (video.height - layout().height) / 2,
          width: layout().width,
          height: layout().height,
          opacity: presence(frame(), props.durationInFrames),
          transform: `scale(${fit()})`,
        }}
      >
        {layout().units.map((unit, index) => (
          <Text
            style={{
              position: "absolute",
              left: unit.x,
              top: unit.y,
              width: unit.width + size,
              height: unit.height,
              numberOfLines: 1,
              ...font,
              color: theme.accent,
              opacity: Math.min(1, Math.max(0, open(index) * 3)),
              transformOrigin: `${unit.width / 2}px 0px`,
              transform: `perspective(${size * 5}px) rotateX(${(open(index) - 1) * 90}deg)`,
            }}
          >
            {unit.text}
          </Text>
        ))}
      </View>
    </View>
  );
}
