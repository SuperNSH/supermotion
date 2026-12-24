import { Text, View } from "nsh";
import { Captions, readableInk, toBlockTheme, useTheme, useUnit, type BlockTheme, type CaptionPlacement, type CaptionWord } from "supermotion";

const VARIANTS = ["box", "marker", "underline"] as const;

export type CaptionBoxProps = {
  words: CaptionWord[];
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  placement?: CaptionPlacement;
};

export function CaptionBox(props: CaptionBoxProps) {
  const px = useUnit();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), foreground: "#ffffff", ...props.theme };
  if (!Array.isArray(props.words) || props.words.length === 0) throw new Error("CaptionBox: words must be a non-empty array");
  const variant = props.variant ?? "box";
  if (!VARIANTS.includes(variant)) throw new Error(`CaptionBox: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const ink = readableInk(theme.accent, style);
  const size = px(64);
  return (
    <Captions
      words={props.words}
      preset="bold"
      placement={props.placement}
      renderWord={(word, state) => (
        <View style={{ paddingHorizontal: px(14), paddingVertical: px(6) }}>
          <View
            style={{
              position: "absolute",
              left: 0,
              bottom: variant === "underline" ? 0 : variant === "marker" ? px(10) : 0,
              top: variant === "underline" ? size + px(16) : variant === "marker" ? px(40) : 0,
              width: `${variant === "box" ? 100 : variant === "marker" ? Math.min(1, Math.max(0, state.elapsedMs() / 180)) * 100 : state.progress() * 100}%`,
              borderRadius: variant === "box" ? px(14) : px(4),
              backgroundColor: theme.accent,
              opacity: (variant === "marker" ? !state.upcoming() : state.active()) ? 1 : 0,
            }}
          />
          <Text
            style={{
              fontFamily: theme.fontFamily,
              fontSize: size,
              fontWeight: "bold",
              lineHeight: Math.round(size * 1.2),
              color: variant === "box" && state.active() ? ink : theme.foreground,
              textShadow: variant === "box" && state.active() ? "none" : `0 ${px(4)}px ${px(14)}px rgba(0, 0, 0, 0.85)`,
            }}
          >
            {word.text}
          </Text>
        </View>
      )}
    />
  );
}
