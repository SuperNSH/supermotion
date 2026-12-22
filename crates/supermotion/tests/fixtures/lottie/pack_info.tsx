import { mount, View } from "nsh";
import { Composition, useLottieInfo } from "supermotion";

function Scene() {
  const first = useLottieInfo("pack.lottie");
  const second = useLottieInfo("pack.lottie", "second");
  return (
    <If when={first() !== null && second() !== null}>
      {() => {
        const [one, two] = [first(), second()];
        if (one === null || two === null) return null;
        const widths = [one.frames, two.frames, one.animations.length * 10, one.themes.length * 10];
        return (
          <View style={{ position: "absolute", left: 0, top: 0, width: 200, height: 100, backgroundColor: "#000000" }}>
            {widths.map((width, row) => (
              <View style={{ position: "absolute", left: 0, top: row * 20, width, height: 10, backgroundColor: "#ffffff" }} />
            ))}
          </View>
        );
      }}
    </If>
  );
}

mount(() => <Composition id="pack_info" width={200} height={100} fps={30} durationInFrames={2} component={Scene} />);
