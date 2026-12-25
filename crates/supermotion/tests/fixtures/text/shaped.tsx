import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useMeasureText, useTextOutline } from "supermotion";

function Scene() {
  const outline = useTextOutline({ text: "AVATAR", fontSize: 100 });
  const measured = useMeasureText({ text: "AVATAR", fontSize: 100 });
  const near = () => outline().advance > 0 && Math.abs(outline().advance - measured().width) < 1;
  return (
    <AbsoluteFill>
      <View style={{ width: 20, height: 20, backgroundColor: near() ? "#00ff00" : "#ff0000" }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="shaped" width={40} height={40} fps={30} durationInFrames={1} component={Scene} />);
