import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame, type ViewStyle } from "supermotion";

const BOX = { position: "absolute", left: 40, top: 40, width: 240, height: 100 } as const;
const INK = "#101820";

const PANELS: Record<string, ViewStyle> = {
  opaque: { backgroundColor: "#ffffff" },
  gradient: { backgroundImage: "linear-gradient(90deg, #ffffff 0%, #dddddd 100%)" },
  rounded: { backgroundColor: "#ffffff", borderRadius: 16 },
  glass: { backgroundColor: "#ffffffcc" },
  faded: { backgroundColor: "#ffffff", opacity: 0.9 },
  soft: { backgroundColor: "#ffffff", filter: "blur(4px)" },
  tilted: { backgroundColor: "#ffffff", transform: "rotate(20deg)" },
};

function Label(props: { text: string }) {
  return <Text style={{ position: "absolute", left: 80, top: 66, color: INK, fontSize: 40, fontWeight: 700 }}>{props.text}</Text>;
}

function Scene(props: { which: string }) {
  const frame = useCurrentFrame();
  if (props.which === "wipe") {
    return (
      <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
        <Label text="Under" />
        <View style={{ position: "absolute", left: 0, top: 0, width: 320, height: 180, backgroundColor: "#33587a", transform: `translateX(${Math.min(0, frame() * 8 - 320)}px)` }} />
      </AbsoluteFill>
    );
  }
  return (
    <AbsoluteFill style={{ backgroundColor: "#e8eef4" }}>
      {props.which === "behind" ? <View style={{ ...BOX, ...PANELS.opaque }} /> : null}
      <Label text="Under" />
      {props.which === "behind" ? null : <View style={{ ...BOX, ...PANELS[props.which] }} />}
      <Label text="Above" />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="main"
    width={320}
    height={180}
    fps={30}
    durationInFrames={45}
    defaultProps={{ which: "opaque" }}
    component={Scene}
  />
));
