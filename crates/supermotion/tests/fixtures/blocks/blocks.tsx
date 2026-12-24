import { mount, View } from "nsh";
import {
  AbsoluteFill,
  Aurora,
  Loop,
  SeamlessLoop,
  useCurrentFrame,
  useUnit,
  Badge,
  Comparison,
  Composition,
  Connector,
  Countdown,
  Cursor,
  Icon,
  LowerThird,
  Marquee,
  ProgressBar,
  QrCode,
  Spotlight,
} from "supermotion";

const THEME = { accent: "#00ff00", foreground: "#ff00ff", background: "#000000", fontFamily: "sans-serif" };

function Stage(props: { children?: unknown }) {
  return <AbsoluteFill style={{ backgroundColor: "#000000" }}>{props.children}</AbsoluteFill>;
}

function Badges() {
  return (
    <Stage>
      <Badge label="NEW" tone="accent" theme={THEME} />
    </Stage>
  );
}

function BadgeLeaves() {
  return (
    <Stage>
      <Badge label="NEW" tone="accent" theme={THEME} durationInFrames={30} />
    </Stage>
  );
}

function LowerThirds() {
  return (
    <Stage>
      <LowerThird name="Ada" title="Engineer" theme={THEME} />
    </Stage>
  );
}

function Progress() {
  return (
    <Stage>
      <ProgressBar position="bottom" height={40} color="#00ff00" />
    </Stage>
  );
}

function Pointer() {
  return (
    <Stage>
      <Cursor path={[{ frame: 0, x: 100, y: 100 }, { frame: 60, x: 400, y: 200 }]} color="#ffffff" />
    </Stage>
  );
}

function BadgeCentred() {
  return (
    <AbsoluteFill style={{ alignItems: "center", justifyContent: "center", backgroundColor: "#000000" }}>
      <Badge label="NEW" tone="accent" theme={THEME} />
    </AbsoluteFill>
  );
}

function Lamp() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff" }}>
      <Spotlight x={(frame) => 300 + frame * 10} y={200} radius={150} feather={50} dim={0.9} />
    </AbsoluteFill>
  );
}

function Line() {
  return (
    <Stage>
      <Connector from={{ x: 200, y: 540 }} to={{ x: 1700, y: 540 }} bend={0} color="#00ff00" width={8} />
    </Stage>
  );
}

function Mark() {
  return (
    <Stage>
      <Icon path="M0 0h24v24H0z" filled size={480} color="#00ff00" />
    </Stage>
  );
}

function Wipe() {
  return (
    <Stage>
      <Comparison
        before={<View style={{ width: "100%", height: "100%", backgroundColor: "#ff0000" }} />}
        after={<View style={{ width: "100%", height: "100%", backgroundColor: "#0000ff" }} />}
        split={0.5}
      />
    </Stage>
  );
}

function Ticker() {
  return (
    <Stage>
      <Marquee items={["Alpha", "Beta"]} speed={3} />
    </Stage>
  );
}

function Code() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#ffffff", alignItems: "center", justifyContent: "center" }}>
      <QrCode value="https://supermotion.fyi/" ecc="M" size={1000} quietZone={4} foreground="#000000" background="#ffffff" />
    </AbsoluteFill>
  );
}

function BadCountdown() {
  return (
    <Stage>
      <Countdown seconds={-1} />
    </Stage>
  );
}

function BadIcon() {
  return (
    <Stage>
      <Icon path="M0 0h24v24H0z" svg="<svg/>" />
    </Stage>
  );
}

function Units() {
  const px = useUnit();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ width: px(100), height: px(100), backgroundColor: "#00ff00" }} />
    </AbsoluteFill>
  );
}

function Ramp() {
  const frame = useCurrentFrame();
  const value = () => 100 + frame();
  return <AbsoluteFill style={{ backgroundColor: `rgb(${value()}, ${value()}, ${value()})` }} />;
}

function Seamless() {
  return (
    <SeamlessLoop durationInFrames={60} blendFrames={20}>
      <Ramp />
    </SeamlessLoop>
  );
}

function SeamlessAurora() {
  return (
    <SeamlessLoop durationInFrames={60} blendFrames={20}>
      <Aurora />
    </SeamlessLoop>
  );
}

function RestartingAurora() {
  return (
    <Loop durationInFrames={60}>
      <Aurora />
    </Loop>
  );
}

function SeamlessBadBlend() {
  return (
    <SeamlessLoop durationInFrames={60} blendFrames={60}>
      <Ramp />
    </SeamlessLoop>
  );
}

mount(() => <Composition id="unit-portrait" width={1080} height={1920} fps={30} durationInFrames={30} component={Units} />);
mount(() => <Composition id="unit-4k" width={3840} height={2160} fps={30} durationInFrames={30} component={Units} />);
mount(() => <Composition id="seamless" width={320} height={180} fps={30} durationInFrames={180} component={Seamless} />);
mount(() => <Composition id="seamless-aurora" width={320} height={180} fps={30} durationInFrames={180} component={SeamlessAurora} />);
mount(() => <Composition id="loop-aurora" width={320} height={180} fps={30} durationInFrames={180} component={RestartingAurora} />);
mount(() => <Composition id="seamless-bad" width={320} height={180} fps={30} durationInFrames={60} component={SeamlessBadBlend} />);
mount(() => <Composition id="badge" width={1920} height={1080} fps={30} durationInFrames={60} component={Badges} />);
mount(() => <Composition id="badge-leaves" width={1920} height={1080} fps={30} durationInFrames={60} component={BadgeLeaves} />);
mount(() => <Composition id="lower-third" width={1920} height={1080} fps={30} durationInFrames={60} component={LowerThirds} />);
mount(() => <Composition id="progress" width={1920} height={1080} fps={30} durationInFrames={120} component={Progress} />);
mount(() => <Composition id="cursor" width={1920} height={1080} fps={30} durationInFrames={90} component={Pointer} />);
mount(() => <Composition id="badge-centred" width={1920} height={1080} fps={30} durationInFrames={60} component={BadgeCentred} />);
mount(() => <Composition id="spotlight" width={1920} height={1080} fps={30} durationInFrames={80} component={Lamp} />);
mount(() => <Composition id="connector" width={1920} height={1080} fps={30} durationInFrames={60} component={Line} />);
mount(() => <Composition id="icon" width={1920} height={1080} fps={30} durationInFrames={30} component={Mark} />);
mount(() => <Composition id="comparison" width={1920} height={1080} fps={30} durationInFrames={30} component={Wipe} />);
mount(() => <Composition id="marquee" width={1920} height={1080} fps={30} durationInFrames={60} component={Ticker} />);
mount(() => <Composition id="qr" width={1000} height={1000} fps={30} durationInFrames={30} component={Code} />);
mount(() => <Composition id="bad-countdown" width={1920} height={1080} fps={30} durationInFrames={30} component={BadCountdown} />);
mount(() => <Composition id="bad-icon" width={1920} height={1080} fps={30} durationInFrames={30} component={BadIcon} />);
