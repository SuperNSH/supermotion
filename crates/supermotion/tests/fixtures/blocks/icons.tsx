import { mount } from "nsh";
import { AbsoluteFill, Composition, Icon, type IconProps } from "supermotion";

const SHOWN: Record<string, IconProps> = {
  "drawn-path": { path: "M2 12h20", strokeWidth: 4, drawFrames: 40 },
};

mount(() => (
  <>
    {Object.entries(SHOWN).map(([id, icon]) => (
      <Composition
        id={id}
        width={1080}
        height={1080}
        fps={30}
        durationInFrames={60}
        component={() => (
          <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "center", justifyContent: "center" }}>
            <Icon size={960} color="#00ff00" {...icon} />
          </AbsoluteFill>
        )}
      />
    ))}
  </>
));
