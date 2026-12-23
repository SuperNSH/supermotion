import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Img, Light, Mesh, RuntimeShader, Scene3D, Svg, useCurrentFrame } from "supermotion";
import glow from "./glow.svg";
import spinner from "./spinner.svg";

const PULSE = `<svg viewBox="0 0 40 40"><circle cx="20" cy="20" r="10" fill="#f472b6"><animate attributeName="r" values="10;18;10" dur="1s" repeatCount="indefinite"/></circle></svg>`;
const FADE = `<svg viewBox="0 0 40 40"><rect width="20" height="20" fill="#f472b6"/><set attributeName="opacity" to="0" begin="1s"/></svg>`;
const STILL = `<svg viewBox="0 0 40 40"><!-- <animate/> --><circle cx="20" cy="20" r="10" fill="#a3e635"/></svg>`;

function Scene(props: { which: string }) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220", padding: 24, gap: 16 }}>
      <Text style={{ color: "#f8fafc", fontSize: 40, transform: `translateX(${frame()}px)` }}>Loading</Text>
      {props.which === "img" ? <Img src={spinner} style={{ width: 120, height: 120 }} /> : null}
      {props.which === "glow" ? <Img src={glow} style={{ width: 120, height: 120 }} /> : null}
      {props.which === "draw" ? <Svg src={PULSE} width={120} height={120} draw={1} /> : null}
      {props.which === "texture" ? (
        <Scene3D width={120} height={120} camera={{ position: [0, 0, 3], target: [0, 0, 0] }}>
          <Light type="ambient" intensity={1} />
          <Mesh geometry="box" material={{ map: { svg: PULSE, width: 64, height: 64 } }} />
        </Scene3D>
      ) : null}
      {props.which === "shader" ? (
        <RuntimeShader width={120} height={120} source="uniform shader pulse; half4 main(float2 p) { return pulse.eval(p); }" images={{ pulse: { svg: PULSE } }} />
      ) : null}
      {props.which === "shaderFile" ? (
        <RuntimeShader width={120} height={120} source="uniform shader pulse; half4 main(float2 p) { return pulse.eval(p); }" images={{ pulse: spinner }} />
      ) : null}
      {props.which === "canvas" ? <Svg src={PULSE} width={120} height={120} /> : null}
      {props.which === "image" ? <Svg src={FADE} width={120} height={120} /> : null}
      {props.which === "still" ? <Svg src={STILL} width={120} height={120} /> : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="main" width={640} height={360} fps={30} durationInFrames={12} component={Scene} defaultProps={{ which: "img" }} />
));
