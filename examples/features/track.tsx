import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, Layer, useTrackedPoint, Video } from "supermotion";
import clip from "./assets/moving.mp4";
import pin from "./assets/moving.track.json";

const WIDTH = 1280;
const HEIGHT = 720;
const PATCH = 260;

function Scene() {
  const at = useTrackedPoint(pin, { width: WIDTH, height: HEIGHT, smooth: true });
  return (
    <AbsoluteFill>
      <Video src={clip} muted style={{ width: WIDTH, height: HEIGHT }} />
      <View
        style={{
          position: "absolute",
          left: at().x - PATCH / 2,
          top: at().y - PATCH / 2,
          width: PATCH,
          height: PATCH,
          borderRadius: PATCH / 2,
          overflow: "hidden",
        }}
      >
        <Layer filters={{ blur: 24 }} style={{ position: "absolute", left: PATCH / 2 - at().x, top: PATCH / 2 - at().y, width: WIDTH, height: HEIGHT }}>
          <Video src={clip} muted style={{ width: WIDTH, height: HEIGHT }} />
        </Layer>
      </View>
      <View style={{ position: "absolute", left: at().x - 110, top: at().y - 200, width: 220, alignItems: "center" }}>
        <Text style={{ color: "#f8fafc", backgroundColor: "#0f172a", fontSize: 32, padding: 12, borderRadius: 10 }}>hidden</Text>
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="track" width={WIDTH} height={HEIGHT} fps={30} durationInFrames={120} component={Scene} />);
