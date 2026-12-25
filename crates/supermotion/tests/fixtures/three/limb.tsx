import { mount, View } from "nsh";
import { Composition, Limb, twoBone, useCurrentFrame, type ShapePoint } from "supermotion";

const gap = (a: ShapePoint, b: ShapePoint) => Math.hypot(a[0] - b[0], a[1] - b[1]);
const near = (a: number, b: number, what: string) => {
  if (!(Math.abs(a - b) < 1e-9)) throw new Error(`${what}: ${a} is not ${b}`);
};

function check() {
  for (const bend of [1, -1] as const) {
    const { joint, end, angles } = twoBone([10, 20], [70, 40], 50, 40, bend);
    near(gap([10, 20], joint), 50, "upper");
    near(gap(joint, end), 40, "lower");
    near(gap(end, [70, 40]), 0, "reached");
    near(angles[0], (Math.atan2(joint[1] - 20, joint[0] - 10) * 180) / Math.PI, "upper angle");
    near(angles[1], (Math.atan2(end[1] - joint[1], end[0] - joint[0]) * 180) / Math.PI, "lower angle");
  }
  const down = twoBone([0, 0], [60, 0], 50, 40).joint;
  const up = twoBone([0, 0], [60, 0], 50, 40, -1).joint;
  if (!(down[1] > 0 && up[1] < 0)) throw new Error(`bend sides ${down} ${up}`);
  const far = twoBone([0, 0], [300, 400], 50, 40);
  near(far.joint[0], 30, "straight joint x");
  near(far.joint[1], 40, "straight joint y");
  near(far.end[0], 54, "straight end x");
  near(far.end[1], 72, "straight end y");
  near(far.angles[0], far.angles[1], "straight angles");
  const close = twoBone([0, 0], [5, 0], 50, 40);
  near(close.end[0], 10, "folded end");
  near(gap([0, 0], close.joint), 50, "folded upper");
  near(gap(close.joint, close.end), 40, "folded lower");
  near(gap([0, 0], twoBone([0, 0], [0, 0], 50, 40).end), 10, "target on root");
  for (const run of [() => twoBone([0, 0], [1, 0], 0, 1), () => twoBone([0, 0], [NaN, 0], 1, 1), () => Limb({ root: [0, 0], target: [1, 1], lengths: [1, 1], taper: 2 })]) {
    let message = "no error";
    try {
      run();
    } catch (error) {
      message = (error as Error).message;
    }
    if (!/^(twoBone|Limb): /.test(message)) throw new Error(message);
  }
}

function Arm() {
  check();
  const frame = useCurrentFrame();
  return (
    <View style={{ width: 200, height: 200, backgroundColor: "#000000" }}>
      <Limb root={[40, 100]} target={() => [160, 100 - frame() * 20]} lengths={[80, 80]} width={24} taper={0.5} color="#ff0000" />
    </View>
  );
}

mount(() => <Composition id="limb" width={200} height={200} fps={30} durationInFrames={3} component={Arm} />);
