import { mount } from "nsh";
import { Composition, Lottie, type LottieProps } from "supermotion";

function Scene(props: LottieProps) {
  return <Lottie src="pack.lottie" {...props} />;
}

mount(() => <Composition id="pack" width={200} height={100} fps={30} durationInFrames={120} component={Scene} />);
