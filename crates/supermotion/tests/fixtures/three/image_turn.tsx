import { mount, View } from "nsh";
import { Composition, Img, useImageGrid } from "supermotion";

const FILES = [1, 2, 3, 4, 5, 6, 7, 8].map((turn) => `turn${turn}.jpg`).concat("turn6.png", "turn6.webp").map((file) => `asset:/${file}`);

function Row(props: { src: string }) {
  const grid = useImageGrid(props.src, { columns: 2, rows: 2 });
  return (
    <View style={{ width: 128, height: 64, flexDirection: "row" }}>
      <Img src={props.src} style={{ width: 64, height: 64, objectFit: "fill" }} />
      <View style={{ width: 64, height: 64, flexDirection: "row", flexWrap: "wrap" }}>
        {[0, 1, 2, 3].map((cell) => (
          <View style={{ width: 32, height: 32, backgroundColor: grid().colors[cell] ?? "#000000" }} />
        ))}
      </View>
    </View>
  );
}

function Turned() {
  return (
    <View style={{ width: 128, height: 640 }}>
      {FILES.map((src) => (
        <Row src={src} />
      ))}
    </View>
  );
}

mount(() => <Composition id="turned" width={128} height={640} fps={30} durationInFrames={1} component={Turned} />);
