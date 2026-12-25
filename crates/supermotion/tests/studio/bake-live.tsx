import { computed, mount, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import { previewCompositions, setPreviewView } from "../../../../tsx/host.ts";
import { enablePreview } from "../../../../tsx/host.ts";
import { setLiveBaker } from "../../../../tsx/bake.ts";
import { CompositionStage, createPlayer } from "../../../../tsx/player.tsx";
import { Composition, useBake } from "../../../../tsx/index.tsx";

enablePreview();

const asked = signal("none");
const cancelled = signal(0);
let answer: (ok: boolean) => void = () => {};

setLiveBaker((request, done, failed) => {
  asked.set(`${request.fps} ${request.frames} ${request.specs}`);
  answer = (ok) =>
    ok
      ? done({
          pile: {
            key: "k1",
            frames: request.frames,
            tracks: [{ name: "blocks", type: "pose", items: 3, names: [] }],
            events: [{ frame: 2, sub: 0, kind: "hit", a: null, b: null, strength: 1, position: [0, 0, 0] }],
          },
        })
      : failed('bake "pile": unknown kind "fluid"; this build has physics');
  return () => cancelled.set(cancelled() + 1);
});

function Pile() {
  const pile = useBake("pile");
  const instances = pile.instances("blocks", 1);
  const drawn = "baked" in instances ? instances.baked.key : instances.matrices.length;
  return <Text>{`ready ${pile.ready} frames ${pile.frames} events ${pile.events().length} drawn ${drawn}`}</Text>;
}

function Misnamed() {
  try {
    useBake("pil");
  } catch (error) {
    return <Text>{(error as Error).message}</Text>;
  }
  return <Text>no error</Text>;
}

const size = { width: 320, height: 180, fps: 30, durationInFrames: 10 };
const spec = (count: unknown) => ({ pile: { kind: "physics", count } });

const state = createPlayer({ entries: () => previewCompositions() });
const shown = computed(() => state.current());
setPreviewView(() => (
  <View style={{ flex: 1 }}>
    <Text>{`asked ${asked()}`}</Text>
    <Text>{`cancelled ${cancelled()}`}</Text>
    <Button label="answer" onPress={() => answer(true)}>
      <Text>answer</Text>
    </Button>
    <Button label="refuse" onPress={() => answer(false)}>
      <Text>refuse</Text>
    </Button>
    {["calculated", "broken", "broken-static", "function", "misnamed"].map((id) => (
      <Button label={id} onPress={() => state.selected.set(id)}>
        <Text>{id}</Text>
      </Button>
    ))}
    <View style={{ width: 320, height: 180 }}>
      {() => {
        const entry = shown();
        return entry === undefined ? null : <CompositionStage entry={entry} frame={state.frame} />;
      }}
    </View>
  </View>
));

mount(() => (
  <View style={{ flex: 1 }}>
    <Composition id="pile" {...size} component={Pile} defaultProps={{ count: 4 }} bakes={({ count }) => spec(count)} />
    <Composition
      id="calculated"
      {...size}
      component={Pile}
      defaultProps={{ count: 4 }}
      calculateMetadata={() => ({ durationInFrames: 20, props: { count: 9 } })}
      bakes={({ count }) => spec(count)}
    />
    <Composition
      id="broken"
      {...size}
      component={Pile}
      calculateMetadata={(): { props: { items: string[] } } => {
        throw new Error("the data file is missing");
      }}
      bakes={({ items }: { items?: string[] }) => spec(items!.length)}
    />
    <Composition
      id="broken-static"
      {...size}
      component={Pile}
      calculateMetadata={() => {
        throw new Error("the data file is missing");
      }}
      bakes={spec(7)}
    />
    <Composition id="function" {...size} component={Pile} bakes={spec(() => 1)} />
    <Composition id="misnamed" {...size} component={Misnamed} bakes={spec(1)} />
  </View>
));
