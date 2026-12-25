import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

type Props = { mode: string };

const GRADIENT = "linear-gradient(90deg, #ff0000, #0000ff)";

function Scene({ mode }: Props) {
  const frame = useCurrentFrame();
  const type = { fontSize: 120, fontWeight: 700 as const, alignSelf: "flex-start" as const };
  const clip = { ...type, color: "transparent", backgroundClip: "text" as const };
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", padding: 40 }}>
      {mode === "plain" ? (
        <Text style={{ ...type, color: "#ffffff" }}>MMMM</Text>
      ) : mode === "gradient" ? (
        <Text style={{ ...clip, backgroundImage: GRADIENT }}>MMMM</Text>
      ) : mode === "covered" ? (
        <Text style={{ ...clip, color: "#ffffff", backgroundImage: GRADIENT }}>MMMM</Text>
      ) : mode === "hidden" ? (
        <Text style={{ ...clip, backgroundColor: "#00ff00" }}>
          MM<Text style={{ visibility: "hidden" }}>MM</Text>
        </Text>
      ) : mode === "view" ? (
        <View style={{ width: 200, height: 100, backgroundColor: "#00ff00", backgroundClip: "text" }} />
      ) : (
        <Text style={{ ...clip, backgroundColor: frame() < 3 ? "#ff0000" : "#0000ff" }}>MMMM</Text>
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="clip"
    width={640}
    height={240}
    fps={30}
    durationInFrames={6}
    component={Scene}
    defaultProps={{ mode: "plain" }}
  />
));
