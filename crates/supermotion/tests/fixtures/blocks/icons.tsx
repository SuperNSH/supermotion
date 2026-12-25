import { mount } from "nsh";
import { AbsoluteFill, Composition, Icon, type IconProps } from "supermotion";

const SHOWN: Record<string, IconProps> = {
  rocket: { name: "rocket" },
  "rocket-drawing": { name: "rocket", drawFrames: 40 },
  house: { name: "house" },
  home: { name: "home" },
  dots: { name: "chart-scatter" },
  "thin-dots": { name: "chart-scatter", strokeWidth: 0.25 },
  "filled-fading": { name: "square", filled: true, drawFrames: 40 },
  "filled-minus": { name: "minus", filled: true },
  "drawn-path": { path: "M2 12h20", strokeWidth: 4, drawFrames: 40 },
  misspelled: { name: "rocet" },
  "one-word": { name: "arrow" },
  unlike: { name: "qqqqqqqq" },
  empty: { name: "" },
  "name-and-path": { name: "rocket", path: "M2 12h20" },
  nothing: {},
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
