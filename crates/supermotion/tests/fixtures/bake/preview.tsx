import { Composition, useBake } from "supermotion";
import { mount, Text } from "nsh";

function Key() {
  const drawn = useBake("pile").instances("lines", 0);
  return <Text>{"baked" in drawn ? drawn.baked.key : ""}</Text>;
}

mount(() => (
  <Composition
    id="key"
    width={640}
    height={360}
    fps={29.97}
    durationInFrames={4}
    component={Key}
    bakes={{ pile: { kind: "lines", tag: "preview", count: 2, step: [0.5, 0, 9.81], big: 1e21 } }}
  />
));
