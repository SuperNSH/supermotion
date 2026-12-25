import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_SIDE = 30;
const MAX_WORD = 16;
const PROBE = 100;
const TURN = 10;

export type TextSwapProps = {
  words: string[];
  before?: string;
  after?: string;
  everyFrames?: number;
  backdrop?: boolean;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`TextSwap: ${prop} must be a string of 1 to ${max} characters`);
  }
  if (/[\r\n\u2028\u2029]/.test(value)) throw new Error(`TextSwap: ${prop} must be a single line`);
  return value;
}

function presence(frame: number, duration: number | undefined): number {
  const enter = interpolate(frame, [0, 10], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  if (duration === undefined) return enter;
  return enter * interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function TextSwap(props: TextSwapProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.words) || props.words.length < 2 || props.words.length > 6) {
    throw new Error("TextSwap: words must list 2 to 6 words");
  }
  const words = props.words.map((word, index) => textOf(`words[${index}]`, word, MAX_WORD));
  const before = props.before === undefined ? "" : textOf("before", props.before, MAX_SIDE);
  const after = props.after === undefined ? "" : textOf("after", props.after, MAX_SIDE);
  const every = props.everyFrames ?? 30;
  if (!Number.isInteger(every) || every < TURN) throw new Error(`TextSwap: everyFrames must be a whole number of at least ${TURN}, got ${every}`);
  const font = { fontFamily: theme.fontFamily, fontSize: PROBE, fontWeight: 800 };
  const measured = useMeasureText({ text: [...words, before, after].join("\n"), ...font });
  const widthOf = (index: number): number => measured().lines[index].width;
  const widest = (): number => Math.max(...words.map((_, index) => widthOf(index)));
  const column = video.width - 2 * px(90);
  const sides = [before, after].filter((side) => side !== "").length;
  const row = (): number =>
    widest() + (before === "" ? 0 : widthOf(words.length)) + (after === "" ? 0 : widthOf(words.length + 1)) + sides * PROBE * 0.28;
  const stacked = (): boolean => column / row() < px(110) / PROBE;
  const size = (): number => {
    const across = stacked() ? Math.max(widest(), widthOf(words.length), widthOf(words.length + 1)) : row();
    return Math.floor(Math.min(px(150), (PROBE * column * 0.97) / across));
  };
  const step = (): number => Math.floor(frame() / every);
  const turned = (): number =>
    step() === 0
      ? 1
      : interpolate(frame() - step() * every, [0, TURN], [0, 1], { easing: Easing.inOut(Easing.cubic), extrapolateRight: "clamp" });
  const current = (): number => step() % words.length;
  const previous = (): number => (step() + words.length - 1) % words.length;
  const line = (): number => Math.round(size() * 1.25);
  const slot = (): number => {
    if (stacked()) return (widest() * size()) / PROBE + size() * 0.2;
    return ((widthOf(previous()) * (1 - turned()) + widthOf(current()) * turned()) * size()) / PROBE;
  };
  const type = (color: string) => ({
    fontFamily: theme.fontFamily,
    fontWeight: 800,
    fontSize: size(),
    lineHeight: line(),
    numberOfLines: 1,
    color,
  });
  const rolling = (offset: number, index: number) => ({
    ...type(theme.accent),
    transform: `scale(${Math.min(1, slot() / ((widthOf(index) * size()) / PROBE))})`,
    position: "absolute" as const,
    left: (slot() - (widest() * size()) / PROBE) / 2 - size() / 2,
    top: offset * line(),
    width: (widest() * size()) / PROBE + size(),
    textAlign: "center" as const,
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
          flexDirection: stacked() ? "column" : "row",
          alignItems: "center",
          gap: stacked() ? 0 : size() * 0.28,
          opacity: presence(frame(), props.durationInFrames),
        }}
      >
        {before === "" ? null : <Text style={type(theme.foreground)}>{before}</Text>}
        <View style={{ width: slot(), height: line(), overflow: "hidden" }}>
          <Text style={{ ...rolling(-turned(), previous()), opacity: 1 - turned() }}>{words[previous()]}</Text>
          <Text style={{ ...rolling(1 - turned(), current()), opacity: turned() }}>{words[current()]}</Text>
        </View>
        {after === "" ? null : <Text style={type(theme.foreground)}>{after}</Text>}
      </View>
    </View>
  );
}
