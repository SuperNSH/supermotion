function channel(value: number): number {
  const share = value / 255;
  return share <= 0.04045 ? share / 12.92 : ((share + 0.055) / 1.055) ** 2.4;
}

function rgb(color: string, over = "#000000"): number[] {
  const byte = (text: string, at: number) => parseInt(text.slice(at, at + 2), 16);
  const alpha = color.length === 9 ? byte(color, 7) / 255 : 1;
  return [1, 3, 5].map((at) => byte(color, at) * alpha + byte(over, at) * (1 - alpha));
}

export function contrast(ink: string, surface: string, under = "#000000"): number {
  const luminance = (parts: number[]) => 0.2126 * channel(parts[0]) + 0.7152 * channel(parts[1]) + 0.0722 * channel(parts[2]);
  const [high, low] = [luminance(rgb(ink)), luminance(rgb(surface, under))].sort((a, b) => b - a);
  return (high + 0.05) / (low + 0.05);
}
