import { Text, View } from "nsh";
import { Captions, readableInk, useTheme, useUnit, type BlockTheme, type CaptionPlacement, type CaptionWord } from "supermotion";

const MAX_SPEAKERS = 8;

export type CaptionSpeakerProps = {
  words: CaptionWord[];
  names?: Record<string, string>;
  theme?: Partial<BlockTheme>;
  placement?: CaptionPlacement;
};

function oneAtATime(words: CaptionWord[]): CaptionWord[] {
  const sorted = [...words].sort((a, b) => a.startMs - b.startMs);
  return sorted.map((word, at) => ({ ...word, endMs: Math.min(word.endMs, sorted[at + 1]?.startMs ?? word.endMs) }));
}

function turnsOf(words: CaptionWord[]): CaptionWord[][] {
  const turns: CaptionWord[][] = [];
  for (const word of oneAtATime(words)) {
    const turn = turns[turns.length - 1];
    if (turn !== undefined && turn[0].speaker === word.speaker) turn.push(word);
    else turns.push([word]);
  }
  return turns;
}

export function CaptionSpeaker(props: CaptionSpeakerProps) {
  const px = useUnit();
  const style = useTheme();
  if (!Array.isArray(props.words) || props.words.length === 0) throw new Error("CaptionSpeaker: words must be a non-empty array");
  const speakers: string[] = [];
  for (const word of props.words) {
    if (word.speaker === undefined) throw new Error(`CaptionSpeaker: the word "${word.text}" has no speaker`);
    if (!speakers.includes(word.speaker)) speakers.push(word.speaker);
  }
  if (speakers.length > MAX_SPEAKERS) throw new Error(`CaptionSpeaker: at most ${MAX_SPEAKERS} speakers, got ${speakers.length}`);
  const colorOf = (speaker: string): string => {
    const at = speakers.indexOf(speaker);
    if (at === 0 && props.theme?.accent !== undefined) return props.theme.accent;
    return style.palette.series[at % style.palette.series.length];
  };
  const fontFamily = props.theme?.fontFamily ?? style.typography.displayFamily;
  const size = px(64);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0 }}>
      {turnsOf(props.words).map((turn) => {
        const speaker = turn[0].speaker ?? "";
        const color = colorOf(speaker);
        return (
          <Captions
            words={turn}
            preset="bold"
            placement={props.placement}
            renderWord={(word, state) => (
              <View
                style={{
                  paddingHorizontal: px(12),
                  paddingVertical: px(4),
                  borderRadius: px(12),
                  backgroundColor: state.active() ? color : "rgba(0, 0, 0, 0)",
                }}
              >
                <View
                  style={{
                    position: "absolute",
                    left: 0,
                    bottom: size + px(30),
                    display: state.index === 0 ? "flex" : "none",
                    paddingHorizontal: px(18),
                    paddingVertical: px(6),
                    borderRadius: px(40),
                    backgroundColor: color,
                  }}
                >
                  <Text style={{ fontFamily, fontSize: px(30), fontWeight: 700, color: readableInk(color, style) }}>
                    {props.names?.[speaker] ?? speaker}
                  </Text>
                </View>
                <Text
                  style={{
                    fontFamily,
                    fontSize: size,
                    fontWeight: "bold",
                    lineHeight: Math.round(size * 1.2),
                    color: state.active() ? readableInk(color, style) : (props.theme?.foreground ?? "#ffffff"),
                    textShadow: state.active() ? "none" : `0 ${px(4)}px ${px(14)}px rgba(0, 0, 0, 0.85)`,
                  }}
                >
                  {word.text}
                </Text>
              </View>
            )}
          />
        );
      })}
    </View>
  );
}
