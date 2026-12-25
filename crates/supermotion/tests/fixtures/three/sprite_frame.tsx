import { mount, View } from "nsh";
import { Composition, Scene3D, Sprite3D, spriteFrame, useCurrentFrame } from "supermotion";

function Sheet() {
  const frame = useCurrentFrame();
  return (
    <View style={{ width: 64, height: 64, backgroundColor: "#000000" }}>
      <Scene3D width={64} height={64} camera={{ position: [0, 0, 4], target: [0, 0, 0], orthoHeight: 2 }} environment="none" toneMapping="linear" antialias={1}>
        <Sprite3D size={2} map={spriteFrame("sheet.png", { columns: 2, rows: 2, frame: frame() })} />
      </Scene3D>
    </View>
  );
}

mount(() => [<Composition key="sheet" id="sheet" width={64} height={64} fps={30} durationInFrames={6} component={Sheet} />]);
