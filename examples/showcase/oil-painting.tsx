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

const SKY_WASH_DABS = makeDabs(420, 401, (next, i) => {
  const palette = ["#1f3a60", "#2f4d73", "#58567e", "#8f5d7b", "#c97478", "#e8986e", "#f5be84", "#fde19a"];
  const y = next() * HEIGHT * 0.62;
  const tY = y / (HEIGHT * 0.62);
  const band = Math.min(palette.length - 1, Math.max(0, Math.floor(tY * palette.length + (next() - 0.5) * 1.6)));
  return {
    x: next() * WIDTH,
    y,
    len: 75 + next() * 110,
    wid: 18 + next() * 22,
    ang: -0.14 + Math.sin(i * 0.37) * 0.16 + (next() - 0.5) * 0.18,
    color: palette[band],
    alpha: 0.22 + next() * 0.22,
  };
});

const CLOUD_BANK_DABS = makeDabs(260, 523, (next) => {
  const cxCenter = next() < 0.55 ? WIDTH * (0.18 + next() * 0.45) : WIDTH * (0.62 + next() * 0.32);
  const cyCenter = HEIGHT * (0.16 + next() * 0.28);
  const colors = ["#f8c49a", "#f4a582", "#e88a7d", "#fde4a8", "#d77a86"];
  return {
    x: cxCenter + (next() - 0.5) * 210,
    y: cyCenter + (next() - 0.5) * 58,
    len: 52 + next() * 76,
    wid: 14 + next() * 18,
    ang: -0.08 + (next() - 0.5) * 0.2,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.18 + next() * 0.2,
  };
});

const RIDGE_DABS = makeDabs(200, 617, (next) => {
  const colors = ["#343a54", "#434969", "#5b5375", "#765d79", "#2a3046"];
  return {
    x: next() * WIDTH,
    y: HEIGHT * (0.47 + next() * 0.16),
    len: 44 + next() * 68,
    wid: 10 + next() * 14,
    ang: -0.25 + (next() - 0.5) * 0.45,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.38 + next() * 0.32,
  };
});

const SEA_DABS = makeDabs(520, 709, (next) => {
  const palette = ["#0e4a5b", "#146674", "#1b7c85", "#1c587a", "#265378", "#2d9490", "#0b3546"];
  const y = HEIGHT * 0.58 + next() * HEIGHT * 0.42;
  const depth = (y - HEIGHT * 0.58) / (HEIGHT * 0.42);
  return {
    x: next() * WIDTH,
    y,
    len: 48 + depth * 64 + next() * 58,
    wid: 5 + depth * 6 + next() * 6,
    ang: (next() - 0.5) * 0.08,
    color: palette[Math.floor(next() * palette.length)],
    alpha: 0.24 + next() * 0.26,
  };
});

const CLIFF_DABS = makeDabs(280, 911, (next) => {
  const colors = ["#784222", "#945932", "#b3743f", "#5a2f18", "#422112", "#c9853b"];
  return {
    x: WIDTH * 0.62 + next() * WIDTH * 0.4,
    y: HEIGHT * 0.52 + next() * HEIGHT * 0.49,
    len: 36 + next() * 52,
    wid: 12 + next() * 16,
    ang: -0.68 + (next() - 0.5) * 0.55,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.38 + next() * 0.34,
  };
});

const GRASS_DABS = makeDabs(180, 1013, (next) => {
  const colors = ["#2b5526", "#3d6e32", "#527e38", "#6f8f42", "#1f421d"];
  return {
    x: WIDTH * 0.67 + next() * WIDTH * 0.34,
    y: HEIGHT * 0.53 + next() * HEIGHT * 0.14,
    len: 24 + next() * 34,
    wid: 7 + next() * 10,
    ang: -0.3 + (next() - 0.5) * 0.7,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.42 + next() * 0.35,
  };
});

const CYPRESS_DABS = makeDabs(140, 1229, (next) => {
  const colors = ["#1b4332", "#24553d", "#2d6a4f", "#40916c"];
  return {
    x: (next() - 0.5) * 24,
    y: (next() - 0.5) * 104,
    len: 15 + next() * 20,
    wid: 7 + next() * 8,
    ang: -Math.PI * 0.5 + (next() - 0.5) * 0.45,
    color: colors[Math.floor(next() * colors.length)],
    alpha: 0.62 + next() * 0.3,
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
        sky.addColorStop(0, "#1c3254");
        sky.addColorStop(0.32, "#35587a");
        sky.addColorStop(0.65, "#bb6c82");
        sky.addColorStop(0.88, "#ef787e");
        sky.addColorStop(1, "#f7b293");
        cx.fillStyle = sky;
        cx.fillRect(0, 0, w, h * 0.64);

        for (let i = 0; i < SKY_WASH_DABS.length; i++) {
          const d = SKY_WASH_DABS[i];
          const drift = ((d.x + t * (9 + (i % 4) * 3)) % (w + 220)) - 110 - d.x;
          paintBrushStroke(cx, d, drift, Math.sin(t * 1.2 + i) * 3);
        }
        for (let i = 0; i < CLOUD_BANK_DABS.length; i++) {
          const d = CLOUD_BANK_DABS[i];
          const drift = ((d.x + t * (14 + (i % 3) * 4)) % (w + 260)) - 130 - d.x;
          paintBrushStroke(cx, d, drift, Math.cos(t * 0.9 + i * 0.5) * 2.5);
        }
        cx.globalAlpha = 1;

        const sunX = w * 0.36 + Math.sin(t * 0.45) * 24;
        const sunY = h * 0.45;
        const sunGlow = cx.createRadialGradient(sunX, sunY, 16, sunX, sunY, 410);
        sunGlow.addColorStop(0, "#fffbeb");
        sunGlow.addColorStop(0.18, "#fde047");
        sunGlow.addColorStop(0.45, "rgba(251, 146, 60, 0.52)");
        sunGlow.addColorStop(1, "rgba(251, 146, 60, 0)");
        cx.fillStyle = sunGlow;
        cx.fillRect(0, 0, w, h * 0.68);

        cx.save();
        cx.beginPath();
        cx.moveTo(0, h * 0.6);
        cx.lineTo(w * 0.19, h * 0.48);
        cx.lineTo(w * 0.44, h * 0.56);
        cx.lineTo(w * 0.69, h * 0.49);
        cx.lineTo(w, h * 0.58);
        cx.lineTo(w, h * 0.64);
        cx.lineTo(0, h * 0.64);
        cx.closePath();
        cx.fillStyle = "#393f5a";
        cx.fill();
        cx.clip();
        for (let i = 0; i < RIDGE_DABS.length; i++) {
          paintBrushStroke(cx, RIDGE_DABS[i]);
        }
        cx.restore();
        cx.globalAlpha = 1;

        const sea = cx.createLinearGradient(0, h * 0.58, 0, h);
        sea.addColorStop(0, "#1d4e68");
        sea.addColorStop(0.45, "#0f706b");
        sea.addColorStop(1, "#0b2c3d");
        cx.fillStyle = sea;
        cx.fillRect(0, h * 0.58, w, h * 0.42);

        for (let i = 0; i < SEA_DABS.length; i++) {
          const d = SEA_DABS[i];
          paintBrushStroke(cx, d, Math.sin(t * 2.0 + i * 0.65) * 16, 0);
        }

        for (let row = 0; row < 48; row++) {
          const y = h * 0.595 + row * 9;
          const depth = row / 48;
          const span = 28 + depth * 72 + (row % 4) * 14;
          const shift = Math.sin(t * 2.6 + row * 0.7) * (20 + depth * 22);
          const ox = ((row % 5) - 2) * (16 + depth * 28);
          const color = row % 4 === 0 ? "#fffbeb" : row % 2 === 0 ? "#fde047" : "#fdba74";
          paintBrushStroke(
            cx,
            {
              x: sunX + shift + ox,
              y,
              len: span,
              wid: 4 + depth * 5,
              ang: (row % 2 === 0 ? 1 : -1) * 0.025,
              color,
              alpha: row % 4 === 0 ? 0.88 : 0.68,
            },
            0,
            0,
          );
        }
        cx.globalAlpha = 1;

        const sailX = w * 0.16 + t * 92;
        const sailY = h * 0.73 + Math.sin(t * 2.4) * 7;
        const tilt = Math.sin(t * 2.2) * 0.04;
        cx.save();
        cx.translate(sailX, sailY);
        cx.rotate(tilt);
        cx.fillStyle = "#223044";
        cx.beginPath();
        cx.moveTo(-54, 0);
        cx.lineTo(62, 0);
        cx.lineTo(38, 24);
        cx.lineTo(-40, 24);
        cx.closePath();
        cx.fill();
        cx.fillStyle = "#fdf2d0";
        cx.beginPath();
        cx.moveTo(4, -138);
        cx.lineTo(48, -10);
        cx.lineTo(4, -10);
        cx.closePath();
        cx.fill();
        cx.fillStyle = "#ea6820";
        cx.beginPath();
        cx.moveTo(-2, -108);
        cx.lineTo(-38, -12);
        cx.lineTo(-2, -12);
        cx.closePath();
        cx.fill();
        cx.restore();

        const cliffGrad = cx.createLinearGradient(w * 0.65, h * 0.5, w, h);
        cliffGrad.addColorStop(0, "#915530");
        cliffGrad.addColorStop(0.5, "#673b24");
        cliffGrad.addColorStop(1, "#3b2316");
        cx.save();
        cx.beginPath();
        cx.moveTo(w * 0.63, h);
        cx.quadraticCurveTo(w * 0.68, h * 0.64, w * 0.78, h * 0.56);
        cx.lineTo(w, h * 0.52);
        cx.lineTo(w, h);
        cx.closePath();
        cx.fillStyle = cliffGrad;
        cx.fill();
        cx.clip();
        for (let i = 0; i < CLIFF_DABS.length; i++) {
          paintBrushStroke(cx, CLIFF_DABS[i]);
        }
        cx.restore();

        cx.save();
        cx.beginPath();
        cx.ellipse(w * 0.81, h * 0.585, 195, 52, -0.1, 0, Math.PI * 2);
        cx.fillStyle = "#2f5d29";
        cx.fill();
        cx.clip();
        for (let i = 0; i < GRASS_DABS.length; i++) {
          paintBrushStroke(cx, GRASS_DABS[i]);
        }
        cx.restore();
        cx.globalAlpha = 1;

        const trees: [number, number, number][] = [
          [w * 0.7, h * 0.63, 0.85],
          [w * 0.73, h * 0.61, 1.02],
          [w * 0.91, h * 0.53, 1.15],
          [w * 0.95, h * 0.55, 0.92],
        ];
        for (const [tx, ty, sc] of trees) {
          cx.save();
          cx.translate(tx, ty - 58 * sc);
          cx.scale(sc, sc);
          for (let i = 0; i < CYPRESS_DABS.length; i++) {
            paintBrushStroke(cx, CYPRESS_DABS[i]);
          }
          cx.restore();
        }
        cx.globalAlpha = 1;

        const lhX = w * 0.82;
        const lhTop = h * 0.25;
        const lhBot = h * 0.58;
        const beamAngle = -Math.PI * 0.84 + Math.sin(t * 1.55) * 0.34;
        cx.save();
        cx.translate(lhX, lhTop + 24);
        cx.rotate(beamAngle);
        for (let layer = 0; layer < 12; layer++) {
          const frac = layer / 11;
          const beam = cx.createLinearGradient(0, 0, 880, 0);
          const alpha = 0.048 * (1 - frac * 0.45);
          beam.addColorStop(0, `rgba(254, 240, 138, ${alpha.toFixed(3)})`);
          beam.addColorStop(0.5, `rgba(253, 224, 71, ${(alpha * 0.42).toFixed(3)})`);
          beam.addColorStop(1, "rgba(253, 224, 71, 0)");
          cx.fillStyle = beam;
          const spread = 42 + frac * 145;
          cx.beginPath();
          cx.moveTo(0, -8 - frac * 6);
          cx.lineTo(880, -spread);
          cx.lineTo(880, spread);
          cx.lineTo(0, 8 + frac * 6);
          cx.closePath();
          cx.fill();
        }
        cx.restore();

        cx.save();
        cx.beginPath();
        cx.moveTo(lhX - 24, lhTop + 42);
        cx.lineTo(lhX + 24, lhTop + 42);
        cx.lineTo(lhX + 42, lhBot);
        cx.lineTo(lhX - 42, lhBot);
        cx.closePath();
        cx.fillStyle = "#f4f1ea";
        cx.fill();
        cx.clip();
        cx.fillStyle = "#d93829";
        cx.fillRect(lhX - 44, lhTop + 120, 88, 46);
        cx.fillRect(lhX - 44, lhTop + 220, 88, 46);
        const shadeWall = cx.createLinearGradient(lhX - 42, 0, lhX + 42, 0);
        shadeWall.addColorStop(0, "rgba(254, 243, 199, 0.25)");
        shadeWall.addColorStop(0.65, "rgba(0, 0, 0, 0)");
        shadeWall.addColorStop(1, "rgba(30, 41, 59, 0.28)");
        cx.fillStyle = shadeWall;
        cx.fillRect(lhX - 44, lhTop + 40, 88, lhBot - lhTop);
        cx.restore();

        cx.fillStyle = "#243247";
        cx.fillRect(lhX - 28, lhTop, 56, 42);
        cx.fillStyle = "#fef08a";
        cx.beginPath();
        cx.arc(lhX, lhTop + 24, 18, 0, Math.PI * 2);
        cx.fill();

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
            brushScale: 3.4,
            impasto: 0.95,
            canvasGrain: 0.48,
            anisotropy: 1.55,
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
