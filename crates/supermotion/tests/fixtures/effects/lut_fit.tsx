import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame } from "supermotion";

function cube(size: number, out: (r: number, g: number, b: number) => number[], head = ""): string {
  const rows = [`LUT_3D_SIZE ${size}`, head];
  for (let b = 0; b < size; b++) {
    for (let g = 0; g < size; g++) {
      for (let r = 0; r < size; r++) rows.push(out(r, g, b).join(" "));
    }
  }
  return rows.join("\n");
}

const invert = (size: number) => cube(size, (r, g, b) => [r, g, b].map((v) => 1 - v / (size - 1)));
const identity = (size: number, head = "") => cube(size, (r, g, b) => [r, g, b].map((v) => v / (size - 1)), head);
const spikes = (size: number, red: number, green: number, blue: number) =>
  cube(size, (r, g, b) => [r === red ? 1 : 0, g === green ? 1 : 0, b === blue ? 1 : 0]);

function Box(props: { left: number; width: number; height: number; color: string }) {
  return <View style={{ position: "absolute", left: props.left, top: 0, width: props.width, height: props.height, backgroundColor: props.color }} />;
}

function gradient(width: number, height: number, lut: string | null) {
  const picture = () => (
    <View style={{ position: "absolute", left: 0, top: 0, width, height, backgroundImage: "linear-gradient(to right, #000000, #ffffff)" }}>
      <Box left={1001} width={1} height={height} color="#ffffff" />
    </View>
  );
  return () => (lut === null ? picture() : <Effects chain={[Fx.lut({ cube: lut })]}>{picture()}</Effects>);
}

function Sharp() {
  const small = spikes(33, 8, 24, 13);
  const large = spikes(65, 17, 47, 26);
  const layers: [string, number, number, string][] = [
    [small, 0, 101, "rgb(64, 191, 104)"],
    [large, 101, 137, "rgb(68, 187, 104)"],
    [small, 238, 53, "rgb(64, 191, 104)"],
    [large, 291, 209, "rgb(68, 187, 104)"],
  ];
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {layers.map(([lut, top, height, color]) => (
        <Effects chain={[Fx.lut({ cube: lut })]} style={{ position: "absolute", left: 0, top, width: 2400, height }}>
          <Box left={0} width={2400} height={height} color={color} />
        </Effects>
      ))}
    </AbsoluteFill>
  );
}

function Narrow() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Effects chain={[Fx.lut({ cube: identity(33) })]} style={{ position: "absolute", left: 0, top: 0, width: 80, height: 80 }}>
        <View style={{ width: "100%", height: "100%", alignItems: "center", justifyContent: "center" }}>
          <View style={{ width: 40, height: 40, backgroundColor: "#ffffff" }} />
        </View>
      </Effects>
      <Effects chain={[Fx.lut({ cube: invert(33) })]} split={0.5} style={{ position: "absolute", left: 100, top: 0, width: 100, height: 80 }}>
        <Box left={0} width={100} height={80} color="#ff0000" />
      </Effects>
    </AbsoluteFill>
  );
}

function Domain() {
  const frame = useCurrentFrame();
  const first = identity(17);
  const second = identity(17, "DOMAIN_MAX 2 2 2");
  return (
    <Effects chain={[Fx.lut({ cube: frame() < 4 ? first : second })]}>
      <Box left={0} width={200} height={100} color="rgb(100, 100, 100)" />
    </Effects>
  );
}

mount(() => (
  <>
    <Composition id="wide-plain" width={1920} height={1080} fps={30} durationInFrames={1} component={gradient(1920, 1080, null)} />
    <Composition id="wide-65" width={1920} height={1080} fps={30} durationInFrames={1} component={gradient(1920, 1080, invert(65))} />
    <Composition id="wide-33" width={1920} height={1080} fps={30} durationInFrames={1} component={gradient(1920, 1080, invert(33))} />
    <Composition id="tall-plain" width={2160} height={3840} fps={30} durationInFrames={1} component={gradient(2160, 3840, null)} />
    <Composition id="tall-65" width={2160} height={3840} fps={30} durationInFrames={1} component={gradient(2160, 3840, invert(65))} />
    <Composition id="sharp" width={2400} height={500} fps={30} durationInFrames={1} component={Sharp} />
    <Composition id="narrow" width={200} height={80} fps={30} durationInFrames={1} component={Narrow} />
    <Composition id="domain" width={200} height={100} fps={30} durationInFrames={8} component={Domain} />
  </>
));
