import { Text, View } from "nsh";
import { Easing, interpolate, toBlockTheme, useCurrentFrame, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

// Each cell is [column, row, columns, rows].
const WIDE: Record<number, number[][]> = {
  2: [[0, 0, 2, 2], [2, 0, 2, 2]],
  3: [[0, 0, 2, 2], [2, 0, 2, 1], [2, 1, 2, 1]],
  4: [[0, 0, 2, 2], [2, 0, 2, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
  5: [[0, 0, 2, 2], [2, 0, 1, 1], [3, 0, 1, 1], [2, 1, 1, 1], [3, 1, 1, 1]],
  6: [[0, 0, 2, 2], [2, 0, 2, 1], [2, 1, 2, 1], [0, 2, 1, 1], [1, 2, 2, 1], [3, 2, 1, 1]],
};
const TALL: Record<number, number[][]> = {
  2: [[0, 0, 2, 1], [0, 1, 2, 1]],
  3: [[0, 0, 2, 2], [0, 2, 1, 1], [1, 2, 1, 1]],
  4: [[0, 0, 2, 2], [0, 2, 1, 1], [1, 2, 1, 1], [0, 3, 2, 1]],
  5: [[0, 0, 2, 2], [0, 2, 1, 1], [1, 2, 1, 1], [0, 3, 1, 1], [1, 3, 1, 1]],
  6: [[0, 0, 2, 1], [0, 1, 1, 1], [1, 1, 1, 1], [0, 2, 2, 1], [0, 3, 1, 1], [1, 3, 1, 1]],
};

export type BentoGridProps = {
  tiles: { title: string; stat?: string; body?: string }[];
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`BentoGrid: ${prop} must be a non-empty string of at most ${max} characters`);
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

export function BentoGrid(props: BentoGridProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.tiles) || WIDE[props.tiles.length] === undefined) {
    throw new Error("BentoGrid: tiles must list 2 to 6 tiles");
  }
  const tiles = props.tiles.map((tile, index) => ({
    title: textOf(`tiles[${index}].title`, tile.title, 28),
    stat: tile.stat === undefined ? undefined : textOf(`tiles[${index}].stat`, tile.stat, 6),
    body: tile.body === undefined ? undefined : textOf(`tiles[${index}].body`, tile.body, 60),
  }));
  const wide = video.width > video.height;
  const cells = (wide ? WIDE : TALL)[tiles.length];
  const columns = wide ? 4 : 2;
  const rows = Math.max(...cells.map(([, row, , span]) => row + span));
  const gap = px(24);
  const width = Math.min(video.width - px(120), px(1680));
  const height = Math.min(video.height - px(120), rows * px(wide ? 380 : 340));
  const cellWidth = (width - gap * (columns - 1)) / columns;
  const cellHeight = (height - gap * (rows - 1)) / rows;
  const total = props.durationInFrames ?? video.durationInFrames;
  const each = Math.min(8, (total * 0.5) / tiles.length);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", opacity: leave(frame(), props.durationInFrames) }}>
      <View style={{ width, height }}>
        {tiles.map((tile, index) => {
          const [column, row, across, down] = cells[index];
          const lead = index === 0;
          const color = lead ? theme.background : theme.foreground;
          const font = { fontFamily: theme.fontFamily, color } as const;
          const at = 2 + index * each;
          return (
            <View
              style={{
                position: "absolute",
                left: column * (cellWidth + gap),
                top: row * (cellHeight + gap),
                width: across * cellWidth + (across - 1) * gap,
                height: down * cellHeight + (down - 1) * gap,
                justifyContent: "flex-end",
                gap: px(8),
                padding: px(32),
                overflow: "hidden",
                borderRadius: px(36),
                borderWidth: px(2),
                borderColor: "rgba(127, 127, 127, 0.3)",
                backgroundColor: lead ? theme.accent : theme.background,
                opacity: ramp(frame(), at, 10),
                transform: `translateY(${(1 - ramp(frame(), at, 16)) * px(60)}px)`,
              }}
            >
              {tile.stat === undefined ? null : (
                <Text style={{ ...font, fontSize: px(lead ? 220 : 76), fontWeight: 800, color: lead ? theme.background : theme.accent }}>
                  {tile.stat}
                </Text>
              )}
              <Text style={{ ...font, fontSize: px(lead ? 56 : 36), fontWeight: 700 }}>{tile.title}</Text>
              {tile.body === undefined ? null : (
                <Text style={{ ...font, fontSize: px(lead ? 34 : 28), fontWeight: 500, opacity: 0.75 }}>{tile.body}</Text>
              )}
            </View>
          );
        })}
      </View>
    </View>
  );
}
