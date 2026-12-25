import { Canvas, Path2D, Text, View } from "nsh";
import { Easing, Img, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_VIDEOS = 3;

export type OutroVideo = { title: string; image?: string };

export type OutroGridProps = {
  videos: OutroVideo[];
  heading?: string;
  buttonLabel?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`OutroGrid: ${prop} must be a string of 1 to ${max} characters`);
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

export function OutroGrid(props: OutroGridProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  if (!Array.isArray(props.videos) || props.videos.length === 0 || props.videos.length > MAX_VIDEOS) {
    throw new Error(`OutroGrid: videos must list 1 to ${MAX_VIDEOS} videos`);
  }
  const videos = props.videos.map((entry, index) => ({ title: textOf(`videos[${index}].title`, entry.title, 48), image: entry.image }));
  const heading = textOf("heading", props.heading ?? "Watch next", 32);
  const label = textOf("buttonLabel", props.buttonLabel ?? "Subscribe", 16);
  const stacked = video.width < video.height * 1.3;
  const count = videos.length;
  const gap = px(stacked ? 40 : 56);
  const caption = px(68);
  const byWidth = stacked ? video.width - 2 * px(90) : (video.width - 2 * px(100) - gap * (count - 1)) / count;
  const byHeight = stacked ? (((video.height - px(460) - gap * (count - 1)) / count - caption) * 16) / 9 : byWidth;
  const width = Math.floor(Math.min(byWidth, byHeight, px(stacked ? 860 : 780)));
  const height = Math.round((width * 9) / 16);
  const pulse = (): number => 1 + 0.03 * Math.sin((Math.max(0, frame() - 30) / video.fps) * Math.PI * 2);
  let play: Path2D | null = null;
  return (
    <View
      style={{
        width: "100%",
        height: "100%",
        alignItems: "center",
        justifyContent: "center",
        gap: px(56),
        backgroundColor: theme.background,
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      <Text style={{ fontFamily: theme.fontFamily, fontSize: px(60), fontWeight: 800, color: theme.foreground, opacity: ramp(frame(), 0, 12) }}>{heading}</Text>
      <View style={{ flexDirection: stacked ? "column" : "row", alignItems: "center", gap }}>
        {videos.map((entry, index) => {
          const enter = () => ramp(frame(), 4 + index * 7, 16);
          return (
            <View style={{ width, gap: px(16), opacity: enter(), transform: `translateY(${(1 - enter()) * px(56)}px)` }}>
              <View
                style={{
                  width,
                  height,
                  borderRadius: px(24),
                  borderWidth: px(6),
                  borderColor: theme.accent,
                  overflow: "hidden",
                  alignItems: "center",
                  justifyContent: "center",
                  backgroundColor: "rgba(127, 127, 127, 0.18)",
                }}
              >
                {entry.image === undefined ? (
                  <Canvas
                    style={{ width: px(96), height: px(96) }}
                    draw={(context, canvas) => {
                      context.save();
                      context.scale(canvas.width / 24, canvas.height / 24);
                      play ??= new Path2D("M7 4 L20 12 L7 20 Z");
                      context.fillStyle = theme.foreground;
                      context.globalAlpha = 0.7;
                      context.fill(play);
                      context.restore();
                    }}
                  />
                ) : (
                  <Img src={entry.image} style={{ width: "100%", height: "100%", objectFit: "cover" }} />
                )}
              </View>
              <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 600, textAlign: "center", color: theme.foreground }}>{entry.title}</Text>
            </View>
          );
        })}
      </View>
      <View style={{ opacity: ramp(frame(), 18, 12) }}>
        <View style={{ paddingHorizontal: px(64), paddingVertical: px(24), borderRadius: px(60), backgroundColor: theme.accent, transform: `scale(${pulse()})` }}>
          <Text style={{ fontFamily: theme.fontFamily, fontSize: px(42), fontWeight: 800, color: readableInk(theme.accent, style) }}>{label}</Text>
        </View>
      </View>
    </View>
  );
}
