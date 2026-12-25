import { Image, Text, View } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MOVE = 18;

export type PhotoGridProps = {
  photos: string[];
  caption?: string;
  everyFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

type Rect = { x: number; y: number; width: number; height: number };

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`PhotoGrid: ${prop} must be a string of 1 to ${max} characters`);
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

function row(count: number, area: Rect, gap: number, across: boolean): Rect[] {
  const length = ((across ? area.width : area.height) - gap * (count - 1)) / count;
  return Array.from({ length: count }, (_, index) =>
    across
      ? { x: area.x + index * (length + gap), y: area.y, width: length, height: area.height }
      : { x: area.x, y: area.y + index * (length + gap), width: area.width, height: length },
  );
}

function mosaic(count: number, area: Rect, gap: number, wide: boolean): Rect[] {
  if (count === 2) return row(2, area, gap, !wide);
  const per = Math.ceil(Math.sqrt(count));
  const lines = row(Math.ceil(count / per), area, gap, !wide);
  return lines.flatMap((line, index) => row(Math.min(per, count - index * per), line, gap, wide));
}

function lead(count: number, area: Rect, gap: number, wide: boolean): Rect[] {
  const main = ((wide ? area.width : area.height) - gap) * 0.62;
  const first = wide ? { ...area, width: main } : { ...area, height: main };
  const rest = wide
    ? { ...area, x: area.x + main + gap, width: area.width - main - gap }
    : { ...area, y: area.y + main + gap, height: area.height - main - gap };
  return [first, ...row(count - 1, rest, gap, !wide)];
}

export function PhotoGrid(props: PhotoGridProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  const photos = props.photos;
  if (!Array.isArray(photos) || photos.length < 2 || photos.length > 6 || photos.some((src) => typeof src !== "string" || src === "")) {
    throw new Error("PhotoGrid: photos must list 2 to 6 images");
  }
  const caption = props.caption === undefined ? undefined : textOf("caption", props.caption, 32);
  const every = props.everyFrames ?? 45;
  if (!(Number.isInteger(every) && every >= 20)) throw new Error("PhotoGrid: everyFrames must be a whole number of at least 20");
  const gap = px(20);
  const area = { x: gap, y: gap, width: video.width - gap * 2, height: video.height - gap * 2 };
  const wide = video.width >= video.height;
  const layouts = [lead(photos.length, area, gap, wide), mosaic(photos.length, area, gap, wide), row(photos.length, area, gap, wide)];
  const place = (index: number): Rect => {
    const turn = Math.floor(frame() / every);
    const to = layouts[turn % layouts.length]![index]!;
    if (turn === 0) return to;
    const from = layouts[(turn - 1) % layouts.length]![index]!;
    const at = ramp(frame(), turn * every, MOVE, Easing.inOut(Easing.cubic));
    const mix = (key: keyof Rect): number => Math.round(from[key] + (to[key] - from[key]) * at);
    return { x: mix("x"), y: mix("y"), width: mix("width"), height: mix("height") };
  };
  return (
    <View
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: video.width,
        height: video.height,
        backgroundColor: theme.background,
        opacity: leave(frame(), props.durationInFrames),
      }}
    >
      {photos.map((src, index) => (
        <View
          style={{
            position: "absolute",
            left: place(index).x,
            top: place(index).y,
            width: place(index).width,
            height: place(index).height,
            overflow: "hidden",
            borderRadius: px(24),
            opacity: ramp(frame(), index * 3, 10),
            transform: `scale(${0.9 + 0.1 * ramp(frame(), index * 3, 16)})`,
          }}
        >
          <Image src={src} style={{ width: place(index).width, height: place(index).height, objectFit: "cover" }} />
        </View>
      ))}
      {caption === undefined ? null : (
        <View style={{ position: "absolute", left: 0, right: 0, bottom: video.height > video.width ? px(160) : px(72), alignItems: "center" }}>
          <View
            style={{
              maxWidth: video.width - px(160),
              paddingHorizontal: px(48),
              paddingVertical: px(18),
              borderRadius: px(100),
              backgroundColor: theme.accent,
              boxShadow: `0 ${px(14)}px ${px(36)}px rgba(0, 0, 0, 0.4)`,
              opacity: ramp(frame(), 12, 10),
              transform: `translateY(${(1 - ramp(frame(), 12, 14)) * px(48)}px)`,
            }}
          >
            <Text style={{ fontFamily: theme.fontFamily, fontSize: px(52), fontWeight: 800, textAlign: "center", color: readableInk(theme.accent, style) }}>
              {caption}
            </Text>
          </View>
        </View>
      )}
    </View>
  );
}
