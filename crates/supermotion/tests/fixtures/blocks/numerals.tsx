import { mount } from "nsh";
import { AbsoluteFill, Composition, CountFlip, Notification, SocialPost, StatCard, Testimonial } from "supermotion";

const theme = { foreground: "#ff0000", background: "#000000", accent: "#0000ff" };

function Scene(props: { which: string; value: number; name: string }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "flex-start" }}>
      {props.which === "stat" ? <StatCard value={props.value} suffix="|" label="x" countFrames={1} theme={theme} style={{ width: 900 }} /> : null}
      {props.which === "likes" ? <SocialPost name="a" handle="a" body="a" likes={props.value} theme={theme} /> : null}
      {props.which === "testimonial" ? <Testimonial quote="q" name={props.name} theme={theme} /> : null}
      {props.which === "post" ? <SocialPost name={props.name} handle="a" body="a" theme={theme} /> : null}
      {props.which === "notification" ? <Notification title={props.name} theme={theme} /> : null}
      {props.which === "flip" ? <CountFlip from={props.value} to={props.value} fontSize={200} color="#ff0000" cardColor="#000000" /> : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="numerals"
    width={1080}
    height={1080}
    fps={30}
    durationInFrames={121}
    component={Scene}
    defaultProps={{ which: "stat", value: 1111, name: "a" }}
  />
));
