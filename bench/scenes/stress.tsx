import { mount, Text, View } from "nsh";
import {
  AbsoluteFill,
  Audio,
  Composition,
  Easing,
  interpolate,
  interpolateColors,
  Layer,
  Light,
  Mesh,
  Scene3D,
  Sequence,
  sfx,
  spring,
  springPresets,
  stagger,
  Text3D,
  useCurrentFrame,
  useVideoConfig,
} from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;
const TAGS = ["2D", "3D", "TEXT", "AUDIO", "MOTION"];

function StressStage3D() {
  const frame = useCurrentFrame();
  const orbit = () => (frame() / DURATION) * Math.PI * 0.75 - 0.35;
  return (
    <Scene3D
      width={WIDTH}
      height={HEIGHT}
      camera={() => ({
        position: [Math.sin(orbit()) * 6.4, 2.2, Math.cos(orbit()) * 6.4],
        target: [0, 0.25, 0],
        fov: 42,
      })}
      environment="studio"
      background="#070b16"
      shadows
      antialias={2}
    >
      <Light type="directional" position={[3.5, 6.2, 4.0]} intensity={2.4} color="#ffffff" />
      <Light type="point" position={[-2.4, 2.0, 2.4]} intensity={4.2} color="#38bdf8" />
      <Light type="point" position={[2.6, 1.4, -2.0]} intensity={3.6} color="#f472b6" />
      <Light type="ambient" intensity={0.12} color="#e2e8f0" />
      <Mesh geometry="box" args={[10, 0.14, 10]} position={[0, -0.8, 0]} material={{ color: "#1e293b", roughness: 0.75, metalness: 0.2 }} />
      <Mesh
        geometry="torus"
        args={[0.78, 0.24]}
        position={[0, 0.35, -0.4]}
        rotation={() => [frame() * 2.5, frame() * 3.2, 0]}
        material={{ color: "#f59e0b", metalness: 0.92, roughness: 0.2 }}
      />
      <Mesh
        geometry="sphere"
        args={[0.56]}
        position={[-1.95, 0.05, 0.55]}
        material={{ color: "#38bdf8", roughness: 0.22, metalness: 0.85 }}
      />
      <Mesh
        geometry="icosahedron"
        args={[0.5, 1]}
        position={[1.85, 0.1, 0.7]}
        rotation={() => [frame() * 1.8, frame() * 3.6, frame() * 1.2]}
        material={{ color: "#ec4899", roughness: 0.35, metalness: 0.45 }}
      />
      <Text3D
        size={0.62}
        depth={0.18}
        align="center"
        position={[0, 1.65, -0.8]}
        rotation={() => [0, Math.sin(frame() / 14) * 16, 0]}
        fontWeight={800}
        material={{ color: "#f8fafc", metalness: 0.7, roughness: 0.26 }}
      >
        STRESS
      </Text3D>
    </Scene3D>
  );
}

function StressHud() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const progress = () => frame() / (DURATION - 1);
  const accent = () =>
    interpolateColors(frame() % 60, [0, 30, 60], ["#38bdf8", "#a855f7", "#38bdf8"], {
      space: "oklch",
    });
  const radius = () =>
    Math.max(48, interpolate(frame(), [0, DURATION - 1], [110, 185], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }));
  const layerBlur = () =>
    Math.max(0, interpolate(frame(), [0, 45, DURATION - 1], [8, 1.5, 6], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }));
  const barWidth = () =>
    interpolate(frame(), [0, DURATION - 1], [120, 620], {
      extrapolateLeft: "clamp",
      extrapolateRight: "clamp",
      easing: Easing.inOut(Easing.cubic),
    });

  return (
    <AbsoluteFill>
      <Layer
        clip={{ kind: "circle", cx: 190, cy: 190, radius: radius() }}
        filters={[
          { blur: layerBlur() },
          { dropShadow: { x: 0, y: 12, blur: 18, color: "#00000099" } },
        ]}
        outline={{ color: "#38bdf8", width: 3, offset: 6 }}
        blend="screen"
        style={{
          position: "absolute",
          left: 88 + progress() * 140,
          top: 560,
          width: 380,
          height: 380,
          backgroundImage: "linear-gradient(135deg, #0ea5e988 0%, #6366f188 100%)",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <Text style={{ color: "#ffffff", fontSize: 38, fontWeight: 700 }}>LAYER</Text>
      </Layer>

      <View
        style={{
          position: "absolute",
          left: 80,
          top: 72,
          width: 760,
          padding: 32,
          borderRadius: 24,
          backgroundColor: "#0b1220cc",
          borderWidth: 1,
          borderColor: "#334155",
          boxShadow: "0 20px 44px #00000088",
          gap: 18,
        }}
      >
        <Text style={{ color: accent(), fontSize: 22, fontWeight: 700, letterSpacing: 3 }}>BENCHMARK · STRESS</Text>
        <Text style={{ color: "#f8fafc", fontSize: 64, fontWeight: 800, letterSpacing: -1 }}>Multi-Layer Stress</Text>
        <View style={{ flexDirection: "row", gap: 12 }}>
          {TAGS.map((tag, index) => {
            const enter = () => spring({ frame: frame() - stagger(index, 4), fps, config: springPresets.snappy });
            return (
              <View
                style={{
                  paddingHorizontal: 14,
                  paddingVertical: 6,
                  borderRadius: 10,
                  backgroundColor: "#1e293b",
                  borderWidth: 1,
                  borderColor: accent(),
                  opacity: Math.min(1, Math.max(0, enter())),
                  transform: `translateY(${(1 - enter()) * 16}px)`,
                }}
              >
                <Text style={{ color: "#e2e8f0", fontSize: 20, fontWeight: 700 }}>{tag}</Text>
              </View>
            );
          })}
        </View>
        <View style={{ width: 620, height: 8, borderRadius: 4, backgroundColor: "#1e293b" }}>
          <View style={{ width: barWidth(), height: 8, borderRadius: 4, backgroundColor: accent() }} />
        </View>
      </View>

      <View style={{ position: "absolute", right: 80, bottom: 64 }}>
        <Text style={{ color: "#cbd5e1", fontSize: 26, fontWeight: 600 }}>
          {() => `1920x1080 · 4x MSAA · 4x motionBlur · frame ${String(frame()).padStart(3, "0")}`}
        </Text>
      </View>
    </AbsoluteFill>
  );
}

function StressScene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#070b16" }}>
      <Audio src={sfx("braam", { seed: 7, seconds: 2.8 })} volume={0.45} />
      <Sequence from={24}>
        <Audio src={sfx("whoosh", { seed: 11, seconds: 0.9 })} volume={0.5} />
      </Sequence>
      <Sequence from={54}>
        <Audio src={sfx("impact", { seed: 19, seconds: 0.6 })} volume={0.55} />
      </Sequence>
      <StressStage3D />
      <StressHud />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="stress"
    width={WIDTH}
    height={HEIGHT}
    fps={FPS}
    durationInFrames={DURATION}
    motionBlur={{ samples: 4, shutterAngle: 180 }}
    audio={{ loudness: -16 }}
    component={StressScene}
  />
));
