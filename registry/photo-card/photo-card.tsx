import { Image, Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["polaroid", "frame"] as const;

export type PhotoCardProps = {
  src: string;
  caption?: string;
  variant?: (typeof VARIANTS)[number];
  tilt?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`PhotoCard: ${prop} must be a string of 1 to ${max} characters`);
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

export function PhotoCard(props: PhotoCardProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (typeof props.src !== "string" || props.src === "") throw new Error("PhotoCard: src must be an image path or URL");
  const caption = props.caption === undefined ? undefined : textOf("caption", props.caption, 40);
  const variant = props.variant ?? "polaroid";
  if (!VARIANTS.includes(variant)) throw new Error(`PhotoCard: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const tilt = props.tilt ?? (variant === "polaroid" ? -4 : 0);
  if (!(tilt >= -15 && tilt <= 15)) throw new Error("PhotoCard: tilt must be a number from -15 to 15");
  const polaroid = variant === "polaroid";
  const portrait = video.height > video.width;
  const width = portrait ? px(860) : px(940);
  const height = portrait ? px(980) : px(680);
  const mat = polaroid ? px(32) : px(22);
  const settle = (): number => ramp(frame(), 0, 20, Easing.out(Easing.back(1.4)));
  const zoom = (): number => 1 + 0.08 * Math.min(1, frame() / Math.max(1, (props.durationInFrames ?? video.durationInFrames) - 1));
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
          padding: mat,
          paddingBottom: polaroid && caption === undefined ? px(120) : mat,
          borderRadius: polaroid ? px(8) : px(28),
          backgroundColor: polaroid ? "#fbfaf6" : theme.background,
          borderWidth: polaroid ? 0 : px(6),
          borderColor: theme.accent,
          boxShadow: `0 ${px(30)}px ${px(70)}px rgba(0, 0, 0, 0.45)`,
          opacity: ramp(frame(), 0, 8),
          transform: `rotate(${tilt + (1 - settle()) * 8}deg) scale(${1.15 - 0.15 * settle()})`,
        }}
      >
        <View style={{ width, height, overflow: "hidden", borderRadius: polaroid ? 0 : px(12) }}>
          <Image src={props.src} style={{ width, height, objectFit: "cover", transform: `scale(${zoom()})` }} />
        </View>
        {caption === undefined ? null : (
          <Text
            style={{
              width,
              marginTop: mat,
              fontFamily: theme.fontFamily,
              fontSize: px(52),
              fontWeight: 700,
              textAlign: "center",
              color: polaroid ? "#1c1b19" : theme.foreground,
              opacity: ramp(frame(), 12, 10),
            }}
          >
            {caption}
          </Text>
        )}
        {polaroid ? (
          <View
            style={{
              position: "absolute",
              left: (width + mat * 2 - px(240)) / 2,
              top: -px(30),
              width: px(240),
              height: px(64),
              backgroundColor: theme.accent,
              opacity: ramp(frame(), 16, 6),
              transform: "rotate(3deg)",
            }}
          />
        ) : null}
      </View>
    </View>
  );
}
