import { mount } from "nsh";
import { AbsoluteFill, Composition, Svg } from "supermotion";

type Props = { kind: string; draw: number };

const SQUARE =
  '<marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2" markerUnits="userSpaceOnUse"><rect width="4" height="4" fill="#0000ff"/></marker>';
const HEAD =
  '<marker id="m" viewBox="0 0 10 10" markerWidth="4" markerHeight="4" refY="5" orient="auto"><path d="M 0 0 L 10 5 L 0 10 Z" fill="context-stroke"/></marker>';

const SOURCES: Record<string, string> = {
  line: '<defs>' + SQUARE + '</defs><polyline points="3,5 15,5 27,5" fill="none" stroke="#ff0000" stroke-width="0.4" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/>',
  turned: HEAD + '<path d="M 15 0 L 15 4" stroke="#00ff00" stroke-width="1" marker-end="url(#m)"/>',
  arc: SQUARE + '<g marker-mid="url(#m)"><path d="M 5 9 A 8 8 0 0 1 21 9 L 27 9" fill="none" stroke="#ff0000" stroke-width="0.4"/></g>',
};

function Scene(props: Props) {
  return (
    <AbsoluteFill>
      <Svg src={'<svg viewBox="0 0 30 10">' + SOURCES[props.kind] + "</svg>"} width={300} height={100} draw={props.draw} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="markers" width={300} height={100} fps={30} durationInFrames={1} background="transparent" defaultProps={{ kind: "line", draw: 1 }} component={Scene} />
));
