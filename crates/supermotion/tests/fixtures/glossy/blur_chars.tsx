import { mount } from "nsh";
import { Composition, BlurRevealText } from "supermotion";

mount(() => (
  <Composition
    id="blur-chars"
    width={640}
    height={120}
    fps={30}
    durationInFrames={1}
    background="#05080f"
    component={() => (
      <BlurRevealText
        text="Let's go!"
        mode="char"
        progress={1}
        driftY={0}
        style={{ fontSize: 56, fontWeight: 400, color: "#f8fafc" }}
      />
    )}
  />
));
