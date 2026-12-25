import { Canvas, Text, View, type JSX } from "nsh";
import { Easing, interpolate, readableInk, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_AREAS = 8;
const MOVE_FRAMES = 12;

export type SpotlightArea = { x: number; y: number; width: number; height: number; label?: string };

export type SpotlightStepsProps = {
  areas: SpotlightArea[];
  everyFrames?: number;
  dim?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
  children?: JSX.Element;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`SpotlightSteps: ${prop} must be a string of 1 to ${max} characters`);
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

function fraction(prop: string, value: unknown): number {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new Error(`SpotlightSteps: ${prop} must be a number from 0 to 1`);
  return value;
}

export function SpotlightSteps(props: SpotlightStepsProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const style = useTheme();
  const theme = { ...toBlockTheme(style), ...props.theme };
  if (!Array.isArray(props.areas) || props.areas.length === 0 || props.areas.length > MAX_AREAS) {
    throw new Error(`SpotlightSteps: areas must list 1 to ${MAX_AREAS} areas`);
  }
  const areas = props.areas.map((area, index) => ({
    x: fraction(`areas[${index}].x`, area.x) * video.width,
    y: fraction(`areas[${index}].y`, area.y) * video.height,
    width: fraction(`areas[${index}].width`, area.width) * video.width,
    height: fraction(`areas[${index}].height`, area.height) * video.height,
    label: area.label === undefined ? undefined : textOf(`areas[${index}].label`, area.label, 60),
  }));
  const every = props.everyFrames ?? 45;
  if (!Number.isInteger(every) || every <= MOVE_FRAMES) {
    throw new Error(`SpotlightSteps: everyFrames must be a whole number above ${MOVE_FRAMES}, got ${every}`);
  }
  const dim = props.dim ?? 0.72;
  if (!(dim >= 0 && dim <= 1)) throw new Error(`SpotlightSteps: dim must be a number from 0 to 1, got ${dim}`);
  const step = (): number => Math.min(areas.length - 1, Math.floor(frame() / every));
  const hole = () => {
    const to = areas[step()];
    const from = areas[Math.max(0, step() - 1)];
    const t = Easing.inOut(Easing.cubic)(Math.min(1, (frame() - step() * every) / MOVE_FRAMES));
    const mix = (a: number, b: number) => a + (b - a) * t;
    return { x: mix(from.x, to.x), y: mix(from.y, to.y), width: mix(from.width, to.width), height: mix(from.height, to.height) };
  };
  const full = { position: "absolute", left: 0, top: 0, width: video.width, height: video.height } as const;
  return (
    <View style={full}>
      {props.children}
      <View style={{ ...full, opacity: ramp(frame(), 0, 10) * leave(frame(), props.durationInFrames) }}>
        <Canvas
          style={full}
          draw={(context) => {
            const { x, y, width, height } = hole();
            const radius = Math.min(px(20), width / 2, height / 2);
            const outline = () => {
              context.moveTo(x + radius, y);
              context.arc(x + radius, y + radius, radius, -Math.PI / 2, -Math.PI, true);
              context.arc(x + radius, y + height - radius, radius, Math.PI, Math.PI / 2, true);
              context.arc(x + width - radius, y + height - radius, radius, Math.PI / 2, 0, true);
              context.arc(x + width - radius, y + radius, radius, 0, -Math.PI / 2, true);
              context.closePath();
            };
            context.beginPath();
            context.rect(0, 0, video.width, video.height);
            outline();
            context.fillStyle = `rgba(0, 0, 0, ${dim})`;
            context.fill();
            context.beginPath();
            outline();
            context.strokeStyle = theme.accent;
            context.lineWidth = px(6);
            context.stroke();
          }}
        />
        {areas.map((area, index) => {
          if (area.label === undefined) return null;
          const room = px(720);
          const center = Math.min(video.width - room / 2, Math.max(room / 2, area.x + area.width / 2));
          const below = area.y + area.height + px(130) < video.height;
          return (
            <View
              style={{
                position: "absolute",
                left: center - room / 2,
                width: room,
                top: below ? area.y + area.height + px(28) : Math.max(0, area.y - px(104)),
                alignItems: "center",
                opacity: step() === index ? ramp(frame(), index * every + MOVE_FRAMES - 4, 8) : 0,
              }}
            >
              <View style={{ paddingHorizontal: px(30), paddingVertical: px(16), borderRadius: px(40), backgroundColor: theme.accent }}>
                <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 700, color: readableInk(theme.accent, style) }}>
                  {area.label}
                </Text>
              </View>
            </View>
          );
        })}
      </View>
    </View>
  );
}
