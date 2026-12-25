import { Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type PriceTagProps = {
  price: string;
  was?: string;
  label?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`PriceTag: ${prop} must be a string of 1 to ${max} characters`);
  }
  return value;
}

function ramp(frame: number, start: number, length: number, easing = Easing.out(Easing.cubic)): number {
  return interpolate(frame, [start, start + length], [0, 1], { easing, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

function leave(frame: number, duration: number | undefined): number {
  if (duration === undefined) return 1;
  return interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function PriceTag(props: PriceTagProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const price = textOf("price", props.price, 14);
  const was = props.was === undefined ? undefined : textOf("was", props.was, 14);
  const label = props.label === undefined ? undefined : textOf("label", props.label, 24);
  const measured = useMeasureText({ text: price, fontFamily: theme.fontFamily, fontSize: px(220), fontWeight: 900 });
  const room = Math.min(video.width - px(240), px(1200));
  const size = (): number => Math.floor(px(220) * Math.min(1, (room * 0.98) / measured().width));
  const arrive = was === undefined ? 8 : 28;
  const pop = (): number => ramp(frame(), arrive, 14, Easing.out(Easing.back(2)));
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        alignItems: "center",
        justifyContent: "center",
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      <View
        style={{
          alignItems: "center",
          gap: px(16),
          paddingHorizontal: px(72),
          paddingVertical: px(48),
          borderRadius: px(40),
          backgroundColor: theme.background,
          boxShadow: `0 ${px(24)}px ${px(64)}px rgba(0, 0, 0, 0.4)`,
          opacity: ramp(frame(), 0, 8),
          transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(60)}px)`,
        }}
      >
        {label === undefined ? null : (
          <Text style={{ fontFamily: theme.fontFamily, fontSize: px(44), fontWeight: 700, color: theme.foreground, textTransform: "uppercase" }}>
            {label}
          </Text>
        )}
        {was === undefined ? null : (
          <View style={{ paddingHorizontal: px(14) }}>
            <Text style={{ fontFamily: theme.fontFamily, fontSize: px(100), fontWeight: 600, color: theme.foreground, opacity: 0.65 }}>{was}</Text>
            <View
              style={{
                position: "absolute",
                left: 0,
                right: 0,
                top: "50%",
                height: px(10),
                marginTop: -px(5),
                borderRadius: px(5),
                backgroundColor: theme.accent,
                transformOrigin: "0% 50%",
                transform: `rotate(-6deg) scaleX(${ramp(frame(), 14, 10)})`,
                opacity: frame() < 14 ? 0 : 1,
              }}
            />
          </View>
        )}
        <View
          style={{
            paddingHorizontal: px(40),
            borderRadius: px(28),
            backgroundColor: theme.accent,
            opacity: ramp(frame(), arrive, 6),
            transform: `scale(${0.4 + 0.6 * pop()})`,
          }}
        >
          <Text
            style={{
              fontFamily: theme.fontFamily,
              fontSize: size(),
              fontWeight: 900,
              lineHeight: Math.round(size() * 1.18),
              color: readableInk(theme.accent, style),
            }}
          >
            {price}
          </Text>
        </View>
      </View>
    </View>
  );
}
