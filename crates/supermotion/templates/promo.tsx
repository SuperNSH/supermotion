import { Image, mount, Text, View, type JSX } from "nsh";
import {
  AbsoluteFill,
  Animate,
  Composition,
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
const DURATION = 360;

const STYLE: StyleId = "neobrutal-zine";
const S = stylePresets[STYLE];

const PAPER = S.palette.ground;
const INK = S.palette.ink;
const RED = S.palette.accent;
const CARD = S.palette.surface;
const DISPLAY = S.typography.displayFamily;
const BODY = S.typography.bodyFamily;
const HOOK_FRAMES = 100;
const PRODUCT_FRAMES = 164;
const END_FRAMES = 120;
const TRANSITION_FRAMES = 12;

const SAMPLE_PHOTO = `data:image/svg+xml;utf8,${encodeURIComponent(
  "<svg xmlns='http://www.w3.org/2000/svg' width='1000' height='1000'><defs><linearGradient id='b' x1='0' y1='0' x2='1' y2='1'><stop offset='0' stop-color='#a8e6ff'/><stop offset='1' stop-color='#6a7dff'/></linearGradient></defs><rect width='1000' height='1000' fill='url(#b)'/><ellipse cx='500' cy='860' rx='320' ry='44' fill='#1b2a6b' opacity='0.3'/><path d='M370 400C370 180 630 180 630 400' fill='none' stroke='#0a0a0a' stroke-width='36'/><path d='M255 380H745L805 850H195Z' fill='#ff9f1a' stroke='#0a0a0a' stroke-width='14' stroke-linejoin='round'/><rect x='400' y='540' width='200' height='130' rx='20' fill='#fff' stroke='#0a0a0a' stroke-width='10'/><circle cx='500' cy='605' r='34' fill='#ff3b21'/></svg>",
)}`;

const promoSchema = Schema.object({
  store: Schema.string({ maxLength: 24, default: "Harbour Goods" }),
  headline: Schema.string({ minLength: 1, maxLength: 28, default: "Summer sale" }),
  discount: Schema.string({ minLength: 1, maxLength: 12, default: "35% off" }),
  product: Schema.string({ minLength: 1, maxLength: 36, default: "Canvas weekend bag" }),
  was: Schema.string({ maxLength: 12, default: "$120" }),
  price: Schema.string({ minLength: 1, maxLength: 12, default: "$78" }),
  photo: Schema.string({ default: "" }),
  until: Schema.string({ maxLength: 36, default: "Ends Sunday night" }),
  link: Schema.string({ maxLength: 40, default: "harbourgoods.example" }),
});

type Props = ReturnType<typeof promoSchema.parse>;

function fit(text: string, size: number, width: number): number {
  return Math.floor(Math.min(size, width / (Math.max(1, text.length) * 0.62)));
}

function Line(props: { text: string; size: number; color: string; weight?: number; family?: string }) {
  return (
    <Text
      style={{
        color: props.color,
        fontFamily: props.family ?? DISPLAY,
        fontSize: props.size,
        fontWeight: props.weight ?? S.typography.displayWeight,
        lineHeight: Math.round(props.size * 1.14),
        textTransform: "uppercase",
        textAlign: "center",
      }}
    >
      {props.text}
    </Text>
  );
}

function Headline(props: { text: string; size: number; width: number; color: string }) {
  const { width, height } = useVideoConfig();
  const words = props.text.split(" ").filter((word) => word !== "");
  const lines = width > height || words.length > 3 ? [props.text] : words;
  const size = fit("x".repeat(Math.max(...lines.map((line) => line.length))), props.size, props.width);
  return (
    <View style={{ alignItems: "center" }}>
      {lines.map((line) => (
        <Line text={line} size={size} color={props.color} />
      ))}
    </View>
  );
}

function Block(props: { text: string; size: number; background: string; color: string; tilt: number }) {
  const px = useUnit();
  return (
    <View
      style={{
        paddingHorizontal: px(44),
        paddingVertical: px(14),
        backgroundColor: props.background,
        borderWidth: px(8),
        borderColor: INK,
        borderRadius: px(16),
        boxShadow: `${px(14)}px ${px(14)}px 0 ${INK}`,
        transform: `rotate(${props.tilt}deg)`,
      }}
    >
      <Line text={props.text} size={props.size} color={props.color} />
    </View>
  );
}

function Scene(props: { background: string; children: JSX.Element | JSX.Element[] | (JSX.Element | null)[] }) {
  const px = useUnit();
  return (
    <AbsoluteFill style={{ backgroundColor: props.background, alignItems: "center", justifyContent: "center", gap: px(52), padding: px(80) }}>
      {props.children}
    </AbsoluteFill>
  );
}

function Hook(props: Props) {
  const px = useUnit();
  const { width } = useVideoConfig();
  const room = width - px(240);
  return (
    <Scene background={PAPER}>
      <Animate in="fade-down" inFrames={14}>
        <Line text={props.store} size={px(64)} color={INK} />
      </Animate>
      <Animate in="zoom" inFrames={16} delay={6}>
        <Headline text={props.headline} size={px(230)} width={room} color={INK} />
      </Animate>
      <Animate in="fade-up" inFrames={16} delay={18}>
        <Block text={props.discount} size={fit(props.discount, px(180), room - px(100))} background={RED} color={INK} tilt={-4} />
      </Animate>
    </Scene>
  );
}

function Product(props: Props) {
  const px = useUnit();
  const { width, height } = useVideoConfig();
  const frame = useCurrentFrame();
  const zoom = () => interpolate(frame(), [0, PRODUCT_FRAMES], [1, 1.08], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const wide = width > height;
  const side = wide ? px(800) : height > width ? px(880) : px(480);
  const text = wide ? width - side - px(280) : width - px(200);
  return (
    <AbsoluteFill
      style={{ backgroundColor: S.palette.surfaceAlt, flexDirection: wide ? "row" : "column", alignItems: "center", justifyContent: "center", gap: wide ? px(100) : px(48) }}
    >
      <Animate in="fade-right" inFrames={18}>
        <View style={{ width: side, height: side, borderWidth: px(10), borderColor: INK, borderRadius: px(32), overflow: "hidden", backgroundColor: CARD, boxShadow: `${px(18)}px ${px(18)}px 0 ${INK}` }}>
          <Image src={props.photo === "" ? SAMPLE_PHOTO : props.photo} style={{ width: side - px(20), height: side - px(20), objectFit: "cover", transform: `scale(${zoom()})` }} />
        </View>
      </Animate>
      <View style={{ width: text, alignItems: "center", gap: px(24) }}>
        <Animate in="fade-up" inFrames={14} delay={12}>
          <Line text={props.product} size={fit(props.product, px(68), text)} color={INK} />
        </Animate>
        {props.was === "" ? null : (
          <Animate in="fade-up" inFrames={14} delay={24}>
            <View style={{ paddingHorizontal: px(12) }}>
              <Line text={props.was} size={px(88)} color={S.palette.inkMuted} weight={500} />
              <View style={{ position: "absolute", left: 0, right: 0, top: "48%", height: px(10), backgroundColor: RED, transform: "rotate(-8deg)" }} />
            </View>
          </Animate>
        )}
        <Animate in="zoom" inFrames={18} delay={40}>
          <Block text={props.price} size={fit(props.price, px(150), text - px(100))} background={RED} color={INK} tilt={-3} />
        </Animate>
      </View>
    </AbsoluteFill>
  );
}

function End(props: Props) {
  const px = useUnit();
  const { width } = useVideoConfig();
  const room = width - px(200);
  return (
    <Scene background={RED}>
      <Animate in="fade-up" inFrames={16} delay={8}>
        <Headline text={props.headline} size={px(170)} width={room} color={INK} />
      </Animate>
      <Animate in="zoom" inFrames={18} delay={18}>
        <Block text="Shop now" size={px(110)} background={PAPER} color={INK} tilt={-2} />
      </Animate>
      <Animate in="fade-up" inFrames={16} delay={30}>
        <View style={{ alignItems: "center", gap: px(16) }}>
          <Line text={props.until} size={fit(props.until, px(64), room)} color={INK} />
          <Text style={{ color: INK, fontFamily: BODY, fontSize: px(56), fontWeight: 700 }}>{props.link}</Text>
        </View>
      </Animate>
    </Scene>
  );
}

function Video(props: Props) {
  const transition = { type: "wipe" as const, timing: linearTiming({ durationInFrames: TRANSITION_FRAMES }) };
  const items: TransitionItem[] = [
    { durationInFrames: HOOK_FRAMES, component: () => <Hook {...props} /> },
    { durationInFrames: PRODUCT_FRAMES, component: () => <Product {...props} />, transition },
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
  <Composition id="main" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} schema={promoSchema} component={Styled} />
));
