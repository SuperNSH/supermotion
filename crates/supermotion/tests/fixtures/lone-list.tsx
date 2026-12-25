import { mount, Text } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence, sfx, useCurrentFrame } from "supermotion";

function Scene(props: { name: string }) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Sequence name={props.name} durationInFrames={10}>
        <Audio src={sfx("impact")} />
      </Sequence>
      <Text>{`${props.name} ${frame()}`}</Text>
    </AbsoluteFill>
  );
}

const size = { width: 640, height: 360, fps: 30, durationInFrames: 10 };
let measured = 0;

mount(() => (
  <>
    {["a", "b", "c", "d"].map((id) =>
      id < "c" ? (
        <Composition id={id} {...size} defaultProps={{ name: id }} component={Scene} />
      ) : (
        <Composition
          id={id}
          {...size}
          defaultProps={{ name: id }}
          calculateMetadata={async () => {
            measured += 1;
            return { durationInFrames: 20, props: { name: `${id} measured ${measured}` } };
          }}
          component={Scene}
        />
      ),
    )}
  </>
));
