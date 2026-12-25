import { mount } from "nsh";
import { AbsoluteFill, Composition, transitionSeries, type Transition } from "supermotion";

const GRADIENT = "linear-gradient(90deg, #000000, #ffffff)";

const SPLIT = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAABCAIAAAB2XpiaAAAADklEQVR4nGP4DwYMYAAAONQF+wIKRYsAAAAASUVORK5CYII=";

const block = (color: string) => () => <AbsoluteFill style={{ backgroundColor: color }} />;

const HalfWhite = () => (
  <AbsoluteFill style={{ backgroundColor: "#000000" }}>
    <AbsoluteFill style={{ left: 160, backgroundColor: "#ffffff" }} />
  </AbsoluteFill>
);

const matte = (fields: Partial<Transition>): Transition => ({ type: "matte", durationInFrames: 20, ...fields });

const CASES: Record<string, Transition> = {
  gradient: matte({ matte: GRADIENT }),
  hard: matte({ matte: GRADIENT, softness: 0 }),
  element: matte({ matte: HalfWhite }),
  image: matte({ matte: SPLIT }),
  missing: matte({}),
  number: matte({ matte: 5 as unknown as string }),
  object: matte({ matte: {} as unknown as string }),
  soft: matte({ matte: GRADIENT, softness: 2 }),
  direction: matte({ matte: GRADIENT, direction: "left" }),
  elsewhere: { type: "fade", durationInFrames: 20, matte: GRADIENT },
  "soft-elsewhere": { type: "fade", durationInFrames: 20, softness: 0.5 },
};

mount(() =>
  Object.entries(CASES).map(([id, transition]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={50} component={() => (
      <AbsoluteFill>
        {transitionSeries([
          { durationInFrames: 30, component: block("#ff0000") },
          { durationInFrames: 30, transition, component: block("#0000ff") },
        ])}
      </AbsoluteFill>
    )} />
  )),
);
