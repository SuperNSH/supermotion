import { Canvas, mount, type CanvasRenderingContext2D } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, RippleSurface, useBaked, useCurrentFrame, useVideoConfig } from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

type Pebble = {
  x: number;
  y: number;
  rx: number;
  ry: number;
  rot: number;
  depth: number;
  toneR: number;
  toneG: number;
  toneB: number;
};

type KoiSpec = {
  cx: number;
  cy: number;
  rx: number;
  ry: number;
  fx: number;
  fy: number;
  phase: number;
  tailFreq: number;
  tailPhase: number;
  scale: number;
  body: string;
  belly: string;
  spotA: string;
  spotB: string;
  waveAmp: number;
  waveFreq: number;
};

type LilyPadSpec = {
  x: number;
  y: number;
  radius: number;
  notch: number;
  colorEdge: string;
  colorCenter: string;
  phase: number;
  lotusScale?: number;
};

const KOI_SPECS: readonly KoiSpec[] = [
  {
    cx: 0.44,
    cy: 0.56,
    rx: 190 / WIDTH,
    ry: 85 / HEIGHT,
    fx: 0.72,
    fy: 1.15,
    phase: 0,
    tailFreq: 7.4,
    tailPhase: 0,
    scale: 1.32,
    body: "#fff8f0",
    belly: "#fde7d2",
    spotA: "#f97316",
    spotB: "#dc2626",
    waveAmp: 1.0,
    waveFreq: 1.22,
  },
  {
    cx: 0.66,
    cy: 0.25,
    rx: 160 / WIDTH,
    ry: 72 / HEIGHT,
    fx: 0.68,
    fy: 1.05,
    phase: 0.9,
    tailFreq: 6.4,
    tailPhase: 1.2,
    scale: 1.02,
    body: "#fb923c",
    belly: "#fed7aa",
    spotA: "#1e293b",
    spotB: "#fff7ed",
    waveAmp: 0.78,
    waveFreq: 1.08,
  },
  {
    cx: 0.24,
    cy: 0.74,
    rx: 135 / WIDTH,
    ry: 75 / HEIGHT,
    fx: 0.65,
    fy: 0.95,
    phase: 3.4,
    tailFreq: 6.9,
    tailPhase: 2.5,
    scale: 0.92,
    body: "#fed7aa",
    belly: "#ffedd5",
    spotA: "#ea580c",
    spotB: "#9a3412",
    waveAmp: 0.68,
    waveFreq: 0.96,
  },
];

const LILY_PADS: readonly LilyPadSpec[] = [
  { x: 370, y: 290, radius: 134, notch: 0.4, colorEdge: "#114626", colorCenter: "#299e52", phase: 0.0, lotusScale: 1.05 },
  { x: 535, y: 225, radius: 88, notch: 2.3, colorEdge: "#14532d", colorCenter: "#38b366", phase: 1.4 },
  { x: 1490, y: 790, radius: 148, notch: 4.1, colorEdge: "#0f3f23", colorCenter: "#228b49", phase: 2.3, lotusScale: 0.84 },
  { x: 1650, y: 670, radius: 98, notch: 1.2, colorEdge: "#14532d", colorCenter: "#2ea359", phase: 3.7 },
];

function koiState(spec: KoiSpec, t: number): { nx: number; ny: number; heading: number } {
  const nx = spec.cx + Math.cos(t * spec.fx + spec.phase) * spec.rx;
  const ny = spec.cy + Math.sin(t * spec.fy + spec.phase) * spec.ry;
  const dx = -spec.rx * WIDTH * spec.fx * Math.sin(t * spec.fx + spec.phase);
  const dy = spec.ry * HEIGHT * spec.fy * Math.cos(t * spec.fy + spec.phase);
  return { nx, ny, heading: Math.atan2(dy, dx) };
}

function padOffset(pad: LilyPadSpec, t: number): { dx: number; dy: number; tilt: number } {
  return {
    dx: Math.sin(t * 1.15 + pad.phase) * 4.5,
    dy: Math.cos(t * 1.55 + pad.phase * 1.3) * 4.2,
    tilt: Math.sin(t * 1.3 + pad.phase) * 0.025,
  };
}

const PEBBLES: Pebble[] = (() => {
  const bases: readonly (readonly [number, number, number])[] = [
    [28, 52, 64],
    [38, 66, 78],
    [46, 76, 86],
    [32, 58, 68],
    [54, 82, 90],
    [24, 46, 56],
  ];
  const list: Pebble[] = [];
  let s = 1337;
  const next = () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
  for (let i = 0; i < 84; i++) {
    const x = next() * WIDTH;
    const y = next() * HEIGHT;
    const dx = (x / WIDTH - 0.56) * 1.25;
    const dy = (y / HEIGHT - 0.42) * 1.25;
    const radialDepth = Math.min(1, Math.hypot(dx, dy) * 0.92);
    const depth = Math.min(1, Math.max(0.05, radialDepth * 0.72 + next() * 0.34));
    const base = bases[i % bases.length];
    list.push({
      x,
      y,
      rx: 20 + next() * 48,
      ry: 14 + next() * 34,
      rot: next() * Math.PI,
      depth,
      toneR: base[0],
      toneG: base[1],
      toneB: base[2],
    });
  }
  list.sort((a, b) => b.depth - a.depth);
  return list;
})();

function drawPebble(cx: CanvasRenderingContext2D, p: Pebble): void {
  const deepR = 5;
  const deepG = 24;
  const deepB = 34;
  const atten = 1 - p.depth * 0.68;
  const r = Math.round(deepR + (p.toneR - deepR) * atten);
  const g = Math.round(deepG + (p.toneG - deepG) * atten);
  const b = Math.round(deepB + (p.toneB - deepB) * atten);
  const hiR = Math.min(255, Math.round(r + 22 * atten));
  const hiG = Math.min(255, Math.round(g + 30 * atten));
  const hiB = Math.min(255, Math.round(b + 34 * atten));
  cx.save();
  cx.translate(p.x, p.y);
  cx.rotate(p.rot);
  cx.globalAlpha = 0.28 + 0.46 * atten;
  cx.fillStyle = "rgba(2, 10, 16, 0.55)";
  cx.beginPath();
  cx.ellipse(p.rx * 0.12, p.ry * 0.16, p.rx * 1.04, p.ry * 1.04, 0, 0, Math.PI * 2);
  cx.fill();
  const grad = cx.createRadialGradient(-p.rx * 0.28, -p.ry * 0.28, p.rx * 0.08, 0, 0, p.rx * 1.05);
  grad.addColorStop(0, `rgb(${hiR},${hiG},${hiB})`);
  grad.addColorStop(0.65, `rgb(${r},${g},${b})`);
  grad.addColorStop(1, `rgb(${Math.max(3, r - 12)},${Math.max(12, g - 16)},${Math.max(18, b - 18)})`);
  cx.fillStyle = grad;
  cx.beginPath();
  cx.ellipse(0, 0, p.rx, p.ry, 0, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function drawKoi(cx: CanvasRenderingContext2D, spec: KoiSpec, x: number, y: number, heading: number, phase: number): void {
  cx.save();
  cx.translate(x, y);
  cx.rotate(heading);
  cx.scale(spec.scale, spec.scale);
  const wag = Math.sin(phase) * 14;
  const tailWag = Math.sin(phase - 0.95) * 24;
  const finFlutter = Math.sin(phase * 0.7) * 0.12;

  cx.fillStyle = "rgba(2, 10, 16, 0.34)";
  cx.beginPath();
  cx.ellipse(-8, 22, 72, 22, 0.04, 0, Math.PI * 2);
  cx.fill();

  cx.save();
  cx.globalAlpha = 0.62;
  const drawPectoral = (sign: number) => {
    cx.save();
    cx.translate(16, sign * 15);
    cx.rotate(sign * (0.72 + finFlutter));
    const fg = cx.createLinearGradient(0, 0, -26, sign * 24);
    fg.addColorStop(0, spec.body);
    fg.addColorStop(1, "rgba(255, 247, 237, 0.12)");
    cx.fillStyle = fg;
    cx.beginPath();
    cx.moveTo(6, 0);
    cx.quadraticCurveTo(-8, sign * 26, -28, sign * 18);
    cx.quadraticCurveTo(-18, sign * 4, -8, 0);
    cx.closePath();
    cx.fill();
    cx.restore();
  };
  drawPectoral(-1);
  drawPectoral(1);
  cx.restore();

  cx.save();
  cx.globalAlpha = 0.72;
  const tailGrad = cx.createLinearGradient(-76, tailWag, -122, tailWag);
  tailGrad.addColorStop(0, spec.body);
  tailGrad.addColorStop(0.65, spec.belly);
  tailGrad.addColorStop(1, "rgba(255, 247, 237, 0.25)");
  cx.fillStyle = tailGrad;
  cx.beginPath();
  cx.moveTo(-76, tailWag);
  cx.quadraticCurveTo(-106, tailWag - 26, -120, tailWag - 16);
  cx.quadraticCurveTo(-98, tailWag, -120, tailWag + 16);
  cx.quadraticCurveTo(-106, tailWag + 26, -76, tailWag);
  cx.closePath();
  cx.fill();
  cx.restore();

  const bodyGrad = cx.createLinearGradient(0, -22, 0, 22);
  bodyGrad.addColorStop(0, spec.belly);
  bodyGrad.addColorStop(0.42, spec.body);
  bodyGrad.addColorStop(1, spec.belly);
  cx.fillStyle = bodyGrad;
  cx.beginPath();
  cx.moveTo(64, 0);
  cx.quadraticCurveTo(38, -24, -10, -16 + wag * 0.28);
  cx.quadraticCurveTo(-52, -10 + wag * 0.65, -86, tailWag);
  cx.quadraticCurveTo(-52, 10 + wag * 0.65, -10, 16 + wag * 0.28);
  cx.quadraticCurveTo(38, 24, 64, 0);
  cx.closePath();
  cx.fill();

  cx.save();
  cx.clip();
  cx.fillStyle = spec.spotA;
  cx.beginPath();
  cx.ellipse(24, -3 + wag * 0.06, 22, 12, -0.18, 0, Math.PI * 2);
  cx.fill();
  cx.beginPath();
  cx.ellipse(-20, 4 + wag * 0.3, 18, 9, 0.22, 0, Math.PI * 2);
  cx.fill();
  cx.fillStyle = spec.spotB;
  cx.beginPath();
  cx.ellipse(-4, -9 + wag * 0.14, 13, 7, -0.1, 0, Math.PI * 2);
  cx.fill();
  cx.beginPath();
  cx.ellipse(-48, -2 + wag * 0.56, 12, 6, 0.12, 0, Math.PI * 2);
  cx.fill();
  const ridge = cx.createLinearGradient(60, -12, -70, 8);
  ridge.addColorStop(0, "rgba(255, 255, 255, 0.24)");
  ridge.addColorStop(0.5, "rgba(255, 255, 255, 0.06)");
  ridge.addColorStop(1, "rgba(15, 23, 42, 0.12)");
  cx.fillStyle = ridge;
  cx.fillRect(-90, -28, 160, 56);
  cx.restore();

  cx.strokeStyle = "rgba(255, 250, 242, 0.42)";
  cx.lineWidth = 2.2;
  cx.beginPath();
  cx.moveTo(14, wag * 0.05);
  cx.quadraticCurveTo(-24, wag * 0.32, -62, wag * 0.72);
  cx.stroke();

  cx.fillStyle = "#0f172a";
  cx.beginPath();
  cx.arc(46, -10, 2.6, 0, Math.PI * 2);
  cx.arc(46, 10, 2.6, 0, Math.PI * 2);
  cx.fill();

  cx.strokeStyle = "rgba(255, 237, 213, 0.65)";
  cx.lineWidth = 1.4;
  cx.beginPath();
  cx.moveTo(60, -5);
  cx.quadraticCurveTo(68, -11, 72, -16);
  cx.moveTo(60, 5);
  cx.quadraticCurveTo(68, 11, 72, 16);
  cx.stroke();
  cx.restore();
}

function drawSubmergedPadShadow(cx: CanvasRenderingContext2D, pad: LilyPadSpec, t: number): void {
  const off = padOffset(pad, t);
  const x = pad.x + off.dx;
  const y = pad.y + off.dy;
  cx.save();
  cx.translate(x + 14, y + 20);
  cx.rotate(off.tilt);
  const sg = cx.createRadialGradient(0, 0, pad.radius * 0.2, 0, 0, pad.radius * 1.12);
  sg.addColorStop(0, "rgba(2, 12, 18, 0.56)");
  sg.addColorStop(0.78, "rgba(2, 12, 18, 0.34)");
  sg.addColorStop(1, "rgba(2, 12, 18, 0)");
  cx.fillStyle = sg;
  cx.beginPath();
  cx.arc(0, 0, pad.radius * 1.12, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function drawLilyPad(cx: CanvasRenderingContext2D, pad: LilyPadSpec, t: number): void {
  const off = padOffset(pad, t);
  const x = pad.x + off.dx;
  const y = pad.y + off.dy;
  const r = pad.radius;
  const start = pad.notch + 0.16;
  const end = pad.notch + Math.PI * 2 - 0.16;
  cx.save();
  cx.translate(x, y);
  cx.rotate(off.tilt);

  const meniscus = cx.createRadialGradient(0, 0, r * 0.88, 0, 0, r * 1.12);
  meniscus.addColorStop(0, "rgba(3, 18, 28, 0.42)");
  meniscus.addColorStop(0.45, "rgba(186, 230, 253, 0.24)");
  meniscus.addColorStop(0.72, "rgba(186, 230, 253, 0.08)");
  meniscus.addColorStop(1, "rgba(186, 230, 253, 0)");
  cx.fillStyle = meniscus;
  cx.beginPath();
  cx.moveTo(0, 0);
  cx.arc(0, 0, r * 1.12, start - 0.03, end + 0.03);
  cx.closePath();
  cx.fill();

  const grad = cx.createRadialGradient(-r * 0.24, -r * 0.24, r * 0.06, 0, 0, r);
  grad.addColorStop(0, pad.colorCenter);
  grad.addColorStop(0.72, pad.colorEdge);
  grad.addColorStop(1, "#0b311b");
  cx.fillStyle = grad;
  cx.beginPath();
  cx.moveTo(0, 0);
  cx.arc(0, 0, r, start, end);
  cx.closePath();
  cx.fill();

  cx.strokeStyle = "rgba(216, 243, 255, 0.28)";
  cx.lineWidth = 2.2;
  cx.beginPath();
  cx.arc(0, 0, r - 1, start, end);
  cx.stroke();

  cx.strokeStyle = "rgba(187, 247, 208, 0.24)";
  cx.lineWidth = 1.8;
  for (let i = 0; i < 10; i++) {
    const a = pad.notch + 0.38 + (i / 10) * (Math.PI * 2 - 0.76);
    const ex = Math.cos(a) * r * 0.88;
    const ey = Math.sin(a) * r * 0.88;
    cx.beginPath();
    cx.moveTo(0, 0);
    cx.quadraticCurveTo(ex * 0.52 + Math.sin(a) * 6, ey * 0.52 - Math.cos(a) * 6, ex, ey);
    cx.stroke();
  }

  const dropAngles = [pad.notch + 1.3, pad.notch + 2.8, pad.notch + 4.4];
  for (let i = 0; i < dropAngles.length; i++) {
    const da = dropAngles[i];
    const dr = r * (0.42 + i * 0.14);
    const dx = Math.cos(da) * dr;
    const dy = Math.sin(da) * dr;
    const rad = 3.2 + (i % 2) * 1.8;
    const dg = cx.createRadialGradient(dx - rad * 0.3, dy - rad * 0.3, 0.5, dx, dy, rad);
    dg.addColorStop(0, "rgba(240, 249, 255, 0.85)");
    dg.addColorStop(1, "rgba(125, 211, 252, 0.16)");
    cx.fillStyle = dg;
    cx.beginPath();
    cx.arc(dx, dy, rad, 0, Math.PI * 2);
    cx.fill();
  }
  cx.restore();
}

function drawLotus(cx: CanvasRenderingContext2D, x: number, y: number, scale: number, pulse: number): void {
  cx.save();
  cx.translate(x, y);
  cx.scale(scale, scale);
  cx.fillStyle = "rgba(4, 24, 16, 0.38)";
  cx.beginPath();
  cx.ellipse(5, 8, 56, 52, 0, 0, Math.PI * 2);
  cx.fill();
  for (let ring = 0; ring < 3; ring++) {
    const count = ring === 0 ? 11 : ring === 1 ? 9 : 7;
    const rad = ring === 0 ? 58 : ring === 1 ? 43 : 28;
    for (let i = 0; i < count; i++) {
      const a = (i / count) * Math.PI * 2 + ring * 0.31 + Math.sin(pulse * 0.9 + ring) * 0.025;
      cx.save();
      cx.rotate(a);
      const grad = cx.createLinearGradient(0, 0, rad, 0);
      grad.addColorStop(0, "#fff8fb");
      grad.addColorStop(0.55, ring === 2 ? "#fce7f3" : "#fbcfe8");
      grad.addColorStop(1, ring === 0 ? "#ec4899" : "#f472b6");
      cx.fillStyle = grad;
      cx.beginPath();
      cx.moveTo(0, 0);
      cx.quadraticCurveTo(rad * 0.54, -rad * 0.34, rad, 0);
      cx.quadraticCurveTo(rad * 0.54, rad * 0.34, 0, 0);
      cx.fill();
      cx.strokeStyle = "rgba(255, 245, 250, 0.45)";
      cx.lineWidth = 0.8;
      cx.stroke();
      cx.restore();
    }
  }
  const core = cx.createRadialGradient(0, 0, 2, 0, 0, 17);
  core.addColorStop(0, "#fef9c3");
  core.addColorStop(0.55, "#facc15");
  core.addColorStop(1, "#d97706");
  cx.fillStyle = core;
  cx.beginPath();
  cx.arc(0, 0, 15, 0, Math.PI * 2);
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
        const bg = cx.createRadialGradient(w * 0.58, h * 0.36, 40, w * 0.5, h * 0.5, w * 0.74);
        bg.addColorStop(0, "#0e4d64");
        bg.addColorStop(0.42, "#072b3b");
        bg.addColorStop(0.82, "#041925");
        bg.addColorStop(1, "#020f17");
        cx.fillStyle = bg;
        cx.fillRect(0, 0, w, h);

        for (let i = 0; i < PEBBLES.length; i++) {
          drawPebble(cx, PEBBLES[i]);
        }
        cx.globalAlpha = 1;

        for (let i = 0; i < LILY_PADS.length; i++) {
          drawSubmergedPadShadow(cx, LILY_PADS[i], t);
        }

        const lantern = cx.createRadialGradient(w * 0.82, h * 0.18, 12, w * 0.82, h * 0.18, 380);
        lantern.addColorStop(0, "rgba(254, 224, 178, 0.34)");
        lantern.addColorStop(0.45, "rgba(251, 146, 60, 0.11)");
        lantern.addColorStop(1, "rgba(251, 146, 60, 0)");
        cx.fillStyle = lantern;
        cx.fillRect(0, 0, w, h);

        for (let i = 0; i < KOI_SPECS.length; i++) {
          const spec = KOI_SPECS[i];
          const st = koiState(spec, t);
          drawKoi(cx, spec, st.nx * w, st.ny * h, st.heading, t * spec.tailFreq + spec.tailPhase);
        }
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
        for (let i = 0; i < LILY_PADS.length; i++) {
          drawLilyPad(cx, LILY_PADS[i], t);
        }
        for (let i = 0; i < LILY_PADS.length; i++) {
          const pad = LILY_PADS[i];
          if (pad.lotusScale !== undefined) {
            const off = padOffset(pad, t);
            drawLotus(cx, pad.x + off.dx + 8, pad.y + off.dy - 4, pad.lotusScale, t + i * 1.4);
          }
        }
      }}
    />
  );
}

function RipplesShowcase() {
  const k0x = useBaked((f) => koiState(KOI_SPECS[0], f / FPS).nx, { from: 0, to: DURATION - 1 });
  const k0y = useBaked((f) => koiState(KOI_SPECS[0], f / FPS).ny, { from: 0, to: DURATION - 1 });
  const k1x = useBaked((f) => koiState(KOI_SPECS[1], f / FPS).nx, { from: 0, to: DURATION - 1 });
  const k1y = useBaked((f) => koiState(KOI_SPECS[1], f / FPS).ny, { from: 0, to: DURATION - 1 });
  const k2x = useBaked((f) => koiState(KOI_SPECS[2], f / FPS).nx, { from: 0, to: DURATION - 1 });
  const k2y = useBaked((f) => koiState(KOI_SPECS[2], f / FPS).ny, { from: 0, to: DURATION - 1 });
  return (
    <AbsoluteFill style={{ backgroundColor: "#020f17" }}>
      <Effects chain={[Fx.vignette({ strength: 0.38, radius: 0.62, softness: 0.44 })]}>
        <AbsoluteFill>
          <RippleSurface
            sources={[
              { x: k0x, y: k0y, phase: 0, frequency: KOI_SPECS[0].waveFreq, amplitude: KOI_SPECS[0].waveAmp },
              { x: k1x, y: k1y, phase: 1.4, frequency: KOI_SPECS[1].waveFreq, amplitude: KOI_SPECS[1].waveAmp },
              { x: k2x, y: k2y, phase: 2.7, frequency: KOI_SPECS[2].waveFreq, amplitude: KOI_SPECS[2].waveAmp },
              { x: 0.81, y: 0.2, phase: 0.6, frequency: 0.84, amplitude: 0.42 },
            ]}
            rainRate={3.5}
            seed={42}
            amplitude={0.8}
            wavelength={120}
            speed={1.08}
            damping={0.8}
            refraction={1.0}
            chromatic={0.28}
            specular={0.95}
            caustics={0.55}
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
