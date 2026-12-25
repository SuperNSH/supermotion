import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Schema } from "supermotion";

const schema = Schema.object({
  hold: Schema.number({ min: 1, max: 60 }),
  mode: Schema.enum(["ok", "throw"], { default: "ok" }),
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
    id="metadata-schema"
    width={320}
    height={180}
    fps={30}
    durationInFrames={10}
    defaultProps={{ hold: 10, mode: "ok" }}
    schema={schema}
    calculateMetadata={async ({ props }) => {
      if (props.mode === "throw") throw new Error("the rows did not load");
      return { durationInFrames: props.hold * 2, props: { rows: [1, 2, 3] } };
    }}
    component={Scene}
  />
));
