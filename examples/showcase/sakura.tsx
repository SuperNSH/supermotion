import { Canvas, mount, type CanvasRenderingContext2D } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, SakuraFall, useCurrentFrame, useVideoConfig } from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 90;

function seededRng(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

type Star = { x: number; y: number; r: number; phase: number; alpha: number };

const STARS: Star[] = (() => {
  const next = seededRng(4099);
  const out: Star[] = [];
  for (let i = 0; i < 86; i++) {
    out.push({
      x: next() * WIDTH,
      y: next() * HEIGHT * 0.46,
      r: 0.7 + next() * 1.9,
      phase: next() * Math.PI * 2,
      alpha: 0.22 + next() * 0.58,
    });
  }
  return out;
})();

type BranchSeg = {
  parentIndex: number;
  depth: number;
  x0: number;
  y0: number;
  cx: number;
  cy: number;
  x1: number;
  y1: number;
  r0: number;
  r1: number;
  swayPhase: number;
  swayAmp: number;
};

type NodeBlossom = {
  segIndex: number;
  tAlong: number;
  ox: number;
  oy: number;
  r: number;
  rot: number;
  tone: string;
  layer: 0 | 1 | 2;
  bud: boolean;
};

type BranchTree = {
  segments: BranchSeg[];
  blossoms: NodeBlossom[];
};

function buildBranchTree(
  seed: number,
  roots: readonly { x: number; y: number; angle: number; len: number; radius: number; maxDepth: number }[],
): BranchTree {
  const next = seededRng(seed);
  const paletteBack = ["#9d3a68", "#be4d7c", "#d46a96"];
  const paletteMid = ["#f9a8d4", "#fbcfe8", "#ffd6e7", "#f7b2d4"];
  const paletteLit = ["#ffeaf2", "#fff5fa", "#ffdbe9"];
  const segments: BranchSeg[] = [];
  const blossoms: NodeBlossom[] = [];

  const grow = (
    parentIndex: number,
    x0: number,
    y0: number,
    angle: number,
    len: number,
    r0: number,
    depth: number,
    maxDepth: number,
  ) => {
    const bend = (next() - 0.5) * 0.38;
    const midAngle = angle + bend * 0.55;
    const endAngle = angle + bend;
    const cx = x0 + Math.cos(midAngle) * len * 0.54;
    const cy = y0 + Math.sin(midAngle) * len * 0.54;
    const x1 = x0 + Math.cos(endAngle) * len;
    const y1 = y0 + Math.sin(endAngle) * len;
    const r1 = Math.max(2.2, r0 * (0.62 + next() * 0.14));
    const idx = segments.length;
    segments.push({
      parentIndex,
      depth,
      x0,
      y0,
      cx,
      cy,
      x1,
      y1,
      r0,
      r1,
      swayPhase: next() * Math.PI * 2,
      swayAmp: 0.008 + depth * 0.009,
    });

    if (depth >= 1) {
      const clusterCount = depth >= maxDepth ? 10 : 5 + depth * 2;
      for (let k = 0; k < clusterCount; k++) {
        const tAlong = depth >= maxDepth ? 0.35 + next() * 0.65 : 0.25 + next() * 0.72;
        const spread = 12 + (maxDepth - depth) * 6 + next() * 34;
        const ang = next() * Math.PI * 2;
        const layerPick = next();
        const layer: 0 | 1 | 2 = layerPick < 0.28 ? 0 : layerPick < 0.78 ? 1 : 2;
        const pal = layer === 0 ? paletteBack : layer === 1 ? paletteMid : paletteLit;
        blossoms.push({
          segIndex: idx,
          tAlong,
          ox: Math.cos(ang) * spread,
          oy: Math.sin(ang) * spread * 0.78,
          r: (layer === 0 ? 18 : layer === 1 ? 13 : 11) + next() * 11,
          rot: next() * Math.PI * 2,
          tone: pal[Math.floor(next() * pal.length)],
          layer,
          bud: layer === 1 && next() < 0.16,
        });
      }
    }

    if (depth >= maxDepth) return;
    const forkCount = depth === 0 ? 2 : next() < 0.65 ? 2 : 3;
    for (let f = 0; f < forkCount; f++) {
      const spreadSign = f === 0 ? -1 : f === 1 ? 1 : next() < 0.5 ? -1 : 1;
      const forkAngle = endAngle + spreadSign * (0.22 + next() * 0.38) + (f === 0 ? 0.06 : -0.04);
      const startFrac = f === 0 ? 0.96 : 0.55 + next() * 0.38;
      const inv = 1 - startFrac;
      const sx = inv * inv * x0 + 2 * inv * startFrac * cx + startFrac * startFrac * x1;
      const sy = inv * inv * y0 + 2 * inv * startFrac * cy + startFrac * startFrac * y1;
      const sr = r0 + (r1 - r0) * startFrac;
      grow(idx, sx, sy, forkAngle, len * (0.64 + next() * 0.18), sr * 0.88, depth + 1, maxDepth);
    }
  };

  for (const root of roots) {
    grow(-1, root.x, root.y, root.angle, root.len, root.radius, 0, root.maxDepth);
  }
  return { segments, blossoms };
}

const FOREGROUND_TREE = buildBranchTree(9021, [
  { x: -70, y: 155, angle: 0.08, len: 290, radius: 28, maxDepth: 3 },
  { x: -50, y: 235, angle: 0.24, len: 235, radius: 19, maxDepth: 3 },
  { x: WIDTH + 60, y: 175, angle: Math.PI - 0.14, len: 270, radius: 23, maxDepth: 3 },
]);

const MIDGROUND_TREE = buildBranchTree(4411, [
  { x: -40, y: 390, angle: -0.08, len: 210, radius: 16, maxDepth: 2 },
  { x: WIDTH + 40, y: 330, angle: Math.PI + 0.1, len: 220, radius: 15, maxDepth: 2 },
]);

function drawTaperedBranch(
  cx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  cxp: number,
  cyp: number,
  x1: number,
  y1: number,
  r0: number,
  r1: number,
  atmospheric: boolean,
): void {
  const steps = 6;
  const leftX: number[] = [];
  const leftY: number[] = [];
  const rightX: number[] = [];
  const rightY: number[] = [];
  for (let i = 0; i <= steps; i++) {
    const u = i / steps;
    const inv = 1 - u;
    const px = inv * inv * x0 + 2 * inv * u * cxp + u * u * x1;
    const py = inv * inv * y0 + 2 * inv * u * cyp + u * u * y1;
    const tx = 2 * inv * (cxp - x0) + 2 * u * (x1 - cxp);
    const ty = 2 * inv * (cyp - y0) + 2 * u * (y1 - cyp);
    const len = Math.max(Math.hypot(tx, ty), 0.001);
    const nx = -ty / len;
    const ny = tx / len;
    const r = r0 + (r1 - r0) * u;
    leftX.push(px + nx * r);
    leftY.push(py + ny * r);
    rightX.push(px - nx * r);
    rightY.push(py - ny * r);
  }
  cx.beginPath();
  cx.moveTo(leftX[0], leftY[0]);
  for (let i = 1; i <= steps; i++) cx.lineTo(leftX[i], leftY[i]);
  for (let i = steps; i >= 0; i--) cx.lineTo(rightX[i], rightY[i]);
  cx.closePath();
  const grad = cx.createLinearGradient(leftX[0], leftY[0], rightX[0], rightY[0]);
  if (atmospheric) {
    grad.addColorStop(0, "#352148");
    grad.addColorStop(1, "#221433");
  } else {
    grad.addColorStop(0, "#2f1b38");
    grad.addColorStop(0.32, "#1c0f26");
    grad.addColorStop(1, "#110818");
  }
  cx.fillStyle = grad;
  cx.fill();

  if (!atmospheric && r0 > 7) {
    cx.strokeStyle = "rgba(216, 180, 232, 0.22)";
    cx.lineWidth = Math.max(1, r1 * 0.18);
    cx.beginPath();
    cx.moveTo(leftX[0], leftY[0]);
    for (let i = 1; i <= steps; i++) cx.lineTo(leftX[i], leftY[i]);
    cx.stroke();

    cx.strokeStyle = "rgba(92, 48, 86, 0.45)";
    cx.lineWidth = Math.max(0.8, r1 * 0.14);
    for (let k = 1; k < steps; k += 2) {
      const mx = (leftX[k] + rightX[k]) * 0.5;
      const my = (leftY[k] + rightY[k]) * 0.5;
      const mx2 = (leftX[k + 1] + rightX[k + 1]) * 0.5;
      const my2 = (leftY[k + 1] + rightY[k + 1]) * 0.5;
      cx.beginPath();
      cx.moveTo(mx, my);
      cx.lineTo(mx2, my2);
      cx.stroke();
    }
  }
}

function drawBlossom(cx: CanvasRenderingContext2D, x: number, y: number, b: NodeBlossom, pulse: number, atmospheric: boolean): void {
  cx.save();
  cx.translate(x, y);
  cx.rotate(b.rot);
  const r = b.r * pulse;
  if (b.layer === 0) {
    const halo = cx.createRadialGradient(0, 0, r * 0.12, 0, 0, r * 1.45);
    halo.addColorStop(0, atmospheric ? "rgba(186, 98, 146, 0.42)" : "rgba(198, 86, 134, 0.52)");
    halo.addColorStop(0.6, atmospheric ? "rgba(148, 72, 122, 0.18)" : "rgba(156, 58, 108, 0.24)");
    halo.addColorStop(1, "rgba(156, 58, 108, 0)");
    cx.fillStyle = halo;
    cx.beginPath();
    cx.arc(0, 0, r * 1.45, 0, Math.PI * 2);
    cx.fill();
    cx.restore();
    return;
  }
  if (b.bud) {
    cx.fillStyle = "#f472b6";
    cx.globalAlpha = atmospheric ? 0.55 : 0.88;
    cx.beginPath();
    cx.ellipse(0, 0, r * 0.34, r * 0.62, 0, 0, Math.PI * 2);
    cx.fill();
    cx.fillStyle = "#ffe4ef";
    cx.beginPath();
    cx.ellipse(-r * 0.08, -r * 0.16, r * 0.16, r * 0.28, 0, 0, Math.PI * 2);
    cx.fill();
    cx.restore();
    return;
  }
  const baseAlpha = atmospheric ? 0.56 : b.layer === 2 ? 0.94 : 0.84;
  for (let p = 0; p < 5; p++) {
    cx.save();
    cx.rotate((p * Math.PI * 2) / 5);
    const grad = cx.createRadialGradient(0, r * 0.4, r * 0.06, 0, r * 0.45, r * 0.78);
    grad.addColorStop(0, "#fff8fb");
    grad.addColorStop(0.55, b.tone);
    grad.addColorStop(1, b.layer === 2 ? "#f9a8d4" : "#ec4899");
    cx.globalAlpha = baseAlpha;
    cx.fillStyle = grad;
    cx.beginPath();
    cx.moveTo(0, 0);
    cx.bezierCurveTo(-r * 0.44, r * 0.26, -r * 0.38, r * 0.82, -r * 0.12, r * 0.95);
    cx.lineTo(0, r * 0.74);
    cx.lineTo(r * 0.12, r * 0.95);
    cx.bezierCurveTo(r * 0.38, r * 0.82, r * 0.44, r * 0.26, 0, 0);
    cx.closePath();
    cx.fill();
    if (!atmospheric && b.layer === 2) {
      cx.strokeStyle = "rgba(255, 248, 252, 0.55)";
      cx.lineWidth = 0.85;
      cx.stroke();
    }
    cx.restore();
  }
  cx.globalAlpha = baseAlpha;
  cx.fillStyle = "#be185d";
  cx.beginPath();
  cx.arc(0, 0, r * 0.15, 0, Math.PI * 2);
  cx.fill();
  cx.fillStyle = "#fef08a";
  cx.beginPath();
  cx.arc(0, 0, r * 0.075, 0, Math.PI * 2);
  cx.fill();
  cx.restore();
}

function renderBranchTree(cx: CanvasRenderingContext2D, tree: BranchTree, t: number, atmospheric: boolean): void {
  const count = tree.segments.length;
  const dxArr = new Float64Array(count);
  const dyArr = new Float64Array(count);
  const exArr = new Float64Array(count);
  const eyArr = new Float64Array(count);
  const cxArr = new Float64Array(count);
  const cyArr = new Float64Array(count);
  const sxArr = new Float64Array(count);
  const syArr = new Float64Array(count);

  for (let i = 0; i < count; i++) {
    const seg = tree.segments[i];
    const pDx = seg.parentIndex >= 0 ? dxArr[seg.parentIndex] : 0;
    const pDy = seg.parentIndex >= 0 ? dyArr[seg.parentIndex] : 0;
    const localRot = Math.sin(t * (1.35 + seg.depth * 0.45) + seg.swayPhase) * seg.swayAmp;
    const cosR = Math.cos(localRot);
    const sinR = Math.sin(localRot);
    const sx = seg.x0 + pDx;
    const sy = seg.y0 + pDy;
    const rcx = seg.cx - seg.x0;
    const rcy = seg.cy - seg.y0;
    const rex = seg.x1 - seg.x0;
    const rey = seg.y1 - seg.y0;
    const acx = sx + rcx * cosR - rcy * sinR;
    const acy = sy + rcx * sinR + rcy * cosR;
    const aex = sx + rex * cosR - rey * sinR;
    const aey = sy + rex * sinR + rey * cosR;
    sxArr[i] = sx;
    syArr[i] = sy;
    cxArr[i] = acx;
    cyArr[i] = acy;
    exArr[i] = aex;
    eyArr[i] = aey;
    dxArr[i] = aex - seg.x1;
    dyArr[i] = aey - seg.y1;
  }

  for (let i = 0; i < tree.blossoms.length; i++) {
    const b = tree.blossoms[i];
    if (b.layer !== 0) continue;
    const s = b.segIndex;
    const u = b.tAlong;
    const inv = 1 - u;
    const bx = inv * inv * sxArr[s] + 2 * inv * u * cxArr[s] + u * u * exArr[s] + b.ox;
    const by = inv * inv * syArr[s] + 2 * inv * u * cyArr[s] + u * u * eyArr[s] + b.oy;
    drawBlossom(cx, bx, by, b, 1 + Math.sin(t * 2.1 + i * 0.4) * 0.03, atmospheric);
  }

  for (let i = 0; i < count; i++) {
    const seg = tree.segments[i];
    drawTaperedBranch(cx, sxArr[i], syArr[i], cxArr[i], cyArr[i], exArr[i], eyArr[i], seg.r0, seg.r1, atmospheric);
  }

  for (let layer = 1; layer <= 2; layer++) {
    for (let i = 0; i < tree.blossoms.length; i++) {
      const b = tree.blossoms[i];
      if (b.layer !== layer) continue;
      const s = b.segIndex;
      const u = b.tAlong;
      const inv = 1 - u;
      const bx = inv * inv * sxArr[s] + 2 * inv * u * cxArr[s] + u * u * exArr[s] + b.ox;
      const by = inv * inv * syArr[s] + 2 * inv * u * cyArr[s] + u * u * eyArr[s] + b.oy;
      const flutter = 1 + Math.sin(t * 2.3 + i * 0.37) * 0.04;
      drawBlossom(cx, bx, by, b, flutter, atmospheric);
    }
  }
  cx.globalAlpha = 1;
}

function drawEntasisPillar(
  cx: CanvasRenderingContext2D,
  topX: number,
  topY: number,
  botX: number,
  botY: number,
  rTop: number,
  rBot: number,
  lanternX: number,
  lanternY: number,
  flicker: number,
): void {
  const steps = 10;
  const lx: number[] = [];
  const ly: number[] = [];
  const rx: number[] = [];
  const ry: number[] = [];
  for (let i = 0; i <= steps; i++) {
    const u = i / steps;
    const x = topX + (botX - topX) * u;
    const y = topY + (botY - topY) * u;
    const entasis = Math.sin(u * Math.PI) * 2.4;
    const r = rTop + (rBot - rTop) * u + entasis;
    lx.push(x - r);
    ly.push(y);
    rx.push(x + r);
    ry.push(y);
  }
  cx.beginPath();
  cx.moveTo(lx[0], ly[0]);
  for (let i = 1; i <= steps; i++) cx.lineTo(lx[i], ly[i]);
  for (let i = steps; i >= 0; i--) cx.lineTo(rx[i], ry[i]);
  cx.closePath();

  const lacquer = cx.createLinearGradient(topX - rBot, 0, topX + rBot, 0);
  lacquer.addColorStop(0, "#350d18");
  lacquer.addColorStop(0.32, "#6a1826");
  lacquer.addColorStop(0.72, "#4c1220");
  lacquer.addColorStop(1, "#290913");
  cx.fillStyle = lacquer;
  cx.fill();

  cx.save();
  cx.clip();
  const lGlow = cx.createRadialGradient(lanternX, lanternY, 16, lanternX, lanternY, 340);
  lGlow.addColorStop(0, `rgba(254, 215, 130, ${(0.52 * flicker).toFixed(3)})`);
  lGlow.addColorStop(0.45, `rgba(245, 158, 11, ${(0.22 * flicker).toFixed(3)})`);
  lGlow.addColorStop(1, "rgba(245, 158, 11, 0)");
  cx.fillStyle = lGlow;
  cx.fillRect(topX - 60, topY, 120, botY - topY);

  const rimGrad = cx.createLinearGradient(rx[0] - 8, topY, rx[0], topY);
  rimGrad.addColorStop(0, "rgba(219, 234, 254, 0)");
  rimGrad.addColorStop(1, "rgba(226, 238, 255, 0.34)");
  cx.fillStyle = rimGrad;
  cx.fillRect(topX - 4, topY, rBot + 16, botY - topY);
  cx.restore();

  cx.fillStyle = "#140d1d";
  cx.beginPath();
  cx.moveTo(botX - rBot * 1.45, botY - 58);
  cx.lineTo(botX + rBot * 1.45, botY - 58);
  cx.lineTo(botX + rBot * 1.65, botY + 14);
  cx.lineTo(botX - rBot * 1.65, botY + 14);
  cx.closePath();
  cx.fill();

  cx.fillStyle = "rgba(8, 4, 14, 0.62)";
  cx.fillRect(topX - rTop - 5, topY + 62, (rTop + 5) * 2, 12);
}

function drawToriiAndLantern(cx: CanvasRenderingContext2D, t: number): void {
  const flicker = 0.92 + Math.sin(t * 7.3) * 0.045 + Math.sin(t * 13.1 + 1.4) * 0.035;
  const centerX = 1312;
  const topY = 552;
  const botY = 1074;
  const lx = 1038;
  const ly = 790;

  drawEntasisPillar(cx, centerX - 122, topY + 12, centerX - 144, botY, 15, 22, lx, ly + 22, flicker);
  drawEntasisPillar(cx, centerX + 122, topY + 12, centerX + 144, botY, 15, 22, lx, ly + 22, flicker);

  const drawDaiwa = (x: number) => {
    cx.fillStyle = "#140a1a";
    cx.fillRect(x - 22, topY + 12, 44, 14);
    cx.fillStyle = "rgba(255, 232, 240, 0.16)";
    cx.fillRect(x - 20, topY + 12, 40, 2);
  };
  drawDaiwa(centerX - 122);
  drawDaiwa(centerX + 122);

  cx.save();
  cx.beginPath();
  cx.moveTo(centerX - 208, topY + 78);
  cx.lineTo(centerX + 208, topY + 78);
  cx.lineTo(centerX + 202, topY + 102);
  cx.lineTo(centerX - 202, topY + 102);
  cx.closePath();
  const nukiGrad = cx.createLinearGradient(0, topY + 78, 0, topY + 102);
  nukiGrad.addColorStop(0, "#681928");
  nukiGrad.addColorStop(0.55, "#4c111e");
  nukiGrad.addColorStop(1, "#2a0913");
  cx.fillStyle = nukiGrad;
  cx.fill();
  cx.clip();
  const nukiSpill = cx.createRadialGradient(lx, ly + 22, 10, lx, ly + 22, 390);
  nukiSpill.addColorStop(0, `rgba(254, 215, 130, ${(0.45 * flicker).toFixed(3)})`);
  nukiSpill.addColorStop(1, "rgba(251, 146, 60, 0)");
  cx.fillStyle = nukiSpill;
  cx.fillRect(centerX - 210, topY + 74, 420, 34);
  cx.restore();

  cx.fillStyle = "#160a1c";
  cx.fillRect(centerX - 144, topY + 73, 44, 7);
  cx.fillRect(centerX + 100, topY + 73, 44, 7);
  cx.fillStyle = "rgba(8, 3, 12, 0.55)";
  cx.fillRect(centerX - 140, topY + 78, 36, 24);
  cx.fillRect(centerX + 104, topY + 78, 36, 24);

  cx.fillStyle = "#1d0c1c";
  cx.fillRect(centerX - 19, topY + 20, 38, 66);
  cx.strokeStyle = "rgba(245, 200, 112, 0.55)";
  cx.lineWidth = 2;
  cx.strokeRect(centerX - 15, topY + 25, 30, 56);
  cx.fillStyle = "rgba(245, 208, 125, 0.45)";
  cx.fillRect(centerX - 3, topY + 34, 6, 38);

  cx.beginPath();
  cx.moveTo(centerX - 246, topY + 18);
  cx.quadraticCurveTo(centerX, topY + 38, centerX + 246, topY + 18);
  cx.lineTo(centerX + 236, topY + 34);
  cx.quadraticCurveTo(centerX, topY + 52, centerX - 236, topY + 34);
  cx.closePath();
  cx.fillStyle = "#48101c";
  cx.fill();

  cx.beginPath();
  cx.moveTo(centerX - 278, topY - 12);
  cx.quadraticCurveTo(centerX, topY + 18, centerX + 278, topY - 12);
  cx.lineTo(centerX + 254, topY + 20);
  cx.quadraticCurveTo(centerX, topY + 42, centerX - 254, topY + 20);
  cx.closePath();
  const kasagiGrad = cx.createLinearGradient(0, topY - 14, 0, topY + 36);
  kasagiGrad.addColorStop(0, "#1c1229");
  kasagiGrad.addColorStop(0.45, "#2b1224");
  kasagiGrad.addColorStop(1, "#5c1724");
  cx.fillStyle = kasagiGrad;
  cx.fill();

  cx.strokeStyle = "rgba(226, 238, 255, 0.52)";
  cx.lineWidth = 2.4;
  cx.beginPath();
  cx.moveTo(centerX - 276, topY - 11);
  cx.quadraticCurveTo(centerX, topY + 18, centerX + 276, topY - 11);
  cx.stroke();

  const lanternAura = cx.createRadialGradient(lx, ly + 20, 6, lx, ly + 20, 220);
  lanternAura.addColorStop(0, `rgba(254, 240, 158, ${(0.55 * flicker).toFixed(3)})`);
  lanternAura.addColorStop(0.28, `rgba(251, 191, 36, ${(0.22 * flicker).toFixed(3)})`);
  lanternAura.addColorStop(0.62, `rgba(249, 115, 22, ${(0.07 * flicker).toFixed(3)})`);
  lanternAura.addColorStop(1, "rgba(249, 115, 22, 0)");
  cx.fillStyle = lanternAura;
  cx.beginPath();
  cx.arc(lx, ly + 20, 220, 0, Math.PI * 2);
  cx.fill();

  cx.fillStyle = "#191226";
  cx.fillRect(lx - 34, ly + 236, 68, 52);
  cx.beginPath();
  cx.moveTo(lx - 15, ly + 56);
  cx.lineTo(lx + 15, ly + 56);
  cx.lineTo(lx + 21, ly + 238);
  cx.lineTo(lx - 21, ly + 238);
  cx.closePath();
  cx.fill();
  cx.fillRect(lx - 36, ly + 44, 72, 14);
  cx.fillRect(lx - 28, ly - 2, 56, 48);

  cx.beginPath();
  cx.moveTo(lx - 58, ly + 2);
  cx.quadraticCurveTo(lx - 18, ly - 18, lx, ly - 38);
  cx.quadraticCurveTo(lx + 18, ly - 18, lx + 58, ly + 2);
  cx.lineTo(lx + 42, ly + 8);
  cx.lineTo(lx - 42, ly + 8);
  cx.closePath();
  cx.fill();

  cx.beginPath();
  cx.moveTo(lx, ly - 52);
  cx.quadraticCurveTo(lx + 9, ly - 40, lx + 6, ly - 32);
  cx.lineTo(lx - 6, ly - 32);
  cx.quadraticCurveTo(lx - 9, ly - 40, lx, ly - 52);
  cx.closePath();
  cx.fill();

  cx.strokeStyle = "rgba(226, 238, 255, 0.36)";
  cx.lineWidth = 1.8;
  cx.beginPath();
  cx.moveTo(lx + 2, ly - 36);
  cx.quadraticCurveTo(lx + 20, ly - 16, lx + 56, ly + 1);
  cx.stroke();

  const windowGrad = cx.createRadialGradient(lx, ly + 24, 2, lx, ly + 22, 22);
  windowGrad.addColorStop(0, "#fffef0");
  windowGrad.addColorStop(0.5, "#fef08a");
  windowGrad.addColorStop(1, "#f59e0b");
  cx.fillStyle = windowGrad;
  cx.fillRect(lx - 16, ly + 8, 32, 30);

  cx.fillStyle = "#221428";
  cx.fillRect(lx - 2, ly + 8, 4, 30);
  cx.fillRect(lx - 16, ly + 21, 32, 3);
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
        sky.addColorStop(0, "#080c1f");
        sky.addColorStop(0.32, "#191838");
        sky.addColorStop(0.62, "#512654");
        sky.addColorStop(0.84, "#9d466a");
        sky.addColorStop(1, "#e79b80");
        cx.fillStyle = sky;
        cx.fillRect(0, 0, w, h);

        for (let i = 0; i < STARS.length; i++) {
          const st = STARS[i];
          const tw = 0.65 + 0.35 * Math.sin(t * 2.4 + st.phase);
          cx.globalAlpha = st.alpha * tw;
          cx.fillStyle = i % 5 === 0 ? "#fde68a" : "#e0f2fe";
          cx.beginPath();
          cx.arc(st.x, st.y, st.r, 0, Math.PI * 2);
          cx.fill();
        }
        cx.globalAlpha = 1;

        const moonX = w * 0.72;
        const moonY = h * 0.27;
        const halo = cx.createRadialGradient(moonX, moonY, 44, moonX, moonY, 410);
        halo.addColorStop(0, "rgba(255, 246, 232, 0.52)");
        halo.addColorStop(0.32, "rgba(253, 214, 228, 0.19)");
        halo.addColorStop(0.68, "rgba(192, 132, 252, 0.06)");
        halo.addColorStop(1, "rgba(192, 132, 252, 0)");
        cx.fillStyle = halo;
        cx.fillRect(0, 0, w, h);

        const moonGrad = cx.createRadialGradient(moonX - 18, moonY - 18, 10, moonX, moonY, 76);
        moonGrad.addColorStop(0, "#fffdf8");
        moonGrad.addColorStop(0.76, "#fff2e0");
        moonGrad.addColorStop(1, "#f7d9c4");
        cx.fillStyle = moonGrad;
        cx.beginPath();
        cx.arc(moonX, moonY, 76, 0, Math.PI * 2);
        cx.fill();

        cx.save();
        cx.beginPath();
        cx.arc(moonX, moonY, 76, 0, Math.PI * 2);
        cx.clip();
        cx.fillStyle = "rgba(204, 174, 168, 0.18)";
        cx.beginPath();
        cx.arc(moonX + 18, moonY - 12, 24, 0, Math.PI * 2);
        cx.arc(moonX - 24, moonY + 18, 19, 0, Math.PI * 2);
        cx.arc(moonX + 12, moonY + 30, 14, 0, Math.PI * 2);
        cx.fill();
        cx.restore();

        const farRidge = cx.createLinearGradient(0, h * 0.5, 0, h * 0.85);
        farRidge.addColorStop(0, "#3b2758");
        farRidge.addColorStop(1, "#22163b");
        cx.fillStyle = farRidge;
        cx.beginPath();
        cx.moveTo(0, h);
        cx.lineTo(0, h * 0.65);
        cx.bezierCurveTo(w * 0.16, h * 0.55, w * 0.34, h * 0.56, w * 0.49, h * 0.63);
        cx.bezierCurveTo(w * 0.66, h * 0.52, w * 0.85, h * 0.54, w, h * 0.61);
        cx.lineTo(w, h);
        cx.closePath();
        cx.fill();

        const mistA = cx.createLinearGradient(0, h * 0.56, 0, h * 0.82);
        mistA.addColorStop(0, "rgba(249, 168, 212, 0)");
        mistA.addColorStop(0.55, "rgba(244, 164, 206, 0.14)");
        mistA.addColorStop(1, "rgba(255, 224, 236, 0.22)");
        cx.fillStyle = mistA;
        cx.fillRect(0, h * 0.56, w, h * 0.26);

        const midRidge = cx.createLinearGradient(0, h * 0.66, 0, h);
        midRidge.addColorStop(0, "#211638");
        midRidge.addColorStop(1, "#120c22");
        cx.fillStyle = midRidge;
        cx.beginPath();
        cx.moveTo(0, h);
        cx.lineTo(0, h * 0.76);
        cx.bezierCurveTo(w * 0.22, h * 0.66, w * 0.44, h * 0.7, w * 0.62, h * 0.78);
        cx.bezierCurveTo(w * 0.78, h * 0.7, w * 0.9, h * 0.71, w, h * 0.75);
        cx.lineTo(w, h);
        cx.closePath();
        cx.fill();

        renderBranchTree(cx, MIDGROUND_TREE, t, true);

        const mistB = cx.createLinearGradient(0, h * 0.72, 0, h);
        mistB.addColorStop(0, "rgba(255, 218, 234, 0)");
        mistB.addColorStop(0.5, "rgba(249, 180, 216, 0.14)");
        mistB.addColorStop(1, "rgba(255, 232, 240, 0.26)");
        cx.fillStyle = mistB;
        cx.fillRect(0, h * 0.72, w, h * 0.28);

        drawToriiAndLantern(cx, t);

        for (let band = 0; band < 3; band++) {
          const drift = Math.sin(t * (0.45 + band * 0.15) + band * 2.1) * 70;
          const by = h * (0.85 + band * 0.055);
          const mg = cx.createRadialGradient(w * 0.56 + drift, by, 60, w * 0.56 + drift, by, 620);
          mg.addColorStop(0, band === 1 ? "rgba(254, 224, 198, 0.15)" : "rgba(255, 226, 238, 0.13)");
          mg.addColorStop(1, "rgba(255, 226, 238, 0)");
          cx.fillStyle = mg;
          cx.fillRect(0, 0, w, h);
        }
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
        renderBranchTree(cx, FOREGROUND_TREE, frame() / fps, false);
      }}
    />
  );
}

function SakuraShowcase() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#080c1f" }}>
      <Effects chain={[Fx.bloom({ threshold: 0.74, intensity: 0.42, radius: 18 }), Fx.vignette({ strength: 0.36, radius: 0.62, softness: 0.42 })]}>
        <AbsoluteFill>
          <TwilightSky />
          <SakuraFall
            count={72}
            seed={101}
            speed={0.78}
            wind={0.075}
            turbulence={0.04}
            flutter={0.9}
            bokeh={1.85}
            glow={0.48}
            colors={["#fbcfe8", "#f9a8d4", "#ffe4ef"]}
          />
          <ForegroundBoughs />
          <SakuraFall
            count={160}
            seed={2026}
            speed={1.12}
            wind={0.13}
            turbulence={0.075}
            flutter={1.35}
            bokeh={1.25}
            glow={0.72}
          />
        </AbsoluteFill>
      </Effects>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="sakura" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} component={SakuraShowcase} />
));
