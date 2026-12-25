import { mount, View } from "nsh";
import { AbsoluteFill, AngleMarker, AreaBetween, Composition, ImplicitPlot, PlaneTransform } from "supermotion";

type Props = {
  kind: string;
  progress: number | null;
  rule: "left" | "right";
  angle: number;
  rays: boolean;
};

const RED = { categorical: ["#ff0000", "#00ff00", "#0000ff"] };

function Scene(props: Props) {
  const progress = () => props.progress ?? undefined;
  const box = { width: 640, height: 360 };
  const turn = (props.angle * Math.PI) / 180;
  switch (props.kind) {
    case "circle":
      return <ImplicitPlot {...box} fn={(x: number, y: number) => x * x + y * y - 9} color="#ff0000" grid={false} progress={progress()} />;
    case "pole":
      return <ImplicitPlot {...box} fn={(x: number) => 1 / x} x={[-4.7, 5]} color="#ff0000" grid={false} cells={33} progress={progress()} />;
    case "levels":
      return <ImplicitPlot {...box} fn={(x: number, y: number) => x * x + y * y} levels={[1, 4, 9]} theme={RED} progress={progress()} />;
    case "between":
      return <AreaBetween {...box} fn={() => 2} baseline={() => -1} interval={[-1, 1]} x={[-2, 2]} y={[-2, 4]} color="#ff0000" grid={false} progress={progress()} />;
    case "bars":
      return <AreaBetween {...box} fn={(x: number) => x} x={[0, 2]} y={[0, 2]} bars={2} rule={props.rule} color="#ff0000" grid={false} progress={progress()} />;
    case "angle":
      return (
        <AngleMarker
          {...box}
          vertex={[100, 300]}
          from={[400, 300]}
          to={[100 + 250 * Math.cos(turn), 300 - 250 * Math.sin(turn)]}
          radius={60}
          rays={props.rays}
          label=""
          color="#ff0000"
          progress={progress()}
        />
      );
    case "plane":
      return <PlaneTransform {...box} matrix={[[0, -1], [1, 0]]} extent={2} theme={RED} progress={progress()} />;
    case "all":
      return (
        <AbsoluteFill>
          <ImplicitPlot width={320} height={180} fn={(x: number, y: number) => x * x + y * y - 9} progress={progress()} />
          <View style={{ position: "absolute", left: 320, top: 0 }}>
            <AreaBetween width={320} height={180} fn={(x: number) => Math.sin(x)} bars={12} progress={progress()} />
          </View>
          <View style={{ position: "absolute", left: 0, top: 180 }}>
            <AngleMarker width={320} height={180} vertex={[60, 150]} from={[260, 150]} to={[180, 30]} progress={progress()} />
          </View>
          <View style={{ position: "absolute", left: 320, top: 180 }}>
            <PlaneTransform width={320} height={180} matrix={[[1, 1], [0, 1]]} vectors={[{ x: 1, y: 2, label: "v" }]} progress={progress()} />
          </View>
        </AbsoluteFill>
      );
    case "dense":
      return (
        <ImplicitPlot
          {...box}
          fn={(x: number, y: number) => x * x + y * y - 9}
          levels={Array.from({ length: 32 }, (_, index) => index - 8)}
          cells={512}
          progress={progress()}
        />
      );
    case "asymptote":
      return <AreaBetween {...box} fn={(x: number) => 1 / (x - 0.013)} x={[-4, 5]} y={[-3, 3]} samples={21} color="#ff0000" grid={false} progress={progress()} />;
    case "asymptote-below":
      return <AreaBetween {...box} fn={() => 0} baseline={(x: number) => 1 / (x - 0.013)} x={[-4, 5]} y={[-3, 3]} samples={21} color="#ff0000" grid={false} progress={progress()} />;
    case "bad-levels":
      return <ImplicitPlot fn={() => 0} levels={[]} />;
    case "bad-interval":
      return <AreaBetween fn={(x: number) => x} interval={[2, 1]} />;
    case "bad-angle":
      return <AngleMarker vertex={[10, 10]} from={[10, 10]} to={[20, 20]} />;
    case "bad-matrix":
      return <PlaneTransform matrix={[[1, 0]] as unknown as [[number, number], [number, number]]} />;
    default:
      return null;
  }
}

mount(() => (
  <Composition
    id="maths"
    width={640}
    height={360}
    fps={30}
    durationInFrames={60}
    component={Scene}
    defaultProps={{ kind: "circle", progress: 1, rule: "left", angle: 90, rays: true }}
  />
));
