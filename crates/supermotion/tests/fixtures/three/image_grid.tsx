import { mount, View } from "nsh";
import { cancelRender, Composition, gridSample, Mesh, Scene3D, Surface3D, useImageGrid, voxelInstances } from "supermotion";

const flat = { unlit: true, color: "#ffffff", doubleSided: true };
const camera = { position: [0, 8, 0], target: [0, 0, 0], up: [0, 0, -1], orthoHeight: 2 } as const;

const same = (got: unknown, want: unknown, what: string) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(`${what}: ${JSON.stringify(got)} is not ${JSON.stringify(want)}`);
};

const refusal = (run: () => unknown) => {
  try {
    run();
  } catch (error) {
    return (error as Error).message;
  }
  return "no error";
};

function Blocks() {
  const grid = useImageGrid("quarters.png", { columns: 2, rows: 2 });
  const clear = useImageGrid("clear.png", { columns: 4, rows: 1 });
  const check = () => {
    const g = grid();
    const c = clear();
    if (g.values.length === 0 || c.values.length === 0) return;
    const round = (values: readonly number[]) => values.map((v) => Math.round(v * 1e6) / 1e6);
    same([g.columns, g.rows, g.colors], [2, 2, ["#800000", "#00ff00", "#0000ff", "#ffffff"]], "grid");
    same(round(g.values), round([(0.2126 * 128) / 255, 0.7152, 0.0722, 1]), "values");
    same([c.values, c.colors], [[1, 1, 0, 0], ["#ffffff", "#ffffff", "#00000000", "#00000000"]], "clear");
    const [a, b, d, e] = g.values as [number, number, number, number];
    same(round([gridSample(g, 0, 0), gridSample(g, 1, 0), gridSample(g, 0, 1), gridSample(g, 0.5, 0.5), gridSample(g, -1, 2)]), round([a, b, d, (a + b + d + e) / 4, d]), "gridSample");
    const tall = voxelInstances(g, { height: 5 });
    same([tall.colors, tall.matrices.length], [g.colors, 4], "voxels");
    same(tall.matrices[1], [1, 0, 0, 0, 0, 1 + b * 4, 0, 0, 0, 0, 1, 0, 0.5, (1 + b * 4) / 2, -0.5, 1], "block");
    same(voxelInstances(c).matrices.length, 2, "see-through cells");
    const bad = [
      refusal(() => useImageGrid("quarters.png", { columns: 0, rows: 2 })),
      refusal(() => voxelInstances(g, { height: 0.5 })),
      refusal(() => voxelInstances({ columns: 101, rows: 100, values: new Array(10100).fill(1), colors: new Array(10100).fill("#ffffff") })),
    ];
    same(bad.map((message) => message.split(":")[0]), ["useImageGrid", "voxelInstances", "voxelInstances"], "errors");
  };
  return (
    <View
      style={(() => {
        try {
          check();
        } catch (error) {
          cancelRender((error as Error).message);
        }
        return { width: 96, height: 96 };
      })()}
    >
      <Scene3D width={96} height={96} background="#000000" camera={camera} toneMapping="linear">
        <Mesh geometry="box" args={[0.9, 1, 0.9]} instances={voxelInstances(grid())} material={flat} />
      </Scene3D>
    </View>
  );
}

function Terrain() {
  const grid = useImageGrid("quarters.png", { columns: 2, rows: 2 });
  return (
    <Scene3D width={96} height={96} background="#000000" camera={{ position: [0, 0, 5], target: [0, 0, 0], orthoHeight: 2 }}>
      <Surface3D fn={(u, v) => [u * 1.6 - 0.8, v * (0.1 + gridSample(grid(), u, 0)) - 0.5, 0]} steps={8} material={flat} />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="blocks" width={96} height={96} fps={30} durationInFrames={3} component={Blocks} />
    <Composition id="terrain" width={96} height={96} fps={30} durationInFrames={1} component={Terrain} />
  </>
));
