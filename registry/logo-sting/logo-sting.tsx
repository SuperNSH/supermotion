import { Canvas, Path2D, Text, View } from "nsh";
import { Easing, getSubpaths, interpolate, pathLength, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const VARIANTS = ["draw-on", "assemble", "flash", "rings"] as const;
const DEFAULT_MARK = "M12 1.5 L22.5 12 L12 22.5 L1.5 12 Z M12 7 L7 12 L12 17 L17 12 Z";

export type LogoStingProps = {
  name: string;
  path?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`LogoSting: ${prop} must be a string of 1 to ${max} characters`);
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

export function LogoSting(props: LogoStingProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "draw-on";
  if (!VARIANTS.includes(variant)) throw new Error(`LogoSting: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  const name = textOf("name", props.name, 24);
  const path = props.path === undefined ? DEFAULT_MARK : textOf("path", props.path, 4000);
  const stage = px(760);
  const size = px(340);
  const full = { position: "absolute", left: 0, top: 0, width: video.width, height: video.height } as const;
  let mark: Path2D | null = null;
  let longest = 0;
  return (
    <View style={{ ...full, alignItems: "center", justifyContent: "center", backgroundColor: theme.background }}>
      <View style={{ alignItems: "center", opacity: leave(frame(), props.durationInFrames) }}>
        <Canvas
          style={{ width: stage, height: stage, marginVertical: -(stage - size) / 2 }}
          draw={(context, canvas) => {
            const now = frame();
            const shape = (mark ??= new Path2D(path));
            const unit = canvas.width / stage;
            const paint = (scale: number, alpha: number, dx = 0, dy = 0) => {
              context.save();
              context.globalAlpha = alpha;
              context.translate(canvas.width / 2 + dx * unit, canvas.height / 2 + dy * unit);
              context.scale((size * unit * scale) / 24, (size * unit * scale) / 24);
              context.translate(-12, -12);
              context.fillStyle = theme.accent;
              context.fill(shape);
              context.restore();
            };
            if (variant === "draw-on") {
              const drawn = Easing.inOut(Easing.cubic)(Math.min(1, now / 24));
              context.save();
              context.globalAlpha = now === 0 ? 0 : 1 - ramp(now, 24, 10);
              context.translate(canvas.width / 2, canvas.height / 2);
              context.scale((size * unit) / 24, (size * unit) / 24);
              context.translate(-12, -12);
              context.strokeStyle = theme.accent;
              context.lineWidth = 0.5;
              context.lineJoin = "round";
              longest ||= Math.max(...getSubpaths(path).map(pathLength));
              context.setLineDash([longest, longest]);
              context.lineDashOffset = longest * (1 - drawn);
              context.stroke(shape);
              context.restore();
              paint(1, ramp(now, 20, 12));
            } else if (variant === "assemble") {
              const landed = ramp(now, 2, 24);
              const apart = (1 - landed) * px(190);
              for (const [sx, sy] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
                context.save();
                context.translate(sx * apart * unit, sy * apart * unit);
                context.beginPath();
                context.rect(sx < 0 ? 0 : canvas.width / 2, sy < 0 ? 0 : canvas.height / 2, canvas.width / 2, canvas.height / 2);
                context.clip();
                paint(1, ramp(now, 0, 14));
                context.restore();
              }
            } else if (variant === "flash") {
              const hit = interpolate(now, [2, 12], [0, 1], { easing: Easing.in(Easing.cubic), extrapolateLeft: "clamp", extrapolateRight: "clamp" });
              paint(2.1 - 1.1 * hit, hit);
            } else {
              for (let ring = 0; ring < 3; ring++) {
                const age = (now - 8 - ring * 7) / 30;
                if (age <= 0 || age >= 1) continue;
                context.save();
                context.globalAlpha = 1 - age;
                context.strokeStyle = theme.accent;
                context.lineWidth = px(10) * (1 - age) * unit;
                context.beginPath();
                context.arc(canvas.width / 2, canvas.height / 2, (size * 0.45 + px(200) * Easing.out(Easing.cubic)(age)) * unit, 0, Math.PI * 2);
                context.stroke();
                context.restore();
              }
              const pop = interpolate(now, [2, 18], [0, 1], { easing: Easing.out(Easing.back(2)), extrapolateLeft: "clamp", extrapolateRight: "clamp" });
              paint(pop, Math.min(1, pop));
            }
          }}
        />
        <Text
          style={{
            marginTop: px(56),
            fontFamily: theme.fontFamily,
            fontSize: px(96),
            fontWeight: 800,
            letterSpacing: px(2),
            textAlign: "center",
            color: theme.foreground,
            opacity: ramp(frame(), 22, 12),
            transform: `translateY(${(1 - ramp(frame(), 22, 18)) * px(36)}px)`,
          }}
        >
          {name}
        </Text>
      </View>
      {variant === "flash" ? (
        <View
          style={{
            ...full,
            backgroundColor: "#ffffff",
            opacity: interpolate(frame(), [6, 12, 24], [0, 0.9, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }),
          }}
        />
      ) : null}
    </View>
  );
}
