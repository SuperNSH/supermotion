import { mount, Text, type TextStyle } from "nsh";
import {
  AbsoluteFill,
  AnimatedText,
  BlurRevealText,
  Composition,
  Counter,
  FitText,
  GradientText,
  HighlightText,
  OutlineText,
  RollingText,
  Scramble,
  TextMorph,
  Typewriter,
  UnderlineText,
  useMeasureText,
} from "supermotion";

type Props = { which: string; text: string; to: number; variant: TextStyle["fontVariant"] };

function Measured(props: { text: string; variant: TextStyle["fontVariant"] }) {
  const measure = useMeasureText({ text: props.text, fontSize: 48, fontWeight: 700, fontVariant: props.variant });
  return <AbsoluteFill style={{ backgroundColor: "#ffffff", width: measure().width }} />;
}

function Scene(props: Props) {
  const font = { fontSize: 48, fontWeight: 700, color: "#ffffff", fontVariant: props.variant };
  const { which, text } = props;
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "flex-start" }}>
      {which === "plain" ? <Text style={font}>{text}</Text> : null}
      {which === "counter" ? <Counter to={props.to} suffix="|" durationInFrames={10} fontSize={48} fontWeight={700} color="#ffffff" /> : null}
      {which === "counter-variant" ? <Counter to={props.to} suffix="|" durationInFrames={10} {...font} /> : null}
      {which === "measured" ? <Measured text={text} variant={props.variant} /> : null}
      {which === "animated" ? <AnimatedText {...font} by="char">{text}</AnimatedText> : null}
      {which === "typewriter" ? <Typewriter {...font} speed={60} cursor={false}>{text}</Typewriter> : null}
      {which === "scramble" ? <Scramble {...font} durationInFrames={10}>{text}</Scramble> : null}
      {which === "outline" ? <OutlineText {...font} strokeWidth={0}>{text}</OutlineText> : null}
      {which === "gradient" ? <GradientText {...font} colors={["#ffffff", "#ffffff"]}>{text}</GradientText> : null}
      {which === "highlight" ? <HighlightText {...font} highlight="#000000">{text}</HighlightText> : null}
      {which === "underline" ? <UnderlineText {...font} lineColor="#000000">{text}</UnderlineText> : null}
      {which === "rolling" ? <RollingText {...font} from={text} to={text} /> : null}
      {which === "blur" ? <BlurRevealText text={text} mode="char" progress={1} style={font} /> : null}
      {which === "morph" ? <TextMorph {...font} texts={[text, text]} at={[0, 5]} durationInFrames={10} /> : null}
      {which === "fit" ? <FitText {...font} within={props.to} min={8} max={400}>{text}</FitText> : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="variants"
    width={640}
    height={120}
    fps={30}
    durationInFrames={121}
    component={Scene}
    defaultProps={{ which: "plain", text: "1111|", to: 1111, variant: "normal" }}
  />
));
