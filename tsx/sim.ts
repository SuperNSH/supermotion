export type GridPathKey = { frame: number; position: [number, number] };

export type GridSimOptions = {
  rule: "ripple";
  width: number;
  height: number;
  stepsPerFrame?: number;
  seed?: string | number;
  start?: { image?: string; circles?: [number, number, number][] };
  obstacles?: { radius: number; path: GridPathKey[] }[];
  colors?: [string, string];
  speed?: number;
  damping?: number;
  drops?: { rate: number; strength: number };
};

export function gridSim(options: GridSimOptions): GridSimOptions & { kind: "gridSim" } {
  return { ...options, kind: "gridSim" };
}
