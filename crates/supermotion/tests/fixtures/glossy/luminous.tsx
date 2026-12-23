import { mount } from "nsh";
import { AbsoluteFill, Composition, GlassPill, GlossyJelly, GooeyMorph, useCurrentFrame } from "supermotion";

mount(() => [
  <Composition
    id="luminous-icons"
    width={480}
    height={240}
    fps={30}
    durationInFrames={1}
    background="#000000"
    component={() => (
      <AbsoluteFill style={{ backgroundColor: "#000000", flexDirection: "row", flexWrap: "wrap" }}>
        <GlossyJelly kind="gmail" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="drive" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="calendar" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="bananas" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="letterG" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="plane" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="sheets" colorMode="brand" finish="luminous" width={120} height={120} />
        <GlossyJelly kind="bag" colorMode="brand" finish="luminous" width={120} height={120} />
      </AbsoluteFill>
    )}
  />,
  <Composition
    id="marble-morph"
    width={240}
    height={240}
    fps={30}
    durationInFrames={11}
    background="#000000"
    component={() => {
      const frame = useCurrentFrame();
      return (
        <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "center", justifyContent: "center" }}>
          <GooeyMorph
            from="drive"
            to="calendar"
            progress={() => frame() / 10}
            morphStyle="marble"
            finish="luminous"
            fromColorMode="brand"
            toColorMode="brand"
            spinY={() => (frame() === 7 ? 35 : 0)}
            width={240}
            height={240}
          />
        </AbsoluteFill>
      );
    }}
  />,
  <Composition
    id="chromatic-pill"
    width={360}
    height={160}
    fps={30}
    durationInFrames={4}
    background="#000000"
    component={() => {
      const frame = useCurrentFrame();
      return (
        <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "center", justifyContent: "center" }}>
          <GlassPill
            theme="dark"
            width={280}
            height={88}
            rimColor="#ff6a64"
            rimColors={["#ff8452", "#ffffff", "#4a9cff"]}
            rimIntensity={() => 1 + frame() * 0.05}
          />
        </AbsoluteFill>
      );
    }}
  />,
]);
