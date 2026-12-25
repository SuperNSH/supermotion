import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_CHAPTERS = 8;

export type ProgressChaptersProps = {
  chapters: { label: string; from: number }[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`ProgressChapters: ${prop} must be a non-empty string`);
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

export function ProgressChapters(props: ProgressChaptersProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.chapters) || props.chapters.length === 0 || props.chapters.length > MAX_CHAPTERS) {
    throw new Error(`ProgressChapters: chapters must list 1 to ${MAX_CHAPTERS} chapters`);
  }
  const total = props.durationInFrames ?? video.durationInFrames;
  const chapters = props.chapters.map((chapter, index) => {
    const after = index === 0 ? -1 : props.chapters[index - 1].from;
    const to = props.chapters[index + 1]?.from ?? total;
    if ((index === 0 && chapter.from !== 0) || !(chapter.from > after && chapter.from < total)) {
      throw new Error(`ProgressChapters: chapters[${index}].from must start at 0, increase and stay below ${total}`);
    }
    return { label: textOf(`chapters[${index}].label`, chapter.label), from: chapter.from, to };
  });
  const margin = px(64);
  const inset = px(28);
  const width = video.width - margin * 2 - inset * 2;
  const size = px(32);
  const named = chapters.every((chapter) => chapter.label.length * size * 0.6 <= ((chapter.to - chapter.from) / total) * width);
  const current = (): number => chapters.reduce((found, chapter, index) => (frame() >= chapter.from ? index : found), 0);
  const bottom = video.height > video.width ? Math.round(video.height * 0.12) : px(54);
  const text = { fontFamily: theme.fontFamily, fontSize: size, fontWeight: 700, color: "#ffffff" } as const;
  return (
    <View
      style={{
        position: "absolute",
        left: margin,
        bottom,
        width: video.width - margin * 2,
        gap: px(16),
        paddingHorizontal: inset,
        paddingVertical: px(22),
        borderRadius: px(24),
        backgroundColor: "rgba(10, 12, 18, 0.78)",
        opacity: ramp(frame(), 0, 10) * (props.durationInFrames === undefined ? 1 : leave(frame(), total)),
      }}
    >
      {named ? null : <Text style={text}>{`${current() + 1}/${chapters.length}  ${chapters[current()].label}`}</Text>}
      <View style={{ flexDirection: "row", gap: px(8), alignItems: "flex-end" }}>
        {chapters.map((chapter, index) => (
          <View style={{ flexGrow: chapter.to - chapter.from, flexShrink: 1, flexBasis: 0, gap: px(16) }}>
            {named ? <Text style={{ ...text, opacity: current() === index ? 1 : 0.6 }}>{chapter.label}</Text> : null}
            <View style={{ height: px(14), borderRadius: px(7), overflow: "hidden", backgroundColor: "rgba(255, 255, 255, 0.3)" }}>
              <View
                style={{
                  width: `${Math.min(1, Math.max(0, (frame() + 1 - chapter.from) / (chapter.to - chapter.from))) * 100}%`,
                  height: "100%",
                  backgroundColor: theme.accent,
                }}
              />
            </View>
          </View>
        ))}
      </View>
    </View>
  );
}
