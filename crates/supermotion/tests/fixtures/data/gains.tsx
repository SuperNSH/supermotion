import { mount, View } from "nsh";
import { Audio, Composition, sfx } from "supermotion";

const Scene = () => (
  <View>
    <Audio src={sfx("tick")} volume={0.25} />
    <Audio src={sfx("pop")} from={10} volume={0.5} fadeIn={5} />
    <Audio src={sfx("whoosh")} from={20} volume={(frame) => (frame < 10 ? 0.2 : 0.8)} />
  </View>
);

mount(() => <Composition id="gains" width={320} height={180} fps={30} durationInFrames={90} component={Scene} />);
