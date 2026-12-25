import { Text, View } from "nsh";
import { Icon, Img, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme, type ImgProps } from "supermotion";

const HEART = "M12 20C6 16 3 12.6 3 9a4.5 4.5 0 0 1 9-1.5A4.5 4.5 0 0 1 21 9c0 3.6-3 7-9 11z";
const REPLY = "M4 5h16v11H10l-5 4v-4H4z";
const REPOST = "M5 11V8h13M15 5l3 3-3 3M19 13v3H6M9 19l-3-3 3-3";

export type PostCardProps = {
  author: string;
  text: string;
  handle?: string;
  avatar?: ImgProps["src"];
  likes?: number;
  replies?: number;
  reposts?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`PostCard: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function countOf(prop: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 999_999_999) {
    throw new Error(`PostCard: ${prop} must be a whole number from 0 to 999999999`);
  }
  return value;
}

function short(value: number): string {
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  if (value >= 1000) return `${(value / 1000).toFixed(1)}K`;
  return String(value);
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

export function PostCard(props: PostCardProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const author = textOf("author", props.author, 30);
  const body = textOf("text", props.text, 240);
  const handle = props.handle === undefined ? undefined : textOf("handle", props.handle, 30);
  const counts = [
    { name: "replies", icon: REPLY, value: countOf("replies", props.replies ?? 0) },
    { name: "reposts", icon: REPOST, value: countOf("reposts", props.reposts ?? 0) },
    { name: "likes", icon: HEART, value: countOf("likes", props.likes ?? 0) },
  ];
  const total = props.durationInFrames ?? video.durationInFrames;
  const counted = (): number => ramp(frame(), 10, Math.max(20, total * 0.7));
  const width = Math.min(video.width - px(120), px(video.height > video.width ? 940 : 1040));
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View
        style={{
          width,
          gap: px(36),
          padding: px(52),
          borderRadius: px(40),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(28)}px ${px(70)}px rgba(0, 0, 0, 0.4)`,
          opacity: ramp(frame(), 0, 10),
          transform: `translateY(${(1 - ramp(frame(), 0, 18)) * px(60)}px)`,
        }}
      >
        <View style={{ flexDirection: "row", alignItems: "center", gap: px(24) }}>
          {props.avatar === undefined ? (
            <View style={{ width: px(96), height: px(96), borderRadius: px(48), alignItems: "center", justifyContent: "center", backgroundColor: theme.accent }}>
              <Text style={{ ...font, color: theme.background, fontSize: px(36), fontWeight: 800 }}>{initials(author)}</Text>
            </View>
          ) : (
            <Img src={props.avatar} style={{ width: px(96), height: px(96), borderRadius: px(48), objectFit: "cover" }} />
          )}
          <View style={{ flexShrink: 1 }}>
            <Text style={{ ...font, fontSize: px(40), fontWeight: 700 }}>{author}</Text>
            {handle === undefined ? null : <Text style={{ ...font, fontSize: px(30), opacity: 0.6 }}>{handle}</Text>}
          </View>
        </View>
        <Text style={{ ...font, fontSize: px(body.length > 120 ? 42 : 54), lineHeight: px(body.length > 120 ? 58 : 72), fontWeight: 500 }}>{body}</Text>
        <View style={{ flexDirection: "row", justifyContent: "space-between", paddingTop: px(30), paddingRight: px(80), borderTopWidth: px(2), borderColor: "rgba(127, 127, 127, 0.3)" }}>
          {counts.map((count) => (
            <View style={{ flexDirection: "row", alignItems: "center", gap: px(16) }}>
              <Icon path={count.icon} size={44} color={count.name === "likes" ? theme.accent : theme.foreground} filled={count.name === "likes"} />
              <Text style={{ ...font, fontSize: px(34), fontWeight: 700, fontVariant: "tabular-nums" }}>
                {short(Math.round(count.value * counted()))}
              </Text>
            </View>
          ))}
        </View>
      </View>
    </View>
  );
}
