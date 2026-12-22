import { Image, mount, Text, View } from "nsh";
import { AbsoluteFill, ClipTo, Composition, Svg, useCurrentFrame } from "supermotion";

const HEAD = 'xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"';
const uri = (source: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(source)}`;
const PHOTO = uri(`<svg ${HEAD}><linearGradient id="g" x2="1" y2="1"><stop stop-color="#0ea5e9"/><stop offset="1" stop-color="#f97316"/></linearGradient><rect width="100" height="100" fill="url(#g)"/></svg>`);
const LOADER = `<svg ${HEAD}><style>@keyframes spin{to{transform:rotate(360deg)}}circle{animation:spin .5s linear infinite;transform-origin:50% 50%}</style><circle cx="50" cy="50" r="34" fill="none" stroke="#a3e635" stroke-width="12" stroke-dasharray="120 94"/><rect x="40" y="40" width="20" height="20" fill="#f43f5e"><animate attributeName="width" values="20;44;20" dur=".5s" repeatCount="indefinite"/></rect></svg>`;
const LOGO = `<svg ${HEAD}><defs><linearGradient id="g"><stop stop-color="#facc15"/><stop offset="1" stop-color="#ec4899"/></linearGradient></defs><g transform="rotate(-8 50 50)"><path d="M10 80Q50-30 90 80T10 80" fill="url(#g)" fill-rule="evenodd"/><path d="M12 90H88" stroke="#38bdf8" stroke-width="6" stroke-dasharray="14 6"/></g></svg>`;

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <View style={{ position: "absolute", left: 24, top: 24, width: 150, height: 130, borderRadius: 40, borderCurve: "continuous", borderWidth: 6, borderColor: "#38bdf8", backgroundColor: "#1e293b", boxShadow: "0 8px 20px #000000aa" }} />
      <Image src={PHOTO} style={{ position: "absolute", left: 200, top: 24, width: 150, height: 130, borderRadius: 40, borderCurve: "continuous" }} />
      <View style={{ position: "absolute", left: 230 + 6 * frame(), top: 60, width: 160, height: 60, borderRadius: 30, borderCurve: "continuous", glassEffect: "regular" }} />
      <Svg src={LOADER} width={140} height={140} style={{ position: "absolute", left: 24, top: 190 }} />
      <Svg src={LOGO} width={150} height={150} draw={1} style={{ position: "absolute", left: 200, top: 184 }} />
      <ClipTo path="M10 10H140V140H10ZM40 75a35 35 0 1070 0 35 35 0 10-70 0" box={[150, 150]} style={{ position: "absolute", left: 400, top: 184, width: 150, height: 150 }}>
        <AbsoluteFill style={{ backgroundColor: "#a78bfa" }} />
      </ClipTo>
      <Text style={{ position: "absolute", left: 420, top: 40, width: 200, color: "#f8fafc", fontSize: 24 }}>
        {"Raised "}
        <View style={{ width: 26, height: 26, borderRadius: 13, backgroundColor: "#f43f5e", verticalAlign: "middle" }} />
        {" and "}
        <Text style={{ fontSize: 14, verticalAlign: "super" }}>super</Text>
      </Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="gpu-paint-features" width={640} height={360} fps={30} durationInFrames={12} component={Scene} />);
