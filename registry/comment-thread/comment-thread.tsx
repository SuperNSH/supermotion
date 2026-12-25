import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_REPLIES = 3;

export type CommentThreadProps = {
  comment: { author: string; text: string };
  replies: { author: string; text: string }[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`CommentThread: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function initials(name: string): string {
  const words = name.trim().split(/\s+/);
  return words.slice(0, 2).map((word) => Array.from(word)[0].toUpperCase()).join("");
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

export function CommentThread(props: CommentThreadProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.replies) || props.replies.length === 0 || props.replies.length > MAX_REPLIES) {
    throw new Error(`CommentThread: replies must list 1 to ${MAX_REPLIES} replies`);
  }
  const posts = [props.comment, ...props.replies].map((post, index) => {
    const prop = index === 0 ? "comment" : `replies[${index - 1}]`;
    return { author: textOf(`${prop}.author`, post?.author, 30), text: textOf(`${prop}.text`, post?.text, index === 0 ? 120 : 90) };
  });
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(36, (total * 0.65) / posts.length);
  const width = Math.min(video.width - px(120), px(video.height > video.width ? 940 : 1080));
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View style={{ width, gap: px(22) }}>
        {posts.map((post, index) => {
          const reply = index > 0;
          const at = 2 + index * each;
          return (
            <View
              style={{
                flexDirection: "row",
                gap: px(24),
                marginLeft: reply ? px(88) : 0,
                padding: px(30),
                borderRadius: px(32),
                borderWidth: px(2),
                borderColor: reply ? "rgba(127, 127, 127, 0.3)" : theme.accent,
                backgroundColor: theme.background,
                boxShadow: `0 ${px(16)}px ${px(40)}px rgba(0, 0, 0, 0.3)`,
                opacity: ramp(frame(), at, 8),
                transform: `translateY(${(1 - ramp(frame(), at, 14)) * px(44)}px)`,
              }}
            >
              <View style={{ width: px(reply ? 68 : 84), height: px(reply ? 68 : 84), borderRadius: px(42), alignItems: "center", justifyContent: "center", backgroundColor: reply ? "rgba(127, 127, 127, 0.35)" : theme.accent }}>
                <Text style={{ ...font, color: reply ? theme.foreground : theme.background, fontSize: px(reply ? 26 : 32), fontWeight: 800 }}>{initials(post.author)}</Text>
              </View>
              <View style={{ flexGrow: 1, flexShrink: 1, gap: px(6) }}>
                <Text style={{ ...font, fontSize: px(28), fontWeight: 700, opacity: 0.65 }}>{post.author}</Text>
                <Text style={{ ...font, fontSize: px(reply ? 34 : 42), lineHeight: px(reply ? 46 : 56), fontWeight: 500 }}>{post.text}</Text>
              </View>
            </View>
          );
        })}
      </View>
    </View>
  );
}
