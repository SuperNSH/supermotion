import { Canvas, mount, type CanvasRenderingContext2D } from "nsh";
import { AbsoluteFill, Composition, Effects, oilPaint, useBaked, useCurrentFrame, useVideoConfig } from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

type Dab = { x: number; y: number; len: number; wid: number; ang: number; color: string; alpha: number };

function makeDabs(count: number, seed: number, gen: (next: () => number, index: number) => Dab): Dab[] {
  let s = seed >>> 0;
  const next = () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
  return Array.from({ length: count }, (_, i) => gen(next, i));
}

function ridgeHeightFar(x: number): number {
  const u = x / WIDTH;
  return (
    HEIGHT * 0.565 -
    Math.sin(u * Math.PI * 1.15 + 0.35) * 62 -
    Math.sin(u * Math.PI * 3.4 - 0.8) * 24 -
    Math.cos(u * Math.PI * 5.2) * 10
  );
}

function ridgeHeightNear(x: number): number {
  const u = x / WIDTH;
  return (
    HEIGHT * 0.59 -
    Math.sin(u * Math.PI * 1.45 - 0.4) * 38 -
    Math.cos(u * Math.PI * 3.9 + 0.5) * 18
  );
}

function cliffTopY(x: number): number {
  const u = Math.max(0, Math.min(1, (x - WIDTH * 0.62) / (WIDTH * 0.38)));
  return HEIGHT * (0.98 - Math.pow(u, 0.42) * 0.45) - Math.sin(u * Math.PI * 2.5) * 16;
}

const SKY_WASH_DABS = makeDabs(440, 401, (next, i) => {
  const palette = ["#1d355b", "#2d4c75", "#51547e", "#875a7d", "#c6717b", "#e6956c", "#f5bd83", "#fde09b"];
  const y = next() * HEIGHT * 0.62;
  const tY = y / (HEIGHT * 0.62);
  const band = Math.min(palette.length - 1, Math.max(0, Math.floor(tY * palette.length + (next() - 0.5) * 1.6)));
  return {
    x: next() * WIDTH,
    y,
    len: 72 + next() * 114,
    wid: 18 + next() * 22,
    ang: -0.14 + Math.sin(i * 0.37) * 0.16 + (next() - 0.5) * 0.16,
    color: palette[band],
    alpha: 0.24 + next() * 0.24,
  };
});

const CLOUD_BANK_DABS = makeDabs(300, 523, (next) => {
  const cxCenter = next() < 0.55 ? WIDTH * (0.14 + next() * 0.46) : WIDTH * (0.58 + next() * 0.35);
  const cyCenter = HEIGHT * (0.15 + next() * 0.28);
  const dy = (next() - 0.5) * 62;
  const topTone = dy < -4;
  const colors = topTone ? ["#786085", "#9d6b87", "#c77b86"] : ["#fde6a8", "#f9c695", "#f3a37e", "#e88a7d"];
  return {
    x: cxCenter + (next() - 0.5) * 230,
    y: cyCenter + dy,
    len: 52 + next() * 78,
    wid: 14 + next() * 18,
    ang: -0.06 + (next() - 0.5) * 0.2,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.22 + next() * 0.24,
  };
});

const SUN_SWIRL_DABS = makeDabs(96, 577, (next, i) => {
  const a = (i / 96) * Math.PI * 2 + next() * 0.4;
  const dist = 16 + Math.pow(next(), 0.72) * 195;
  const colors = dist < 68 ? ["#fffdf0", "#fef3a6", "#fde047"] : ["#fdba74", "#fb923c", "#f59e6c"];
  return {
    x: Math.cos(a) * dist,
    y: Math.sin(a) * dist * 0.82,
    len: 28 + dist * 0.24 + next() * 24,
    wid: 8 + next() * 10,
    ang: a + Math.PI * 0.5 + (next() - 0.5) * 0.24,
    color: colors[Math.floor(next() * colors.length)],
    alpha: dist < 65 ? 0.52 + next() * 0.3 : 0.22 + next() * 0.22,
  };
});

const RIDGE_FAR_DABS = makeDabs(240, 617, (next) => {
  const x = next() * WIDTH;
  const top = ridgeHeightFar(x);
  const y = top + next() * (HEIGHT * 0.63 - top);
  const slope = (ridgeHeightFar(x + 12) - ridgeHeightFar(x - 12)) / 24;
  const nearCrest = y - top < 24;
  const colors = nearCrest ? ["#8f6885", "#a9788b", "#6e5c82"] : ["#43476b", "#545279", "#373c5c", "#64587d"];
  return {
    x,
    y,
    len: 36 + next() * 62,
    wid: 10 + next() * 14,
    ang: Math.atan(slope) + (next() - 0.5) * 0.32,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.42 + next() * 0.34,
  };
});

const RIDGE_NEAR_DABS = makeDabs(210, 653, (next) => {
  const x = next() * WIDTH;
  const top = ridgeHeightNear(x);
  const y = top + next() * (HEIGHT * 0.635 - top);
  const slope = (ridgeHeightNear(x + 12) - ridgeHeightNear(x - 12)) / 24;
  const colors = ["#2b314b", "#3a3d5a", "#4f4664", "#23283f", "#6a526c"];
  return {
    x,
    y,
    len: 34 + next() * 54,
    wid: 9 + next() * 13,
    ang: Math.atan(slope) + (next() - 0.5) * 0.36,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.46 + next() * 0.36,
  };
});

const SEA_DABS = makeDabs(640, 709, (next) => {
  const palette = ["#0e495c", "#146876", "#1d828a", "#1b5578", "#275279", "#2f9993", "#0b3546", "#3d5e7f"];
  const y = HEIGHT * 0.585 + next() * HEIGHT * 0.415;
  const depth = (y - HEIGHT * 0.585) / (HEIGHT * 0.415);
  return {
    x: next() * WIDTH,
    y,
    len: 46 + depth * 68 + next() * 56,
    wid: 5 + depth * 6.5 + next() * 5.5,
    ang: (next() - 0.5) * 0.08,
    color: palette[Math.floor(next() * palette.length)],
    alpha: 0.28 + next() * 0.28,
  };
});

const CLIFF_DABS = makeDabs(380, 911, (next) => {
  const x = WIDTH * 0.61 + next() * WIDTH * 0.4;
  const top = cliffTopY(x);
  const y = top - 10 + next() * (HEIGHT - top + 20);
  const sunlit = x < WIDTH * 0.82 && y < top + 160;
  const colors = sunlit
    ? ["#b8783e", "#d1904b", "#9b5d32", "#c88241"]
    : ["#754223", "#582e19", "#3f2217", "#483242", "#8e5530"];
  return {
    x,
    y,
    len: 32 + next() * 52,
    wid: 11 + next() * 16,
    ang: -0.62 + (next() - 0.5) * 0.62,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.46 + next() * 0.36,
  };
});

const MEADOW_DABS = makeDabs(260, 1013, (next) => {
  const x = WIDTH * 0.67 + next() * WIDTH * 0.34;
  const base = cliffTopY(x);
  const y = base - 16 + next() * 84;
  const sunlit = y < base + 26;
  const colors = sunlit
    ? ["#6f8f40", "#8fa249", "#4f7a34", "#c0a352"]
    : ["#2b5526", "#3d6e32", "#20431e", "#4b7236"];
  return {
    x,
    y,
    len: 22 + next() * 36,
    wid: 7 + next() * 10,
    ang: -0.26 + (next() - 0.5) * 0.72,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.48 + next() * 0.36,
  };
});

const CYPRESS_SPECS: readonly { x: number; y: number; scale: number; lean: number; swayPhase: number; dabs: Dab[] }[] = [
  { x: WIDTH * 0.735, scale: 0.84, lean: -0.05, swayPhase: 0.2, seed: 1229 },
  { x: WIDTH * 0.768, scale: 1.04, lean: 0.04, swayPhase: 1.3, seed: 1487 },
  { x: WIDTH * 0.908, scale: 1.18, lean: -0.04, swayPhase: 2.5, seed: 1753 },
  { x: WIDTH * 0.952, scale: 0.94, lean: 0.06, swayPhase: 3.8, seed: 2017 },
].map((spec) => ({
  ...spec,
  y: cliffTopY(spec.x) + 12,
  dabs: makeDabs(150, spec.seed, (next) => {
    const hNorm = next();
    const halfW = (1 - Math.pow(hNorm, 1.35)) * 24 + 4;
    const lx = (next() * 2 - 1) * halfW;
    const ly = -hNorm * 124;
    const sunlitEdge = lx < -halfW * 0.25;
    const colors = sunlitEdge
      ? ["#4c8c58", "#6aa05e", "#2d6a4f", "#8aa456"]
      : ["#163428", "#1f4936", "#112822", "#265540"];
    return {
      x: lx,
      y: ly,
      len: 14 + (1 - hNorm * 0.4) * 18 + next() * 8,
      wid: 6 + next() * 7,
      ang: -Math.PI * 0.5 + (lx / Math.max(halfW, 1)) * 0.24 + (next() - 0.5) * 0.35,
      color: colors[Math.floor(next() * colors.length)],
      alpha: 0.62 + next() * 0.3,
    };
  }),
}));

const SAIL_HULL_DABS = makeDabs(64, 2411, (next) => {
  const u = next() * 2 - 1;
  const v = next();
  const topRim = v < 0.28;
  const colors = topRim ? ["#b87b4b", "#8a5332", "#475569"] : ["#1c2a3f", "#273752", "#162133", "#364663"];
  return {
    x: u * (54 - v * 16),
    y: v * 25,
    len: 16 + next() * 18,
    wid: 5 + next() * 5,
    ang: (next() - 0.5) * 0.16,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.72 + next() * 0.24,
  };
});

const MAIN_SAIL_DABS = makeDabs(92, 2503, (next) => {
  const v = next();
  const maxX = 4 + v * 52;
  const x = 4 + next() * maxX;
  const y = -142 + v * 130;
  const sunlit = x < 4 + maxX * 0.52;
  const colors = sunlit ? ["#fffbeb", "#fef3c7", "#fde7b2"] : ["#e9c9a6", "#d7a999", "#c79a96"];
  return {
    x,
    y,
    len: 16 + next() * 20,
    wid: 6 + next() * 7,
    ang: -1.12 + (next() - 0.5) * 0.42,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.68 + next() * 0.28,
  };
});

const JIB_SAIL_DABS = makeDabs(64, 2609, (next) => {
  const v = next();
  const maxX = 4 + v * 40;
  const x = -2 - next() * maxX;
  const y = -112 + v * 100;
  const colors = x > -2 - maxX * 0.5 ? ["#f59e42", "#ea6820", "#fb923c"] : ["#c84d1a", "#a33c18", "#d95b22"];
  return {
    x,
    y,
    len: 15 + next() * 18,
    wid: 5.5 + next() * 6,
    ang: 1.15 + (next() - 0.5) * 0.38,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.72 + next() * 0.24,
  };
});

const LIGHTHOUSE_DABS = makeDabs(210, 2903, (next) => {
  const v = next();
  const y = 44 + v * 314;
  const halfW = 24 + v * 20;
  const u = next() * 2 - 1;
  const x = u * halfW;
  const isRedBand = (y > 116 && y < 168) || (y > 218 && y < 270);
  const lit = u < -0.1;
  const shadow = u > 0.35;
  let colors: string[];
  if (isRedBand) {
    colors = lit ? ["#ea5840", "#dc3b2b", "#f1765a"] : shadow ? ["#7f1d1d", "#991b1b", "#641c24"] : ["#c92f24", "#b82820"];
  } else {
    colors = lit ? ["#fffbeb", "#fef3c7", "#f7ecd4"] : shadow ? ["#94a3b8", "#7c8ea6", "#b6c0cf"] : ["#efe7d8", "#e5dac6"];
  }
  return {
    x,
    y,
    len: 16 + next() * 22,
    wid: 6 + next() * 7,
    ang: (next() - 0.5) * 0.22,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.72 + next() * 0.26,
  };
});

const BEAM_MOTE_DABS = makeDabs(110, 3109, (next) => {
  const dist = 28 + Math.pow(next(), 0.78) * 840;
  const spread = 12 + (dist / 880) * 140;
  const y = (next() * 2 - 1) * spread;
  const falloff = 1 - dist / 920;
  const colors = dist < 260 ? ["#fffbeb", "#fef08a", "#fde047"] : ["#fde68a", "#fcd34d", "#fed7aa"];
  return {
    x: dist,
    y,
    len: 28 + dist * 0.09 + next() * 34,
    wid: 6 + (dist / 880) * 14 + next() * 8,
    ang: (y / Math.max(dist, 40)) + (next() - 0.5) * 0.08,
    color: colors[Math.floor(next() * colors.length)],
    alpha: Math.max(0.04, falloff * (0.12 + next() * 0.14)),
  };
});

function paintBrushStroke(cx: CanvasRenderingContext2D, d: Dab, dx = 0, dy = 0): void {
  cx.save();
  cx.translate(d.x + dx, d.y + dy);
  cx.rotate(d.ang);
  cx.globalAlpha = d.alpha;
  cx.fillStyle = d.color;
  const hw = d.len * 0.5;
  const hh = d.wid * 0.5;
  cx.beginPath();
  cx.moveTo(-hw, 0);
  cx.bezierCurveTo(-hw * 0.45, -hh, hw * 0.45, -hh * 0.9, hw, -hh * 0.15);
  cx.bezierCurveTo(hw * 0.55, hh, -hw * 0.45, hh * 0.95, -hw, 0);
  cx.closePath();
  cx.fill();
  cx.restore();
}

function HarborPainting() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: WIDTH, height: HEIGHT }}
      draw={(cx, size) => {
        const t = frame() / fps;
        const w = size.width;
        const h = size.height;

        const sky = cx.createLinearGradient(0, 0, 0, h * 0.62);
        sky.addColorStop(0, "#1a3052");
        sky.addColorStop(0.32, "#35587c");
        sky.addColorStop(0.64, "#b86b82");
        sky.addColorStop(0.87, "#ed7c7a");
        sky.addColorStop(1, "#f7b590");
        cx.fillStyle = sky;
        cx.fillRect(0, 0, w, h * 0.64);

        for (let i = 0; i < SKY_WASH_DABS.length; i++) {
          const d = SKY_WASH_DABS[i];
          const drift = ((d.x + t * (9 + (i % 4) * 3)) % (w + 220)) - 110 - d.x;
          paintBrushStroke(cx, d, drift, Math.sin(t * 1.15 + i) * 2.8);
        }
        for (let i = 0; i < CLOUD_BANK_DABS.length; i++) {
          const d = CLOUD_BANK_DABS[i];
          const drift = ((d.x + t * (14 + (i % 3) * 4)) % (w + 260)) - 130 - d.x;
          paintBrushStroke(cx, d, drift, Math.cos(t * 0.85 + i * 0.5) * 2.4);
        }
        cx.globalAlpha = 1;

        const sunX = w * 0.36 + Math.sin(t * 0.45) * 24;
        const sunY = h * 0.45;
        const sunGlow = cx.createRadialGradient(sunX, sunY, 18, sunX, sunY, 430);
        sunGlow.addColorStop(0, "#fffdf0");
        sunGlow.addColorStop(0.18, "#fde047");
        sunGlow.addColorStop(0.46, "rgba(251, 146, 60, 0.52)");
        sunGlow.addColorStop(1, "rgba(251, 146, 60, 0)");
        cx.fillStyle = sunGlow;
        cx.fillRect(0, 0, w, h * 0.68);

        for (let i = 0; i < SUN_SWIRL_DABS.length; i++) {
          paintBrushStroke(cx, SUN_SWIRL_DABS[i], sunX, sunY);
        }
        cx.globalAlpha = 1;

        cx.beginPath();
        cx.moveTo(0, h * 0.64);
        for (let x = 0; x <= w; x += 32) cx.lineTo(x, ridgeHeightFar(x));
        cx.lineTo(w, h * 0.64);
        cx.closePath();
        cx.fillStyle = "#48486e";
        cx.fill();
        for (let i = 0; i < RIDGE_FAR_DABS.length; i++) {
          paintBrushStroke(cx, RIDGE_FAR_DABS[i]);
        }

        cx.beginPath();
        cx.moveTo(0, h * 0.64);
        for (let x = 0; x <= w; x += 32) cx.lineTo(x, ridgeHeightNear(x));
        cx.lineTo(w, h * 0.64);
        cx.closePath();
        cx.fillStyle = "#313650";
        cx.fill();
        for (let i = 0; i < RIDGE_NEAR_DABS.length; i++) {
          paintBrushStroke(cx, RIDGE_NEAR_DABS[i]);
        }
        cx.globalAlpha = 1;

        const sea = cx.createLinearGradient(0, h * 0.585, 0, h);
        sea.addColorStop(0, "#1d4e6a");
        sea.addColorStop(0.45, "#0f6e6b");
        sea.addColorStop(1, "#0a2a3b");
        cx.fillStyle = sea;
        cx.fillRect(0, h * 0.585, w, h * 0.415);

        for (let i = 0; i < SEA_DABS.length; i++) {
          const d = SEA_DABS[i];
          paintBrushStroke(cx, d, Math.sin(t * 2.0 + i * 0.65) * 16, 0);
        }

        for (let row = 0; row < 52; row++) {
          const y = h * 0.595 + row * 8.4;
          const depth = row / 52;
          const span = 26 + depth * 74 + (row % 4) * 15;
          const shift = Math.sin(t * 2.5 + row * 0.68) * (18 + depth * 24);
          const ox = ((row % 5) - 2) * (16 + depth * 26);
          const color = row % 4 === 0 ? "#fffbeb" : row % 2 === 0 ? "#fde047" : "#fdba74";
          paintBrushStroke(
            cx,
            {
              x: sunX + shift + ox,
              y,
              len: span,
              wid: 4 + depth * 5.2,
              ang: (row % 2 === 0 ? 1 : -1) * 0.025,
              color,
              alpha: row % 4 === 0 ? 0.88 : 0.66,
            },
            0,
            0,
          );
        }
        cx.globalAlpha = 1;

        const sailX = w * 0.16 + t * 92;
        const sailY = h * 0.73 + Math.sin(t * 2.4) * 7;
        const tilt = Math.sin(t * 2.2) * 0.04;

        for (let r = 0; r < 14; r++) {
          const ry = sailY + 26 + r * 8.5;
          const sway = Math.sin(t * 3.1 + r * 0.7) * (10 + r * 1.4);
          const col = r < 4 ? "#1d2d44" : r % 3 === 0 ? "#f59e42" : "#f7dfb3";
          paintBrushStroke(
            cx,
            {
              x: sailX + sway + (r % 2 === 0 ? 10 : -8),
              y: ry,
              len: 34 + (14 - r) * 3.5,
              wid: 5 + r * 0.3,
              ang: 0.02 * (r % 2 === 0 ? 1 : -1),
              color: col,
              alpha: Math.max(0.14, 0.56 - r * 0.03),
            },
            0,
            0,
          );
        }
        for (let wIdx = 0; wIdx < 12; wIdx++) {
          paintBrushStroke(
            cx,
            {
              x: sailX - 42 - wIdx * 16,
              y: sailY + 21 + Math.sin(t * 3 + wIdx) * 3.5,
              len: 20 + (wIdx % 3) * 10,
              wid: 3.5 + (wIdx % 2) * 2,
              ang: -0.03,
              color: wIdx % 2 === 0 ? "#e0f2fe" : "#7dd3fc",
              alpha: Math.max(0.1, 0.54 - wIdx * 0.038),
            },
            0,
            0,
          );
        }

        cx.save();
        cx.translate(sailX, sailY);
        cx.rotate(tilt);
        cx.strokeStyle = "#3a281d";
        cx.lineWidth = 5;
        cx.beginPath();
        cx.moveTo(2, 4);
        cx.lineTo(2, -148);
        cx.stroke();
        for (let i = 0; i < MAIN_SAIL_DABS.length; i++) paintBrushStroke(cx, MAIN_SAIL_DABS[i]);
        for (let i = 0; i < JIB_SAIL_DABS.length; i++) paintBrushStroke(cx, JIB_SAIL_DABS[i]);
        for (let i = 0; i < SAIL_HULL_DABS.length; i++) paintBrushStroke(cx, SAIL_HULL_DABS[i]);
        cx.restore();
        cx.globalAlpha = 1;

        const cliffGrad = cx.createLinearGradient(w * 0.65, h * 0.5, w, h);
        cliffGrad.addColorStop(0, "#945730");
        cliffGrad.addColorStop(0.5, "#673a22");
        cliffGrad.addColorStop(1, "#372016");
        cx.beginPath();
        cx.moveTo(w * 0.62, h);
        for (let x = w * 0.62; x <= w; x += 24) cx.lineTo(x, cliffTopY(x));
        cx.lineTo(w, h);
        cx.closePath();
        cx.fillStyle = cliffGrad;
        cx.fill();

        for (let i = 0; i < CLIFF_DABS.length; i++) paintBrushStroke(cx, CLIFF_DABS[i]);
        for (let i = 0; i < MEADOW_DABS.length; i++) paintBrushStroke(cx, MEADOW_DABS[i]);
        cx.globalAlpha = 1;

        for (let tIdx = 0; tIdx < CYPRESS_SPECS.length; tIdx++) {
          const tree = CYPRESS_SPECS[tIdx];
          const sway = Math.sin(t * 1.45 + tree.swayPhase) * 0.032;
          cx.save();
          cx.translate(tree.x, tree.y);
          cx.rotate(tree.lean + sway);
          cx.scale(tree.scale, tree.scale);
          for (let i = 0; i < tree.dabs.length; i++) {
            paintBrushStroke(cx, tree.dabs[i]);
          }
          cx.restore();
        }
        cx.globalAlpha = 1;

        const lhX = w * 0.82;
        const lhTop = h * 0.25;
        const beamAngle = -Math.PI * 0.84 + Math.sin(t * 1.55) * 0.34;
        cx.save();
        cx.translate(lhX, lhTop + 24);
        cx.rotate(beamAngle);
        const softCone = cx.createRadialGradient(0, 0, 12, 340, 0, 880);
        softCone.addColorStop(0, "rgba(254, 245, 168, 0.34)");
        softCone.addColorStop(0.38, "rgba(253, 224, 71, 0.14)");
        softCone.addColorStop(1, "rgba(253, 224, 71, 0)");
        cx.fillStyle = softCone;
        cx.beginPath();
        cx.moveTo(0, -14);
        cx.quadraticCurveTo(440, -110, 880, -185);
        cx.lineTo(880, 185);
        cx.quadraticCurveTo(440, 110, 0, 14);
        cx.closePath();
        cx.fill();
        for (let i = 0; i < BEAM_MOTE_DABS.length; i++) {
          const d = BEAM_MOTE_DABS[i];
          const shimmer = Math.sin(t * 2.2 + i * 0.8) * 14;
          paintBrushStroke(cx, d, shimmer, 0);
        }
        cx.restore();
        cx.globalAlpha = 1;

        cx.save();
        cx.translate(lhX, lhTop);
        cx.beginPath();
        cx.moveTo(-24, 42);
        cx.lineTo(24, 42);
        cx.lineTo(43, 360);
        cx.lineTo(-43, 360);
        cx.closePath();
        cx.fillStyle = "#e8dfd0";
        cx.fill();
        for (let i = 0; i < LIGHTHOUSE_DABS.length; i++) {
          paintBrushStroke(cx, LIGHTHOUSE_DABS[i]);
        }

        cx.fillStyle = "#223045";
        cx.fillRect(-34, 36, 68, 10);
        cx.fillRect(-26, 2, 52, 36);
        cx.beginPath();
        cx.moveTo(-30, 4);
        cx.quadraticCurveTo(0, -24, 30, 4);
        cx.closePath();
        cx.fillStyle = "#1c283b";
        cx.fill();

        const lampGlow = cx.createRadialGradient(0, 22, 2, 0, 22, 24);
        lampGlow.addColorStop(0, "#fffef4");
        lampGlow.addColorStop(0.55, "#fef08a");
        lampGlow.addColorStop(1, "rgba(251, 191, 36, 0.25)");
        cx.fillStyle = lampGlow;
        cx.beginPath();
        cx.arc(0, 22, 22, 0, Math.PI * 2);
        cx.fill();
        cx.restore();
        cx.globalAlpha = 1;

        const vig = cx.createRadialGradient(w * 0.48, h * 0.5, h * 0.34, w * 0.5, h * 0.5, w * 0.66);
        vig.addColorStop(0, "rgba(20, 14, 10, 0)");
        vig.addColorStop(1, "rgba(18, 12, 8, 0.36)");
        cx.fillStyle = vig;
        cx.fillRect(0, 0, w, h);
      }}
    />
  );
}

function OilPaintingShowcase() {
  const lightAngle = useBaked((f) => 120 + Math.sin((f / FPS) * 1.1) * 28, { from: 0, to: DURATION - 1 });
  return (
    <AbsoluteFill style={{ backgroundColor: "#1a1612" }}>
      <Effects
        chain={[
          oilPaint({
            radius: 4,
            brushScale: 3.3,
            impasto: 0.95,
            canvasGrain: 0.48,
            anisotropy: 1.5,
            lightAngle,
          }),
        ]}
      >
        <HarborPainting />
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="oil-painting" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} component={OilPaintingShowcase} />
));
