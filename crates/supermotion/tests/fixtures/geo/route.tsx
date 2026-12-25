import { mount } from "nsh";
import { Composition, MapRoute, parseGpx, WorldMap } from "supermotion";

type Props = { points: [number, number][] | null; ends: boolean; gpx: string | null; marker: "dot" | "plane"; progress: number; curve: "great-circle" | "arc" };

function Scene(props: Props) {
  const points = props.gpx === null ? props.points : parseGpx(props.gpx);
  return (
    <WorldMap draw={1} width={960} height={540} theme="dark">
      {points === null ? null : props.ends ? (
        <MapRoute from={points[0]} to={points[1]} progress={props.progress} color="#00ff00" width={6} marker={props.marker} />
      ) : (
        <MapRoute points={points} progress={props.progress} curve={props.curve} color="#00ff00" width={6} marker={props.marker} />
      )}
    </WorldMap>
  );
}

mount(() => (
  <Composition
    id="route"
    width={960}
    height={540}
    fps={30}
    durationInFrames={60}
    component={Scene}
    defaultProps={{ points: null, ends: false, gpx: null, marker: "dot", progress: 1, curve: "great-circle" }}
  />
));
