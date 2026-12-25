import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["stack", "fan", "swipe"] as const;

export type CardStackProps = {
  cards: { title: string; body?: string }[];
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`CardStack: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function CardStack(props: CardStackProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "stack";
  if (!VARIANTS.includes(variant)) throw new Error(`CardStack: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  if (!Array.isArray(props.cards) || props.cards.length < 2 || props.cards.length > 5) {
    throw new Error("CardStack: cards must list 2 to 5 cards");
  }
  const cards = props.cards.map((card, index) => ({
    title: textOf(`cards[${index}].title`, card.title, 24),
    body: card.body === undefined ? undefined : textOf(`cards[${index}].body`, card.body, 80),
  }));
  const count = cards.length;
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = (total - 24) / count;
  const wide = video.width > video.height;
  const width = px(wide ? 660 : 700);
  const height = px(wide ? 640 : 800);
  const left = (video.width - width) / 2;
  const top = (video.height - height) / 2;
  const step = (index: number): number => ramp(frame(), 4 + index * each, 14);
  const front = (): number => cards.reduce((sum, _, index) => (index === 0 ? 0 : sum + step(index)), 0);
  const pose = (index: number): { x: number; y: number; turn: number; scale: number; order: number; shown: number; text: number } => {
    if (variant === "stack") {
      const depth = cards.reduce((sum, _, newer) => (newer > index ? sum + step(newer) : sum), 0);
      return {
        x: 0,
        y: (1 - step(index)) * px(260) - depth * px(46),
        turn: (1 - step(index)) * 6,
        scale: 1 - depth * 0.06,
        order: index,
        shown: step(index),
        text: Math.max(0, 1 - depth * 2),
      };
    }
    const offset = index - front();
    if (variant === "fan") {
      const spread = index - (count - 1) / 2;
      const open = ramp(frame(), 6, 20);
      const lift = Math.max(0, 1 - Math.abs(offset));
      const room = wide ? px(300) : Math.min(px(150), (video.width - width * 0.86) / count);
      return {
        x: spread * room * open,
        y: (Math.abs(spread) * px(34) - lift * px(70)) * open,
        turn: spread * 7 * open,
        scale: 0.86 + lift * 0.1,
        order: Math.round(lift * 10) * 10 + index,
        shown: ramp(frame(), 0, 10),
        text: Math.max(0, lift * 2 - 1),
      };
    }
    const gone = Math.min(1, Math.max(0, -offset));
    const depth = Math.max(0, offset);
    return {
      x: -gone * (video.width / 2 + width),
      y: depth * px(44),
      turn: -gone * 14,
      scale: 1 - depth * 0.06,
      order: count - index,
      shown: ramp(frame(), index * 3, 10),
      text: Math.max(0, 1 - depth * 2 - gone * 6),
    };
  };
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}>
      {cards.map((card, index) => (
        <View
          style={{
            position: "absolute",
            left,
            top,
            width,
            height,
            justifyContent: "space-between",
            padding: px(56),
            borderRadius: px(44),
            borderWidth: px(3),
            borderColor: "rgba(127, 127, 127, 0.45)",
            backgroundColor: theme.background,
            boxShadow: `0 ${px(24)}px ${px(60)}px rgba(0, 0, 0, 0.45)`,
            zIndex: pose(index).order,
            opacity: pose(index).shown,
            transform: `translateX(${pose(index).x}px) translateY(${pose(index).y}px) rotate(${pose(index).turn}deg) scale(${pose(index).scale})`,
          }}
        >
          <View style={{ gap: px(24) }}>
            <View style={{ width: px(96), height: px(14), borderRadius: px(7), backgroundColor: theme.accent }} />
            <Text style={{ ...font, fontSize: px(40), fontWeight: 700, opacity: 0.55 * pose(index).text }}>{index + 1} / {count}</Text>
          </View>
          <View style={{ gap: px(20), opacity: pose(index).text }}>
            <Text style={{ ...font, fontSize: px(84), lineHeight: px(96), fontWeight: 800 }}>{card.title}</Text>
            {card.body === undefined ? null : <Text style={{ ...font, fontSize: px(36), lineHeight: px(50), opacity: 0.75 }}>{card.body}</Text>}
          </View>
        </View>
      ))}
    </View>
  );
}
