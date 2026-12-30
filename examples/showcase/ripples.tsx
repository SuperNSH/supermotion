import { Canvas, mount, type CanvasRenderingContext2D } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, RippleSurface, useBaked, useCurrentFrame, useVideoConfig } from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

type Pebble = { x: number; y: number; rx: number; ry: number; rot: number; color: string };

const PEBBLES: Pebble[] = (() => {
  const palette = ["#132630", "#1a3340", "#223f4d", "#162b36", "#294857", "#11222b"];
  const list: Pebble[] = [];
  let s = 1337;
  const next = () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
  for (let i = 0; i < 68; i++) {
    list.push({
      x: next() * WIDTH,
      y: next() * HEIGHT,
      rx: 24 + next() * 52,
      ry: 16 + next() * 36,
      rot: next() * Math.PI,
      color: palette[i % palette.length],
    });
  }
  return list;
})();

function drawKoi(
  cx: CanvasRenderingContext2D,
  x: number,
  y: number,
  heading: number,
  phase: number,
  scale: number,
  bodyColor: string,
  spotColor: string,
): void {
  cx.save();
  cx.translate(x, y);
  cx.rotate(heading);
  cx.scale(scale, scale);
  const wag = Math.sin(phase) * 14;
  const tailWag = Math.sin(phase - 0.9) * 24;
  cx.fillStyle = "rgba(2, 10, 16, 0.36)";
  cx.beginPath();
  cx.ellipse(-6, 18, 66, 20, 0, 0, Math.PI * 2);
  cx.fill();
  cx.fillStyle = bodyColor;
  cx.beginPath();
  cx.moveTo(64, 0);
  cx.quadraticCurveTo(36, -24, -10, -16 + wag * 0.28);
  cx.quadraticCurveTo(-52, -10 + wag * 0.65, -86, tailWag);
  cx.quadraticCurveTo(-52, 10 + wag * 0.65, -10, 16 + wag * 0.28);
  cx.quadraticCurveTo(36, 24, 64, 0);
  cx.closePath();
  cx.fill();
  cx.fillStyle = spotColor;
  cx.beginPath();
  cx.ellipse(18, -4 + wag * 0.08, 22, 11, -0.15, 0, Math.PI * 2);
  cx.fill();
  cx.beginPath();
  cx.ellipse(-18, 5 + wag * 0.28, 16, 8, 0.2, 0, Math.PI * 2);
  cx.fill();
  cx.globalAlpha = 0.78;
  cx.fillStyle = bodyColor;
  cx.beginPath();
  cx.moveTo(-78, tailWag);
  cx.quadraticCurveTo(-108, tailWag - 24, -118, tailWag - 14);
  cx.quadraticCurveTo(-98, tailWag, -118, tailWag + 14);
  cx.quadraticCurveTo(-108, tailWag + 24, -78, tailWag);
  cx.closePath();
  cx.fill();
  cx.beginPath();
  cx.ellipse(14, -22, 18, 7, -0.6, 0, Math.PI * 2);
  cx.ellipse(14, 22, 18, 7, 0.6, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function drawLilyPad(
  cx: CanvasRenderingContext2D,
  x: number,
  y: number,
  radius: number,
  notchAngle: number,
  colorA: string,
  colorB: string,
): void {
  cx.save();
  cx.translate(x, y);
  cx.fillStyle = "rgba(2, 10, 16, 0.48)";
  cx.beginPath();
  cx.arc(10, 14, radius * 1.02, 0, Math.PI * 2);
  cx.fill();
  const grad = cx.createRadialGradient(-radius * 0.22, -radius * 0.22, radius * 0.08, 0, 0, radius);
  grad.addColorStop(0, colorB);
  grad.addColorStop(1, colorA);
  cx.fillStyle = grad;
  cx.beginPath();
  cx.moveTo(0, 0);
  cx.arc(0, 0, radius, notchAngle + 0.16, notchAngle + Math.PI * 2 - 0.16);
  cx.closePath();
  cx.fill();
  cx.strokeStyle = "rgba(187, 247, 208, 0.26)";
  cx.lineWidth = 2;
  for (let i = 0; i < 8; i++) {
    const a = notchAngle + 0.45 + (i / 8) * (Math.PI * 2 - 0.9);
    cx.beginPath();
    cx.moveTo(0, 0);
    cx.lineTo(Math.cos(a) * radius * 0.86, Math.sin(a) * radius * 0.86);
    cx.stroke();
  }
  cx.restore();
}

function drawLotus(cx: CanvasRenderingContext2D, x: number, y: number, scale: number, pulse: number): void {
  cx.save();
  cx.translate(x, y);
  cx.scale(scale, scale);
  for (let ring = 0; ring < 2; ring++) {
    const count = ring === 0 ? 10 : 8;
    const rad = ring === 0 ? 54 : 38;
    for (let i = 0; i < count; i++) {
      const a = (i / count) * Math.PI * 2 + ring * 0.24 + pulse * 0.03;
      cx.save();
      cx.rotate(a);
      const grad = cx.createLinearGradient(0, 0, rad, 0);
      grad.addColorStop(0, "#fdf2f8");
      grad.addColorStop(0.55, "#fbcfe8");
      grad.addColorStop(1, "#f472b6");
      cx.fillStyle = grad;
      cx.beginPath();
      cx.moveTo(0, 0);
      cx.quadraticCurveTo(rad * 0.55, -rad * 0.34, rad, 0);
      cx.quadraticCurveTo(rad * 0.55, rad * 0.34, 0, 0);
      cx.fill();
      cx.restore();
    }
  }
  const core = cx.createRadialGradient(0, 0, 2, 0, 0, 18);
  core.addColorStop(0, "#fef08a");
  core.addColorStop(1, "#f59e0b");
  cx.fillStyle = core;
  cx.beginPath();
  cx.arc(0, 0, 16, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function PondBed() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: WIDTH, height: HEIGHT }}
      draw={(cx, size) => {
        const t = frame() / fps;
        const w = size.width;
        const h = size.height;
        const bg = cx.createRadialGradient(w * 0.58, h * 0.36, 40, w * 0.5, h * 0.5, w * 0.72);
        bg.addColorStop(0, "#0e4b62");
        bg.addColorStop(0.45, "#082b3b");
        bg.addColorStop(1, "#03121b");
        cx.fillStyle = bg;
        cx.fillRect(0, 0, w, h);

        for (let i = 0; i < PEBBLES.length; i++) {
          const p = PEBBLES[i];
          cx.save();
          cx.translate(p.x, p.y);
          cx.rotate(p.rot);
          cx.fillStyle = p.color;
          cx.globalAlpha = 0.68;
          cx.beginPath();
          cx.ellipse(0, 0, p.rx, p.ry, 0, 0, Math.PI * 2);
          cx.fill();
          cx.restore();
        }
        cx.globalAlpha = 1;

        const lantern = cx.createRadialGradient(w * 0.82, h * 0.18, 8, w * 0.82, h * 0.18, 340);
        lantern.addColorStop(0, "rgba(254, 215, 170, 0.34)");
        lantern.addColorStop(0.45, "rgba(251, 146, 60, 0.12)");
        lantern.addColorStop(1, "rgba(251, 146, 60, 0)");
        cx.fillStyle = lantern;
        cx.fillRect(0, 0, w, h);

        const k1x = w * 0.44 + Math.cos(t * 0.72) * 190;
        const k1y = h * 0.56 + Math.sin(t * 1.15) * 85;
        const k1dx = -190 * 0.72 * Math.sin(t * 0.72);
        const k1dy = 85 * 1.15 * Math.cos(t * 1.15);
        drawKoi(cx, k1x, k1y, Math.atan2(k1dy, k1dx), t * 7.5, 1.32, "#fff7ed", "#f97316");

        const k2x = w * 0.66 + Math.cos(t * 0.68 + 0.9) * 160;
        const k2y = h * 0.25 + Math.sin(t * 1.05 + 0.9) * 72;
        const k2dx = -160 * 0.68 * Math.sin(t * 0.68 + 0.9);
        const k2dy = 72 * 1.05 * Math.cos(t * 1.05 + 0.9);
        drawKoi(cx, k2x, k2y, Math.atan2(k2dy, k2dx), t * 6.4 + 1.2, 1.02, "#fb923c", "#1e293b");

        const k3x = w * 0.24 + Math.cos(t * 0.65 + 3.4) * 135;
        const k3y = h * 0.74 + Math.sin(t * 0.95 + 3.4) * 75;
        const k3dx = -135 * 0.65 * Math.sin(t * 0.65 + 3.4);
        const k3dy = 75 * 0.95 * Math.cos(t * 0.95 + 3.4);
        drawKoi(cx, k3x, k3y, Math.atan2(k3dy, k3dx), t * 7.0 + 2.5, 0.9, "#fed7aa", "#ea580c");
      }}
    />
  );
}

function FloatingFlora() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  return (
    <Canvas
      style={{ position: "absolute", left: 0, top: 0, width: WIDTH, height: HEIGHT }}
      draw={(cx) => {
        const t = frame() / fps;
        const bob = Math.sin(t * 1.8) * 5;
        drawLilyPad(cx, 370, 290 + bob * 0.5, 134, 0.4, "#14532d", "#22c55e");
        drawLilyPad(cx, 535, 225 - bob * 0.4, 88, 2.3, "#166534", "#4ade80");
        drawLilyPad(cx, 1490, 790 + bob * 0.6, 148, 4.1, "#14532d", "#16a34a");
        drawLilyPad(cx, 1650, 670 - bob * 0.5, 98, 1.2, "#166534", "#22c55e");
        drawLotus(cx, 378, 288 + bob * 0.5, 1.05, t);
        drawLotus(cx, 1498, 784 + bob * 0.6, 0.82, t + 1.4);
      }}
    />
  );
}

function RipplesShowcase() {
  const src2X = useBaked((f) => 0.44 + Math.cos((f / FPS) * 0.72) * 0.098, { from: 0, to: DURATION - 1 });
  const src2Y = useBaked((f) => 0.56 + Math.sin((f / FPS) * 1.15) * 0.078, { from: 0, to: DURATION - 1 });
  return (
    <AbsoluteFill style={{ backgroundColor: "#03121b" }}>
      <Effects chain={[Fx.vignette({ strength: 0.4, radius: 0.6, softness: 0.42 })]}>
        <AbsoluteFill>
          <RippleSurface
            sources={[
              { x: 0.2, y: 0.27, phase: 0.2, frequency: 1.1 },
              { x: 0.78, y: 0.73, phase: 1.6, frequency: 0.92 },
              { x: src2X, y: src2Y, phase: 0, frequency: 1.3 },
            ]}
            rainRate={7}
            seed={42}
            amplitude={1.25}
            wavelength={88}
            speed={1.2}
            damping={1.15}
            chromatic={0.28}
            specular={1.0}
            caustics={0.85}
            highlightColor="#d8f3ff"
          >
            <PondBed />
          </RippleSurface>
          <FloatingFlora />
        </AbsoluteFill>
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="ripples" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} component={RipplesShowcase} />
));
