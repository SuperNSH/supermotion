import type { PathCurve, PathPoint } from "./path";

type Cursor = { readonly who: string; readonly text: string; at: number };

export type PathPen = {
  readonly move: (x: number, y: number, implied?: boolean) => void;
  readonly line: (x0: number, y0: number, x: number, y: number) => void;
  readonly quad: (x0: number, y0: number, cx: number, cy: number, x: number, y: number) => void;
  readonly cubic: (x0: number, y0: number, curve: PathCurve, inside?: boolean) => void;
  readonly close: (x0: number, y0: number, x: number, y: number) => void;
};

const NUMBER = /[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/y;
const SEPARATOR = /[\s,]/;
const COMMAND_LETTER = /[A-Za-z]/;
const ARITY = new Map<string, number>([
  ["M", 2],
  ["L", 2],
  ["H", 1],
  ["V", 1],
  ["C", 6],
  ["S", 4],
  ["Q", 4],
  ["T", 2],
  ["A", 7],
  ["Z", 0],
]);

function skipSeparators(cursor: Cursor): void {
  while (cursor.at < cursor.text.length && SEPARATOR.test(cursor.text[cursor.at])) cursor.at += 1;
}

function readNumber(cursor: Cursor): number {
  NUMBER.lastIndex = cursor.at;
  const match = NUMBER.exec(cursor.text);
  if (match === null) {
    throw new Error(`${cursor.who}: expected a number at ${cursor.at} in ${JSON.stringify(cursor.text)}`);
  }
  cursor.at = NUMBER.lastIndex;
  skipSeparators(cursor);
  return Number(match[0]);
}

function readFlag(cursor: Cursor): number {
  const char = cursor.text[cursor.at];
  if (char !== "0" && char !== "1") {
    throw new Error(`${cursor.who}: expected an arc flag (0 or 1) at ${cursor.at} in ${JSON.stringify(cursor.text)}`);
  }
  cursor.at += 1;
  skipSeparators(cursor);
  return char === "1" ? 1 : 0;
}

export function lineCurve(x1: number, y1: number, x2: number, y2: number): PathCurve {
  return [x1 + (x2 - x1) / 3, y1 + (y2 - y1) / 3, x1 + (2 * (x2 - x1)) / 3, y1 + (2 * (y2 - y1)) / 3, x2, y2];
}

function arcCurves(
  x1: number,
  y1: number,
  radiusX: number,
  radiusY: number,
  angle: number,
  largeArc: number,
  sweep: number,
  x2: number,
  y2: number,
): PathCurve[] {
  if (x1 === x2 && y1 === y2) return [];
  let rx = Math.abs(radiusX);
  let ry = Math.abs(radiusY);
  if (rx === 0 || ry === 0) return [lineCurve(x1, y1, x2, y2)];
  const phi = (angle * Math.PI) / 180;
  const cosPhi = Math.cos(phi);
  const sinPhi = Math.sin(phi);
  const halfDx = (x1 - x2) / 2;
  const halfDy = (y1 - y2) / 2;
  const x1p = cosPhi * halfDx + sinPhi * halfDy;
  const y1p = -sinPhi * halfDx + cosPhi * halfDy;
  const lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
  if (lambda > 1) {
    rx *= Math.sqrt(lambda);
    ry *= Math.sqrt(lambda);
  }
  const rx2 = rx * rx;
  const ry2 = ry * ry;
  const numerator = rx2 * ry2 - rx2 * y1p * y1p - ry2 * x1p * x1p;
  const denominator = rx2 * y1p * y1p + ry2 * x1p * x1p;
  let factor = denominator === 0 ? 0 : Math.sqrt(Math.max(0, numerator / denominator));
  if (largeArc === sweep) factor = -factor;
  const cxp = (factor * rx * y1p) / ry;
  const cyp = (-factor * ry * x1p) / rx;
  const cx = cosPhi * cxp - sinPhi * cyp + (x1 + x2) / 2;
  const cy = sinPhi * cxp + cosPhi * cyp + (y1 + y2) / 2;
  const ux = (x1p - cxp) / rx;
  const uy = (y1p - cyp) / ry;
  const vx = (-x1p - cxp) / rx;
  const vy = (-y1p - cyp) / ry;
  const start = Math.atan2(uy, ux);
  let sweepAngle = Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
  if (sweep === 0 && sweepAngle > 0) sweepAngle -= 2 * Math.PI;
  if (sweep === 1 && sweepAngle < 0) sweepAngle += 2 * Math.PI;
  const count = Math.max(1, Math.ceil(Math.abs(sweepAngle) / (Math.PI / 2)));
  const step = sweepAngle / count;
  const alpha = (4 / 3) * Math.tan(step / 4);
  const toPlane = (px: number, py: number): [number, number] => [
    cx + cosPhi * px - sinPhi * py,
    cy + sinPhi * px + cosPhi * py,
  ];
  const curves: PathCurve[] = [];
  for (let i = 0; i < count; i++) {
    const a = start + i * step;
    const b = a + step;
    const cosA = Math.cos(a);
    const sinA = Math.sin(a);
    const cosB = Math.cos(b);
    const sinB = Math.sin(b);
    const [c1x, c1y] = toPlane(rx * cosA - alpha * rx * sinA, ry * sinA + alpha * ry * cosA);
    const [c2x, c2y] = toPlane(rx * cosB + alpha * rx * sinB, ry * sinB - alpha * ry * cosB);
    const [ex, ey] = i === count - 1 ? [x2, y2] : toPlane(rx * cosB, ry * sinB);
    curves.push([c1x, c1y, c2x, c2y, ex, ey]);
  }
  return curves;
}

export function walkPath(who: string, text: string, pen: PathPen): void {
  const cursor: Cursor = { who, text, at: 0 };
  let start: PathPoint | null = null;
  let open = false;
  let x = 0;
  let y = 0;
  let command = "";
  let cubicControl: PathPoint | null = null;
  let quadControl: PathPoint | null = null;

  const drawTo = (ex: number, ey: number, draw: () => void): void => {
    if (!open) {
      pen.move(x, y, true);
      open = true;
    }
    draw();
    x = ex;
    y = ey;
  };
  const lineTo = (ex: number, ey: number): void => drawTo(ex, ey, () => pen.line(x, y, ex, ey));
  const quadTo = (cx: number, cy: number, ex: number, ey: number): void => drawTo(ex, ey, () => pen.quad(x, y, cx, cy, ex, ey));
  const cubicTo = (curve: PathCurve, inside = false): void => drawTo(curve[4], curve[5], () => pen.cubic(x, y, curve, inside));

  skipSeparators(cursor);
  while (cursor.at < text.length) {
    if (COMMAND_LETTER.test(text[cursor.at])) {
      const letter = text[cursor.at];
      if (!ARITY.has(letter.toUpperCase())) {
        throw new Error(`${who}: unknown command "${letter}" at ${cursor.at} in ${JSON.stringify(text)}`);
      }
      command = letter;
      cursor.at += 1;
      skipSeparators(cursor);
    } else if (command === "" || command.toUpperCase() === "Z") {
      throw new Error(`${who}: expected a command letter at ${cursor.at} in ${JSON.stringify(text)}`);
    }
    const upper = command.toUpperCase();
    if (start === null && upper !== "M") {
      throw new Error(`${who}: the path must start with M, not ${command}, in ${JSON.stringify(text)}`);
    }
    const relative = command !== upper;
    const args: number[] = [];
    const arity = ARITY.get(upper) ?? 0;
    for (let i = 0; i < arity; i++) {
      args.push(upper === "A" && (i === 3 || i === 4) ? readFlag(cursor) : readNumber(cursor));
    }
    const ox = relative ? x : 0;
    const oy = relative ? y : 0;
    const previousCubic: PathPoint | null = cubicControl;
    const previousQuad: PathPoint | null = quadControl;
    cubicControl = null;
    quadControl = null;
    switch (upper) {
      case "M":
        x = ox + args[0];
        y = oy + args[1];
        start = { x, y };
        pen.move(x, y);
        open = true;
        command = relative ? "l" : "L";
        break;
      case "L":
        lineTo(ox + args[0], oy + args[1]);
        break;
      case "H":
        lineTo(ox + args[0], y);
        break;
      case "V":
        lineTo(x, oy + args[0]);
        break;
      case "C":
        cubicControl = { x: ox + args[2], y: oy + args[3] };
        cubicTo([ox + args[0], oy + args[1], cubicControl.x, cubicControl.y, ox + args[4], oy + args[5]]);
        break;
      case "S": {
        const c1x: number = previousCubic === null ? x : 2 * x - previousCubic.x;
        const c1y: number = previousCubic === null ? y : 2 * y - previousCubic.y;
        cubicControl = { x: ox + args[0], y: oy + args[1] };
        cubicTo([c1x, c1y, cubicControl.x, cubicControl.y, ox + args[2], oy + args[3]]);
        break;
      }
      case "Q":
        quadControl = { x: ox + args[0], y: oy + args[1] };
        quadTo(quadControl.x, quadControl.y, ox + args[2], oy + args[3]);
        break;
      case "T": {
        const cx: number = previousQuad === null ? x : 2 * x - previousQuad.x;
        const cy: number = previousQuad === null ? y : 2 * y - previousQuad.y;
        quadControl = { x: cx, y: cy };
        quadTo(cx, cy, ox + args[0], oy + args[1]);
        break;
      }
      case "A":
        arcCurves(x, y, args[0], args[1], args[2], args[3], args[4], ox + args[5], oy + args[6]).forEach(
          (curve, index, curves) => cubicTo(curve, index < curves.length - 1),
        );
        break;
      case "Z":
        if (open && start !== null) {
          pen.close(x, y, start.x, start.y);
          x = start.x;
          y = start.y;
          open = false;
        }
        break;
    }
  }
}
