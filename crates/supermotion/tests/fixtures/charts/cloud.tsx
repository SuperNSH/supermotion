import { mount } from "nsh";
import { Composition, WordCloud } from "supermotion";

type Props = { seed: number; count: number; progress: number | null; text?: string; size?: [number, number]; equal?: boolean };

const LEVELS = [0, 128, 255];
const COLORS = LEVELS.flatMap((r) => LEVELS.flatMap((g) => LEVELS.map((b) => [r, g, b])))
  .filter((rgb) => Math.max(...rgb) === 255)
  .map((rgb) => "#" + rgb.map((part) => part.toString(16).padStart(2, "0")).join(""));

function Scene(props: Props) {
  const words = Array.from({ length: props.count }, (_, index) => ({
    text: (props.text ?? "MOTION") + index,
    value: props.equal ? 1 : props.count - index,
    color: index < COLORS.length ? COLORS[index] : undefined,
  }));
  const [width, height] = props.size ?? [640, 360];
  return <WordCloud width={width} height={height} words={words} seed={props.seed} progress={props.progress ?? undefined} />;
}

mount(() => (
  <Composition
    id="cloud"
    width={640}
    height={360}
    fps={30}
    durationInFrames={60}
    component={Scene}
    defaultProps={{ seed: 1, count: 19, progress: 1 }}
  />
));
