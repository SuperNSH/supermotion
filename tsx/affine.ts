import type { AffineMatrix, PathPoint } from "./path";

export const IDENTITY: AffineMatrix = [1, 0, 0, 1, 0, 0];

export function multiply(first: AffineMatrix, second: AffineMatrix): AffineMatrix {
  const [a1, b1, c1, d1, e1, f1] = first;
  const [a2, b2, c2, d2, e2, f2] = second;
  return [
    a1 * a2 + c1 * b2,
    b1 * a2 + d1 * b2,
    a1 * c2 + c1 * d2,
    b1 * c2 + d1 * d2,
    a1 * e2 + c1 * f2 + e1,
    b1 * e2 + d1 * f2 + f1,
  ];
}

export function determinant(matrix: AffineMatrix): number {
  return matrix[0] * matrix[3] - matrix[1] * matrix[2];
}

export function mapped(matrix: AffineMatrix, x: number, y: number): PathPoint {
  return { x: matrix[0] * x + matrix[2] * y + matrix[4], y: matrix[1] * x + matrix[3] * y + matrix[5] };
}

export function inverse(matrix: AffineMatrix): AffineMatrix | null {
  const [a, b, c, d, e, f] = matrix;
  const scale = determinant(matrix);
  if (scale === 0) return null;
  return [d / scale, -b / scale, -c / scale, a / scale, (c * f - d * e) / scale, (b * e - a * f) / scale];
}

export function keepsCircles(matrix: AffineMatrix): boolean {
  const [a, b, c, d] = matrix;
  const slack = 1e-6 * Math.max(Math.hypot(a, b), Math.hypot(c, d));
  return Math.abs(a * c + b * d) <= slack * slack * 1e6 && Math.abs(Math.hypot(a, b) - Math.hypot(c, d)) <= slack;
}
