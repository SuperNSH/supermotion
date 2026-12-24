import { Text, View } from "nsh";
import { Captions, contrastRatio, spring, toBlockTheme, useTheme, useUnit, useVideoConfig, type BlockTheme, type CaptionPlacement, type CaptionWord } from "supermotion";

const VARIANTS = ["pop", "drop", "rise", "stamp"] as const;

export type CaptionBounceProps = {
  words: CaptionWord[];
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  placement?: CaptionPlacement;
};

export function CaptionBounce(props: CaptionBounceProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const base = toBlockTheme(useTheme());
  const accent = contrastRatio(base.accent, "#000000") >= 5 ? base.accent : "#facc15";
  const theme = { ...base, accent, foreground: "#ffffff", ...props.theme };
  if (!Array.isArray(props.words) || props.words.length === 0) throw new Error("CaptionBounce: words must be a non-empty array");
  const variant = props.variant ?? "pop";
  if (!VARIANTS.includes(variant)) throw new Error(`CaptionBounce: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const size = px(72);
  const landed = (elapsedMs: number): number =>
    spring({
      frame: Math.max(0, (elapsedMs * video.fps) / 1000),
      fps: video.fps,
      config: variant === "stamp" ? { damping: 26, stiffness: 320, mass: 0.6 } : { damping: 11, stiffness: 190, mass: 0.6 },
    });
  const move = (t: number): string => {
    if (variant === "drop") return `translateY(${(t - 1) * px(110)}px)`;
    if (variant === "rise") return `translateY(${(1 - t) * px(80)}px)`;
    if (variant === "stamp") return `scale(${2.2 - 1.2 * t}) rotate(${(1 - t) * -12}deg)`;
    return `scale(${0.3 + 0.7 * t})`;
  };
  return (
    <Captions
      words={props.words}
      preset="bold"
      placement={props.placement}
      renderWord={(word, state) => (
        <View
          style={{
            paddingHorizontal: px(6),
            opacity: state.upcoming() ? 0 : Math.min(1, Math.max(0, state.elapsedMs() / 90)),
            transform: move(landed(state.elapsedMs())),
          }}
        >
          <Text
            style={{
              fontFamily: theme.fontFamily,
              fontSize: size,
              fontWeight: 900,
              lineHeight: Math.round(size * 1.2),
              color: state.active() ? theme.accent : theme.foreground,
              textShadow: `0 ${px(5)}px ${px(16)}px rgba(0, 0, 0, 0.9)`,
            }}
          >
            {word.text}
          </Text>
        </View>
      )}
    />
  );
}
