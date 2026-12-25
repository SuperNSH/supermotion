export type GridPathKey = { frame: number; position: [number, number] };

export type GridSimOptions = {
  rule: "ripple" | "life" | "reaction-diffusion";
  width: number;
  height: number;
  stepsPerFrame?: number;
  seed?: string | number;
  start?: { image?: string; circles?: [number, number, number][]; density?: number };
  obstacles?: { radius: number; path: GridPathKey[] }[];
  colors?: [string, string];
  speed?: number;
  damping?: number;
  drops?: { rate: number; strength: number };
  birth?: number[];
  survive?: number[];
  wrap?: boolean;
  feed?: number;
  kill?: number;
};

export function gridSim(options: GridSimOptions): GridSimOptions & { kind: "gridSim" } {
  return { ...options, kind: "gridSim" };
}
