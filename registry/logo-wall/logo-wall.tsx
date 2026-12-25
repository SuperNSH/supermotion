import { Text, View } from "nsh";
import { Img, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme, type ImgProps } from "supermotion";

const VARIANTS = ["grid", "rows"] as const;

export type LogoWallProps = {
  logos: { name: string; image?: ImgProps["src"] }[];
  heading?: string;
  variant?: (typeof VARIANTS)[number];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`LogoWall: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function LogoWall(props: LogoWallProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "grid";
  if (!VARIANTS.includes(variant)) throw new Error(`LogoWall: variant "${variant}" is not one of ${VARIANTS.join(", ")}`);
  if (!Array.isArray(props.logos) || props.logos.length < 3 || props.logos.length > 12) {
    throw new Error("LogoWall: logos must list 3 to 12 logos");
  }
  const logos = props.logos.map((logo, index) => ({ name: textOf(`logos[${index}].name`, logo.name, 14), image: logo.image }));
  const heading = props.heading === undefined ? undefined : textOf("heading", props.heading, 40);
  const portrait = video.height > video.width;
  const gap = px(28);
  const columns = portrait ? (logos.length > 4 ? 2 : 1) : logos.length > 8 ? 4 : logos.length === 4 ? 2 : 3;
  const width = variant === "rows" ? px(340) : Math.min(px(portrait && columns === 1 ? 640 : 420), (video.width - px(120) - gap * (columns - 1)) / columns);
  const height = px(180);
  const step = width + gap;
  const lines = portrait ? 4 : 3;
  const loop = Math.max(logos.length, Math.ceil(video.width / step) + 1);
  const tile = (logo: (typeof logos)[number], index: number) => (
    <View
      style={{
        width,
        height,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: px(28),
        borderWidth: px(2),
        borderColor: index % 3 === 0 ? theme.accent : "rgba(127, 127, 127, 0.3)",
        backgroundColor: theme.background,
      }}
    >
      {logo.image === undefined ? (
        <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: Math.min(px(48), (width - px(80)) / (logo.name.length * 0.6)), fontWeight: 800 }}>{logo.name}</Text>
      ) : (
        <Img src={logo.image} style={{ width: width - px(64), height: height - px(64), objectFit: "contain" }} />
      )}
    </View>
  );
  const offset = (line: number, slot: number): number => {
    const travel = slot * step + (line % 2 === 0 ? -1 : 1) * frame() * px(3) + line * step * 0.5;
    const span = loop * step;
    return (((travel % span) + span) % span) - step;
  };
  const edge = (left: number): number => Math.min(1, Math.max(0, (Math.min(left, video.width - left - width) + px(40)) / px(60)));
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", gap: px(56), overflow: "hidden", opacity: leave(frame(), props.durationInFrames) }}>
      {heading === undefined ? null : (
        <Text style={{ fontFamily: theme.fontFamily, color: theme.foreground, fontSize: px(52), fontWeight: 700, textAlign: "center", maxWidth: video.width - px(120), opacity: ramp(frame(), 0, 10) }}>{heading}</Text>
      )}
      {variant === "grid" ? (
        <View style={{ width: width * columns + gap * (columns - 1), flexDirection: "row", flexWrap: "wrap", justifyContent: "center", gap }}>
          {logos.map((logo, index) => (
            <View style={{ opacity: ramp(frame(), 2 + index * 3, 10), transform: `scale(${0.85 + 0.15 * ramp(frame(), 2 + index * 3, 14)})` }}>{tile(logo, index)}</View>
          ))}
        </View>
      ) : (
        <View style={{ width: video.width, height: lines * height + (lines - 1) * gap, opacity: ramp(frame(), 0, 12) }}>
          {Array.from({ length: lines }, (_, line) =>
            Array.from({ length: loop }, (_, slot) => (
              <View style={{ position: "absolute", left: offset(line, slot), top: line * (height + gap), opacity: edge(offset(line, slot)) }}>
                {tile(logos[(slot + line * 2) % logos.length], slot)}
              </View>
            )),
          )}
        </View>
      )}
    </View>
  );
}
