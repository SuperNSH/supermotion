import { Canvas, mount, type CanvasRenderingContext2D } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, SakuraFall, useCurrentFrame, useVideoConfig } from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

type Floret = { x: number; y: number; r: number; rot: number; tone: string; soft: boolean };

const FLORETS: Floret[] = (() => {
  const palette = ["#ffd6e7", "#fbcfe8", "#f9a8d4", "#ffeaf2", "#fdf2f8"];
  const anchors: [number, number, number][] = [
    [90, 145, 140],
    [255, 185, 130],
    [435, 160, 120],
    [620, 220, 108],
    [350, 275, 100],
    [175, 295, 112],
    [790, 285, 86],
    [545, 340, 82],
    [1795, 170, 122],
    [1640, 220, 96],
    [1495, 250, 74],
  ];
  const out: Floret[] = [];
  let s = 9001;
  const next = () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
  for (let a = 0; a < anchors.length; a++) {
    const [ax, ay, ar] = anchors[a];
    for (let i = 0; i < 22; i++) {
      const ang = next() * Math.PI * 2;
      const dist = Math.sqrt(next()) * ar;
      out.push({
        x: ax + Math.cos(ang) * dist,
        y: ay + Math.sin(ang) * dist * 0.62,
        r: 14 + next() * 20,
        rot: next() * Math.PI * 2,
        tone: palette[(a + i) % palette.length],
        soft: i % 3 === 0,
      });
    }
  }
  return out;
})();

function drawFloret(cx: CanvasRenderingContext2D, f: Floret, pulse: number): void {
  cx.save();
  cx.translate(f.x, f.y);
  cx.rotate(f.rot);
  const r = f.r * pulse;
  if (f.soft) {
    const glow = cx.createRadialGradient(0, 0, r * 0.1, 0, 0, r * 1.45);
    glow.addColorStop(0, "rgba(255, 228, 239, 0.52)");
    glow.addColorStop(0.6, "rgba(249, 168, 212, 0.2)");
    glow.addColorStop(1, "rgba(249, 168, 212, 0)");
    cx.fillStyle = glow;
    cx.beginPath();
    cx.arc(0, 0, r * 1.45, 0, Math.PI * 2);
    cx.fill();
    cx.restore();
    return;
  }
  for (let p = 0; p < 5; p++) {
    cx.save();
    cx.rotate((p * Math.PI * 2) / 5);
    const grad = cx.createRadialGradient(0, r * 0.45, r * 0.08, 0, r * 0.5, r * 0.72);
    grad.addColorStop(0, "#fff8fb");
    grad.addColorStop(0.55, f.tone);
    grad.addColorStop(1, "#f472b6");
    cx.globalAlpha = 0.88;
    cx.fillStyle = grad;
    cx.beginPath();
    cx.moveTo(0, 0);
    cx.bezierCurveTo(-r * 0.42, r * 0.28, -r * 0.36, r * 0.82, -r * 0.12, r * 0.94);
    cx.lineTo(0, r * 0.74);
    cx.lineTo(r * 0.12, r * 0.94);
    cx.bezierCurveTo(r * 0.36, r * 0.82, r * 0.42, r * 0.28, 0, 0);
    cx.closePath();
    cx.fill();
    cx.restore();
  }
  cx.globalAlpha = 0.95;
  cx.fillStyle = "#be185d";
  cx.beginPath();
  cx.arc(0, 0, r * 0.16, 0, Math.PI * 2);
  cx.fill();
  cx.fillStyle = "#fef08a";
  cx.beginPath();
  cx.arc(0, 0, r * 0.08, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function TwilightSky() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: WIDTH, height: HEIGHT }}
      draw={(cx, size) => {
        const t = frame() / fps;
        const w = size.width;
        const h = size.height;
        const sky = cx.createLinearGradient(0, 0, 0, h);
        sky.addColorStop(0, "#0b0f24");
        sky.addColorStop(0.38, "#1e1b3a");
        sky.addColorStop(0.68, "#582856");
        sky.addColorStop(0.88, "#a6496b");
        sky.addColorStop(1, "#e7987c");
        cx.fillStyle = sky;
        cx.fillRect(0, 0, w, h);

        const moonX = w * 0.72;
        const moonY = h * 0.28;
        const halo = cx.createRadialGradient(moonX, moonY, 36, moonX, moonY, 340);
        halo.addColorStop(0, "rgba(255, 244, 230, 0.55)");
        halo.addColorStop(0.35, "rgba(253, 212, 224, 0.18)");
        halo.addColorStop(1, "rgba(253, 212, 224, 0)");
        cx.fillStyle = halo;
        cx.fillRect(0, 0, w, h);

        cx.fillStyle = "#fff7ed";
        cx.beginPath();
        cx.arc(moonX, moonY, 74, 0, Math.PI * 2);
        cx.fill();

        cx.fillStyle = "#261a3f";
        cx.beginPath();
        cx.moveTo(0, h);
        cx.lineTo(0, h * 0.68);
        cx.quadraticCurveTo(w * 0.24, h * 0.53, w * 0.48, h * 0.65);
        cx.quadraticCurveTo(w * 0.76, h * 0.52, w, h * 0.64);
        cx.lineTo(w, h);
        cx.closePath();
        cx.fill();

        cx.fillStyle = "#171129";
        cx.beginPath();
        cx.moveTo(0, h);
        cx.lineTo(0, h * 0.78);
        cx.quadraticCurveTo(w * 0.34, h * 0.67, w * 0.64, h * 0.79);
        cx.quadraticCurveTo(w * 0.84, h * 0.71, w, h * 0.76);
        cx.lineTo(w, h);
        cx.closePath();
        cx.fill();

        const mist = cx.createLinearGradient(0, h * 0.64, 0, h);
        mist.addColorStop(0, "rgba(249, 168, 212, 0)");
        mist.addColorStop(0.6, "rgba(249, 168, 212, 0.12)");
        mist.addColorStop(1, "rgba(255, 228, 239, 0.26)");
        cx.fillStyle = mist;
        cx.fillRect(0, h * 0.64, w, h * 0.36);

        const sway = Math.sin(t * 1.4) * 3;
        cx.save();
        cx.translate(sway * 0.3, 0);
        cx.fillStyle = "#120a1b";
        cx.fillRect(1170, 565, 28, 515);
        cx.fillRect(1425, 565, 28, 515);
        cx.fillRect(1120, 632, 382, 22);
        cx.fillRect(1152, 578, 316, 16);
        cx.beginPath();
        cx.moveTo(1062, 566);
        cx.quadraticCurveTo(1310, 590, 1560, 566);
        cx.lineTo(1580, 536);
        cx.quadraticCurveTo(1310, 560, 1042, 536);
        cx.closePath();
        cx.fill();
        cx.fillRect(1296, 565, 28, 74);

        const lx = 1045;
        const ly = 795;
        cx.fillStyle = "#120a1b";
        cx.fillRect(lx - 18, ly + 42, 36, 244);
        cx.fillRect(lx - 32, ly, 64, 44);
        cx.beginPath();
        cx.moveTo(lx - 48, ly + 2);
        cx.quadraticCurveTo(lx, ly - 38, lx + 48, ly + 2);
        cx.closePath();
        cx.fill();
        const lGlow = cx.createRadialGradient(lx, ly + 22, 4, lx, ly + 22, 95);
        lGlow.addColorStop(0, "rgba(254, 240, 138, 0.92)");
        lGlow.addColorStop(0.35, "rgba(251, 191, 36, 0.36)");
        lGlow.addColorStop(1, "rgba(251, 191, 36, 0)");
        cx.fillStyle = lGlow;
        cx.beginPath();
        cx.arc(lx, ly + 22, 95, 0, Math.PI * 2);
        cx.fill();
        cx.fillStyle = "#fef08a";
        cx.fillRect(lx - 12, ly + 10, 24, 24);
        cx.restore();
      }}
    />
  );
}

function ForegroundBoughs() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: WIDTH, height: HEIGHT }}
      draw={(cx) => {
        const t = frame() / fps;
        const swayX = Math.sin(t * 1.6) * 10;
        const swayY = Math.cos(t * 1.2) * 6;
        cx.save();
        cx.translate(swayX, swayY);
        cx.strokeStyle = "#180d22";
        cx.lineCap = "round";
        cx.lineWidth = 42;
        cx.beginPath();
        cx.moveTo(-40, 160);
        cx.quadraticCurveTo(300, 130, 610, 215);
        cx.quadraticCurveTo(780, 260, 910, 305);
        cx.stroke();
        cx.lineWidth = 22;
        cx.beginPath();
        cx.moveTo(250, 165);
        cx.quadraticCurveTo(410, 255, 615, 355);
        cx.moveTo(470, 175);
        cx.quadraticCurveTo(560, 125, 680, 150);
        cx.moveTo(1950, 185);
        cx.quadraticCurveTo(1740, 180, 1525, 242);
        cx.stroke();
        cx.lineWidth = 10;
        cx.beginPath();
        cx.moveTo(615, 215);
        cx.quadraticCurveTo(735, 170, 845, 195);
        cx.moveTo(395, 255);
        cx.quadraticCurveTo(485, 315, 585, 365);
        cx.moveTo(1640, 215);
        cx.quadraticCurveTo(1545, 265, 1455, 278);
        cx.stroke();

        for (let i = 0; i < FLORETS.length; i++) {
          const f = FLORETS[i];
          const pulse = 1 + Math.sin(t * 2.2 + i * 0.35) * 0.04;
          drawFloret(cx, f, pulse);
        }
        cx.restore();
      }}
    />
  );
}

function SakuraShowcase() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b0f24" }}>
      <Effects chain={[Fx.bloom({ threshold: 0.74, intensity: 0.4, radius: 18 }), Fx.vignette({ strength: 0.36, radius: 0.62, softness: 0.42 })]}>
        <AbsoluteFill>
          <TwilightSky />
          <SakuraFall
            count={65}
            seed={101}
            speed={0.75}
            wind={0.07}
            turbulence={0.03}
            flutter={0.85}
            bokeh={1.9}
            glow={0.45}
            colors={["#fbcfe8", "#f9a8d4", "#ffe4ef"]}
          />
          <ForegroundBoughs />
          <SakuraFall
            count={155}
            seed={2026}
            speed={1.15}
            wind={0.14}
            turbulence={0.06}
            flutter={1.3}
            bokeh={1.2}
            glow={0.7}
          />
        </AbsoluteFill>
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="sakura" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} component={SakuraShowcase} />
));
