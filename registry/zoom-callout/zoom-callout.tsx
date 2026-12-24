import { Canvas, Text, View, type JSX } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

export type ZoomCalloutProps = {
  children: JSX.Element;
  region: { x: number; y: number; width: number; height: number };
  zoom?: number;
  label?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(`ZoomCallout: ${prop} must be a non-empty string`);
  return value;
}

function fraction(prop: string, value: unknown): number {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new Error(`ZoomCallout: ${prop} must be a number from 0 to 1`);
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

export function ZoomCallout(props: ZoomCalloutProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const label = props.label === undefined ? undefined : textOf("label", props.label);
  const asked = props.zoom ?? 2.5;
  if (!(asked > 1 && asked <= 8)) throw new Error("ZoomCallout: zoom must be above 1 and at most 8");
  const w = fraction("region.width", props.region?.width) * video.width;
  const h = fraction("region.height", props.region?.height) * video.height;
  if (w === 0 || h === 0) throw new Error("ZoomCallout: region must have a width and a height");
  const cx = fraction("region.x", props.region?.x) * video.width + w / 2;
  const cy = fraction("region.y", props.region?.y) * video.height + h / 2;
  const tall = video.height > video.width;
  const zoom = Math.min(asked, (video.width * (tall ? 0.86 : 0.55)) / w, (video.height * (tall ? 0.36 : 0.55)) / h);
  const margin = px(90);
  const ix = tall ? video.width / 2 : cx < video.width / 2 ? video.width - margin - (w * zoom) / 2 : margin + (w * zoom) / 2;
  const iy = tall
    ? video.height * (cy < video.height / 2 ? 0.7 : 0.3)
    : cy < video.height / 2
      ? video.height - margin - (h * zoom) / 2
      : margin + (h * zoom) / 2;
  const open = (): number =>
    interpolate(frame(), [10, 30], [0, 1], { easing: Easing.inOut(Easing.cubic), extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const scale = (): number => 1 + (zoom - 1) * open();
  const x = (): number => cx + (ix - cx) * open();
  const y = (): number => cy + (iy - cy) * open();
  const full = { position: "absolute", left: 0, top: 0, width: video.width, height: video.height } as const;
  return (
    <View style={full}>
      <View style={full}>{props.children}</View>
      <View style={{ ...full, opacity: ramp(frame(), 4, 8) * leave(frame(), props.durationInFrames) }}>
        <View
          style={{
            position: "absolute",
            left: cx - w / 2,
            top: cy - h / 2,
            width: w,
            height: h,
            borderWidth: px(5),
            borderColor: theme.accent,
            borderRadius: px(10),
          }}
        />
        <Canvas
          style={full}
          draw={(context) => {
            const dx = x() - cx;
            const dy = y() - cy;
            const edge = (width: number, height: number): number =>
              Math.min(width / 2 / Math.max(1e-6, Math.abs(dx)), height / 2 / Math.max(1e-6, Math.abs(dy)));
            const from = edge(w, h);
            const to = 1 - edge(w * scale(), h * scale());
            if (to <= from) return;
            context.beginPath();
            context.moveTo(cx + dx * from, cy + dy * from);
            context.lineTo(cx + dx * to, cy + dy * to);
            context.strokeStyle = theme.accent;
            context.lineWidth = px(5);
            context.stroke();
          }}
        />
        <View
          style={{
            position: "absolute",
            left: x() - (w * scale()) / 2,
            top: y() - (h * scale()) / 2,
            width: w * scale(),
            height: h * scale(),
            overflow: "hidden",
            borderRadius: px(18),
            backgroundColor: theme.background,
            boxShadow: `0 ${px(18)}px ${px(50)}px rgba(0, 0, 0, 0.5)`,
          }}
        >
          <View
            style={{
              ...full,
              left: (w * scale()) / 2 - cx,
              top: (h * scale()) / 2 - cy,
              transform: `translate(${(scale() - 1) * (video.width / 2 - cx)}px, ${(scale() - 1) * (video.height / 2 - cy)}px) scale(${scale()})`,
            }}
          >
            {props.children}
          </View>
          <View
            style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderWidth: px(6), borderColor: theme.accent, borderRadius: px(18) }}
          />
        </View>
        {label === undefined ? null : (
          <View
            style={{
              position: "absolute",
              left: ix - (w * zoom) / 2,
              top: iy > cy ? iy + (h * zoom) / 2 + px(16) : iy - (h * zoom) / 2 - px(76),
              width: w * zoom,
              flexDirection: "row",
              justifyContent: "center",
              opacity: ramp(frame(), 28, 8),
            }}
          >
            <View style={{ paddingHorizontal: px(24), paddingVertical: px(10), borderRadius: px(14), backgroundColor: theme.background }}>
              <Text style={{ fontFamily: theme.fontFamily, fontSize: px(34), fontWeight: 600, color: theme.foreground }}>{label}</Text>
            </View>
          </View>
        )}
      </View>
    </View>
  );
}
