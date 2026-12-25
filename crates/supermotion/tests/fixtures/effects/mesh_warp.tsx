import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame, type Effect } from "supermotion";

const SIZE = { width: 400, height: 400, fps: 30, durationInFrames: 6 };

function square(left: number, top: number, side: number, color: string) {
  return <View style={{ position: "absolute", left, top, width: side, height: side, backgroundColor: color }} />;
}

function Content() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0000ff" }}>
      {square(195, 195, 10, "#ffffff")}
      {square(30, 30, 20, "#ff0000")}
      {square(340, 60, 20, "#00ff00")}
      {square(60, 340, 20, "#ffff00")}
      {square(310, 196, 8, "#ff00ff")}
    </AbsoluteFill>
  );
}

function offsets(x: number): [number, number][] {
  return Array.from({ length: 81 }, (_, index) => (index === 40 ? [x, 0] : [0, 0]));
}

function warped(chain: () => Effect[]) {
  return () => (
    <Effects chain={chain()}>
      <Content />
    </Effects>
  );
}

function Moving() {
  const frame = useCurrentFrame();
  return (
    <Effects chain={[Fx.meshWarp({ columns: 8, rows: 8, offsets: offsets(frame() * 4) })]}>
      <Content />
    </Effects>
  );
}

const warp = (x: number) => warped(() => [Fx.meshWarp({ columns: 8, rows: 8, offsets: offsets(x) })]);

mount(() => [
  <Composition id="plain" {...SIZE} component={Content} />,
  <Composition id="zero" {...SIZE} component={warp(0)} />,
  <Composition id="moved" {...SIZE} component={warp(20)} />,
  <Composition id="moving" {...SIZE} component={Moving} />,
  <Composition id="short" {...SIZE} component={warped(() => [Fx.meshWarp({ columns: 8, rows: 8, offsets: [[0, 0]] })])} />,
]);
