import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_WORDS = 8;
const MAX_CHARS = 16;
const PROBE = 100;
const LEADING = 1.02;

export type KineticStackProps = {
  words: string[];
  everyFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`KineticStack: ${prop} must be a string of 1 to ${max} characters`);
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

export function KineticStack(props: KineticStackProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.words) || props.words.length === 0 || props.words.length > MAX_WORDS) {
    throw new Error(`KineticStack: words must list 1 to ${MAX_WORDS} words`);
  }
  const words = props.words.map((word, index) => {
    const text = textOf(`words[${index}]`, word, MAX_CHARS);
    if (/[\r\n\u2028\u2029]/.test(text)) throw new Error(`KineticStack: words[${index}] must be a single line`);
    return text.toUpperCase();
  });
  const every = props.everyFrames ?? 12;
  if (!Number.isInteger(every) || every < 1) throw new Error(`KineticStack: everyFrames must be a whole number of at least 1, got ${every}`);
  const measured = useMeasureText({ text: words.join("\n"), fontFamily: theme.fontFamily, fontSize: PROBE, fontWeight: 900 });
  const column = Math.min(video.width - 2 * px(90), px(1100));
  const sizes = (): number[] => {
    const lines = measured().lines;
    const fitted = words.map((_, index) => Math.min(px(360), (PROBE * column * 0.97) / lines[index].width));
    const total = fitted.reduce((sum, size) => sum + size * LEADING, 0);
    const shrink = Math.min(1, (video.height * 0.82) / total);
    return fitted.map((size) => Math.floor(size * shrink));
  };
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        alignItems: "center",
        justifyContent: "center",
        backgroundColor: theme.background,
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      {words.map((word, index) => {
        const enter = () => ramp(frame(), 2 + index * every, 9);
        const side = index % 2 === 0 ? -1 : 1;
        return (
          <Text
            style={{
              width: video.width,
              textAlign: "center",
              fontFamily: theme.fontFamily,
              fontWeight: 900,
              fontSize: sizes()[index],
              lineHeight: Math.round(sizes()[index] * LEADING),
              color: index % 2 === 0 ? theme.foreground : theme.accent,
              opacity: enter(),
              transform: `translateX(${side * (1 - enter()) * px(220)}px) scale(${1.25 - 0.25 * enter()})`,
            }}
          >
            {word}
          </Text>
        );
      })}
    </View>
  );
}
