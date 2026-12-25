import { Text, View } from "nsh";
import { Easing, Icon, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type AiChatProps = {
  prompt: string;
  answer: string;
  assistant?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`AiChat: ${prop} must be a non-empty string of at most ${max} characters`);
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

function ramp01(frame: number, start: number, length: number): number {
  return Math.min(1, Math.max(0, (frame - start) / Math.max(1, length)));
}

function leave(frame: number, duration: number | undefined): number {
  if (duration === undefined) return 1;
  return interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function AiChat(props: AiChatProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const prompt = textOf("prompt", props.prompt, 160);
  const answer = textOf("answer", props.answer, 420);
  const assistant = textOf("assistant", props.assistant ?? "Assistant", 30);
  const total = props.durationInFrames ?? video.durationInFrames;
  const letters = Array.from(prompt);
  const words = answer.split(" ");
  const typing = Math.min(total * 0.28, letters.length * 1.5);
  const sent = 8 + typing;
  const reply = sent + 8;
  const streaming = Math.min(total * 0.82 - reply, words.length * 3);
  const typed = (): string => letters.slice(0, Math.floor(ramp01(frame(), 6, typing) * letters.length)).join("");
  const streamed = (): string => words.slice(0, Math.ceil(ramp01(frame(), reply, streaming) * words.length)).join(" ");
  const text = { fontFamily: theme.fontFamily, fontSize: px(38), lineHeight: px(54), fontWeight: 500 } as const;
  const width = Math.min(video.width - px(120), px(1180));
  const inner = width - px(96);
  const measure = { fontFamily: theme.fontFamily, fontSize: px(38), lineHeight: px(54), fontWeight: 500 };
  const bubble = useMeasureText({ ...measure, text: prompt, maxWidth: inner * 0.82 - px(68) });
  const response = useMeasureText({ ...measure, text: answer, maxWidth: inner });
  const field = useMeasureText({ ...measure, text: `${prompt}|`, maxWidth: inner - px(144) });
  const fit = (): number => {
    const box = Math.max(px(68), field().height) + px(34);
    return Math.min(1, (video.height - px(60)) / (px(96 + 54 + 102 + 44) + bubble().height + response().height + box));
  };
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center" }}>
      <View
        style={{
          width,
          gap: px(34),
          padding: px(48),
          borderRadius: px(40),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(30)}px ${px(80)}px rgba(0, 0, 0, 0.35)`,
          opacity: ramp(frame(), 0, 10) * leave(frame(), props.durationInFrames),
          transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(50)}px) scale(${fit()})`,
        }}
      >
        <View style={{ flexDirection: "row", alignItems: "center", gap: px(18) }}>
          <View style={{ width: px(28), height: px(28), borderRadius: px(14), backgroundColor: theme.accent }} />
          <Text style={{ ...text, fontSize: px(32), fontWeight: 700, color: theme.foreground }}>{assistant}</Text>
        </View>
        <View
          style={{
            alignSelf: "flex-end",
            maxWidth: "82%",
            paddingHorizontal: px(34),
            paddingVertical: px(22),
            borderRadius: px(32),
            backgroundColor: "rgba(127, 127, 127, 0.18)",
            opacity: frame() >= sent ? 1 : 0,
          }}
        >
          <Text style={{ ...text, color: theme.foreground }}>{prompt}</Text>
        </View>
        <View>
          <Text style={{ ...text, color: theme.foreground, opacity: 0 }}>{answer}</Text>
          <View style={{ position: "absolute", left: 0, top: 0, right: 0 }}>
            <Text style={{ ...text, color: theme.foreground }}>{streamed()}</Text>
          </View>
        </View>
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: px(20),
            paddingLeft: px(34),
            paddingRight: px(16),
            paddingVertical: px(14),
            borderRadius: px(60),
            borderWidth: px(3),
            borderColor: theme.accent,
          }}
        >
          <View style={{ flexGrow: 1, flexShrink: 1 }}>
            <Text style={{ ...text, color: theme.foreground, opacity: frame() < sent && typed() !== "" ? 1 : 0.45 }}>
              {frame() < sent && typed() !== "" ? `${typed()}|` : "Ask anything"}
            </Text>
          </View>
          <View style={{ width: px(68), height: px(68), borderRadius: px(34), alignItems: "center", justifyContent: "center", backgroundColor: theme.accent }}>
            <Icon path="M12 19V5M6 11l6-6 6 6" size={40} strokeWidth={2.5} color={theme.background} />
          </View>
        </View>
      </View>
    </View>
  );
}
