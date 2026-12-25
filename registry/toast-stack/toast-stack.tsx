import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_TOASTS = 5;

export type ToastStackProps = {
  toasts: { title: string; body?: string; icon?: string }[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`ToastStack: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function ToastStack(props: ToastStackProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.toasts) || props.toasts.length === 0 || props.toasts.length > MAX_TOASTS) {
    throw new Error(`ToastStack: toasts must list 1 to ${MAX_TOASTS} notifications`);
  }
  const toasts = props.toasts.map((toast, index) => ({
    title: textOf(`toasts[${index}].title`, toast.title, 30),
    body: toast.body === undefined ? undefined : textOf(`toasts[${index}].body`, toast.body, 40),
    icon: textOf(`toasts[${index}].icon`, toast.icon ?? "M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 21h4", 2000),
  }));
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(30, (total * 0.7) / toasts.length);
  const portrait = video.height > video.width;
  const width = Math.min(video.width - px(120), px(portrait ? 920 : 720));
  const height = px(152);
  const gap = px(20);
  const left = portrait ? (video.width - width) / 2 : video.width - width - px(64);
  const first = portrait ? Math.round(video.height * 0.1) : px(64);
  const at = (index: number): number => 4 + index * each;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}>
      {toasts.map((toast, index) => (
        <View
          style={{
            position: "absolute",
            left,
            top: first + toasts.slice(index + 1).reduce((sum, _, newer) => sum + ramp(frame(), at(index + 1 + newer), 14) * (height + gap), 0),
            width,
            height,
            flexDirection: "row",
            alignItems: "center",
            gap: px(28),
            paddingHorizontal: px(28),
            borderRadius: px(32),
            borderWidth: px(2),
            borderColor: "rgba(127, 127, 127, 0.3)",
            backgroundColor: theme.background,
            boxShadow: `0 ${px(18)}px ${px(44)}px rgba(0, 0, 0, 0.35)`,
            opacity: ramp(frame(), at(index), 8),
            transform: `translateX(${(1 - ramp(frame(), at(index), 16)) * px(120)}px)`,
          }}
        >
          <View style={{ width: px(88), height: px(88), borderRadius: px(24), alignItems: "center", justifyContent: "center", backgroundColor: theme.accent }}>
            <Icon path={toast.icon} size={50} strokeWidth={2.2} color={theme.background} />
          </View>
          <View style={{ flexGrow: 1, flexShrink: 1, gap: px(4) }}>
            <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(36), fontWeight: 700 }}>{toast.title}</Text>
            {toast.body === undefined ? null : (
              <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(28), opacity: 0.68 }}>{toast.body}</Text>
            )}
          </View>
        </View>
      ))}
    </View>
  );
}
