import { Canvas, Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const LEVELS = [0.3, 0.55, 0.78, 1];
const DAY = 86_400_000;

export type ContributionGridProps = {
  values: number[];
  start?: string;
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function timeOf(start: string): number {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(start));
  const time = match ? Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])) : NaN;
  if (!match || new Date(time).getUTCMonth() !== Number(match[2]) - 1 || new Date(time).getUTCDate() !== Number(match[3])) {
    throw new Error(`ContributionGrid: start must be a date like "2026-01-31", not ${JSON.stringify(start)}`);
  }
  return time;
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

export function ContributionGrid(props: ContributionGridProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const values = props.values;
  if (!Array.isArray(values) || values.length < 1 || values.length > 371 || !values.every((value) => Number.isFinite(value) && value >= 0)) {
    throw new Error("ContributionGrid: values must list 1 to 371 numbers, none below 0");
  }
  if (props.title !== undefined && (typeof props.title !== "string" || props.title.trim() === "" || props.title.length > 60)) {
    throw new Error("ContributionGrid: title must be a non-empty string of at most 60 characters");
  }
  const first = props.start === undefined ? null : timeOf(props.start);
  const offset = first === null ? 0 : new Date(first).getUTCDay();
  const weeks = Math.ceil((offset + values.length) / 7);
  const peak = Math.max(...values);
  const step = Math.min(px(90), (video.width - px(120)) / weeks, (video.height - px(320)) / 7);
  const gap = step * 0.18;
  const labelSize = px(28);
  const top = first === null ? 0 : labelSize * 1.6;
  const width = weeks * step - gap;
  const height = top + 7 * step - gap;
  const months: { column: number; name: string }[] = [];
  if (first !== null) {
    let month = -1;
    for (let column = 0; column < weeks; column++) {
      const next = new Date(first + Math.max(0, column * 7 - offset) * DAY).getUTCMonth();
      const last = months[months.length - 1];
      if (next !== month && (last === undefined || (column - last.column) * step >= labelSize * 2.6) && column * step + labelSize * 2 <= width) {
        months.push({ column, name: MONTHS[next] });
      }
      month = next;
    }
  }
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", gap: px(40), opacity: leave(frame(), props.durationInFrames) * ramp(frame(), 0, 10) }}>
      {props.title === undefined ? null : (
        <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(56), fontWeight: 800, textAlign: "center", maxWidth: video.width - px(120) }}>
          {props.title}
        </Text>
      )}
      <Canvas
        style={{ width, height }}
        draw={(cx) => {
          const now = frame();
          cx.font = `600 ${labelSize}px ${theme.fontFamily}`;
          cx.textBaseline = "top";
          cx.fillStyle = theme.foreground;
          cx.globalAlpha = 0.65;
          months.forEach((month) => cx.fillText(month.name, month.column * step, 0));
          values.forEach((value, day) => {
            const column = Math.floor((offset + day) / 7);
            const local = ramp(now, 6 + (column * 18) / weeks, 8);
            if (local <= 0) return;
            const level = value === 0 ? -1 : Math.ceil((value / peak) * LEVELS.length) - 1;
            const size = (step - gap) * local;
            const inset = (step - gap - size) / 2;
            cx.globalAlpha = level < 0 ? 0.12 : LEVELS[level];
            cx.fillStyle = level < 0 ? theme.foreground : theme.accent;
            cx.beginPath();
            cx.roundRect(column * step + inset, top + ((offset + day) % 7) * step + inset, size, size, size * 0.2);
            cx.fill();
          });
        }}
      />
    </View>
  );
}
