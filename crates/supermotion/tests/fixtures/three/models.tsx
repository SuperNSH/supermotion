import { mount, View } from "nsh";
import { Composition, Light, Mesh, Scene3D, useModelInfo } from "supermotion";

type Props = { src?: string; info?: string; fade?: number; variant?: string; list?: boolean };

function Clips(props: { src: string }) {
  const info = useModelInfo(props.src);
  const seconds = () => info().clips.reduce((total, clip) => total + clip.duration, 0);
  return <View style={{ position: "absolute", left: 0, top: 110, height: 10, width: seconds() * 10, backgroundColor: "#ffffff" }} />;
}

function Tile(props: Props) {
  const fade = props.fade ?? 0;
  const model = props.src === undefined;
  return (
    <View style={{ width: 160, height: 120, backgroundColor: "#000000" }}>
      <Scene3D width={160} height={120} camera={{ src: "tile.gltf", camera: "Shot" }} environment="none" toneMapping="linear" antialias={1}>
        {model ? (
          <Mesh
            src="tile.gltf"
            lights
            variant={props.variant}
            animations={[
              { clip: "Left", time: 2, loop: false, weight: 1 - fade },
              { clip: "Up", time: 2, loop: false, weight: fade },
            ]}
          />
        ) : (
          <>
            <Light type="ambient" intensity={1} />
            <Mesh src={props.src} />
          </>
        )}
      </Scene3D>
      {props.list ? <Clips src={props.info ?? "tile.gltf"} /> : null}
    </View>
  );
}

mount(() => [
  <Composition key="tile" id="tile" width={160} height={120} fps={30} durationInFrames={2} component={Tile} defaultProps={{}} />,
]);
