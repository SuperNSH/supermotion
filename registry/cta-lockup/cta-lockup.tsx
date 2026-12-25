import { Text, View } from "nsh";
import { Easing, interpolate, QrCode, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_LABEL = 28;
const MAX_TITLE = 60;
const MAX_URL = 80;

export type CtaLockupProps = {
  label: string;
  url: string;
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`CtaLockup: ${prop} must be a string of 1 to ${max} characters`);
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

export function CtaLockup(props: CtaLockupProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const label = textOf("label", props.label, MAX_LABEL);
  const url = textOf("url", props.url, MAX_URL);
  const title = props.title === undefined ? undefined : textOf("title", props.title, MAX_TITLE);
  const stacked = video.width < video.height * 1.3;
  const column = stacked ? video.width - px(120) : px(1000);
  const pulse = (): number => 1 + 0.025 * Math.sin((Math.max(0, frame() - 24) / video.fps) * Math.PI * 2);
  const enter = (at: number) => ({
    opacity: ramp(frame(), at, 10),
    transform: `translateY(${(1 - ramp(frame(), at, 16)) * px(40)}px)`,
  });
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        flexDirection: stacked ? "column" : "row",
        alignItems: "center",
        justifyContent: "center",
        gap: px(stacked ? 80 : 120),
        backgroundColor: theme.background,
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      <View style={{ maxWidth: column, alignItems: stacked ? "center" : "flex-start", gap: px(40) }}>
        {title === undefined ? null : (
          <Text
            style={{
              ...enter(2),
              fontFamily: theme.fontFamily,
              fontSize: px(82),
              fontWeight: 800,
              lineHeight: px(94),
              textAlign: stacked ? "center" : "left",
              color: theme.foreground,
            }}
          >
            {title}
          </Text>
        )}
        <View style={enter(8)}>
          <View
            style={{
              paddingHorizontal: px(68),
              paddingVertical: px(30),
              borderRadius: px(100),
              backgroundColor: theme.accent,
              boxShadow: `0 ${px(16)}px ${px(44)}px rgba(0, 0, 0, 0.35)`,
              transform: `scale(${pulse()})`,
            }}
          >
            <Text style={{ fontFamily: theme.fontFamily, fontSize: px(48), fontWeight: 800, color: readableInk(theme.accent, style) }}>
              {label}
            </Text>
          </View>
        </View>
        <Text style={{ ...enter(14), fontFamily: theme.fontFamily, fontSize: px(36), fontWeight: 500, color: theme.foreground }}>{url}</Text>
      </View>
      <View style={enter(18)}>
        <View style={{ padding: px(16), borderRadius: px(32), backgroundColor: "#ffffff", boxShadow: `0 ${px(20)}px ${px(56)}px rgba(0, 0, 0, 0.35)` }}>
          <QrCode value={url} size={360} quietZone={2} />
        </View>
      </View>
    </View>
  );
}
