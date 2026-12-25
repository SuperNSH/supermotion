import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, TextAnimator, useMeasureText, type TextChange } from "supermotion";
import variable from "../fonts/StemWide.ttf";

type Props = { mode: string; axes: Record<string, number>; change: TextChange; weight: number };

function Measured() {
  const at = (wght: number) =>
    useMeasureText({ text: "III", fontFamily: variable, fontSize: 80, fontVariationSettings: `"wght" ${wght}` });
  const thin = at(200);
  const heavy = at(800);
  const plain = useMeasureText({ text: "III", fontFamily: variable, fontSize: 80, fontWeight: 200 });
  const wrong = () => thin().width !== plain().width || thin().width >= heavy().width;
  return <Text style={{ color: "#ffffff", fontSize: 40 }}>{wrong() ? "I" : ""}</Text>;
}

function Scene(props: Props) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", padding: 40 }}>
      {props.mode === "measure" ? (
        <Measured />
      ) : props.mode === "plain" ? (
        <Text style={{ color: "#ffffff", fontFamily: variable, fontSize: 80, fontWeight: props.weight }}>III</Text>
      ) : (
        <TextAnimator
          fontFamily={variable}
          fontSize={80}
          fontWeight={props.weight}
          color="#ffffff"
          axes={props.axes}
          selectors={[() => 1]}
          change={props.change}
        >
          III
        </TextAnimator>
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="axes"
    width={480}
    height={240}
    fps={30}
    durationInFrames={1}
    component={Scene}
    defaultProps={{ mode: "plain", axes: {}, change: {}, weight: 400 }}
  />
));
