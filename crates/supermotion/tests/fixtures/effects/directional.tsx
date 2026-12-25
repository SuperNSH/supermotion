import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx } from "supermotion";

function Square() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: 80, top: 45, width: 160, height: 90, backgroundColor: "#ffffff" }} />
    </AbsoluteFill>
  );
}

mount(() =>
  [
    { id: "angle-0", radius: 40, angle: 0 },
    { id: "angle-90", radius: 40, angle: 90 },
    { id: "long", radius: 200, angle: 0 },
  ].map(({ id, radius, angle }) => (
    <Composition id={id} width={320} height={180} fps={30} durationInFrames={1} component={() => (
      <Effects chain={[Fx.directionalBlur(radius, { angle })]}>
        <Square />
      </Effects>
    )} />
  )),
);
