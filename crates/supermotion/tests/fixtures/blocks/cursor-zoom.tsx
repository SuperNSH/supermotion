import { mount, View } from "nsh";
import { Composition, cursorZoom, useCurrentFrame, type CursorPoint } from "supermotion";

const PATH: CursorPoint[] = [
  { frame: 0, x: 40, y: 40 },
  { frame: 30, x: 100, y: 60 },
  { frame: 60, x: 220, y: 120 },
];
const CLICKS = [30, 60];

function close(actual: number, expected: number, what: string) {
  if (Math.abs(actual - expected) > 1e-9) throw new Error(`${what}: expected ${expected}, got ${actual}`);
}

function check() {
  const lone = (frame: number) => cursorZoom(PATH, [30], frame, { ramp: 10, hold: 5 });
  close(lone(0).scale, 1, "before the first click");
  close(lone(20).scale, 1, "as the zoom starts");
  close(lone(30).scale, 1.6, "on the click");
  close(lone(35).scale, 1.6, "end of the hold");
  close(lone(45).scale, 1, "after release");
  close(lone(30).x, 100 * (1 - 1.6), "x keeps the click in place");
  close(lone(30).y, 60 * (1 - 1.6), "y keeps the click in place");
  close(cursorZoom(PATH, [30], 30).scale, 1.6, "default scale");
  close(cursorZoom(PATH, [30], 72).scale, 1, "default release");
  close(cursorZoom(PATH, [], 30).scale, 1, "no clicks");

  let previous = cursorZoom(PATH, CLICKS, 0);
  for (let frame = 1; frame <= 120; frame++) {
    const next = cursorZoom(PATH, CLICKS, frame);
    if (Math.abs(next.scale - previous.scale) > 0.1 || Math.abs(next.x - previous.x) > 20 || Math.abs(next.y - previous.y) > 20) {
      throw new Error(`two close clicks jump at frame ${frame}: ${JSON.stringify([previous, next])}`);
    }
    if (frame >= 30 && frame <= 90) close(next.scale, 1.6, `zoomed between close clicks, frame ${frame}`);
    previous = next;
  }
  close(previous.scale, 1, "after the last release");
  const reversed = cursorZoom(PATH, [60, 30], 50);
  close(reversed.x, cursorZoom(PATH, CLICKS, 50).x, "click order");
}

function Scene() {
  check();
  const frame = useCurrentFrame();
  const zoom = () => cursorZoom(PATH, [30], frame(), { scale: 2, ramp: 10 });
  return (
    <View style={{ width: 320, height: 180, backgroundColor: "#000000" }}>
      <View
        style={{
          position: "absolute",
          left: 0,
          top: 0,
          width: 320,
          height: 180,
          transformOrigin: "0px 0px",
          transform: `translate(${zoom().x}px, ${zoom().y}px) scale(${zoom().scale})`,
        }}
      >
        <View style={{ position: "absolute", left: 90, top: 50, width: 20, height: 20, backgroundColor: "#00ff00" }} />
      </View>
    </View>
  );
}

mount(() => <Composition id="zoom" width={320} height={180} fps={30} durationInFrames={120} component={Scene} />);
