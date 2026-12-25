import { Canvas, Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["starburst", "ribbon", "corner"] as const;
const POINTS = 18;

export type SaleBurstProps = {
  text: string;
  caption?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`SaleBurst: ${prop} must be a string of 1 to ${max} characters`);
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

export function SaleBurst(props: SaleBurstProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const text = textOf("text", props.text, 10);
  const caption = props.caption === undefined ? undefined : textOf("caption", props.caption, 18);
  const variant = props.variant ?? "starburst";
  if (!VARIANTS.includes(variant)) throw new Error(`SaleBurst: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  if (variant === "corner" && caption !== undefined) throw new Error("SaleBurst: the corner variant has no room for a caption");
  const ink = readableInk(theme.accent, style);
  const big = variant === "starburst" ? px(120) : variant === "ribbon" ? px(130) : px(64);
  const room = variant === "starburst" ? px(290) : variant === "ribbon" ? video.width - px(320) : px(360);
  const measured = useMeasureText({ text: text.toUpperCase(), fontFamily: theme.fontFamily, fontSize: big, fontWeight: 900 });
  const size = (): number => Math.floor(big * Math.min(1, room / measured().width));
  const small = variant === "starburst" ? px(46) : px(44);
  const under =
    caption === undefined
      ? undefined
      : useMeasureText({ text: caption.toUpperCase(), fontFamily: theme.fontFamily, fontSize: small, fontWeight: 700 });
  const captionSize = (): number => Math.floor(small * Math.min(1, (variant === "starburst" ? px(260) : room) / under!().width));
  const enter = (): number => ramp(frame(), 4, 14, Easing.out(Easing.back(1.8)));
  const line = (value: string, fontSize: number, fontWeight: number) => (
    <Text
      style={{
        fontFamily: theme.fontFamily,
        fontSize,
        fontWeight,
        lineHeight: Math.round(fontSize * 1.1),
        textTransform: "uppercase",
        color: ink,
      }}
    >
      {value}
    </Text>
  );
  const words = () => (
    <View style={{ alignItems: "center" }}>
      {line(text, size(), 900)}
      {caption === undefined ? null : line(caption, captionSize(), 700)}
    </View>
  );
  const shadow = `0 ${px(14)}px ${px(36)}px rgba(0, 0, 0, 0.4)`;

  const starburst = () => {
    const side = px(440);
    return (
      <View
        style={{
          position: "absolute",
          right: px(64),
          top: video.height > video.width ? px(140) : px(64),
          width: side,
          height: side,
          alignItems: "center",
          justifyContent: "center",
          opacity: ramp(frame(), 4, 6),
          transform: `scale(${(0.4 + 0.6 * enter()) * (1 + 0.025 * Math.sin((frame() / video.fps) * Math.PI * 2))})`,
        }}
      >
        <Canvas
          style={{ position: "absolute", left: 0, top: 0, width: side, height: side, transform: `rotate(${(1 - enter()) * -60}deg)` }}
          draw={(context, canvas) => {
            const half = canvas.width / 2;
            const turn = (frame() / video.fps) * 0.25;
            context.beginPath();
            for (let index = 0; index < POINTS * 2; index += 1) {
              const radius = half * (index % 2 === 0 ? 0.99 : 0.84);
              const angle = (index / (POINTS * 2)) * Math.PI * 2 + turn;
              context.lineTo(half + Math.cos(angle) * radius, half + Math.sin(angle) * radius);
            }
            context.closePath();
            context.fillStyle = theme.accent;
            context.fill();
            context.beginPath();
            context.arc(half, half, half * 0.73, 0, Math.PI * 2);
            context.strokeStyle = ink;
            context.lineWidth = half * 0.02;
            context.stroke();
          }}
        />
        {words()}
      </View>
    );
  };

  const ribbon = () => {
    const width = video.width - px(96);
    const height = caption === undefined ? px(190) : px(250);
    return (
      <View
        style={{
          position: "absolute",
          left: px(48),
          top: Math.round(video.height * 0.12),
          width,
          height,
          alignItems: "center",
          justifyContent: "center",
          transform: `scaleX(${enter()})`,
          opacity: ramp(frame(), 4, 6),
        }}
      >
        <Canvas
          style={{ position: "absolute", left: 0, top: 0, width, height }}
          draw={(context, canvas) => {
            const notch = canvas.height * 0.32;
            context.beginPath();
            context.moveTo(0, 0);
            context.lineTo(canvas.width, 0);
            context.lineTo(canvas.width - notch, canvas.height / 2);
            context.lineTo(canvas.width, canvas.height);
            context.lineTo(0, canvas.height);
            context.lineTo(notch, canvas.height / 2);
            context.closePath();
            context.fillStyle = theme.accent;
            context.fill();
          }}
        />
        {words()}
      </View>
    );
  };

  const corner = () => {
    const width = px(680);
    const height = px(108);
    const inset = px(190);
    return (
      <View
        style={{
          position: "absolute",
          left: video.width - inset - width / 2,
          top: inset - height / 2,
          width,
          height,
          alignItems: "center",
          justifyContent: "center",
          backgroundColor: theme.accent,
          boxShadow: shadow,
          opacity: ramp(frame(), 4, 6),
          transform: `translate(${(1 - enter()) * px(200)}px, ${(1 - enter()) * -px(200)}px) rotate(45deg)`,
        }}
      >
        {line(text, size(), 900)}
      </View>
    );
  };

  return (
    <View
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: video.width,
        height: video.height,
        overflow: "hidden",
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      {variant === "starburst" ? starburst() : variant === "ribbon" ? ribbon() : corner()}
    </View>
  );
}
