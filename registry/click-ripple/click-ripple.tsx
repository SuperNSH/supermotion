import { Canvas, Path2D, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["click", "tap"] as const;
const MAX_CLICKS = 20;
const RIPPLE_FRAMES = 24;
const TRAVEL_FRAMES = 24;
const ARROW = "M5 3v16.5l4.4-4.2 3 6.2 2.5-1.2-3-6.1h6.1z";

export type ClickRippleProps = {
  clicks: { x: number; y: number; frame: number }[];
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function fraction(prop: string, value: unknown): number {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new Error(`ClickRipple: ${prop} must be a number from 0 to 1`);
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

export function ClickRipple(props: ClickRippleProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "click";
  if (!VARIANTS.includes(variant)) throw new Error(`ClickRipple: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  if (!Array.isArray(props.clicks) || props.clicks.length === 0 || props.clicks.length > MAX_CLICKS) {
    throw new Error(`ClickRipple: clicks must list 1 to ${MAX_CLICKS} points`);
  }
  const clicks = props.clicks.map((click, index) => {
    const after = index === 0 ? -1 : props.clicks[index - 1].frame;
    if (!(click.frame > after)) throw new Error(`ClickRipple: clicks[${index}].frame must be a number after the click before it`);
    return {
      x: fraction(`clicks[${index}].x`, click.x) * video.width,
      y: fraction(`clicks[${index}].y`, click.y) * video.height,
      frame: click.frame,
    };
  });
  const entry = { x: clicks[0].x + px(260), y: clicks[0].y + px(300), frame: clicks[0].frame - TRAVEL_FRAMES };
  const at = (now: number): [number, number] => {
    let from = entry;
    for (const to of clicks) {
      if (now < to.frame) {
        const depart = Math.max(from.frame, to.frame - TRAVEL_FRAMES);
        const t = Easing.inOut(Easing.cubic)(Math.min(1, Math.max(0, (now - depart) / (to.frame - depart))));
        return [from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t];
      }
      from = to;
    }
    return [from.x, from.y];
  };
  let arrow: Path2D | null = null;
  return (
    <View
      style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}
    >
      <Canvas
        style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height }}
        draw={(context) => {
          const now = frame();
          for (const click of clicks) {
            const age = now - click.frame;
            if (age < 0 || age > RIPPLE_FRAMES) continue;
            const spread = Easing.out(Easing.cubic)(age / RIPPLE_FRAMES);
            context.fillStyle = theme.accent;
            context.strokeStyle = theme.accent;
            context.globalAlpha = age < 10 ? 1 : 1 - (age - 10) / (RIPPLE_FRAMES - 10);
            context.beginPath();
            context.arc(click.x, click.y, px(22), 0, Math.PI * 2);
            context.fill();
            for (const [delay, width] of [[0, 8], [0.3, 4]]) {
              context.globalAlpha = Math.max(0, 1 - age / RIPPLE_FRAMES);
              context.lineWidth = px(width);
              context.beginPath();
              context.arc(click.x, click.y, px(26) + px(96) * Math.max(0, spread - delay), 0, Math.PI * 2);
              context.stroke();
            }
          }
          const [x, y] = at(now);
          const pressed = clicks.some((click) => now >= click.frame - 2 && now < click.frame + 5);
          context.globalAlpha = interpolate(now, [entry.frame, entry.frame + 8], [0, 1], {
            extrapolateLeft: "clamp",
            extrapolateRight: "clamp",
          });
          context.save();
          context.translate(x, y);
          if (variant === "tap") {
            context.beginPath();
            context.arc(0, 0, px(pressed ? 34 : 46), 0, Math.PI * 2);
            context.fillStyle = pressed ? "rgba(255, 255, 255, 0.75)" : "rgba(255, 255, 255, 0.45)";
            context.fill();
            context.strokeStyle = "#ffffff";
            context.lineWidth = px(5);
            context.stroke();
          } else {
            const scale = px(pressed ? 72 : 84) / 24;
            context.scale(scale, scale);
            context.translate(-5, -3);
            arrow ??= new Path2D(ARROW);
            context.fillStyle = "#ffffff";
            context.strokeStyle = "#0f172a";
            context.lineWidth = 1.5;
            context.lineJoin = "round";
            context.fill(arrow);
            context.stroke(arrow);
          }
          context.restore();
          context.globalAlpha = 1;
        }}
      />
    </View>
  );
}
