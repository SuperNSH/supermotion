import { View, type JSX } from "nsh";
import {
  ContactShadows3D,
  interpolate,
  interpolateColors,
  Light,
  Mesh,
  Scene3D,
  toBlockTheme,
  useCurrentFrame,
  useTheme,
  useVideoConfig,
  type BlockTheme,
  type Vec3,
} from "supermotion";

const FOV = 30;

export type Stage3DProps = {
  children?: JSX.Element;
  size?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function Stage3D(props: Stage3DProps) {
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const size = props.size ?? 2;
  if (!(size > 0 && size <= 1000)) throw new Error(`Stage3D: size must be above 0 and at most 1000, got ${size}`);
  const upright = Math.tan((FOV * Math.PI) / 360);
  const half = Math.atan(upright * Math.min(1, video.width / video.height));
  const distance = (size * 0.75) / Math.sin(half);
  const camera = (): { position: Vec3; target: Vec3; fov: number } => {
    const back = interpolate(frame(), [0, 45], [1.08, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" }) * distance;
    return { position: [0, size / 2 + back * 0.32, back * 0.95], target: [0, size / 2, 0], fov: FOV };
  };
  const fade = (): number => {
    const limits = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;
    const end = props.durationInFrames;
    const enter = interpolate(frame(), [0, 15], [0, 1], limits);
    return end === undefined ? enter : Math.min(enter, interpolate(frame(), [end - 15, end - 1], [1, 0], limits));
  };
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, backgroundColor: theme.background }}>
      <View style={{ width: video.width, height: video.height, opacity: fade() }}>
        <Scene3D width={video.width} height={video.height} camera={camera()} environment="studio" envIntensity={0.6} antialias={2}>
          <Light type="directional" position={[size * 2, size * 3, size * 2]} intensity={2} />
          <Light type="directional" position={[-size * 3, size, -size * 2]} intensity={1.2} color={theme.accent} />
          <Mesh
            geometry="circle"
            args={[size * 1.1, 96]}
            rotation={[-90, 0, 0]}
            material={{ color: interpolateColors(0.16, [0, 1], [theme.background, theme.foreground]), roughness: 0.9 }}
          />
          <ContactShadows3D size={size * 2.5} height={size} blur={size * 0.15} opacity={0.6} />
          {props.children}
        </Scene3D>
      </View>
    </View>
  );
}
