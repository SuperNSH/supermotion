import { mount, Text } from "nsh";
import { AbsoluteFill, breakLines, Composition } from "supermotion";

const FONT = { fontSize: 40, fontWeight: 700 };
const STYLE = { ...FONT, color: "#ffffff" };

function Scene(props: { mode: string }) {
  const options = { hyphenate: (props.mode === "german" ? "de" : "en-US") as "en-US" };
  const narrow = breakLines("hyphenation", 180, FONT, options);
  const after = breakLines("The hyphenation", 220, FONT, options);
  const shown = (lines: string[]) => lines.map((line) => line.trimEnd()).join("\n");
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", flexDirection: "column", alignItems: "flex-start" }}>
      <Text style={STYLE}>{props.mode === "expected" ? "hyphen-\nation" : shown(narrow())}</Text>
      <Text style={STYLE}>{props.mode === "expected" ? "The hy-\nphenation" : shown(after())}</Text>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="hyphen" width={640} height={240} fps={30} durationInFrames={1} component={Scene} defaultProps={{ mode: "hyphen" }} />
));
