import { Canvas, Path2D, Text, View } from "nsh";
import { Easing, Img, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const ARROW = "M5 3 L5 19 L9.5 15 L12.5 21 L15.5 19.5 L12.5 14 L18.5 14 Z";

export type FollowCardProps = {
  name: string;
  handle: string;
  avatar?: string;
  buttonLabel?: string;
  pressedLabel?: string;
  pressAt?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`FollowCard: ${prop} must be a string of 1 to ${max} characters`);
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

export function FollowCard(props: FollowCardProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const name = textOf("name", props.name, 32);
  const handle = textOf("handle", props.handle, 32);
  const before = textOf("buttonLabel", props.buttonLabel ?? "Follow", 16);
  const after = textOf("pressedLabel", props.pressedLabel ?? "Following", 16);
  const pressAt = props.pressAt ?? 45;
  if (!Number.isInteger(pressAt) || pressAt < 0) throw new Error(`FollowCard: pressAt must be a frame number, got ${pressAt}`);
  const initials = name
    .trim()
    .split(/\s+/)
    .slice(0, 2)
    .map((word) => Array.from(word)[0].toUpperCase())
    .join("");
  const pressed = (): boolean => frame() >= pressAt;
  const squash = (): number => interpolate(frame(), [pressAt - 3, pressAt, pressAt + 6], [1, 0.92, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const reach = (): number => Easing.inOut(Easing.cubic)(Math.min(1, Math.max(0, (frame() - (pressAt - 20)) / 20)));
  const face = px(220);
  let arrow: Path2D | null = null;
  return (
    <View style={{ width: "100%", height: "100%", alignItems: "center", justifyContent: "center", backgroundColor: theme.background }}>
      <View
        style={{
          width: Math.min(px(760), video.width - 2 * px(80)),
          alignItems: "center",
          paddingVertical: px(64),
          gap: px(18),
          borderRadius: px(48),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.35)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(24)}px ${px(70)}px rgba(0, 0, 0, 0.25)`,
          opacity: ramp(frame(), 0, 12) * leave(frame(), props.durationInFrames),
          transform: `translateY(${(1 - ramp(frame(), 0, 18)) * px(60)}px)`,
        }}
      >
        <View style={{ padding: px(8), borderRadius: face, borderWidth: px(8), borderColor: theme.accent }}>
          <View
            style={{ width: face, height: face, borderRadius: face / 2, overflow: "hidden", alignItems: "center", justifyContent: "center", backgroundColor: theme.accent }}
          >
            {props.avatar === undefined ? (
              <Text style={{ fontFamily: theme.fontFamily, fontSize: px(84), fontWeight: 800, color: readableInk(theme.accent, style) }}>{initials}</Text>
            ) : (
              <Img src={props.avatar} style={{ width: face, height: face, objectFit: "cover" }} />
            )}
          </View>
        </View>
        <Text style={{ marginTop: px(16), fontFamily: theme.fontFamily, fontSize: px(58), fontWeight: 800, textAlign: "center", color: theme.foreground }}>{name}</Text>
        <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 500, color: theme.foreground, opacity: 0.65 }}>{handle}</Text>
        <View style={{ marginTop: px(30) }}>
          <View
            style={{
              width: px(440),
              height: px(108),
              alignItems: "center",
              justifyContent: "center",
              borderRadius: px(54),
              borderWidth: px(6),
              borderColor: theme.accent,
              backgroundColor: pressed() ? "transparent" : theme.accent,
              transform: `scale(${squash()})`,
            }}
          >
            <Text
              style={{
                fontFamily: theme.fontFamily,
                fontSize: px(44),
                fontWeight: 800,
                color: pressed() ? theme.foreground : readableInk(theme.accent, style),
              }}
            >
              {pressed() ? `${after} ✓` : before}
            </Text>
          </View>
          <Canvas
            style={{
              position: "absolute",
              left: px(300),
              top: px(56),
              width: px(100),
              height: px(100),
              opacity: ramp(frame(), pressAt - 20, 6) * (1 - ramp(frame(), pressAt + 18, 10)),
              transform: `translate(${(1 - reach()) * px(200)}px, ${(1 - reach()) * px(220)}px) scale(${squash()})`,
            }}
            draw={(context, canvas) => {
              context.save();
              context.scale(canvas.width / 24, canvas.height / 24);
              arrow ??= new Path2D(ARROW);
              context.fillStyle = "#ffffff";
              context.strokeStyle = "#0f172a";
              context.lineWidth = 1.5;
              context.lineJoin = "round";
              context.fill(arrow);
              context.stroke(arrow);
              context.restore();
            }}
          />
        </View>
      </View>
    </View>
  );
}
