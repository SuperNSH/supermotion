import { mount, View } from "nsh";
import { Composition, Extrude3D, geoContours, Light, Scene3D } from "supermotion";

const ring = (west: number, south: number, size: number) => [
  [west, south],
  [west + size, south],
  [west + size, south + size],
  [west, south + size],
  [west, south],
];

const MAP = {
  type: "FeatureCollection",
  features: [
    { type: "Feature", properties: { name: "yard" }, geometry: { type: "Polygon", coordinates: [ring(10, 50, 0.002), ring(10.0005, 50.0005, 0.001)] } },
    { type: "Feature", properties: { name: "road" }, geometry: { type: "LineString", coordinates: [[10, 50], [10.002, 50.002]] } },
  ],
};

function City() {
  const blocks = geoContours(MAP, { scale: 0.02 });
  const [yard] = blocks;
  const xs = yard.contours[0].map((p) => p[0]);
  const ys = yard.contours[0].map((p) => p[1]);
  const size = [Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)];
  const metres = 6371008.8 * (Math.PI / 180) * 0.002 * 0.02;
  const want = [metres * Math.cos((50.001 * Math.PI) / 180), metres];
  const report = JSON.stringify({ count: blocks.length, name: yard.properties.name, points: yard.contours.map((c) => c.length) });
  if (report !== '{"count":1,"name":"yard","points":[4,4]}') throw new Error(report);
  if (size.some((v, i) => Math.abs(v - want[i]) > 1e-6)) throw new Error(`size ${size} want ${want}`);
  const fail = (run: () => unknown) => {
    try {
      run();
    } catch (error) {
      return (error as Error).message;
    }
    return "no error";
  };
  const bad = [
    fail(() => geoContours({ type: "Point" }, {})),
    fail(() => geoContours({ type: "Polygon", coordinates: [[[0, 0], [1, 0], [0, 0]]] }, {})),
    fail(() => geoContours(MAP, { scale: 0 })),
  ];
  if (!bad.every((message) => message.startsWith("geoContours: "))) throw new Error(bad.join(" | "));
  return (
    <View style={{ width: 200, height: 200, backgroundColor: "#000000" }}>
      <Scene3D width={200} height={200} camera={{ position: [0, 0, 10], target: [0, 0, 0], orthoHeight: 6 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Extrude3D contours={yard.contours} depth={0.5} material={{ color: "#ff0000", roughness: 0.5 }} />
      </Scene3D>
    </View>
  );
}

mount(() => <Composition id="city" width={200} height={200} fps={30} durationInFrames={1} component={City} />);
