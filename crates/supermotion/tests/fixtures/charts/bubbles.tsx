import { mount } from "nsh";
import { BubbleChart, Composition } from "supermotion";

type Props = { values: number[]; progress: number | null };

const COLORS = ["#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ff00ff", "#00ffff", "#ff8000", "#8000ff", "#00ff80", "#ff0080", "#80ff00", "#0080ff"];

function Scene(props: Props) {
  const data = props.values.map((value, index) => ({ label: "b" + index, value, color: COLORS[index % COLORS.length] }));
  return <BubbleChart width={640} height={360} data={data} progress={props.progress ?? undefined} />;
}

mount(() => (
  <Composition
    id="bubbles"
    width={640}
    height={360}
    fps={30}
    durationInFrames={60}
    component={Scene}
    defaultProps={{ values: [100, 81, 64, 49, 49, 36, 25, 25, 16, 16, 9, 9], progress: 1 }}
  />
));
