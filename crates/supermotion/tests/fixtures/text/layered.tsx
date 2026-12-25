import { mount, View } from "nsh";
import { AbsoluteFill, Composition, LayeredText } from "supermotion";

type Props = { own: boolean };

const PLACES = [
  { left: 20, top: 24 },
  { right: 12, bottom: 16 },
];

function Scene(props: Props) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {PLACES.map((place) =>
        props.own ? (
          <LayeredText fontSize={32} style={{ position: "absolute", ...place }}>
            Layered
          </LayeredText>
        ) : (
          <View style={{ position: "absolute", ...place }}>
            <LayeredText fontSize={32}>Layered</LayeredText>
          </View>
        ),
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="main"
    width={320}
    height={180}
    fps={30}
    durationInFrames={1}
    defaultProps={{ own: false } as Props}
    component={Scene}
  />
));
