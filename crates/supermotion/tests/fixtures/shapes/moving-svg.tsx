import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Img, Svg } from "supermotion";
import spinner from "./spinner.svg";

const HEAD = 'xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"';
const SLIDE = `<svg ${HEAD}><rect y="40" width="20" height="20" fill="#f00"><animate attributeName="x" values="0;80" dur="1s" fill="freeze"/></rect></svg>`;
const ORBIT = `<svg ${HEAD}><circle r="10" fill="#0f0"><animateMotion path="M20 50H80V80" dur="1s" repeatCount="indefinite"/></circle></svg>`;
const MASKED = `<svg ${HEAD}><mask id="m"><rect width="100" height="100" fill="#fff"/></mask><g mask="url(#m)"><rect width="20" height="100" fill="#00f"><animateTransform attributeName="transform" type="translate" to="80 0" dur="1s" fill="freeze"/></rect></g></svg>`;

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", flexDirection: "row" }}>
      <Svg src={SLIDE} width={100} height={100} />
      <Svg src={ORBIT} width={100} height={100} />
      <Svg src={MASKED} width={100} height={100} />
      <View style={{ width: 100, height: 100 }}>
        <Img src={spinner} style={{ width: 100, height: 100 }} />
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="moving-svg" width={400} height={100} fps={10} durationInFrames={20} component={Scene} />);
