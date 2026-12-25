import { mount, View } from "nsh";
import { AbsoluteFill, Composition, PhoneFrame, TabletFrame } from "supermotion";

const Body = () => <View style={{ width: "100%", height: "100%", backgroundColor: "#10b981" }} />;

function Stage(props: { children?: unknown }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#808080", justifyContent: "center", alignItems: "center" }}>
      {props.children}
    </AbsoluteFill>
  );
}

const PHONES = [
  ["phone-default", undefined],
  ["phone-notch", "notch"],
  ["phone-island", "island"],
  ["phone-punch", "punch-hole"],
  ["phone-bad", "dimple"],
] as const;

mount(() => [
  ...PHONES.map(([id, variant]) => (
    <Composition
      id={id}
      width={1080}
      height={1920}
      fps={30}
      durationInFrames={90}
      component={() => (
        <Stage>
          <PhoneFrame theme="light" variant={variant as never}>
            <Body />
          </PhoneFrame>
        </Stage>
      )}
    />
  )),
  <Composition
    id="tablet-wide"
    width={1920}
    height={1080}
    fps={30}
    durationInFrames={90}
    component={() => (
      <Stage>
        <TabletFrame theme="dark">
          <Body />
        </TabletFrame>
      </Stage>
    )}
  />,
  <Composition
    id="tablet-overflow"
    width={1920}
    height={1080}
    fps={30}
    durationInFrames={90}
    component={() => (
      <Stage>
        <TabletFrame theme="dark">
          <View style={{ width: "100%" }}>
            <View style={{ height: 2000, backgroundColor: "#10b981" }} />
          </View>
        </TabletFrame>
      </Stage>
    )}
  />,
  <Composition
    id="tablet-tall"
    width={1080}
    height={1920}
    fps={30}
    durationInFrames={90}
    component={() => (
      <Stage>
        <TabletFrame theme="dark">
          <Body />
        </TabletFrame>
      </Stage>
    )}
  />,
]);
