import { Text, View } from "nsh";
import { Easing, Icon, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_ICONS = 10;
const DEFAULT_ICONS = [
  "M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z",
  "M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z",
  "M13 3 5 14h6l-1 7 8-11h-6z",
  "M4 5h16v11H9l-5 4z",
  "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM4 12h16M12 4c3 3 3 13 0 16M12 4c-3 3-3 13 0 16",
  "M5 11h14v9H5zM8 11V8a4 4 0 0 1 8 0v3",
  "M4 7h16v12H4zM4 8l8 6 8-6",
];

export type OrbitIconsProps = {
  center: string;
  icons?: string[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`OrbitIcons: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function OrbitIcons(props: OrbitIconsProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const center = textOf("center", props.center, 10);
  const given = props.icons ?? DEFAULT_ICONS;
  if (!Array.isArray(given) || given.length < 2 || given.length > MAX_ICONS) {
    throw new Error(`OrbitIcons: icons must list 2 to ${MAX_ICONS} SVG paths`);
  }
  const icons = given.map((icon, index) => textOf(`icons[${index}]`, icon, 2000));
  const radius = Math.min(video.width, video.height) / 2 - px(96);
  const inner = icons.length > 4 ? Math.floor(icons.length * 0.4) : 0;
  const rings = inner === 0 ? [{ size: radius * 0.8, icons, turn: 1 }] : [
    { size: radius * 0.58, icons: icons.slice(0, inner), turn: -1 },
    { size: radius, icons: icons.slice(inner), turn: 1 },
  ];
  const cx = video.width / 2;
  const cy = video.height / 2;
  const chip = px(128);
  const hub = px(280);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, opacity: leave(frame(), props.durationInFrames) }}>
      {rings.map((ring, at) => (
        <View
          style={{
            position: "absolute",
            left: cx - ring.size,
            top: cy - ring.size,
            width: ring.size * 2,
            height: ring.size * 2,
            borderRadius: ring.size,
            borderWidth: px(3),
            borderColor: "rgba(127, 127, 127, 0.4)",
            opacity: ramp(frame(), at * 6, 12),
            transform: `scale(${0.8 + 0.2 * ramp(frame(), at * 6, 20)})`,
          }}
        />
      ))}
      {rings.map((ring, at) =>
        ring.icons.map((icon, index) => {
          const angle = (): number => ((index + at * 0.5) / ring.icons.length) * Math.PI * 2 - Math.PI / 2 + (ring.turn * frame() * Math.PI * 2) / (video.fps * 14);
          const start = 6 + at * 6 + index * 3;
          return (
            <View
              style={{
                position: "absolute",
                left: cx + Math.cos(angle()) * ring.size - chip / 2,
                top: cy + Math.sin(angle()) * ring.size - chip / 2,
                width: chip,
                height: chip,
                alignItems: "center",
                justifyContent: "center",
                borderRadius: chip / 2,
                borderWidth: px(3),
                borderColor: "rgba(127, 127, 127, 0.4)",
                backgroundColor: theme.background,
                boxShadow: `0 ${px(12)}px ${px(30)}px rgba(0, 0, 0, 0.35)`,
                opacity: ramp(frame(), start, 10),
                transform: `scale(${0.5 + 0.5 * ramp(frame(), start, 14)})`,
              }}
            >
              <Icon path={icon} size={64} strokeWidth={2} color={theme.accent} />
            </View>
          );
        }),
      )}
      <View
        style={{
          position: "absolute",
          left: cx - hub / 2,
          top: cy - hub / 2,
          width: hub,
          height: hub,
          alignItems: "center",
          justifyContent: "center",
          borderRadius: hub / 2,
          backgroundColor: theme.accent,
          boxShadow: `0 ${px(24)}px ${px(60)}px rgba(0, 0, 0, 0.4)`,
          opacity: ramp(frame(), 0, 10),
          transform: `scale(${0.7 + 0.3 * ramp(frame(), 0, 18)})`,
        }}
      >
        <Text style={{ fontFamily: theme.fontFamily, color: theme.background, fontSize: px(center.length > 6 ? 42 : 60), fontWeight: 800 }}>{center}</Text>
      </View>
    </View>
  );
}
