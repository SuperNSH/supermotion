import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Schema } from "supermotion";

const schema = Schema.object({
  hold: Schema.number({ min: 1, max: 60, default: 7 }),
  look: Schema.object({ width: Schema.number({ default: 40 }) }),
  marks: Schema.array(Schema.object({ gap: Schema.number({ default: 3 }) }), { default: [] }),
  rows: Schema.array(Schema.number()),
});

function Scene(props: { rows: number[] }) {
  return (
    <AbsoluteFill>
      <View style={{ width: props.rows.length * 10, height: 180, backgroundColor: "#ff0000" }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="metadata-defaults"
    width={320}
    height={180}
    fps={30}
    durationInFrames={10}
    defaultProps={{ look: {}, marks: [{}, { gap: 5 }] } as never}
    schema={schema}
    calculateMetadata={({ props }) => ({
      durationInFrames: props.hold * 2,
      width: props.look.width * 10,
      height: props.marks.reduce((sum, mark) => sum + mark.gap, 0) * 10,
      props: { rows: Array.isArray(props.rows) ? props.rows : [1, 2, 3] },
    })}
    component={Scene}
  />
));
