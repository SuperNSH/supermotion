import { mount } from "nsh";
import { AbsoluteFill, Composition, Sequence, Spectrum } from "supermotion";
import tone from "./tone-1k.wav";

function Bars() {
  return <Spectrum src={tone} bands={32} color="#ffffff" style={{ width: 320, height: 160 }} />;
}

function Trimmed() {
  return (
    <AbsoluteFill>
      <Sequence trimBefore={40}>
        <Bars />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => (
  <>
    <Composition id="trimmed" width={320} height={160} fps={30} durationInFrames={10} component={Trimmed} />
    <Composition id="whole" width={320} height={160} fps={30} durationInFrames={60} component={Bars} />
  </>
));
