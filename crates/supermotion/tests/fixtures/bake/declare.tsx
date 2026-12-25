import { Composition, useBake } from "supermotion";
import { mount, Text } from "nsh";

function Shown() {
  const pile = useBake("pile");
  return (
    <Text>
      {JSON.stringify({
        ready: pile.ready,
        frames: pile.frames,
        count: pile.count("lines"),
        names: pile.names("lines"),
        events: pile.events(),
        ends: pile.events({ kind: "end" }).length,
        hits: pile.events({ kind: "hit" }).length,
      })}
    </Text>
  );
}

function Count() {
  return <Text>{String(useBake("pile").events().length)}</Text>;
}

function Rows() {
  const rows = useBake("pile").useTrack("lines");
  const shown = () => {
    const all = [-1, 0, 1.5, 2, 3, 99].map(rows);
    return all[0].length === 0 ? "" : JSON.stringify(all);
  };
  return <Text>{shown}</Text>;
}

function Misnamed() {
  useBake("pil");
  return <Text>never</Text>;
}

const size = { width: 640, height: 360, fps: 30, durationInFrames: 4 };
const lines = (tag: string, more: Record<string, unknown> = {}) => ({
  pile: { kind: "lines", tag, count: 2, step: [1, 0, 0], ...more },
});

mount(() => (
  <>
    <Composition
      id="function"
      {...size}
      component={Shown}
      defaultProps={{ count: 3 }}
      bakes={(props, video) => ({
        pile: {
          kind: "lines",
          tag: "function",
          count: props.count,
          step: [1, 0, 0],
          who: [video.width, video.height, video.fps, video.durationInFrames].join(" "),
        },
      })}
    />
    <Composition id="object" {...size} component={Shown} bakes={lines("object")} />
    <Composition
      id="calculated"
      {...size}
      component={Shown}
      calculateMetadata={async () => ({ durationInFrames: 7 })}
      bakes={(_, video) => lines("calculated", { length: video.durationInFrames })}
    />
    <Composition id="shared" {...size} component={Count} bakes={lines("shared")} />
    <Composition id="many-events" {...size} component={Count} bakes={lines("many events", { hits: 20001 })} />
    <Composition id="rows" {...size} component={Rows} bakes={lines("rows", { late: true })} />
    <Composition
      id="flat-rows"
      {...size}
      component={Rows}
      bakes={{
        pile: {
          kind: "physics",
          gravity: [0, 0, 0],
          plane: { pixelsPerMetre: 100 },
          bodies: { lines: { shape: "sphere", radius: 10, positions: [100, 50], rotations: 30 } },
        },
      }}
    />
    <Composition id="too-long" {...size} durationInFrames={200} component={Rows} bakes={lines("long", { count: 1000 })} />
    <Composition id="unknown-name" {...size} component={Misnamed} bakes={lines("unknown name")} />
    <Composition id="no-bakes" {...size} component={Misnamed} />
    <Composition id="not-finite" {...size} component={Count} bakes={lines("nan", { gravity: [0, 0 / 0] })} />
    <Composition id="function-inside" {...size} component={Count} bakes={lines("fn", { each: () => 1 })} />
    <Composition id="not-plain" {...size} component={Count} bakes={lines("map", { at: new Map() })} />
    <Composition
      id="too-many"
      {...size}
      component={Count}
      bakes={Object.fromEntries(Array.from({ length: 17 }, (_, i) => ["b" + i, { kind: "lines", count: 1 }]))}
    />
    <Composition id="too-big" {...size} component={Count} bakes={lines("big", { text: "x".repeat((17 << 20) - 100) })} />
    <Composition
      id="throws"
      {...size}
      component={Count}
      bakes={() => {
        throw new Error("no shapes");
      }}
    />
  </>
));
