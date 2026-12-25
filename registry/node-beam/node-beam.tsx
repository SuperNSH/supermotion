import { Canvas, Text, View, type CanvasRenderingContext2D } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_SIDE = 4;

export type NodeBeamProps = {
  sources: string[];
  hub: string;
  targets?: string[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

type Point = [number, number];
type Link = [Point, Point, Point, Point];

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`NodeBeam: ${prop} must be a non-empty string of at most ${max} characters`);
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

function along([a, b, c, d]: Link, t: number): Point {
  const s = 1 - t;
  return [
    s * s * s * a[0] + 3 * s * s * t * b[0] + 3 * s * t * t * c[0] + t * t * t * d[0],
    s * s * s * a[1] + 3 * s * s * t * b[1] + 3 * s * t * t * c[1] + t * t * t * d[1],
  ];
}

function stroke(context: CanvasRenderingContext2D, link: Link, from: number, to: number, color: string, width: number): void {
  if (to <= from) return;
  context.beginPath();
  for (let step = 0; step <= 24; step++) {
    const [x, y] = along(link, from + ((to - from) * step) / 24);
    if (step === 0) context.moveTo(x, y);
    else context.lineTo(x, y);
  }
  context.strokeStyle = color;
  context.lineWidth = width;
  context.stroke();
}

export function NodeBeam(props: NodeBeamProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const side = (prop: string, value: unknown, min: number): string[] => {
    if (!Array.isArray(value) || value.length < min || value.length > MAX_SIDE) {
      throw new Error(`NodeBeam: ${prop} must list ${min} to ${MAX_SIDE} names`);
    }
    return value.map((name, index) => textOf(`${prop}[${index}]`, name, 14));
  };
  const sources = side("sources", props.sources, 1);
  const targets = side("targets", props.targets ?? [], 0);
  const hub = textOf("hub", props.hub, 14);
  const wide = video.width > video.height;
  const nodeHeight = px(wide ? 116 : 108);
  const nodeWidth = (count: number): number => (wide ? px(340) : Math.min(px(400), (video.width - px(80) - (count - 1) * px(24)) / Math.max(1, count)));
  const labelSize = (count: number): number => Math.min(px(40), nodeWidth(count) / 8);
  const hubWidth = px(380);
  const hubHeight = px(168);
  const centre: Point = [video.width / 2, video.height / 2];
  const reach = wide ? Math.min(video.width / 2 - px(260), px(660)) : Math.min(video.height / 2 - px(220), px(520));
  const place = (count: number, index: number, direction: number): Point => {
    const spread = index - (count - 1) / 2;
    return wide
      ? [centre[0] + direction * reach, centre[1] + spread * Math.min(px(230), (video.height - px(200)) / count)]
      : [centre[0] + spread * (nodeWidth(count) + px(24)), centre[1] + direction * reach];
  };
  const from = sources.map((_, index) => place(sources.length, index, -1));
  const to = targets.map((_, index) => place(targets.length, index, 1));
  const link = (a: Point, b: Point): Link => {
    const middle = wide ? (a[0] + b[0]) / 2 : (a[1] + b[1]) / 2;
    return wide ? [a, [middle, a[1]], [middle, b[1]], b] : [a, [a[0], middle], [b[0], middle], b];
  };
  const hubEdge = (direction: number): Point => (wide ? [centre[0] + (direction * hubWidth) / 2, centre[1]] : [centre[0], centre[1] + (direction * hubHeight) / 2]);
  const edge = ([x, y]: Point, count: number, direction: number): Point =>
    wide ? [x + (direction * nodeWidth(count)) / 2, y] : [x, y + (direction * nodeHeight) / 2];
  const links: { link: Link; at: number }[] = [
    ...from.map((point, index) => ({ link: link(edge(point, sources.length, 1), hubEdge(-1)), at: 10 + index * 3 })),
    ...to.map((point, index) => ({ link: link(hubEdge(1), edge(point, targets.length, -1)), at: 22 + index * 3 })),
  ];
  const node = (label: string, [x, y]: Point, width: number, height: number, size: number, at: number, main: boolean) => (
    <View
      style={{
        position: "absolute",
        left: x - width / 2,
        top: y - height / 2,
        width,
        height,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: px(28),
        borderWidth: px(main ? 6 : 2),
        borderColor: main ? theme.accent : "rgba(127, 127, 127, 0.4)",
        backgroundColor: theme.background,
        boxShadow: `0 ${px(18)}px ${px(40)}px rgba(0, 0, 0, 0.35)`,
        opacity: ramp(frame(), at, 10),
        transform: `scale(${0.85 + 0.15 * ramp(frame(), at, 14)})`,
      }}
    >
      <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: size, fontWeight: main ? 800 : 700 }}>{label}</Text>
    </View>
  );
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}>
      <Canvas
        style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height }}
        draw={(context) => {
          context.lineCap = "round";
          links.forEach(({ link: line, at }, index) => {
            stroke(context, line, 0, ramp(frame(), at, 14), "rgba(127, 127, 127, 0.55)", px(5));
            const since = frame() - at - 14;
            if (since < 0) return;
            const head = ((since + index * 11) % 36) / 30;
            stroke(context, line, Math.max(0, head - 0.3), Math.min(1, head), theme.accent, px(10));
          });
        }}
      />
      {sources.map((label, index) => node(label, from[index], nodeWidth(sources.length), nodeHeight, labelSize(sources.length), 2 + index * 3, false))}
      {node(hub, centre, hubWidth, hubHeight, px(46), 6, true)}
      {targets.map((label, index) => node(label, to[index], nodeWidth(targets.length), nodeHeight, labelSize(targets.length), 14 + index * 3, false))}
    </View>
  );
}
