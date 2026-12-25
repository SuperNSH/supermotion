import "../fonts/TinyEmoji.ttf";
import { Canvas, mount, Text } from "nsh";
import { AbsoluteFill, Captions, Composition, MotionText, Scene3D, Sprite3D, Svg, svgTexture, Typewriter } from "supermotion";

const EMOJI = "\u{1F600} \u{1F1EF}\u{1F1F5} \u{1F44D}\u{1F3FD} \u{1F469}\u{200D}\u{1F466} \u{2764}\u{FE0F}";
const FONT = { color: "#ffffff", fontSize: 40 };
const SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 80" width="400" height="80"><text x="10" y="60" font-size="40" font-family="Inter" fill="#ffffff">Hi \u{1F600} \u{2764}\u{FE0F}</text></svg>`;

function Place(props: { place: string }) {
  switch (props.place) {
    case "Text":
      return <Text style={FONT}>{`Hi ${EMOJI}`}</Text>;
    case "MotionText":
      return <MotionText style={FONT}>{`Hi ${EMOJI}`}</MotionText>;
    case "Typewriter":
      return <Typewriter {...FONT} speed={60} cursor={false}>{`Hi ${EMOJI}`}</Typewriter>;
    case "Captions":
      return <Captions words={[{ text: `Hi ${EMOJI}`, startMs: 0, endMs: 4000 }]} />;
    case "Canvas":
      return (
        <Canvas
          style={{ width: 600, height: 80 }}
          draw={(cx) => {
            cx.fillStyle = "#ffffff";
            cx.font = "40px Inter";
            cx.fillText(`Hi ${EMOJI}`, 0, 60);
          }}
        />
      );
    case "Svg":
      return <Svg src={SVG} width={400} height={80} />;
    default:
      return (
        <Scene3D width={600} height={300} camera={{ position: [0, 0, 5], target: [0, 0, 0], fov: 40 }}>
          <Sprite3D size={[5, 1]} map={svgTexture(SVG, 800, 160)} />
        </Scene3D>
      );
  }
}

function Scene(props: { place: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Place place={props.place} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="emoji" width={640} height={320} fps={30} durationInFrames={90} component={Scene} defaultProps={{ place: "Text" }} />
));
