import { mount, View } from "nsh";
import {
  AbsoluteFill,
  BlurRevealText,
  Composition,
  Easing,
  GlassPill,
  GlossyJelly,
  GooeyMorph,
  Sequence,
  interpolate,
  interpolateColors,
  useCurrentFrame,
  type JellyShapeKind,
} from "supermotion";

const WIDTH = 1080;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 762;
const ICON_BOX = 640;
const PILL_HEIGHT = 218;
const TEXT_FONT = "Avenir Next";

type Beat = {
  readonly start: number;
  readonly kind: JellyShapeKind;
  readonly caption: string;
  readonly pillWidth: number;
  readonly pillY: number;
  readonly iconY: number;
  readonly iconScale: number;
  readonly rimColor: string;
  readonly rimColors: readonly [string, string, string];
  readonly auraColor: string;
  readonly isDone?: boolean;
};

const BEATS: readonly Beat[] = [
  {
    start: 48,
    kind: "sparkle",
    caption: "Let's go!",
    pillWidth: 446,
    pillY: 578,
    iconY: 420,
    iconScale: 0.78,
    rimColor: "#22d3a8",
    rimColors: ["#ffd41c", "#dcfff0", "#3895ff"],
    auraColor: "rgba(38, 130, 255, 0.22)",
  },
  {
    start: 78,
    kind: "letterG",
    caption: "Tracking it down",
    pillWidth: 706,
    pillY: 580,
    iconY: 420,
    iconScale: 0.76,
    rimColor: "#16c964",
    rimColors: ["#ffd41c", "#b8ffd4", "#3b8eff"],
    auraColor: "rgba(42, 160, 120, 0.16)",
  },
  {
    start: 138,
    kind: "plane",
    caption: "Looking up flights",
    pillWidth: 754,
    pillY: 592,
    iconY: 422,
    iconScale: 0.79,
    rimColor: "#48a6ff",
    rimColors: ["#ffd0a0", "#eef7ff", "#2d7eff"],
    auraColor: "rgba(32, 120, 255, 0.22)",
  },
  {
    start: 198,
    kind: "pin",
    caption: "Planning your route",
    pillWidth: 808,
    pillY: 587,
    iconY: 420,
    iconScale: 0.76,
    rimColor: "#16c964",
    rimColors: ["#ffb86c", "#d2ffe4", "#388eff"],
    auraColor: "rgba(36, 150, 160, 0.16)",
  },
  {
    start: 258,
    kind: "bag",
    caption: "Shopping for you",
    pillWidth: 734,
    pillY: 578,
    iconY: 420,
    iconScale: 0.74,
    rimColor: "#ff5a4a",
    rimColors: ["#ffbe78", "#fff0e8", "#3b82ff"],
    auraColor: "rgba(48, 120, 255, 0.18)",
  },
  {
    start: 318,
    kind: "sparkle",
    caption: "Done!",
    pillWidth: 388,
    pillY: 578,
    iconY: 420,
    iconScale: 0.78,
    rimColor: "#22d3a8",
    rimColors: ["#ffd41c", "#dcfff0", "#3895ff"],
    auraColor: "rgba(56, 178, 140, 0.34)",
    isDone: true,
  },
  {
    start: 348,
    kind: "doc",
    caption: "Editing your doc",
    pillWidth: 706,
    pillY: 580,
    iconY: 413,
    iconScale: 0.74,
    rimColor: "#6c9cff",
    rimColors: ["#9ab8ff", "#dceaff", "#4c88ff"],
    auraColor: "rgba(48, 130, 255, 0.24)",
  },
  {
    start: 408,
    kind: "sheets",
    caption: "Creating analysis",
    pillWidth: 728,
    pillY: 566,
    iconY: 437,
    iconScale: 0.72,
    rimColor: "#24d692",
    rimColors: ["#8cffb4", "#e2fff4", "#42c8f0"],
    auraColor: "rgba(24, 196, 118, 0.22)",
  },
  {
    start: 468,
    kind: "drive",
    caption: "Updating your files",
    pillWidth: 788,
    pillY: 568,
    iconY: 420,
    iconScale: 0.76,
    rimColor: "#62a8ff",
    rimColors: ["#ffe066", "#e0f4ff", "#3b88ff"],
    auraColor: "rgba(48, 148, 220, 0.18)",
  },
  {
    start: 528,
    kind: "calendar",
    caption: "Scheduling it",
    pillWidth: 592,
    pillY: 563,
    iconY: 420,
    iconScale: 0.74,
    rimColor: "#52a8ff",
    rimColors: ["#98ccff", "#e6f6ff", "#3888ff"],
    auraColor: "rgba(48, 142, 255, 0.24)",
  },
  {
    start: 588,
    kind: "bananas",
    caption: "Creating it",
    pillWidth: 516,
    pillY: 585,
    iconY: 404,
    iconScale: 0.80,
    rimColor: "#ffda48",
    rimColors: ["#ffb830", "#fff5cc", "#ffcf38"],
    auraColor: "rgba(255, 206, 48, 0.20)",
  },
  {
    start: 648,
    kind: "gmail",
    caption: "Sending your email",
    pillWidth: 795,
    pillY: 578,
    iconY: 429,
    iconScale: 0.76,
    rimColor: "#ff6a64",
    rimColors: ["#ff8452", "#ffffff", "#4a9cff"],
    auraColor: "rgba(220, 74, 88, 0.16)",
  },
  {
    start: 708,
    kind: "sparkle",
    caption: "Done!",
    pillWidth: 388,
    pillY: 578,
    iconY: 420,
    iconScale: 0.78,
    rimColor: "#22d3a8",
    rimColors: ["#ffd41c", "#dcfff0", "#3895ff"],
    auraColor: "rgba(38, 130, 255, 0.22)",
    isDone: true,
  },
];

const CLAMP = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function beatIndexAt(frame: number): number {
  let idx = 0;
  for (let i = 0; i < BEATS.length; i++) {
    if (frame >= BEATS[i].start) idx = i;
  }
  return idx;
}

function springBounceY(dt: number): number {
  if (dt <= 5) return 0;
  if (dt <= 12) {
    return interpolate(dt, [5, 12], [0, -92], { easing: Easing.out(Easing.cubic), ...CLAMP });
  }
  if (dt <= 21) {
    return interpolate(dt, [12, 21], [-92, 22], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
  }
  if (dt <= 27) {
    return interpolate(dt, [21, 27], [22, -5], { easing: Easing.inOut(Easing.quad), ...CLAMP });
  }
  return interpolate(dt, [27, 32], [-5, 0], { easing: Easing.out(Easing.quad), ...CLAMP });
}

function transitionTilt(dt: number, isDone: boolean): number {
  if (isDone) {
    if (dt < 5) return interpolate(dt, [0, 5], [0, 12], { ...CLAMP });
    return interpolate(dt, [5, 14], [-8, 0], { easing: Easing.out(Easing.cubic), ...CLAMP });
  }
  if (dt < 5) return interpolate(dt, [0, 5], [0, 16], { easing: Easing.in(Easing.quad), ...CLAMP });
  if (dt < 10) return interpolate(dt, [5, 10], [-22, -14], { easing: Easing.out(Easing.quad), ...CLAMP });
  if (dt < 22) return interpolate(dt, [10, 22], [-14, 2.5], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
  return interpolate(dt, [22, 29], [2.5, 0], { easing: Easing.out(Easing.quad), ...CLAMP });
}

function transitionSpinY(dt: number, isDone: boolean): number {
  if (!isDone) return 0;
  if (dt < 5.5) return 0;
  if (dt <= 14.5) {
    return interpolate(dt, [5.5, 14.5], [84, 0], { easing: Easing.out(Easing.cubic), ...CLAMP });
  }
  return 0;
}

type FramePose = {
  readonly fromKind: JellyShapeKind;
  readonly toKind: JellyShapeKind;
  readonly morph: number;
  readonly iconY: number;
  readonly iconScale: number;
  readonly iconRot: number;
  readonly iconSpinY: number;
  readonly iconGlow: number;
  readonly pillVisible: boolean;
  readonly pillOpacity: number;
  readonly pillWidth: number;
  readonly pillY: number;
  readonly rimColor: string;
  readonly rimColors: readonly [string, string, string];
  readonly auraColor: string;
  readonly auraSize: number;
  readonly auraOpacity: number;
  readonly prevCaption: string;
  readonly prevCaptionOpacity: number;
  readonly prevCaptionBlur: number;
  readonly nextCaption: string;
  readonly nextCaptionProgress: number;
  readonly beatIndex: number;
};

function poseAt(frame: number): FramePose {
  const first = BEATS[0];
  if (frame < first.start) {
    let iconY = 595;
    let iconScale = 0.52;
    let iconSpinY = 0;
    let iconRot = 0;
    let auraSize = 420;
    let auraOpacity = 0.15;
    if (frame <= 10) {
      iconScale = interpolate(frame, [0, 10], [0.52, 0.78], { easing: Easing.out(Easing.quad), ...CLAMP });
      iconY = interpolate(frame, [0, 10], [595, 565], { easing: Easing.out(Easing.quad), ...CLAMP });
      auraSize = interpolate(frame, [0, 10], [420, 620], { ...CLAMP });
      auraOpacity = interpolate(frame, [0, 10], [0.16, 0.52], { ...CLAMP });
    } else if (frame <= 26) {
      const t = clamp01((frame - 10) / 14);
      iconScale = interpolate(frame, [10, 24], [0.78, 0.25], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
      iconY = interpolate(frame, [10, 24], [565, 376], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
      iconSpinY = interpolate(t, [0, 1], [0, 360], { easing: Easing.inOut(Easing.quad) });
      iconRot = Math.sin(t * Math.PI) * 14;
      auraSize = interpolate(frame, [10, 22], [620, 960], { ...CLAMP });
      auraOpacity = interpolate(frame, [10, 15, 26], [0.58, 0.78, 0.14], { ...CLAMP });
    } else {
      iconScale = interpolate(frame, [26, 48], [0.25, 0.34], { easing: Easing.out(Easing.quad), ...CLAMP });
      iconY = interpolate(frame, [26, 48], [376, 386], { easing: Easing.out(Easing.quad), ...CLAMP });
      auraSize = 360;
      auraOpacity = interpolate(frame, [26, 34], [0.12, 0.0], { ...CLAMP });
    }
    return {
      fromKind: "sparkle",
      toKind: "sparkle",
      morph: 0,
      iconY,
      iconScale,
      iconRot,
      iconSpinY,
      iconGlow: 0.72,
      pillVisible: false,
      pillOpacity: 0,
      pillWidth: first.pillWidth,
      pillY: first.pillY,
      rimColor: first.rimColor,
      rimColors: first.rimColors,
      auraColor: "rgba(32, 118, 255, 0.45)",
      auraSize,
      auraOpacity,
      prevCaption: "",
      prevCaptionOpacity: 0,
      prevCaptionBlur: 0,
      nextCaption: first.caption,
      nextCaptionProgress: 0,
      beatIndex: 0,
    };
  }

  const idx = beatIndexAt(frame);
  const curr = BEATS[idx];
  const prev = idx > 0 ? BEATS[idx - 1] : curr;
  const dt = frame - curr.start;

  if (idx === 0) {
    const enterT = clamp01(dt / 18);
    const iconScale = interpolate(dt, [0, 16, 21], [0.34, 0.82, curr.iconScale], {
      easing: Easing.out(Easing.cubic),
      ...CLAMP,
    });
    const iconY = interpolate(dt, [0, 16, 22], [386, 434, curr.iconY], {
      easing: Easing.inOut(Easing.cubic),
      ...CLAMP,
    });
    const iconSpinY = interpolate(enterT, [0, 1], [0, 360], { easing: Easing.inOut(Easing.quad) });
    const pillOpacity = interpolate(dt, [1, 5], [0, 1], { ...CLAMP });
    const pillScaleW = interpolate(dt, [1, 10], [320, curr.pillWidth], {
      easing: Easing.out(Easing.cubic),
      ...CLAMP,
    });
    const nextCaptionProgress = interpolate(dt, [2, 9], [0, 1], { ...CLAMP });
    return {
      fromKind: curr.kind,
      toKind: curr.kind,
      morph: 0,
      iconY,
      iconScale,
      iconRot: 0,
      iconSpinY,
      iconGlow: 0.62,
      pillVisible: dt >= 1,
      pillOpacity,
      pillWidth: pillScaleW,
      pillY: curr.pillY,
      rimColor: curr.rimColor,
      rimColors: curr.rimColors,
      auraColor: curr.auraColor,
      auraSize: 560,
      auraOpacity: 0.5,
      prevCaption: "",
      prevCaptionOpacity: 0,
      prevCaptionBlur: 0,
      nextCaption: curr.caption,
      nextCaptionProgress,
      beatIndex: 0,
    };
  }

  const isDone = curr.isDone === true;
  const morphEnd = isDone ? 8.5 : 10;
  const morph = clamp01((dt - 0.5) / morphEnd);
  const bounceY = isDone
    ? interpolate(dt, [4, 10, 18], [0, -14, 0], { easing: Easing.inOut(Easing.quad), ...CLAMP })
    : springBounceY(dt);
  const widthStart = isDone ? 3 : 5;
  const widthEnd = isDone ? 10 : 13;
  const widthT = interpolate(dt, [widthStart, widthEnd], [0, 1], { easing: Easing.out(Easing.cubic), ...CLAMP });
  const pillWidth = prev.pillWidth + (curr.pillWidth - prev.pillWidth) * widthT;
  const basePillY = prev.pillY + (curr.pillY - prev.pillY) * widthT;
  const baseIconY = prev.iconY + (curr.iconY - prev.iconY) * widthT;
  const baseScale = prev.iconScale + (curr.iconScale - prev.iconScale) * clamp01((dt - 2) / 8);
  const scalePulse = isDone
    ? 1 + 0.06 * Math.sin(clamp01((dt - 6) / 10) * Math.PI)
    : 1 - 0.14 * Math.sin(morph * Math.PI) + 0.06 * Math.sin(clamp01((dt - 7) / 11) * Math.PI);

  const colorT = clamp01((dt - 3) / 8);
  const rimColor = interpolateColors(colorT, [0, 1], [prev.rimColor, curr.rimColor]);
  const rimColors: readonly [string, string, string] = [
    interpolateColors(colorT, [0, 1], [prev.rimColors[0], curr.rimColors[0]]),
    interpolateColors(colorT, [0, 1], [prev.rimColors[1], curr.rimColors[1]]),
    interpolateColors(colorT, [0, 1], [prev.rimColors[2], curr.rimColors[2]]),
  ];

  const fadeStart = isDone ? 3 : 6;
  const fadeEnd = isDone ? 6 : 9;
  const revStart = isDone ? 4 : 7;
  const revEnd = isDone ? 9 : 13;
  const prevCaptionOpacity = dt < fadeStart ? 1 : interpolate(dt, [fadeStart, fadeEnd], [1, 0], { ...CLAMP });
  const prevCaptionBlur = dt < fadeStart ? 0 : interpolate(dt, [fadeStart, fadeEnd], [0, 8], { ...CLAMP });
  const nextCaptionProgress = dt < revStart ? 0 : interpolate(dt, [revStart, revEnd], [0, 1], { ...CLAMP });

  let pillOpacity = 1;
  let pillVisible = true;
  let finalIconY = baseIconY + bounceY;
  let finalIconScale = baseScale * scalePulse;
  let auraSize = idx === 5 ? 700 : 540;
  let auraOpacity = idx === 5 ? 0.78 : 0.45;

  if (idx === BEATS.length - 1 && frame >= 742) {
    pillOpacity = interpolate(frame, [742, 748], [1, 0], { ...CLAMP });
    pillVisible = frame < 749;
    if (frame >= 750) {
      finalIconY = interpolate(frame, [750, 761], [curr.iconY, 595], {
        easing: Easing.inOut(Easing.cubic),
        ...CLAMP,
      });
      finalIconScale = interpolate(frame, [750, 761], [curr.iconScale, 0.52], {
        easing: Easing.inOut(Easing.cubic),
        ...CLAMP,
      });
      auraOpacity = interpolate(frame, [750, 761], [0.45, 0.16], { ...CLAMP });
    }
  }

  return {
    fromKind: prev.kind,
    toKind: curr.kind,
    morph,
    iconY: finalIconY,
    iconScale: finalIconScale,
    iconRot: transitionTilt(dt, isDone),
    iconSpinY: transitionSpinY(dt, isDone),
    iconGlow: idx === 5 ? 0.95 : 0.58,
    pillVisible,
    pillOpacity,
    pillWidth,
    pillY: basePillY + bounceY,
    rimColor,
    rimColors,
    auraColor: curr.auraColor,
    auraSize,
    auraOpacity,
    prevCaption: prev.caption,
    prevCaptionOpacity,
    prevCaptionBlur,
    nextCaption: curr.caption,
    nextCaptionProgress,
    beatIndex: idx,
  };
}

const CAPTION_STYLE = {
  fontFamily: TEXT_FONT,
  fontSize: 64,
  fontWeight: 300,
  letterSpacing: -0.4,
  color: "#f4f5f7",
} as const;

function GlossyMorphShowcase() {
  const frame = useCurrentFrame();
  const pose = () => poseAt(frame());

  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View
        style={{
          position: "absolute",
          left: WIDTH / 2 - pose().auraSize / 2,
          top: pose().iconY - pose().auraSize / 2,
          width: pose().auraSize,
          height: pose().auraSize,
          borderRadius: pose().auraSize / 2,
          backgroundImage: `radial-gradient(circle at 50% 50%, ${pose().auraColor} 0%, rgba(0, 0, 0, 0) 70%)`,
          opacity: pose().auraOpacity,
        }}
      />

      <View
        style={{
          position: "absolute",
          left: WIDTH / 2 - pose().pillWidth / 2,
          top: pose().pillY,
          opacity: pose().pillVisible ? pose().pillOpacity : 0,
        }}
      >
        <GlassPill
          theme="dark"
          tint="rgba(23, 23, 25, 0.92)"
          edge="rgba(255, 255, 255, 0.10)"
          width={() => pose().pillWidth}
          height={PILL_HEIGHT}
          paddingX={0}
          rimColor={() => pose().rimColor}
          rimColors={() => pose().rimColors}
          rimIntensity={1.15}
          shadow={0.6}
        >
          <View
            style={{
              position: "relative",
              width: "100%",
              height: "100%",
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            {BEATS.map((beat, index) => {
              const nextStart = index + 1 < BEATS.length ? BEATS[index + 1].start : DURATION;
              const from = Math.max(0, beat.start);
              const durationInFrames = Math.min(DURATION - from, nextStart + 10 - from);
              return (
                <Sequence from={from} durationInFrames={durationInFrames} layout="none">
                  <View
                    style={{
                      position: "absolute",
                      left: 0,
                      right: 0,
                      top: 0,
                      bottom: 0,
                      alignItems: "center",
                      justifyContent: "center",
                      opacity:
                        pose().beatIndex === index
                          ? pose().nextCaptionProgress > 0
                            ? 1
                            : 0
                          : pose().beatIndex === index + 1
                            ? pose().prevCaptionOpacity
                            : 0,
                      filter:
                        pose().beatIndex === index + 1 && pose().prevCaptionBlur > 0.1
                          ? `blur(${pose().prevCaptionBlur}px)`
                          : undefined,
                    }}
                  >
                    <BlurRevealText
                      text={beat.caption}
                      mode="char"
                      maxBlur={10}
                      driftY={0}
                      spread={0.62}
                      progress={() => (pose().beatIndex === index ? pose().nextCaptionProgress : 1)}
                      style={CAPTION_STYLE}
                    />
                  </View>
                </Sequence>
              );
            })}
          </View>
        </GlassPill>
      </View>

      <View
        style={{
          position: "absolute",
          left: WIDTH / 2 - ICON_BOX / 2,
          top: pose().iconY - ICON_BOX / 2,
          width: ICON_BOX,
          height: ICON_BOX,
        }}
      >
        <GooeyMorph
          from={() => pose().fromKind}
          to={() => pose().toKind}
          progress={() => pose().morph}
          morphStyle="marble"
          finish="luminous"
          fromColorMode="brand"
          toColorMode="brand"
          width={ICON_BOX}
          height={ICON_BOX}
          scale={() => pose().iconScale}
          rotation={() => pose().iconRot}
          spinY={() => pose().iconSpinY}
          glow={() => pose().iconGlow}
          gloss={1.15}
          rim={1.0}
          bevel={0.13}
        />
      </View>
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition
    id="glossy-morph"
    width={WIDTH}
    height={HEIGHT}
    fps={FPS}
    durationInFrames={DURATION}
    background="#000000"
    component={GlossyMorphShowcase}
  />,
  <Composition
    id="glossy-hero"
    width={WIDTH}
    height={HEIGHT}
    fps={FPS}
    durationInFrames={1}
    background="#000000"
    component={() => (
      <AbsoluteFill style={{ backgroundColor: "#000000", alignItems: "center", justifyContent: "center" }}>
        <GlossyJelly kind="sparkle" colorMode="brand" finish="luminous" width={640} height={640} scale={0.78} glow={0.7} />
      </AbsoluteFill>
    )}
  />,
]);
