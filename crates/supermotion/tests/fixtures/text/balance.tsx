import { mount, Text } from "nsh";
import { AbsoluteFill, breakLines, Composition, FitText } from "supermotion";

const HEADLINE = "Every headline deserves two even lines ok";
const FONT = { fontSize: 40, fontWeight: 700 };

function Scene(props: { mode: string }) {
  const lines = breakLines(HEADLINE, 640, FONT, { balance: true });
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {props.mode === "lines" ? (
        <Text style={{ ...FONT, color: "#ffffff", width: 640, textAlign: "center" }}>{lines().join("\n")}</Text>
      ) : (
        <FitText within={640} min={40} max={40} lines={2} balance={props.mode === "balance"} fontWeight={700} textAlign="center" color="#ffffff">
          {HEADLINE}
        </FitText>
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="balance" width={640} height={120} fps={30} durationInFrames={1} component={Scene} defaultProps={{ mode: "greedy" }} />
));
