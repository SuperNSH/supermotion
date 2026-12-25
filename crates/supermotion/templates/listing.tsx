import { Image, mount, Text, View } from "nsh";
import {
  AbsoluteFill,
  Animate,
  Composition,
  FitText,
  Schema,
  interpolate,
  linearTiming,
  transitionSeries,
  useCurrentFrame,
  useUnit,
  useVideoConfig,
  stylePresets,
  ThemeProvider,
  type StyleId,
  type TransitionItem,
} from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 420;

const STYLE: StyleId = "editorial-folio";
const S = stylePresets[STYLE];

const PAPER = S.palette.ground;
const INK = S.palette.ink;
const MUTED = S.palette.inkMuted;
const ACCENT = S.palette.accent;
const ON_ACCENT = S.palette.accentInk;
const RULE = S.palette.border;
const DISPLAY = S.typography.displayFamily;
const BODY = S.typography.bodyFamily;
const HOME_FRAMES = 312;
const END_FRAMES = 120;
const TRANSITION_FRAMES = 12;
const FADE_FRAMES = 14;

function picture(body: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(`<svg xmlns='http://www.w3.org/2000/svg' width='1600' height='1200' viewBox='0 0 1600 1200'>${body}</svg>`)}`;
}

const SAMPLE_PHOTOS = [
  picture(
    "<rect width='1600' height='1200' fill='#a9d3ea'/><circle cx='1300' cy='300' r='100' fill='#ffd873'/><g transform='translate(0 60)'><rect y='820' width='1600' height='380' fill='#6f9a5a'/><path d='M360 520L800 220L1240 520Z' fill='#9e3d2c'/><rect x='430' y='500' width='740' height='420' fill='#f4ead8'/><rect x='720' y='660' width='160' height='260' fill='#3f5d6e'/><g fill='#5d87a1'><rect x='500' y='580' width='150' height='150'/><rect x='950' y='580' width='150' height='150'/></g><path d='M720 920H880L1020 1200H580Z' fill='#d8c7a6'/><circle cx='240' cy='720' r='150' fill='#3f6b45'/><rect x='220' y='820' width='40' height='120' fill='#6b4a32'/></g>",
  ),
  picture(
    "<rect width='1600' height='1200' fill='#ecdfcc'/><rect y='860' width='1600' height='340' fill='#a97b52'/><rect x='880' y='180' width='520' height='500' fill='#fbf8f1'/><rect x='910' y='210' width='460' height='440' fill='#a9d3ea'/><path d='M910 650L1070 470L1200 590L1280 520L1370 650Z' fill='#6f9a5a'/><rect x='1135' y='210' width='14' height='440' fill='#fbf8f1'/><rect x='170' y='620' width='620' height='260' rx='60' fill='#9e4a3a'/><rect x='130' y='720' width='700' height='220' rx='50' fill='#b85a47'/><rect x='250' y='660' width='200' height='150' rx='30' fill='#e7c27d'/><circle cx='480' cy='330' r='130' fill='#2e5a78'/><rect x='1430' y='700' width='90' height='220' fill='#3b332b'/><circle cx='1475' cy='630' r='110' fill='#3f6b45'/>",
  ),
  picture(
    "<rect width='1600' height='1200' fill='#f4c9a0'/><circle cx='330' cy='300' r='130' fill='#ffe3a8'/><rect y='640' width='1600' height='560' fill='#6f9a5a'/><g fill='#8a5f40'><path d='M0 560H1600V600H0Z'/><path d='M80 480H130V700H80ZM380 480H430V700H380ZM680 480H730V700H680ZM980 480H1030V700H980ZM1280 480H1330V700H1280Z'/></g><ellipse cx='1050' cy='950' rx='330' ry='90' fill='#d8c7a6'/><rect x='900' y='800' width='300' height='40' fill='#3b332b'/><path d='M940 840L920 960M1160 840L1180 960' stroke='#3b332b' stroke-width='28'/><circle cx='330' cy='820' r='160' fill='#3f6b45'/><circle cx='470' cy='880' r='110' fill='#4f7d50'/>",
  ),
];

const listingSchema = Schema.object({
  status: Schema.string({ maxLength: 24, default: "For sale" }),
  title: Schema.string({ minLength: 1, maxLength: 48, default: "Bright family home with a garden" }),
  address: Schema.string({ maxLength: 48, default: "14 Alder Lane, Northfield" }),
  price: Schema.string({ minLength: 1, maxLength: 16, default: "$685,000" }),
  beds: Schema.number({ min: 0, max: 99, integer: true, default: 3 }),
  baths: Schema.number({ min: 0, max: 99, integer: true, default: 2 }),
  area: Schema.string({ maxLength: 10, default: "142 m²" }),
  photos: Schema.array(Schema.string(), { maxItems: 4, default: [] }),
  agent: Schema.string({ maxLength: 36, default: "Sam Rivera, Alder Homes" }),
  contact: Schema.string({ maxLength: 36, default: "Call 555 0142" }),
});

type Props = ReturnType<typeof listingSchema.parse>;

function Photos(props: { photos: string[]; width: number; height: number }) {
  const frame = useCurrentFrame();
  const photos = props.photos.length === 0 ? SAMPLE_PHOTOS : props.photos;
  const slot = HOME_FRAMES / photos.length;
  const clamp = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;
  return (
    <View style={{ width: props.width, height: props.height, overflow: "hidden", backgroundColor: RULE }}>
      {photos.map((src, index) => (
        <View
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: props.width,
            height: props.height,
            opacity: index === 0 ? 1 : interpolate(frame(), [index * slot, index * slot + FADE_FRAMES], [0, 1], clamp),
          }}
        >
          <Image
            src={src}
            style={{ width: props.width, height: props.height, objectFit: "cover", transform: `scale(${interpolate(frame(), [index * slot, (index + 1) * slot + FADE_FRAMES], [1, 1.08], clamp)})` }}
          />
        </View>
      ))}
    </View>
  );
}

function Spec(props: { value: string; label: string; width: number }) {
  const px = useUnit();
  return (
    <View style={{ gap: px(4), borderTopWidth: px(3), borderColor: RULE, paddingTop: px(14), flex: 1 }}>
      {props.value === "" ? null : (
        <FitText within={props.width} max={px(56)} color={INK} fontFamily={DISPLAY} fontWeight={S.typography.displayWeight}>
          {props.value}
        </FitText>
      )}
      <Text style={{ color: MUTED, fontFamily: BODY, fontSize: px(40), fontWeight: 500 }}>{props.label}</Text>
    </View>
  );
}

function Home(props: Props) {
  const px = useUnit();
  const { width, height } = useVideoConfig();
  const wide = width > height;
  const tall = height > width;
  const photoWidth = wide ? Math.round(width * 0.58) : width;
  const photoHeight = wide ? height : Math.round(height * (tall ? 0.52 : 0.47));
  const panelWidth = wide ? width - photoWidth : width;
  const pad = px(tall ? 80 : wide ? 64 : 48);
  const inner = panelWidth - pad * 2;
  const column = Math.floor((inner - px(32) * 2) / 3);
  return (
    <AbsoluteFill style={{ backgroundColor: PAPER, flexDirection: wide ? "row" : "column" }}>
      <Photos photos={props.photos} width={photoWidth} height={photoHeight} />
      <View style={{ width: panelWidth, height: wide ? height : height - photoHeight, padding: pad, justifyContent: "center", gap: px(tall ? 48 : wide ? 36 : 14) }}>
        <Animate in="fade-up" inFrames={16} delay={6}>
          {props.status === "" ? null : (
            <FitText within={inner} max={px(40)} color={ACCENT} fontFamily={BODY} fontWeight={700} letterSpacing={px(6)}>
              {props.status.toUpperCase()}
            </FitText>
          )}
        </Animate>
        <Animate in="fade-up" inFrames={18} delay={14}>
          <View style={{ gap: px(12) }}>
            <FitText within={inner} lines={2} max={px(tall ? 84 : wide ? 76 : 50)} color={INK} fontFamily={DISPLAY} fontWeight={S.typography.displayWeight}>
              {props.title}
            </FitText>
            {props.address === "" ? null : (
              <FitText within={inner} max={px(wide || tall ? 46 : 40)} color={MUTED} fontFamily={BODY} fontWeight={500}>
                {props.address}
              </FitText>
            )}
          </View>
        </Animate>
        <Animate in="fade-up" inFrames={18} delay={30}>
          <FitText within={inner} max={px(tall ? 140 : wide ? 124 : 88)} color={ACCENT} fontFamily={DISPLAY} fontWeight={S.typography.displayWeight}>
            {props.price}
          </FitText>
        </Animate>
        <Animate in="fade-up" inFrames={18} delay={46}>
          <View style={{ flexDirection: "row", gap: px(32), width: inner }}>
            <Spec value={`${props.beds}`} label={props.beds === 1 ? "bed" : "beds"} width={column} />
            <Spec value={`${props.baths}`} label={props.baths === 1 ? "bath" : "baths"} width={column} />
            <Spec value={props.area} label="floor area" width={column} />
          </View>
        </Animate>
      </View>
    </AbsoluteFill>
  );
}

function End(props: Props) {
  const px = useUnit();
  return (
    <AbsoluteFill style={{ backgroundColor: ACCENT, alignItems: "center", justifyContent: "center", gap: px(48), padding: px(96) }}>
      <Animate in="fade-up" inFrames={18} delay={10}>
        <Text style={{ color: ON_ACCENT, fontFamily: DISPLAY, fontSize: px(132), fontWeight: S.typography.displayWeight, textAlign: "center" }}>Book a viewing</Text>
      </Animate>
      <Animate in="fade-up" inFrames={18} delay={22}>
        <View style={{ alignItems: "center", gap: px(16) }}>
          <Text style={{ color: ON_ACCENT, fontFamily: BODY, fontSize: px(84), fontWeight: 700, textAlign: "center" }}>{props.contact}</Text>
          <Text style={{ color: ON_ACCENT, fontFamily: BODY, fontSize: px(54), fontWeight: 500, textAlign: "center" }}>{props.agent}</Text>
        </View>
      </Animate>
      <Animate in="fade-up" inFrames={18} delay={34}>
        <Text style={{ color: ON_ACCENT, fontFamily: BODY, fontSize: px(50), fontWeight: 500, textAlign: "center" }}>{props.address}</Text>
      </Animate>
    </AbsoluteFill>
  );
}

function Video(props: Props) {
  const transition = { type: "wipe" as const, timing: linearTiming({ durationInFrames: TRANSITION_FRAMES }) };
  const items: TransitionItem[] = [
    { durationInFrames: HOME_FRAMES, component: () => <Home {...props} /> },
    { durationInFrames: END_FRAMES, component: () => <End {...props} />, transition },
  ];
  return <AbsoluteFill style={{ backgroundColor: PAPER }}>{transitionSeries(items)}</AbsoluteFill>;
}

function Styled(props: Props) {
  return (
    <ThemeProvider theme={STYLE}>
      <Video {...props} />
    </ThemeProvider>
  );
}

mount(() => (
  <Composition id="main" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} schema={listingSchema} component={Styled} />
));
