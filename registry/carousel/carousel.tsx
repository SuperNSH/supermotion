import { Text, View } from "nsh";
import { Easing, Img, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme, type ImgProps } from "supermotion";

const VARIANTS = ["flat", "ring", "arc"] as const;
const FILLS = ["#1d4ed8", "#0f766e", "#7c3aed", "#b45309", "#be123c", "#334155", "#15803d", "#a21caf"];

export type CarouselProps = {
  slides: { title?: string; image?: ImgProps["src"] }[];
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`Carousel: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function Carousel(props: CarouselProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "flat";
  if (!VARIANTS.includes(variant)) throw new Error(`Carousel: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  if (!Array.isArray(props.slides) || props.slides.length < 3 || props.slides.length > FILLS.length) {
    throw new Error(`Carousel: slides must list 3 to ${FILLS.length} slides`);
  }
  const slides = props.slides.map((slide, index) => {
    if (slide.title === undefined && slide.image === undefined) throw new Error(`Carousel: slides[${index}] needs a title or an image`);
    return {
      title: slide.title === undefined ? undefined : textOf(`slides[${index}].title`, slide.title, 20),
      image: slide.image,
    };
  });
  const count = slides.length;
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.max(12, Math.min(45, (total - 20) / (count - 1)));
  const wide = video.width > video.height;
  const width = px(wide ? 620 : 660);
  const height = px(wide ? 660 : 880);
  const position = (): number => {
    const at = Math.max(0, (frame() - 16) / each);
    return Math.floor(at) + Easing.inOut(Easing.cubic)(Math.min(1, (at - Math.floor(at)) * 2));
  };
  const offset = (index: number): number => {
    const raw = (((index - position()) % count) + count) % count;
    return raw > count / 2 ? raw - count : raw;
  };
  const pose = (index: number): { x: number; y: number; turn: number; scale: number; near: number; shown: number; shade: number } => {
    const d = offset(index);
    const near = Math.max(0, 1 - Math.abs(d));
    const edge = Math.min(1, Math.max(0, (count / 2 - Math.abs(d)) * 2));
    if (variant === "ring") {
      const angle = (d / count) * Math.PI * 2;
      const depth = (Math.cos(angle) + 1) / 2;
      const radius = Math.min(px(720), (video.width - width * 0.5) / 2);
      return { x: Math.sin(angle) * radius, y: (depth - 0.7) * px(260), turn: 0, scale: 0.42 + 0.58 * depth * depth, near, shown: 1, shade: (1 - depth) * 0.6 };
    }
    if (variant === "arc") {
      return { x: d * width * 0.8, y: d * d * px(90), turn: d * 13, scale: 0.82 + 0.18 * near, near, shown: edge, shade: 0 };
    }
    return { x: d * (width * 0.91 + px(32)), y: 0, turn: 0, scale: 0.82 + 0.18 * near, near, shown: edge, shade: 0 };
  };
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, overflow: "hidden", opacity: leave(frame(), props.durationInFrames) * ramp(frame(), 0, 12) }}>
      {slides.map((slide, index) => (
        <View
          style={{
            position: "absolute",
            left: (video.width - width) / 2,
            top: (video.height - height) / 2,
            width,
            height,
            justifyContent: "flex-end",
            overflow: "hidden",
            borderRadius: px(44),
            backgroundColor: FILLS[index],
            boxShadow: `0 ${px(24)}px ${px(60)}px rgba(0, 0, 0, 0.45)`,
            zIndex: Math.round(pose(index).scale * 1000),
            opacity: pose(index).shown,
            transform: `translateX(${pose(index).x}px) translateY(${pose(index).y}px) rotate(${pose(index).turn}deg) scale(${pose(index).scale})`,
          }}
        >
          {slide.image === undefined ? null : (
            <Img src={slide.image} style={{ position: "absolute", left: 0, top: 0, width, height, objectFit: "cover" }} />
          )}
          {slide.title === undefined ? null : (
            <View style={{ padding: px(48), backgroundColor: slide.image === undefined ? "rgba(0, 0, 0, 0)" : "rgba(0, 0, 0, 0.55)", opacity: Math.max(0, pose(index).near * 4 - 3) }}>
              <Text style={{ fontFamily: theme.fontFamily, color: "#ffffff", fontSize: px(76), lineHeight: px(88), fontWeight: 800 }}>{slide.title}</Text>
            </View>
          )}
          <View style={{ position: "absolute", left: 0, top: 0, width, height, backgroundColor: "#000000", opacity: pose(index).shade }} />
          <View style={{ position: "absolute", left: 0, top: 0, width, height, borderRadius: px(44), borderWidth: px(8), borderColor: theme.accent, opacity: pose(index).near }} />
        </View>
      ))}
    </View>
  );
}
