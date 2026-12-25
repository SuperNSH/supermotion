import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <View style={{ position: "absolute", left: 30, top: 20, transform: "rotate(12deg) scale(0.8)" }}>
        <Scene3D
          width={320}
          height={240}
          camera={{ position: [0, 1.5, 4], target: [0, 0, 0], fov: 40 }}
          background="#1b2436"
          environment="studio"
          quality={{ mode: "path", samples: 2, bounces: 2, denoise: true }}
        >
          <Light type="directional" intensity={2} position={[3, 5, 3]} />
          <Mesh geometry="plane" args={[8, 8]} rotation={[-90, 0, 0]} position={[0, -0.6, 0]} material={{ color: "#c08050" }} />
          <Mesh geometry="sphere" args={[0.6]} material={{ color: "#3060d0", roughness: 0.3 }} />
        </Scene3D>
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={360} height={280} fps={30} durationInFrames={2} component={Scene} />);
