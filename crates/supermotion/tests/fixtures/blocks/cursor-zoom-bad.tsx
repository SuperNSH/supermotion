import { mount, View } from "nsh";
import { Composition, cursorZoom } from "supermotion";

function Scene() {
  cursorZoom([{ frame: 0, x: 0, y: 0 }], [10], 0, { scale: 0.5 });
  return <View />;
}

mount(() => <Composition id="zoom" width={320} height={180} fps={30} durationInFrames={10} component={Scene} />);
