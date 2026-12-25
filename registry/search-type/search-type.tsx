import { Text, View } from "nsh";
import { Easing, Icon, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_RESULTS = 5;

export type SearchTypeProps = {
  query: string;
  results: { title: string; detail?: string }[];
  placeholder?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`SearchType: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function SearchType(props: SearchTypeProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const query = textOf("query", props.query, 40);
  const placeholder = textOf("placeholder", props.placeholder ?? "Search", 40);
  if (!Array.isArray(props.results) || props.results.length === 0 || props.results.length > MAX_RESULTS) {
    throw new Error(`SearchType: results must list 1 to ${MAX_RESULTS} results`);
  }
  const results = props.results.map((result, index) => ({
    title: textOf(`results[${index}].title`, result.title, 36),
    detail: result.detail === undefined ? undefined : textOf(`results[${index}].detail`, result.detail, 44),
  }));
  const total = props.durationInFrames ?? video.durationInFrames;
  const letters = Array.from(query);
  const typing = Math.min(total * 0.3, letters.length * 2.5);
  const first = 8 + typing * 0.5;
  const each = Math.min(7, (total * 0.35) / results.length);
  const typed = (): string => letters.slice(0, Math.floor(interpolate(frame(), [8, 8 + typing], [0, letters.length], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }))).join("");
  const caret = (): boolean => frame() < 8 + typing || Math.floor(frame() / 15) % 2 === 0;
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  const width = Math.min(video.width - px(120), px(1080));
  const row = px(128);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View style={{ width, gap: px(24) }}>
        <View
          style={{
            height: px(128),
            flexDirection: "row",
            alignItems: "center",
            gap: px(28),
            paddingHorizontal: px(44),
            borderRadius: px(64),
            borderWidth: px(4),
            borderColor: theme.accent,
            backgroundColor: theme.background,
            boxShadow: `0 ${px(22)}px ${px(60)}px rgba(0, 0, 0, 0.35)`,
            opacity: ramp(frame(), 0, 10),
            transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(40)}px)`,
          }}
        >
          <Icon path="M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l5 5" size={52} strokeWidth={2.2} color={theme.accent} />
          <View style={{ flexShrink: 1, flexDirection: "row", alignItems: "center", gap: px(4) }}>
            <Text style={{ ...font, fontSize: px(46), fontWeight: 500, opacity: typed() === "" ? 0.45 : 1 }}>
              {typed() === "" ? placeholder : typed()}
            </Text>
            <View style={{ width: px(4), height: px(56), backgroundColor: theme.accent, opacity: caret() ? 1 : 0 }} />
          </View>
        </View>
        <View
          style={{
            height: results.length * row + px(32),
            padding: px(16),
            borderRadius: px(44),
            borderWidth: px(2),
            borderColor: "rgba(127, 127, 127, 0.3)",
            backgroundColor: theme.background,
            boxShadow: `0 ${px(22)}px ${px(60)}px rgba(0, 0, 0, 0.35)`,
            opacity: ramp(frame(), first - 4, 10),
          }}
        >
          {results.map((result, index) => (
            <View
              style={{
                height: row,
                justifyContent: "center",
                gap: px(4),
                paddingHorizontal: px(32),
                borderRadius: px(30),
                backgroundColor: index === 0 ? "rgba(127, 127, 127, 0.18)" : "rgba(0, 0, 0, 0)",
                opacity: ramp(frame(), first + index * each, 8),
                transform: `translateY(${(1 - ramp(frame(), first + index * each, 12)) * px(28)}px)`,
              }}
            >
              <Text style={{ ...font, fontSize: px(40), fontWeight: 700 }}>{result.title}</Text>
              {result.detail === undefined ? null : <Text style={{ ...font, fontSize: px(28), opacity: 0.66 }}>{result.detail}</Text>}
            </View>
          ))}
        </View>
      </View>
    </View>
  );
}
