import { mount, View } from "nsh";
import {
  AbsoluteFill,
  BlurRevealText,
  Composition,
  Easing,
  GlassPill,
  Light,
  Scene3D,
  Sdf3D,
  Sequence,
  interpolate,
  interpolateColors,
  sdf,
  useCurrentFrame,
  type SdfColor3D,
  type SdfNode3D,
  type Vec3,
} from "supermotion";

const WIDTH = 1080;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 762;
const SCENE_BOX = 760;
const PILL_HEIGHT = 198;
const TEXT_FONT = "Avenir Next";

type IconId =
  | "sparkle"
  | "letterG"
  | "plane"
  | "pin"
  | "bag"
  | "doc"
  | "sheets"
  | "drive"
  | "calendar"
  | "bananas"
  | "gmail";

function capsuleArc(
  cx: number,
  cy: number,
  radius: number,
  startDeg: number,
  endDeg: number,
  tube: number,
  segments: number,
  z: number,
  color: SdfColor3D,
): SdfNode3D[] {
  const parts: SdfNode3D[] = [];
  for (let i = 0; i < segments; i++) {
    const a0 = ((startDeg + ((endDeg - startDeg) * i) / segments) * Math.PI) / 180;
    const a1 = ((startDeg + ((endDeg - startDeg) * (i + 1)) / segments) * Math.PI) / 180;
    parts.push(
      sdf.capsule(
        [cx + Math.cos(a0) * radius, cy + Math.sin(a0) * radius, z],
        [cx + Math.cos(a1) * radius, cy + Math.sin(a1) * radius, z],
        tube,
        color,
      ),
    );
  }
  return parts;
}

const STAR_SVG =
  "M -6 -96 C -2 -101 2 -101 6 -96 C 25 -52 52 -25 96 -6 C 101 -2 101 2 96 6 C 52 25 25 52 6 96 C 2 101 -2 101 -6 96 C -25 52 -52 25 -96 6 C -101 2 -101 -2 -96 -6 C -52 -25 -25 -52 -6 -96 Z";

const G_SVG =
  "M 70.6 -63.5 A 95 95 0 1 0 94.8 -6 L 4 -6 L 4 28 L 48.2 28 A 56 56 0 1 1 41.6 -37.5 Z";

const PIN_SVG =
  "M 0 -100 C 57 -100 94 -55 94 -5 C 94 46 46 88 12 128 C 5 136 -5 136 -12 128 C -46 88 -94 46 -94 -5 C -94 -55 -57 -100 0 -100 Z";

const BAG_YELLOW_SVG =
  "M -38 -68 L 62 -68 C 74 -68 79 -58 77 -46 L 74 -22 L 0 0 Z";

const BAG_GREEN_SVG =
  "M 74 -22 L 62 56 C 60 66 52 72 40 72 L 32 72 L 0 0 Z";

const BAG_RED_SVG =
  "M 32 72 L -46 72 C -58 72 -64 64 -66 52 L -68 38 L 0 0 Z";

const BAG_BLUE_SVG =
  "M -68 38 L -77 -46 C -79 -58 -72 -68 -60 -68 L -38 -68 L 0 0 Z";

const BAG_STAR_CUT_SVG =
  "M -36 -36 C -10 -12 10 -12 36 -36 C 12 -10 12 10 36 36 C 10 12 -10 12 -36 36 C -12 10 -12 -10 -36 -36 Z";

const DOC_BODY_SVG =
  "M -54 -92 L 14 -92 L 60 -46 L 60 74 C 60 86 50 96 38 96 L -44 96 C -56 96 -66 86 -66 74 L -66 -80 C -66 -86 -60 -92 -54 -92 Z";

const DOC_FOLD_SVG =
  "M 14 -92 L 60 -46 L 28 -46 C 19 -46 14 -51 14 -60 Z";

const DRIVE_GREEN_SVG =
  "M -80 -6 L -34 -78 C -18 -96 18 -96 34 -78 L 54 -46 L 26 -6 Z";

const DRIVE_BLUE_SVG =
  "M -80 -6 L 26 -6 L 0 40 L 20 74 L -56 74 C -82 74 -98 54 -92 26 Z";

const DRIVE_YELLOW_SVG =
  "M 54 -46 L 92 26 C 98 54 82 74 56 74 L 20 74 L 0 40 L 26 -6 Z";

const DRIVE_HOLE_SVG =
  "M -26 -6 L 26 -6 L 0 40 Z";

const BANANA_FRONT_SVG =
  "M 14 -56 C 52 -46 72 -8 65 36 C 60 66 36 86 8 88 C -6 89 -16 80 -10 68 C 4 44 10 12 4 -26 C 4 -40 8 -50 14 -56 Z";

const BANANA_MID_SVG =
  "M 10 -54 C 28 -22 22 20 -2 56 C -14 72 -32 78 -48 72 C -58 67 -58 54 -48 44 C -28 20 -12 -10 -2 -48 C 2 -54 7 -56 10 -54 Z";

const BANANA_BACK_SVG =
  "M 4 -52 C 4 -16 -18 20 -48 44 C -62 54 -76 52 -84 40 C -89 32 -84 20 -74 14 C -48 -4 -26 -24 -4 -50 C 0 -54 4 -55 4 -52 Z";

const BANANA_STEM_SVG =
  "M 2 -88 L 16 -88 C 18 -72 22 -60 28 -50 C 20 -46 4 -46 -4 -50 C 0 -60 2 -72 2 -88 Z";

const CALENDAR_BODY_SVG =
  "M -82 -58 C -82 -72 -70 -82 -56 -82 L 56 -82 C 70 -82 82 -72 82 -58 L 80 0 L 82 58 C 82 72 70 84 56 84 L -56 84 C -70 84 -82 72 -82 58 L -80 0 Z";

const G_COLOR: SdfColor3D = sdf.polar(
  [
    [0.0, "#0c6cff"],
    [0.06, "#0c6cff"],
    [0.12, "#ff1c24"],
    [0.32, "#ff2226"],
    [0.42, "#ffd000"],
    [0.57, "#ffca00"],
    [0.67, "#00c248"],
    [0.82, "#00c450"],
    [0.91, "#0c6cff"],
    [1.0, "#0c6cff"],
  ],
  { angleOffset: 0 },
);

function buildIcon(kind: IconId): SdfNode3D {
  switch (kind) {
    case "sparkle":
      return sdf.extrudeSvg(STAR_SVG, {
        depth: 0.18,
        bevel: 0.115,
        dome: 0.22,
        scale: 0.96,
        color: sdf.zones("#0c62ff", [
          { position: [0, 0.92, 0], radius: 0.64, color: "#ff1c4c", sharpness: 1.85 },
          { position: [-0.90, 0, 0], radius: 0.72, color: "#ffe000", sharpness: 1.75 },
          { position: [0, -0.92, 0], radius: 0.62, color: "#00de64", sharpness: 1.85 },
          { position: [0.85, 0, 0], radius: 0.68, color: "#1678ff", sharpness: 1.6 },
        ]),
      });

    case "letterG":
      return sdf.extrudeSvg(G_SVG, {
        depth: 0.26,
        bevel: 0.095,
        dome: 0.085,
        scale: 0.96,
        color: G_COLOR,
      });

    case "plane": {
      const planeColor = sdf.linear([-0.85, -0.85, 0], [0.85, 0.85, 0], [
        [0.0, "#0042ff"],
        [0.48, "#0c6eff"],
        [1.0, "#24b4ff"],
      ]);
      const body = sdf.union(
        [
          sdf.capsule([0, -0.66, 0], [0, 0.78, 0], 0.17, planeColor),
          sdf.capsule([0, 0.26, 0], [0.78, -0.18, 0], 0.155, planeColor),
          sdf.capsule([0, 0.26, 0], [-0.78, -0.18, 0], 0.155, planeColor),
          sdf.capsule([0, -0.44, 0], [0.42, -0.68, 0], 0.125, planeColor),
          sdf.capsule([0, -0.44, 0], [-0.42, -0.68, 0], 0.125, planeColor),
        ],
        { smooth: 0.09, colorBlend: 0.12 },
      );
      return sdf.transform(body, { rotate: [0, 0, -45] });
    }

    case "pin": {
      const pinColor = sdf.zones("#1470ff", [
        { position: [-0.52, 0.50, 0], radius: 0.68, color: "#ff163c", sharpness: 1.95 },
        { position: [-0.58, -0.12, 0], radius: 0.56, color: "#ffd400", sharpness: 1.95 },
        { position: [0.02, -0.80, 0], radius: 0.82, color: "#00c448", sharpness: 1.75 },
        { position: [0.54, 0.36, 0], radius: 0.66, color: "#1470ff", sharpness: 1.75 },
      ]);
      const outer = sdf.extrudeSvg(PIN_SVG, {
        depth: 0.30,
        bevel: 0.115,
        dome: 0.08,
        scale: 0.94,
        color: pinColor,
      });
      const hole = sdf.transform(sdf.cylinder(0.38, 1.3, { bevel: 0.025 }), {
        translate: [0, 0.22, 0],
        rotate: [90, 0, 0],
      });
      return sdf.subtract(outer, hole, { smooth: 0.045 });
    }

    case "bag": {
      const s = 0.0102;
      const lobeOpts = { depth: 0.26, bevel: 0.10, dome: 0.08, scale: s, normalize: false };
      const yellow = sdf.extrudeSvg(BAG_YELLOW_SVG, { ...lobeOpts, color: "#ffd000" });
      const green = sdf.extrudeSvg(BAG_GREEN_SVG, { ...lobeOpts, color: "#00b848" });
      const red = sdf.extrudeSvg(BAG_RED_SVG, { ...lobeOpts, color: "#f21c18" });
      const blue = sdf.extrudeSvg(BAG_BLUE_SVG, { ...lobeOpts, color: "#1e74ff" });
      const starCut = sdf.extrudeSvg(BAG_STAR_CUT_SVG, {
        depth: 1.4,
        bevel: 0.02,
        dome: 0,
        scale: s,
        normalize: false,
      });
      const joined = sdf.union([yellow, green, red, blue], { smooth: 0.032, colorBlend: 0.004 });
      const carved = sdf.subtract(joined, starCut, { smooth: 0.025 });
      const body = sdf.transform(carved, { translate: [0, -0.14, 0] });
      const handleSegs = capsuleArc(0, 0.62, 0.27, 4, 176, 0.056, 12, 0, "#3884ff");
      const handle = sdf.union(handleSegs, { smooth: 0.018, colorBlend: 0.02 });
      return sdf.union([body, handle], { smooth: 0.0, colorBlend: 0.004 });
    }

    case "doc": {
      const s = 0.0096;
      const bodyColor = sdf.linear([0, 0.9, 0], [0, -0.9, 0], [
        [0.0, "#0c68ff"],
        [0.55, "#2480ff"],
        [1.0, "#4e96ff"],
      ]);
      const main = sdf.extrudeSvg(DOC_BODY_SVG, {
        depth: 0.28,
        bevel: 0.095,
        dome: 0.06,
        scale: s,
        normalize: false,
        color: bodyColor,
      });
      const flap = sdf.transform(
        sdf.extrudeSvg(DOC_FOLD_SVG, {
          depth: 0.24,
          bevel: 0.075,
          dome: 0.04,
          scale: s,
          normalize: false,
          color: "#60b8ff",
        }),
        { translate: [0, 0, 0.03] },
      );
      const line1 = sdf.capsule([-0.30, -0.24, 0.19], [0.30, -0.24, 0.19], 0.068, "#ffffff");
      const line2 = sdf.capsule([-0.30, -0.46, 0.19], [0.08, -0.46, 0.19], 0.068, "#ffffff");
      return sdf.union([main, flap, line1, line2], { smooth: 0.02, colorBlend: 0.005 });
    }

    case "sheets": {
      const cardColor = sdf.linear([-0.8, 0, 0], [0.8, 0, 0], [
        [0.0, "#00b848"],
        [0.56, "#00c88a"],
        [1.0, "#2cd4e8"],
      ]);
      const front = sdf.transform(
        sdf.box([1.46, 1.06, 0.28], { radius: 0.14, color: cardColor }),
        { translate: [-0.06, 0, 0.04] },
      );
      const back = sdf.transform(
        sdf.box([1.28, 0.88, 0.24], { radius: 0.12, color: "#0a9848" }),
        { translate: [0.16, 0, -0.06] },
      );
      const hBar = sdf.capsule([-0.58, 0.16, 0.19], [0.22, 0.16, 0.19], 0.056, "#ffffff");
      const vBar = sdf.capsule([-0.36, 0.36, 0.19], [-0.36, -0.34, 0.19], 0.056, "#ffffff");
      return sdf.union([front, back, hBar, vBar], { smooth: 0.022, colorBlend: 0.005 });
    }

    case "drive": {
      const s = 0.0098;
      const opts = { depth: 0.28, bevel: 0.105, dome: 0.075, scale: s, normalize: false };
      const grn = sdf.extrudeSvg(DRIVE_GREEN_SVG, {
        ...opts,
        color: sdf.linear([-0.75, 0.15, 0], [0.25, 0.45, 0], [
          [0.0, "#4ec8f0"],
          [0.36, "#16c866"],
          [1.0, "#00c250"],
        ]),
      });
      const blu = sdf.extrudeSvg(DRIVE_BLUE_SVG, {
        ...opts,
        color: sdf.linear([-0.75, -0.35, 0], [0.25, -0.75, 0], [
          [0.0, "#1074ff"],
          [0.68, "#2884ff"],
          [1.0, "#7c94ff"],
        ]),
      });
      const yel = sdf.extrudeSvg(DRIVE_YELLOW_SVG, {
        ...opts,
        color: sdf.linear([0.25, -0.65, 0], [0.75, 0.25, 0], [
          [0.0, "#ffcf00"],
          [1.0, "#ffe424"],
        ]),
      });
      const hole = sdf.extrudeSvg(DRIVE_HOLE_SVG, {
        depth: 1.4,
        bevel: 0.025,
        dome: 0,
        scale: s,
        normalize: false,
      });
      const joined = sdf.union([grn, blu, yel], { smooth: 0.018, colorBlend: 0.003 });
      return sdf.subtract(joined, hole, { smooth: 0.026 });
    }

    case "calendar": {
      const s = 0.0098;
      const pageColor = sdf.linear([0, 0.85, 0], [0, -0.85, 0], [
        [0.0, "#5ca2ff"],
        [0.42, "#1678ff"],
        [1.0, "#0a68ff"],
      ]);
      const front = sdf.transform(
        sdf.extrudeSvg(CALENDAR_BODY_SVG, {
          depth: 0.28,
          bevel: 0.105,
          dome: 0.06,
          scale: s,
          normalize: false,
          color: pageColor,
        }),
        { translate: [0, -0.06, 0.04] },
      );
      const back = sdf.transform(
        sdf.box([1.42, 0.96, 0.24], { radius: 0.14, color: "#98dcff" }),
        { translate: [0, 0.26, -0.07] },
      );
      const top3 = capsuleArc(-0.22, 0.15, 0.185, -95, 130, 0.072, 10, 0.22, "#ffffff");
      const bot3 = capsuleArc(-0.22, -0.20, 0.20, -135, 95, 0.072, 10, 0.22, "#ffffff");
      const stem1 = sdf.capsule([0.28, 0.34, 0.22], [0.28, -0.36, 0.22], 0.076, "#ffffff");
      const serif1 = sdf.capsule([0.14, 0.21, 0.22], [0.28, 0.34, 0.22], 0.07, "#ffffff");
      return sdf.union([front, back, ...top3, ...bot3, stem1, serif1], { smooth: 0.02, colorBlend: 0.005 });
    }

    case "bananas": {
      const s = 0.0096;
      const b1 = sdf.transform(
        sdf.extrudeSvg(BANANA_FRONT_SVG, {
          depth: 0.24,
          bevel: 0.105,
          dome: 0.15,
          scale: s,
          normalize: false,
          color: sdf.linear([0.55, 0.35, 0], [-0.1, -0.78, 0], [
            [0.0, "#fff048"],
            [0.52, "#ffdc18"],
            [1.0, "#f8bc04"],
          ]),
        }),
        { translate: [0, 0, 0.09] },
      );
      const b2 = sdf.transform(
        sdf.extrudeSvg(BANANA_MID_SVG, {
          depth: 0.22,
          bevel: 0.095,
          dome: 0.13,
          scale: s,
          normalize: false,
          color: sdf.linear([0.15, 0.3, 0], [-0.4, -0.68, 0], [
            [0.0, "#ffe428"],
            [0.55, "#ffca0a"],
            [1.0, "#f0ab00"],
          ]),
        }),
        { translate: [0, 0, 0.0] },
      );
      const b3 = sdf.transform(
        sdf.extrudeSvg(BANANA_BACK_SVG, {
          depth: 0.20,
          bevel: 0.088,
          dome: 0.11,
          scale: s,
          normalize: false,
          color: sdf.linear([0.05, 0.28, 0], [-0.72, -0.38, 0], [
            [0.0, "#ffdc1e"],
            [0.6, "#f8be08"],
            [1.0, "#e89f00"],
          ]),
        }),
        { translate: [0, 0, -0.09] },
      );
      const stem = sdf.transform(
        sdf.extrudeSvg(BANANA_STEM_SVG, {
          depth: 0.18,
          bevel: 0.06,
          dome: 0.04,
          scale: s,
          normalize: false,
          color: sdf.linear([0, 0.85, 0], [0, 0.45, 0], [
            [0.0, "#24bd42"],
            [0.65, "#42dc5c"],
            [1.0, "#7ee868"],
          ]),
        }),
        { translate: [0, 0, 0.01] },
      );
      const stemCap = sdf.transform(
        sdf.box([0.14, 0.032, 0.12], { radius: 0.012, color: "#6a4c28" }),
        { translate: [0.086, 0.855, 0.01] },
      );
      const tip1 = sdf.transform(sdf.sphere(0.064, "#5c3014"), { translate: [-0.08, -0.79, 0.09] });
      const tip2 = sdf.transform(sdf.sphere(0.060, "#5c3014"), { translate: [-0.46, -0.64, 0.0] });
      const tip3 = sdf.transform(sdf.sphere(0.056, "#5c3014"), { translate: [-0.79, -0.36, -0.09] });
      return sdf.union([b1, b2, b3, stem, stemCap, tip1, tip2, tip3], {
        smooth: 0.026,
        colorBlend: 0.004,
      });
    }

    case "gmail": {
      const leftLeg = sdf.capsule([-0.74, -0.52, 0], [-0.74, 0.50, 0], 0.205, "#ff1424");
      const leftDiag = sdf.capsule(
        [-0.74, 0.50, 0],
        [0.0, -0.10, 0],
        0.205,
        sdf.linear([-0.74, 0.50, 0], [0.0, -0.10, 0], [
          [0.0, "#ff2868"],
          [0.45, "#ff1c28"],
          [1.0, "#ff4018"],
        ]),
      );
      const rightDiag = sdf.capsule(
        [0.0, -0.10, 0],
        [0.74, 0.50, 0],
        0.205,
        sdf.linear([0.0, -0.10, 0], [0.74, 0.50, 0], [
          [0.0, "#ff5412"],
          [0.62, "#ff9e08"],
          [1.0, "#ffd200"],
        ]),
      );
      const rightLeg = sdf.capsule(
        [0.74, 0.50, 0],
        [0.74, -0.52, 0],
        0.205,
        sdf.linear([0.74, 0.50, 0], [0.74, -0.52, 0], [
          [0.0, "#ffd000"],
          [0.44, "#00c458"],
          [0.74, "#1488ff"],
          [1.0, "#1070ff"],
        ]),
      );
      return sdf.union([leftLeg, leftDiag, rightDiag, rightLeg], { smooth: 0.055, colorBlend: 0.06 });
    }
  }
}

const ICONS: Record<IconId, SdfNode3D> = {
  sparkle: buildIcon("sparkle"),
  letterG: buildIcon("letterG"),
  plane: buildIcon("plane"),
  pin: buildIcon("pin"),
  bag: buildIcon("bag"),
  doc: buildIcon("doc"),
  sheets: buildIcon("sheets"),
  drive: buildIcon("drive"),
  calendar: buildIcon("calendar"),
  bananas: buildIcon("bananas"),
  gmail: buildIcon("gmail"),
};

type Beat = {
  readonly start: number;
  readonly kind: IconId;
  readonly caption: string;
  readonly pillWidth: number;
  readonly pillY: number;
  readonly iconY: number;
  readonly iconScale: number;
  readonly morphBulge: number;
  readonly morphEnd: number;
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
    pillWidth: 432,
    pillY: 540,
    iconY: 410,
    iconScale: 0.88,
    morphBulge: 0.85,
    morphEnd: 10,
    rimColor: "#14d898",
    rimColors: ["#ffd400", "#dcfff0", "#2288ff"],
    auraColor: "rgba(28, 120, 255, 0.28)",
  },
  {
    start: 78,
    kind: "letterG",
    caption: "Tracking it down",
    pillWidth: 696,
    pillY: 562,
    iconY: 424,
    iconScale: 0.88,
    morphBulge: 0.42,
    morphEnd: 9.0,
    rimColor: "#00c854",
    rimColors: ["#ffd400", "#a8ffd0", "#2482ff"],
    auraColor: "rgba(30, 150, 110, 0.18)",
  },
  {
    start: 138,
    kind: "plane",
    caption: "Looking up flights",
    pillWidth: 744,
    pillY: 572,
    iconY: 428,
    iconScale: 0.88,
    morphBulge: 1.0,
    morphEnd: 10.0,
    rimColor: "#2892ff",
    rimColors: ["#ffd0a0", "#eef7ff", "#146eff"],
    auraColor: "rgba(20, 110, 255, 0.26)",
  },
  {
    start: 198,
    kind: "pin",
    caption: "Planning your route",
    pillWidth: 796,
    pillY: 570,
    iconY: 424,
    iconScale: 0.86,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#00c854",
    rimColors: ["#ffb86c", "#d2ffe4", "#2080ff"],
    auraColor: "rgba(24, 145, 155, 0.18)",
  },
  {
    start: 258,
    kind: "bag",
    caption: "Shopping for you",
    pillWidth: 724,
    pillY: 562,
    iconY: 428,
    iconScale: 0.88,
    morphBulge: 0.56,
    morphEnd: 10.0,
    rimColor: "#ff3e30",
    rimColors: ["#ffbe78", "#fff0e8", "#2478ff"],
    auraColor: "rgba(38, 110, 255, 0.20)",
  },
  {
    start: 318,
    kind: "sparkle",
    caption: "Done!",
    pillWidth: 382,
    pillY: 552,
    iconY: 422,
    iconScale: 0.86,
    morphBulge: 0.95,
    morphEnd: 8.5,
    rimColor: "#14d898",
    rimColors: ["#ffd400", "#dcfff0", "#2288ff"],
    auraColor: "rgba(44, 178, 130, 0.36)",
    isDone: true,
  },
  {
    start: 348,
    kind: "doc",
    caption: "Editing your doc",
    pillWidth: 696,
    pillY: 562,
    iconY: 420,
    iconScale: 0.86,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#4c8cff",
    rimColors: ["#88b0ff", "#dceaff", "#3278ff"],
    auraColor: "rgba(36, 120, 255, 0.26)",
  },
  {
    start: 408,
    kind: "sheets",
    caption: "Creating analysis",
    pillWidth: 718,
    pillY: 552,
    iconY: 438,
    iconScale: 0.86,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#00d484",
    rimColors: ["#7cffb0", "#e2fff4", "#28c4ec"],
    auraColor: "rgba(16, 190, 112, 0.24)",
  },
  {
    start: 468,
    kind: "drive",
    caption: "Updating your files",
    pillWidth: 778,
    pillY: 554,
    iconY: 426,
    iconScale: 0.88,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#4898ff",
    rimColors: ["#ffe040", "#e0f4ff", "#247cff"],
    auraColor: "rgba(36, 140, 220, 0.20)",
  },
  {
    start: 528,
    kind: "calendar",
    caption: "Scheduling it",
    pillWidth: 584,
    pillY: 552,
    iconY: 424,
    iconScale: 0.86,
    morphBulge: 0.98,
    morphEnd: 9.5,
    rimColor: "#3898ff",
    rimColors: ["#88c4ff", "#e6f6ff", "#207cff"],
    auraColor: "rgba(36, 134, 255, 0.26)",
  },
  {
    start: 588,
    kind: "bananas",
    caption: "Creating it",
    pillWidth: 508,
    pillY: 568,
    iconY: 416,
    iconScale: 0.90,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#ffd420",
    rimColors: ["#ffb418", "#fff5cc", "#ffca18"],
    auraColor: "rgba(255, 200, 24, 0.24)",
  },
  {
    start: 648,
    kind: "gmail",
    caption: "Sending your email",
    pillWidth: 786,
    pillY: 562,
    iconY: 432,
    iconScale: 0.86,
    morphBulge: 0.85,
    morphEnd: 10.0,
    rimColor: "#ff504a",
    rimColors: ["#ff7840", "#ffffff", "#308eff"],
    auraColor: "rgba(220, 56, 72, 0.18)",
  },
  {
    start: 708,
    kind: "sparkle",
    caption: "Done!",
    pillWidth: 382,
    pillY: 552,
    iconY: 422,
    iconScale: 0.86,
    morphBulge: 1.0,
    morphEnd: 8.0,
    rimColor: "#14d898",
    rimColors: ["#ffd400", "#dcfff0", "#2288ff"],
    auraColor: "rgba(28, 120, 255, 0.24)",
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

function transitionRot(dt: number, isDone: boolean): Vec3 {
  if (isDone) {
    const rz =
      dt < 5
        ? interpolate(dt, [0, 5], [0, -10], { ...CLAMP })
        : interpolate(dt, [5, 16], [10, 0], { easing: Easing.out(Easing.cubic), ...CLAMP });
    const ry =
      dt < 5
        ? interpolate(dt, [0, 5], [0, -55], { easing: Easing.in(Easing.quad), ...CLAMP })
        : interpolate(dt, [5, 8, 12, 18], [-115, -66, -18, 0], { ...CLAMP });
    const rx = interpolate(dt, [4, 10, 18], [0, -6, 0], { easing: Easing.inOut(Easing.quad), ...CLAMP });
    return [rx, ry, rz];
  }
  const rz =
    dt < 5
      ? interpolate(dt, [0, 5], [0, -18], { easing: Easing.in(Easing.quad), ...CLAMP })
      : dt < 10
        ? interpolate(dt, [5, 10], [24, 14], { easing: Easing.out(Easing.quad), ...CLAMP })
        : dt < 22
          ? interpolate(dt, [10, 22], [14, -2.5], { easing: Easing.inOut(Easing.cubic), ...CLAMP })
          : interpolate(dt, [22, 29], [-2.5, 0], { easing: Easing.out(Easing.quad), ...CLAMP });
  const ry =
    dt < 5
      ? interpolate(dt, [0, 5], [0, -44], { easing: Easing.in(Easing.quad), ...CLAMP })
      : interpolate(dt, [5, 18], [52, 0], { easing: Easing.out(Easing.cubic), ...CLAMP });
  const rx =
    dt < 5
      ? interpolate(dt, [0, 5], [0, 14], { ...CLAMP })
      : interpolate(dt, [5, 17], [-16, 0], { easing: Easing.out(Easing.cubic), ...CLAMP });
  return [rx, ry, rz];
}

type FramePose = {
  readonly fromKind: IconId;
  readonly toKind: IconId;
  readonly morph: number;
  readonly morphBulge: number;
  readonly iconY: number;
  readonly iconScale: number;
  readonly iconRot: Vec3;
  readonly pillVisible: boolean;
  readonly pillOpacity: number;
  readonly pillWidth: number;
  readonly pillY: number;
  readonly rimColor: string;
  readonly rimColors: readonly [string, string, string];
  readonly auraColor: string;
  readonly auraSize: number;
  readonly auraOpacity: number;
  readonly prevCaptionOpacity: number;
  readonly prevCaptionBlur: number;
  readonly nextCaptionProgress: number;
  readonly beatIndex: number;
};

function poseAt(frame: number): FramePose {
  const first = BEATS[0];
  if (frame < first.start) {
    let iconY = 595;
    let iconScale = 0.56;
    let ry = 0;
    let rz = 0;
    let rx = 0;
    let auraSize = 420;
    let auraOpacity = 0.16;
    if (frame <= 10) {
      iconScale = interpolate(frame, [0, 10], [0.56, 0.84], { easing: Easing.out(Easing.quad), ...CLAMP });
      iconY = interpolate(frame, [0, 10], [595, 565], { easing: Easing.out(Easing.quad), ...CLAMP });
      auraSize = interpolate(frame, [0, 10], [420, 620], { ...CLAMP });
      auraOpacity = interpolate(frame, [0, 10], [0.16, 0.52], { ...CLAMP });
    } else if (frame <= 26) {
      const t = clamp01((frame - 10) / 14);
      iconScale = interpolate(frame, [10, 24], [0.84, 0.28], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
      iconY = interpolate(frame, [10, 24], [565, 376], { easing: Easing.inOut(Easing.cubic), ...CLAMP });
      ry = interpolate(t, [0, 1], [0, 360], { easing: Easing.inOut(Easing.quad) });
      rz = -Math.sin(t * Math.PI) * 14;
      rx = Math.sin(t * Math.PI) * 12;
      auraSize = interpolate(frame, [10, 22], [620, 940], { ...CLAMP });
      auraOpacity = interpolate(frame, [10, 15, 26], [0.58, 0.78, 0.14], { ...CLAMP });
    } else {
      iconScale = interpolate(frame, [26, 48], [0.28, 0.36], { easing: Easing.out(Easing.quad), ...CLAMP });
      iconY = interpolate(frame, [26, 48], [376, 386], { easing: Easing.out(Easing.quad), ...CLAMP });
      auraSize = 360;
      auraOpacity = interpolate(frame, [26, 34], [0.12, 0.0], { ...CLAMP });
    }
    return {
      fromKind: "sparkle",
      toKind: "sparkle",
      morph: 0,
      morphBulge: 0.85,
      iconY,
      iconScale,
      iconRot: [rx, ry, rz],
      pillVisible: false,
      pillOpacity: 0,
      pillWidth: first.pillWidth,
      pillY: first.pillY,
      rimColor: first.rimColor,
      rimColors: first.rimColors,
      auraColor: "rgba(32, 118, 255, 0.45)",
      auraSize,
      auraOpacity,
      prevCaptionOpacity: 0,
      prevCaptionBlur: 0,
      nextCaptionProgress: 0,
      beatIndex: 0,
    };
  }

  const idx = beatIndexAt(frame);
  const curr = BEATS[idx];
  const prev = idx > 0 ? BEATS[idx - 1] : curr;
  const dt = frame - curr.start;

  if (idx === 0) {
    const iconScale = interpolate(dt, [0, 14, 21], [0.36, 0.90, curr.iconScale], {
      easing: Easing.out(Easing.cubic),
      ...CLAMP,
    });
    const iconY = interpolate(dt, [0, 14, 22], [386, 434, curr.iconY], {
      easing: Easing.inOut(Easing.cubic),
      ...CLAMP,
    });
    const ry = interpolate(dt, [0, 8, 9, 10, 11, 12, 13, 14, 17], [0, 10, 96, 188, 270, 292, 310, 340, 360], {
      ...CLAMP,
    });
    const rx = interpolate(dt, [6, 11, 16], [0, 2, 0], { easing: Easing.inOut(Easing.quad), ...CLAMP });
    const pillOpacity = interpolate(dt, [1, 5], [0, 1], { ...CLAMP });
    const pillScaleW = interpolate(dt, [1, 10], [312, curr.pillWidth], {
      easing: Easing.out(Easing.cubic),
      ...CLAMP,
    });
    const nextCaptionProgress = interpolate(dt, [2, 9], [0, 1], { ...CLAMP });
    return {
      fromKind: curr.kind,
      toKind: curr.kind,
      morph: 0,
      morphBulge: curr.morphBulge,
      iconY,
      iconScale,
      iconRot: [rx, ry, 0],
      pillVisible: dt >= 1,
      pillOpacity,
      pillWidth: pillScaleW,
      pillY: curr.pillY,
      rimColor: curr.rimColor,
      rimColors: curr.rimColors,
      auraColor: curr.auraColor,
      auraSize: 560,
      auraOpacity: 0.55,
      prevCaptionOpacity: 0,
      prevCaptionBlur: 0,
      nextCaptionProgress,
      beatIndex: 0,
    };
  }

  const isDone = curr.isDone === true;
  const morph = clamp01((dt - 0.5) / curr.morphEnd);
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
    : 1 - 0.06 * Math.sin(morph * Math.PI) + 0.06 * Math.sin(clamp01((dt - 7) / 11) * Math.PI);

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
  let auraOpacity = idx === 5 ? 0.78 : 0.48;

  if (idx === BEATS.length - 1 && frame >= 742) {
    pillOpacity = interpolate(frame, [742, 748], [1, 0], { ...CLAMP });
    pillVisible = frame < 749;
    if (frame >= 750) {
      finalIconY = interpolate(frame, [750, 761], [curr.iconY, 595], {
        easing: Easing.inOut(Easing.cubic),
        ...CLAMP,
      });
      finalIconScale = interpolate(frame, [750, 761], [curr.iconScale, 0.56], {
        easing: Easing.inOut(Easing.cubic),
        ...CLAMP,
      });
      auraOpacity = interpolate(frame, [750, 761], [0.48, 0.16], { ...CLAMP });
    }
  }

  return {
    fromKind: prev.kind,
    toKind: curr.kind,
    morph,
    morphBulge: curr.morphBulge,
    iconY: finalIconY,
    iconScale: finalIconScale,
    iconRot: transitionRot(dt, isDone),
    pillVisible,
    pillOpacity,
    pillWidth,
    pillY: basePillY + bounceY,
    rimColor,
    rimColors,
    auraColor: curr.auraColor,
    auraSize,
    auraOpacity,
    prevCaptionOpacity,
    prevCaptionBlur,
    nextCaptionProgress,
    beatIndex: idx,
  };
}

function activeSdfNode(pose: FramePose): SdfNode3D {
  if (pose.fromKind === pose.toKind || pose.morph <= 0.001) return ICONS[pose.fromKind];
  if (pose.morph >= 0.999) return ICONS[pose.toKind];
  return sdf.morph(ICONS[pose.fromKind], ICONS[pose.toKind], pose.morph, {
    bulge: pose.morphBulge,
    colorBlend: 0.16,
  });
}

const CAPTION_STYLE = {
  fontFamily: TEXT_FONT,
  fontSize: 64,
  fontWeight: 300,
  letterSpacing: -0.4,
  color: "#f6f7f9",
} as const;

const LIQUID_GLASS_MATERIAL = {
  color: "#ffffff",
  roughness: 0.09,
  metalness: 0.0,
  ior: 1.85,
  clearcoat: 1.0,
  clearcoatRoughness: 0.042,
  specular: 1.0,
  emissiveFromColor: 0.56,
} as const;

function StudioLights() {
  return (
    <>
      <Light type="ambient" color="#ffffff" intensity={0.04} />
      <Light
        type="rectArea"
        color="#ffffff"
        intensity={46.0}
        position={[3.1, 2.3, 0.18]}
        target={[0, 0, 0]}
        width={0.55}
        height={3.2}
      />
      <Light
        type="rectArea"
        color="#f6fbff"
        intensity={44.0}
        position={[3.1, -2.1, -0.05]}
        target={[0, 0, 0]}
        width={0.50}
        height={2.8}
      />
      <Light
        type="rectArea"
        color="#eef6ff"
        intensity={26.0}
        position={[-3.2, 1.8, 0.15]}
        target={[0, 0, 0]}
        width={0.48}
        height={2.6}
      />
      <Light
        type="rectArea"
        color="#ffffff"
        intensity={18.0}
        position={[1.4, 2.6, 2.6]}
        target={[0, 0, 0]}
        width={0.45}
        height={2.0}
      />
      <Light type="directional" color="#ffffff" intensity={0.65} position={[1.4, 2.2, 3.6]} target={[0, 0, 0]} />
    </>
  );
}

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
          tint="rgba(25, 25, 28, 0.92)"
          edge="rgba(255, 255, 255, 0.12)"
          width={() => pose().pillWidth}
          height={PILL_HEIGHT}
          paddingX={0}
          rimColor={() => pose().rimColor}
          rimColors={() => pose().rimColors}
          rimIntensity={1.0}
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
          left: WIDTH / 2 - SCENE_BOX / 2,
          top: pose().iconY - SCENE_BOX / 2,
          width: SCENE_BOX,
          height: SCENE_BOX,
        }}
      >
        <Scene3D
          width={SCENE_BOX}
          height={SCENE_BOX}
          background={null}
          environment="studio"
          envIntensity={0.28}
          toneMapping="neutral"
          exposure={1.04}
          antialias={4}
          bloom={{ threshold: 1.06, intensity: 0.36, radius: 0.026 }}
          camera={{ position: [0, 0, 5.2], target: [0, 0, 0], fov: 36 }}
        >
          <StudioLights />
          <Sdf3D
            node={() => activeSdfNode(pose())}
            resolution={76}
            scale={() => pose().iconScale}
            rotation={() => pose().iconRot}
            material={LIQUID_GLASS_MATERIAL}
          />
        </Scene3D>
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
        <Scene3D
          width={SCENE_BOX}
          height={SCENE_BOX}
          background={null}
          environment="studio"
          envIntensity={0.28}
          toneMapping="neutral"
          exposure={1.04}
          antialias={4}
          bloom={{ threshold: 1.06, intensity: 0.36, radius: 0.026 }}
          camera={{ position: [0, 0, 5.2], target: [0, 0, 0], fov: 36 }}
        >
          <StudioLights />
          <Sdf3D node={ICONS.sparkle} resolution={76} scale={0.86} material={LIQUID_GLASS_MATERIAL} />
        </Scene3D>
      </AbsoluteFill>
    )}
  />,
]);
