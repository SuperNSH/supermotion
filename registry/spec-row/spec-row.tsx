import { Canvas, Path2D, Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const ICONS = {
  bed: "M3 19V5M3 15h18v4M21 15v-3a3 3 0 0 0-3-3h-7v6M5 10a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
  bath: "M4 12V6a2.5 2.5 0 0 1 5 0M2 12h20M4 12v2a5 5 0 0 0 5 5h6a5 5 0 0 0 5-5v-2M7 19l-1 2M17 19l1 2",
  area: "M4 4h16v16H4zM8 12V8h4M16 12v4h-4M8 8l8 8",
  car: "M3 17v-5l2-6h14l2 6v5zM3 12h18M6 17v2M18 17v2M7 14.5h1M16 14.5h1",
  calendar: "M4 6h16v15H4zM4 11h16M8 3v5M16 3v5",
  pin: "M12 21c5-5 7-8 7-11a7 7 0 0 0-14 0c0 3 2 6 7 11zM9.5 10a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
};

export type SpecRowProps = {
  specs: { value: string | number; label: string; icon?: keyof typeof ICONS; path?: string }[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`SpecRow: ${prop} must be a string of 1 to ${max} characters`);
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

export function SpecRow(props: SpecRowProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.specs) || props.specs.length === 0 || props.specs.length > 5) {
    throw new Error("SpecRow: specs must list 1 to 5 entries");
  }
  const specs = props.specs.map((spec, index) => {
    if (spec.icon !== undefined && !(spec.icon in ICONS)) {
      throw new Error(`SpecRow: specs[${index}].icon "${spec.icon}" is not one of ${Object.keys(ICONS).join(", ")}`);
    }
    return {
      value: textOf(`specs[${index}].value`, String(spec.value), 8),
      label: textOf(`specs[${index}].label`, spec.label, 14),
      path: spec.path ?? (spec.icon === undefined ? undefined : ICONS[spec.icon]),
    };
  });
  const columns = video.height > video.width && specs.length > 3 ? (specs.length === 4 ? 2 : 3) : specs.length;
  const cell = Math.min(px(360), Math.floor((video.width - px(160)) / columns));
  const icon = px(112);
  const fitted = (texts: string[], fontSize: number, fontWeight: number) => {
    const widths = texts.map((text) => useMeasureText({ text, fontFamily: theme.fontFamily, fontSize, fontWeight }));
    return (): number => Math.floor(fontSize * Math.min(1, (cell - px(24)) / Math.max(...widths.map((measured) => measured().width))));
  };
  const valueSize = fitted(specs.map((spec) => spec.value), px(88), 800);
  const labelSize = fitted(specs.map((spec) => spec.label), px(40), 500);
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
          width: cell * columns + px(64),
          flexDirection: "row",
          flexWrap: "wrap",
          justifyContent: "center",
          rowGap: px(48),
          paddingHorizontal: px(32),
          paddingVertical: px(48),
          borderRadius: px(36),
          backgroundColor: theme.background,
          boxShadow: `0 ${px(24)}px ${px(64)}px rgba(0, 0, 0, 0.4)`,
          opacity: ramp(frame(), 0, 8),
        }}
      >
        {specs.map((spec, index) => {
          const at = 4 + index * 8;
          const path = spec.path;
          let shape: Path2D | null = null;
          return (
            <View
              style={{
                width: cell,
                alignItems: "center",
                gap: px(8),
                opacity: ramp(frame(), at, 8),
                transform: `translateY(${(1 - ramp(frame(), at, 14)) * px(40)}px)`,
              }}
            >
              {path === undefined ? null : (
                <Canvas
                  style={{ width: icon, height: icon }}
                  draw={(context, canvas) => {
                    context.save();
                    context.scale(canvas.width / 24, canvas.height / 24);
                    context.strokeStyle = theme.accent;
                    context.lineWidth = 1.8;
                    context.lineCap = "round";
                    context.lineJoin = "round";
                    context.setLineDash([200, 200]);
                    context.lineDashOffset = 200 * (1 - ramp(frame(), at, 24));
                    context.stroke((shape ??= new Path2D(path)));
                    context.restore();
                  }}
                />
              )}
              <Text style={{ fontFamily: theme.fontFamily, fontSize: valueSize(), fontWeight: 800, color: theme.foreground }}>{spec.value}</Text>
              <Text style={{ fontFamily: theme.fontFamily, fontSize: labelSize(), fontWeight: 500, color: theme.foreground, opacity: 0.72 }}>
                {spec.label}
              </Text>
            </View>
          );
        })}
      </View>
    </View>
  );
}
