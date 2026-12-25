import { mount, View } from "nsh";
import { AbsoluteFill, Camera, CameraLayer, Composition, EchoTunnel, KenBurns, MotionBlurTrail, Sequence, Trail, cameraPath, shake, transitionSeries, useCurrentFrame } from "supermotion";

function Box(props: { left: number; top: number; size: number }) {
  return <View style={{ position: "absolute", left: props.left, top: props.top, width: props.size, height: props.size, backgroundColor: "#ffffff" }} />;
}

function Ball(props: { speed: number; top: number }) {
  const frame = useCurrentFrame();
  return <View style={{ position: "absolute", left: 0, top: props.top, width: 20, height: 20, backgroundColor: "#ffffff", transform: `translateX(${frame() * props.speed + 10}px)` }} />;
}

function Plain(props: { children?: unknown }) {
  return <AbsoluteFill style={{ backgroundColor: "#000000" }}>{props.children}</AbsoluteFill>;
}

function Level() {
  const frame = useCurrentFrame();
  return <AbsoluteFill style={{ backgroundColor: `rgb(${frame() * 8 + 40}, 0, 0)` }} />;
}

function Bar() {
  return <View style={{ position: "absolute", left: 100, top: 0, width: 120, height: 20, backgroundColor: "#ffffff" }} />;
}

function Late() {
  return <Sequence from={6}><Ball speed={8} top={60} /></Sequence>;
}

function Dot() {
  const frame = useCurrentFrame();
  return <View style={{ position: "absolute", left: 140, top: 70, width: 40, height: 40, backgroundColor: `rgb(${frame() * 8 + 40}, 0, 0)` }} />;
}

const CAMERA_CASES = {
  tunnel: () => (
    <Plain>
      <EchoTunnel copies={3} lag={5} scale={0.5}>
        {() => <Level />}
      </EchoTunnel>
    </Plain>
  ),
  "tunnel-turn": () => (
    <Plain>
      <EchoTunnel copies={2} scale={0.5} rotate={90}>
        {() => <Bar />}
      </EchoTunnel>
    </Plain>
  ),
  "tunnel-out": () => (
    <Plain>
      <EchoTunnel copies={2} lag={5} scale={2}>
        {() => <Dot />}
      </EchoTunnel>
    </Plain>
  ),
  "tunnel-moving": () => {
    const frame = useCurrentFrame();
    return (
      <Plain>
        <EchoTunnel copies={2} scale={frame() < 10 ? 1 : 0.5} rotate={frame() * 3}>
          {() => <Bar />}
        </EchoTunnel>
      </Plain>
    );
  },
  "tunnel-many": () => (
    <Plain>
      <EchoTunnel copies={33}>{() => <Bar />}</EchoTunnel>
    </Plain>
  ),
  "tunnel-flat": () => (
    <Plain>
      <EchoTunnel scale={0}>{() => <Bar />}</EchoTunnel>
    </Plain>
  ),
  "tunnel-function": () => <Plain><EchoTunnel copies={3} lag={4} scale={0.8}>{() => <Late />}</EchoTunnel></Plain>,
  "tunnel-element": () => <Plain><EchoTunnel copies={3} lag={4} scale={0.8}><Late /></EchoTunnel></Plain>,
  "tunnel-sequence": () => (
    <Plain>
      <EchoTunnel copies={3} lag={4} scale={0.8}><Sequence from={6}><Ball speed={8} top={60} /></Sequence></EchoTunnel>
    </Plain>
  ),
  "tunnel-shared": () => {
    const shared = <Sequence from={6}><Ball speed={8} top={60} /></Sequence>;
    return <Plain><EchoTunnel copies={3} lag={4}>{shared}</EchoTunnel></Plain>;
  },
  "trail-function": () => <Plain><Trail layers={3} lag={4}>{() => <Late />}</Trail></Plain>,
  "trail-element": () => <Plain><Trail layers={3} lag={4}><Late /></Trail></Plain>,
  "trail-sequence": () => (
    <Plain>
      <Trail layers={3} lag={4}><Sequence from={6}><Ball speed={8} top={60} /></Sequence></Trail>
    </Plain>
  ),
  "trail-shared": () => {
    const shared = <Ball speed={8} top={60} />;
    return <Plain><Trail layers={3} lag={4}><Bar />{shared}</Trail></Plain>;
  },
  "motion-blur-function": () => <Plain><MotionBlurTrail samples={4} shutterAngle={360}>{() => <Late />}</MotionBlurTrail></Plain>,
  "motion-blur-element": () => <Plain><MotionBlurTrail samples={4} shutterAngle={360}><Late /></MotionBlurTrail></Plain>,
  "motion-blur-sequence": () => (
    <Plain>
      <MotionBlurTrail samples={4} shutterAngle={360}><Sequence from={6}><Ball speed={8} top={60} /></Sequence></MotionBlurTrail>
    </Plain>
  ),
  "motion-blur-shared": () => {
    const shared = <Sequence from={6}><Ball speed={8} top={60} /></Sequence>;
    return <Plain><MotionBlurTrail samples={4}>{shared}</MotionBlurTrail></Plain>;
  },
  "kenburns-series": () => (
    <Plain>
      {transitionSeries([
        { durationInFrames: 30, component: () => <KenBurns><Box left={20} top={20} size={40} /></KenBurns> },
        { durationInFrames: 30, component: () => <Plain /> },
      ])}
    </Plain>
  ),
  identity: () => (
    <Plain>
      <Camera>
        <CameraLayer>
          <Box left={20} top={20} size={40} />
        </CameraLayer>
      </Camera>
    </Plain>
  ),
  zoom: () => (
    <Plain>
      <Camera zoom={2}>
        <CameraLayer>
          <Box left={120} top={60} size={80} />
        </CameraLayer>
      </Camera>
    </Plain>
  ),
  "parallax-far": () => (
    <Plain>
      <Camera x={40}>
        <CameraLayer depth={2}>
          <Box left={100} top={40} size={20} />
        </CameraLayer>
      </Camera>
    </Plain>
  ),
  "parallax-near": () => (
    <Plain>
      <Camera x={40}>
        <CameraLayer depth={1}>
          <Box left={100} top={40} size={20} />
        </CameraLayer>
      </Camera>
    </Plain>
  ),
  path: () => {
    const path = cameraPath([
      { frame: 0, x: 0 },
      { frame: 40, x: 80 },
    ]);
    const frame = useCurrentFrame();
    return (
      <Plain>
        <Camera x={() => path(frame()).x}>
          <CameraLayer>
            <Box left={100} top={40} size={20} />
          </CameraLayer>
        </Camera>
      </Plain>
    );
  },
  kenburns: () => (
    <Plain>
      <KenBurns durationInFrames={60} to={{ zoom: 1.5 }}>
        <Box left={20} top={20} size={40} />
      </KenBurns>
    </Plain>
  ),
  "kenburns-root": () => (
    <Plain>
      <KenBurns to={{ zoom: 1.5 }}>
        <Box left={20} top={20} size={40} />
      </KenBurns>
    </Plain>
  ),
  shake: () => {
    const sway = shake({ seed: 3, amp: 12, freq: 0.5 });
    const frame = useCurrentFrame();
    return (
      <Plain>
        <Camera x={() => sway(frame()).x} y={() => sway(frame()).y}>
          <CameraLayer>
            <Box left={120} top={60} size={80} />
          </CameraLayer>
        </Camera>
      </Plain>
    );
  },
  trail: () => (
    <Plain>
      <Trail layers={3} lag={4}>
        {() => <Ball speed={5} top={60} />}
      </Trail>
    </Plain>
  ),
  "motion-blur": () => (
    <Plain>
      <MotionBlurTrail samples={4} shutterAngle={360}>
        {() => <Ball speed={40} top={60} />}
      </MotionBlurTrail>
    </Plain>
  ),
};

mount(() =>
  Object.entries(CAMERA_CASES).map(([id, component]) => (
    <Composition key={id} id={id} width={320} height={180} fps={30} durationInFrames={80} component={component} />
  )),
);
