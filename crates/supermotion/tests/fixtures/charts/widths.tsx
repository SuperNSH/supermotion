import { mount } from "nsh";
import { AbsoluteFill, Composition, Funnel } from "supermotion";

function Scene(props: { title: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
      <Funnel
        width={600}
        height={400}
        progress={1}
        theme="light"
        title={props.title === "" ? undefined : props.title}
        stages={[{ label: "a", value: 11111111111111 }]}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="widths" width={600} height={400} fps={30} durationInFrames={2} component={Scene} defaultProps={{ title: "" }} />);
