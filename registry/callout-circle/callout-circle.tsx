import { Canvas, Text, View, type CanvasRenderingContext2D } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["ring", "box", "underline", "arrow"] as const;
const MAX_LABEL = 80;

export type CalloutCircleProps = {
  target: { x: number; y: number; width: number; height: number };
  label?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

type Point = [number, number];

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`CalloutCircle: ${prop} must be a non-empty string`);
  return value;
}

function fraction(prop: string, value: unknown): number {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new Error(`CalloutCircle: ${prop} must be a number from 0 to 1`);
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

function wobble(at: number, size: number): number {
  return (Math.sin(at * 11.3 + 1) * 0.6 + Math.sin(at * 23.7) * 0.4) * size;
}

function path(steps: number, point: (at: number) => Point): Point[] {
  return Array.from({ length: steps + 1 }, (_, step) => point(step / steps));
}

function stroke(context: CanvasRenderingContext2D, points: Point[], progress: number, color: string, width: number): void {
  const last = Math.floor((points.length - 1) * progress);
  if (last < 1) return;
  context.beginPath();
  context.moveTo(points[0][0], points[0][1]);
  for (let at = 1; at <= last; at++) context.lineTo(points[at][0], points[at][1]);
  context.strokeStyle = color;
  context.lineWidth = width;
  context.stroke();
}

export function CalloutCircle(props: CalloutCircleProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "ring";
  if (!VARIANTS.includes(variant)) throw new Error(`CalloutCircle: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const label = props.label === undefined ? undefined : textOf("label", props.label);
  if (label !== undefined && label.length > MAX_LABEL) throw new Error(`CalloutCircle: label must be at most ${MAX_LABEL} characters`);
  const w = fraction("target.width", props.target?.width) * video.width;
  const h = fraction("target.height", props.target?.height) * video.height;
  const left = fraction("target.x", props.target?.x) * video.width;
  const top = fraction("target.y", props.target?.y) * video.height;
  const cx = left + w / 2;
  const cy = top + h / 2;
  const pad = px(20);
  const rx = w * 0.65 + pad;
  const ry = h * 0.7 + pad;
  const above = top > video.height * 0.35;
  const side = cx < video.width / 2 ? 1 : -1;
  const margin = px(48);
  const within = (value: number, size: number): number => Math.min(size - margin, Math.max(margin, value));
  const start: Point = [within(cx + side * px(240), video.width), within(above ? top - px(230) : top + h + px(230), video.height)];
  const tip: Point = [cx + side * w * 0.2, above ? top - pad : top + h + pad];
  const bend: Point = [tip[0] + side * px(30), start[1]];
  const curve = (t: number): Point => [
    (1 - t) * (1 - t) * start[0] + 2 * (1 - t) * t * bend[0] + t * t * tip[0],
    (1 - t) * (1 - t) * start[1] + 2 * (1 - t) * t * bend[1] + t * t * tip[1],
  ];
  const heading = Math.atan2(tip[1] - bend[1], tip[0] - bend[0]);
  const barb = (turn: number): Point => [tip[0] - Math.cos(heading + turn) * px(46), tip[1] - Math.sin(heading + turn) * px(46)];
  const box = (at: number): Point => {
    const width = w + pad * 2;
    const height = h + pad * 2;
    let along = (at * 1.07 * 2 * (width + height)) % (2 * (width + height));
    const shake = wobble(at, px(5));
    if (along < width) return [left - pad + along, top - pad + shake];
    along -= width;
    if (along < height) return [left + w + pad + shake, top - pad + along];
    along -= height;
    if (along < width) return [left + w + pad - along, top + h + pad - shake];
    return [left - pad - shake, top + h + pad - (along - width)];
  };
  const strokes: Point[][] =
    variant === "ring"
      ? [
          path(120, (at) => {
            const angle = -2.5 + at * Math.PI * 2 * 1.1;
            const grow = 0.97 + at * 0.06 + wobble(at, 0.012);
            return [cx + Math.cos(angle) * rx * grow, cy + Math.sin(angle) * ry * grow];
          }),
        ]
      : variant === "box"
        ? [path(160, box)]
        : variant === "underline"
          ? [
              path(60, (at) => [left - pad + at * (w + pad * 2), top + h + pad + wobble(at, px(4)) - at * px(8)]),
              path(60, (at) => [left + w - at * w * 0.85, top + h + pad + px(16) + wobble(at + 0.4, px(3))]),
            ]
          : [path(60, curve), [barb(0.5), tip, barb(-0.5)]];
  const edge = variant === "ring" ? cy - ry : top - pad;
  const under = variant === "ring" ? cy + ry : top + h + pad + px(20);
  const labelWidth = Math.min(video.width - margin * 2, px(720));
  const labelAt: Point =
    variant === "arrow" ? [start[0], start[1] + (above ? -px(44) : px(44))] : [cx, above ? edge - px(56) : under + px(56)];
  const clampY = (value: number): number => Math.min(video.height - margin - px(80), Math.max(margin, value));
  const labelY = above ? { bottom: clampY(video.height - labelAt[1] - px(40)) } : { top: clampY(labelAt[1] - px(40)) };
  return (
    <View
      style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}
    >
      <Canvas
        style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height }}
        draw={(context) => {
          context.lineCap = "round";
          context.lineJoin = "round";
          strokes.forEach((points, index) => {
            const progress = interpolate(frame(), [4 + index * 14, 4 + index * 14 + (index === 0 ? 20 : 8)], [0, 1], {
              easing: Easing.inOut(Easing.cubic),
              extrapolateLeft: "clamp",
              extrapolateRight: "clamp",
            });
            stroke(context, points, progress, "rgba(0, 0, 0, 0.35)", px(18));
            stroke(context, points, progress, theme.accent, px(10));
          });
        }}
      />
      {label === undefined ? null : (
        <View
          style={{
            position: "absolute",
            left: Math.min(video.width - margin - labelWidth, Math.max(margin, labelAt[0] - labelWidth / 2)),
            ...labelY,
            width: labelWidth,
            flexDirection: "row",
            justifyContent: "center",
            opacity: ramp(frame(), 18, 10),
            transform: `translateY(${(1 - ramp(frame(), 18, 14)) * px(24)}px)`,
          }}
        >
          <View style={{ flexShrink: 1, paddingHorizontal: px(30), paddingVertical: px(14), borderRadius: px(16), backgroundColor: theme.background }}>
            <Text style={{ fontFamily: theme.fontFamily, fontSize: px(40), fontWeight: 700, color: theme.foreground }}>{label}</Text>
          </View>
        </View>
      )}
    </View>
  );
}
