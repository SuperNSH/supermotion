import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Path, useTextOutline } from "supermotion";

function Scene(props: { font?: string }) {
  const word = useTextOutline({ text: "O", fontFamily: props.font ?? "Inter", fontWeight: 700, fontSize: 100 });
  const pair = useTextOutline({ text: "OI", fontSize: 100 });
  const sound = () => {
    const { d, glyphs, advance } = word();
    const above = d.every((sub) => sub.curves.every((curve) => curve[5] < 5 && curve[5] > -90));
    const split = pair().glyphs.length === 2 && pair().glyphs[1][0].x > advance;
    return d.length === 2 && glyphs.length === 1 && glyphs[0].length === 2 && advance > 40 && above && split;
  };
  return (
    <AbsoluteFill>
      <View style={{ width: 20, height: 20, backgroundColor: sound() ? "#00ff00" : "#ff0000" }} />
      <View style={{ position: "absolute", left: 40, top: 120 }}>
        <Path d={word().d} stroke="#ffffff" strokeWidth={4} />
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="outline" width={200} height={160} fps={30} durationInFrames={1} component={Scene} />);
