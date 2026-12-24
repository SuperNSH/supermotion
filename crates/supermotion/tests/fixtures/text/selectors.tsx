import { mount, View } from "nsh";
import { AbsoluteFill, Composition, rangeSelector, type RangeSelectorOptions } from "supermotion";

type Case = RangeSelectorOptions & { total: number; weights: (number | null)[] };

function Scene(props: { cases: Case[] }) {
  props.cases.forEach(({ total, weights, ...options }, row) => {
    const select = rangeSelector(options);
    weights.forEach((want, index) => {
      const got = select(index, total, 0);
      if (want !== null && !(Math.abs(got - want) < 1e-5)) throw new Error(`case ${row} letter ${index}: ${got}, not ${want}`);
    });
  });
  const shuffled = (seed: number) => {
    const select = rangeSelector({ end: 50, shape: "ramp-down", random: seed });
    return [0, 1, 2, 3].map((index) => select(index, 4, 0));
  };
  const spread = shuffled(1);
  if ([...spread].sort().join() !== "0,0,0.25,0.75" || spread.join() === "0.75,0.25,0,0" || spread.join() !== shuffled(1).join()) {
    throw new Error(`random seed 1: ${spread.join()}`);
  }
  return (
    <AbsoluteFill>
      <View />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="selectors" width={32} height={32} fps={30} durationInFrames={1} component={Scene} defaultProps={{ cases: [] }} />);
