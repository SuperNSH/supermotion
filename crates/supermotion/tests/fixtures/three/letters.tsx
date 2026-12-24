import { mount, View } from "nsh";
import { Composition, Light, Scene3D, Text3D, useCurrentFrame, type Letter3D, type Text3DProps } from "supermotion";

type Props = { mode?: string };

function Title(props: Props) {
  const frame = useCurrentFrame();
  const seen: string[] = [];
  const letter = (): Text3DProps["letter"] => {
    if (props.mode === "identity") return () => ({});
    if (props.mode === "lift") return (l: Letter3D) => (l.index === 1 ? { position: [0, 0.8, 0] } : {});
    if (props.mode === "hide") return (l: Letter3D) => (l.index === 1 ? { scale: 0 } : {});
    if (props.mode === "turn") return (l: Letter3D) => ({ rotation: [0, frame() * 30 + l.index * 10, 0], position: [0, l.line * 0.1, 0] });
    if (props.mode === "bad") return (() => ({ offset: 1 })) as unknown as Text3DProps["letter"];
    if (props.mode === "report") {
      return (l: Letter3D) => {
        seen.push(`${l.index}/${l.count}/${l.line}/${l.char}`);
        if (l.index === l.count - 1) throw new Error(`seen ${seen.join(" ")}`);
        return {};
      };
    }
    return undefined;
  };
  return (
    <View style={{ width: 320, height: 240 }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Text3D size={1.2} depth={0.3} letter={letter()} material={{ color: "#ff0000", roughness: 0.5 }}>
          {props.mode === "report" ? "AB\nC D" : "LOL"}
        </Text3D>
      </Scene3D>
    </View>
  );
}

mount(() => <Composition id="letters" width={320} height={240} fps={30} durationInFrames={4} component={Title} />);
