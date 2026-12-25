import { Text, View } from "nsh";
import { Img, Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme, type ImgProps } from "supermotion";

const MAX_FACES = 7;
const FILLS = ["#1d4ed8", "#0f766e", "#7c3aed", "#b45309", "#be123c", "#334155", "#15803d"];

export type AvatarClusterProps = {
  people: { name: string; image?: ImgProps["src"] }[];
  more?: number;
  caption?: string;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`AvatarCluster: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function countOf(prop: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 999_999_999) {
    throw new Error(`AvatarCluster: ${prop} must be a whole number from 0 to 999999999`);
  }
  return value;
}

function initials(name: string): string {
  const words = name.trim().split(/\s+/);
  return words.slice(0, 2).map((word) => Array.from(word)[0].toUpperCase()).join("");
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

export function AvatarCluster(props: AvatarClusterProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.people) || props.people.length < 2 || props.people.length > MAX_FACES) {
    throw new Error(`AvatarCluster: people must list 2 to ${MAX_FACES} people`);
  }
  const people = props.people.map((person, index) => ({ name: textOf(`people[${index}].name`, person.name, 30), image: person.image }));
  const more = countOf("more", props.more ?? 0);
  if (more > 999_999) throw new Error("AvatarCluster: more must be at most 999999");
  const caption = props.caption === undefined ? undefined : textOf("caption", props.caption, 40);
  const faces = people.length + (more > 0 ? 1 : 0);
  const size = Math.min(px(200), (video.width - px(120)) / (1 + (faces - 1) * 0.84));
  const face = (index: number) => ({
    width: size,
    height: size,
    marginLeft: index === 0 ? 0 : -size * 0.16,
    borderRadius: size / 2,
    borderWidth: size * 0.05,
    borderColor: theme.background,
    opacity: ramp(frame(), 2 + index * 4, 8),
    transform: `scale(${0.6 + 0.4 * ramp(frame(), 2 + index * 4, 12)})`,
  });
  const center = { alignItems: "center", justifyContent: "center" } as const;
  const font = { fontFamily: theme.fontFamily, fontWeight: 800 } as const;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", gap: px(52), opacity: leave(frame(), props.durationInFrames) }}>
      <View style={{ flexDirection: "row" }}>
        {people.map((person, index) =>
          person.image === undefined ? (
            <View style={{ ...face(index), ...center, backgroundColor: FILLS[index] }}>
              <Text style={{ ...font, color: "#ffffff", fontSize: size * 0.28 }}>{initials(person.name)}</Text>
            </View>
          ) : (
            <Img src={person.image} style={{ ...face(index), objectFit: "cover" }} />
          ),
        )}
        {more === 0 ? null : (
          <View style={{ ...face(people.length), ...center, backgroundColor: theme.accent }}>
            <Text style={{ ...font, color: theme.background, fontSize: Math.min(size * 0.28, (size * 1.2) / (String(more).length + 1)), fontVariant: "tabular-nums" }}>
              {`+${more}`}
            </Text>
          </View>
        )}
      </View>
      {caption === undefined ? null : (
        <Text style={{ ...font, color: theme.foreground, fontSize: px(56), textAlign: "center", maxWidth: video.width - px(120), opacity: ramp(frame(), 2 + faces * 4, 12) }}>{caption}</Text>
      )}
    </View>
  );
}
