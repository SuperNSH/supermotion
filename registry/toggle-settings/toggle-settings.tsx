import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_SETTINGS = 6;

export type ToggleSettingsProps = {
  settings: { label: string; detail?: string; on?: boolean }[];
  title?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`ToggleSettings: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function ToggleSettings(props: ToggleSettingsProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.settings) || props.settings.length === 0 || props.settings.length > MAX_SETTINGS) {
    throw new Error(`ToggleSettings: settings must list 1 to ${MAX_SETTINGS} settings`);
  }
  const settings = props.settings.map((setting, index) => ({
    label: textOf(`settings[${index}].label`, setting.label, 28),
    detail: setting.detail === undefined ? undefined : textOf(`settings[${index}].detail`, setting.detail, 40),
    on: setting.on ?? true,
  }));
  const title = props.title === undefined ? undefined : textOf("title", props.title, 30);
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(20, (total * 0.55) / settings.length);
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View
        style={{
          width: Math.min(video.width - px(120), px(1000)),
          paddingHorizontal: px(52),
          paddingVertical: px(30),
          borderRadius: px(44),
          borderWidth: px(2),
          borderColor: "rgba(127, 127, 127, 0.3)",
          backgroundColor: theme.background,
          boxShadow: `0 ${px(30)}px ${px(80)}px rgba(0, 0, 0, 0.35)`,
          opacity: ramp(frame(), 0, 10),
          transform: `translateY(${(1 - ramp(frame(), 0, 16)) * px(50)}px)`,
        }}
      >
        {title === undefined ? null : (
          <View style={{ paddingVertical: px(20) }}>
            <Text style={{ ...font, fontSize: px(52), fontWeight: 800 }}>{title}</Text>
          </View>
        )}
        {settings.map((setting, index) => {
          const flip = (): number => (setting.on ? ramp(frame(), 16 + index * each, 9) : 0);
          return (
            <View
              style={{
                height: px(132),
                flexDirection: "row",
                alignItems: "center",
                gap: px(28),
                borderTopWidth: index === 0 && title === undefined ? 0 : px(2),
                borderColor: "rgba(127, 127, 127, 0.25)",
              }}
            >
              <View style={{ flexGrow: 1, flexShrink: 1, gap: px(4) }}>
                <Text style={{ ...font, fontSize: px(40), fontWeight: 700 }}>{setting.label}</Text>
                {setting.detail === undefined ? null : <Text style={{ ...font, fontSize: px(28), opacity: 0.66 }}>{setting.detail}</Text>}
              </View>
              <View style={{ width: px(124), height: px(72), borderRadius: px(36), backgroundColor: "rgba(127, 127, 127, 0.4)" }}>
                <View style={{ position: "absolute", left: 0, top: 0, width: px(124), height: px(72), borderRadius: px(36), backgroundColor: theme.accent, opacity: flip() }} />
                <View
                  style={{
                    position: "absolute",
                    left: px(8) + flip() * px(52),
                    top: px(8),
                    width: px(56),
                    height: px(56),
                    borderRadius: px(28),
                    backgroundColor: "#ffffff",
                    boxShadow: `0 ${px(4)}px ${px(10)}px rgba(0, 0, 0, 0.35)`,
                  }}
                />
              </View>
            </View>
          );
        })}
      </View>
    </View>
  );
}
