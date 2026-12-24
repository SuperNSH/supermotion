import { Text, View } from "nsh";
import { Captions, contrastRatio, toBlockTheme, useTheme, useUnit, useVideoConfig, type BlockTheme, type CaptionPlacement, type CaptionWord } from "supermotion";

export type CaptionOneWordProps = { words: CaptionWord[]; theme?: Partial<BlockTheme>; placement?: CaptionPlacement };

export function CaptionOneWord(props: CaptionOneWordProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const base = toBlockTheme(useTheme());
  const accent = contrastRatio(base.accent, "#000000") >= 5 ? base.accent : "#facc15";
  const theme = { ...base, accent, ...props.theme };
  if (!Array.isArray(props.words) || props.words.length === 0) throw new Error("CaptionOneWord: words must be a non-empty array");
  const sizeOf = (text: string): number => Math.min(px(200), Math.floor((video.width * 0.82) / (Math.max(1, [...text].length) * 0.68)));
  return (
    <Captions
      words={props.words}
      preset="bold"
      maxWords={1}
      placement={props.placement ?? "center"}
      renderWord={(word, state) => (
        <View style={{ transform: `scale(${0.7 + 0.3 * (1 - (1 - Math.min(1, Math.max(0, state.elapsedMs() / 160))) ** 3)})` }}>
          <Text
            style={{
              fontFamily: theme.fontFamily,
              fontSize: sizeOf(word.text),
              fontWeight: 900,
              lineHeight: Math.round(sizeOf(word.text) * 1.2),
              textTransform: "uppercase",
              color: theme.accent,
              textShadow: `0 ${px(8)}px ${px(28)}px rgba(0, 0, 0, 0.9)`,
            }}
          >
            {word.text}
          </Text>
        </View>
      )}
    />
  );
}
