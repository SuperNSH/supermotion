import { mount } from "nsh";
import { AbsoluteFill, Clouds, Composition, Fire, Smoke } from "supermotion";

const over = (fill: () => unknown) => () => <AbsoluteFill style={{ backgroundColor: "#102040" }}>{fill()}</AbsoluteFill>;

const FireScene = over(() => <Fire />);
const SmokeScene = over(() => <Smoke />);
const CloudsScene = over(() => <Clouds />);
const Dense = over(() => <Fire density={2} />);

mount(() => (
  <>
    <Composition id="fire" width={128} height={72} fps={30} durationInFrames={31} component={FireScene} />
    <Composition id="smoke" width={128} height={72} fps={30} durationInFrames={31} component={SmokeScene} />
    <Composition id="clouds" width={128} height={72} fps={30} durationInFrames={31} component={CloudsScene} />
    <Composition id="dense" width={128} height={72} fps={30} durationInFrames={31} component={Dense} />
  </>
));
