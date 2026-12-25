import { Image, mount, Text, View, type JSX } from "nsh";
import {
  AbsoluteFill,
  Animate,
  Composition,
  Schema,
  Sequence,
  interpolate,
  useCurrentFrame,
  useUnit,
  useVideoConfig,
  stylePresets,
  ThemeProvider,
  type StyleId,
} from "supermotion";

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 30;
const DURATION = 450;

const STYLE: StyleId = "atelier-bloom";
const S = stylePresets[STYLE];

const PAPER = S.palette.ground;
const INK = S.palette.ink;
const ACCENT = S.palette.accent;
const DISPLAY = S.typography.displayFamily;
const BODY = S.typography.bodyFamily;
const TITLE_FRAMES = 75;
const END_FRAMES = 75;
const PHOTO_END = DURATION - END_FRAMES;
const FADE_FRAMES = 14;

function picture(sky: string, far: string, near: string, sun: string, at: number): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(
    `<svg xmlns='http://www.w3.org/2000/svg' width='1600' height='1200' viewBox='0 0 1600 1200'><rect width='1600' height='1200' fill='${sky}'/><circle cx='${at}' cy='380' r='130' fill='${sun}'/><path d='M0 760Q300 540 640 720T1600 660V1200H0Z' fill='${far}'/><path d='M0 920Q440 760 860 940T1600 880V1200H0Z' fill='${near}'/></svg>`,
  )}`;
}

const SAMPLE_PHOTOS = [
  picture("#f6c9a8", "#c4717f", "#6e3f5c", "#ffe9b0", 940),
  picture("#a9d3ea", "#4f8f9c", "#24566b", "#fff4c2", 660),
  picture("#cfe3c4", "#74a06a", "#3c6249", "#f7d774", 900),
  picture("#2f3a66", "#56508a", "#221f42", "#f1ead8", 720),
];

const SAMPLE_CAPTIONS = ["First evening on the shore", "Out on the water", "The long walk home", "Lights out"];

const slideshowSchema = Schema.object({
  title: Schema.string({ minLength: 1, maxLength: 36, default: "Summer by the sea" }),
  subtitle: Schema.string({ maxLength: 48, default: "Ten days in August" }),
  photos: Schema.array(Schema.string(), { maxItems: 6, default: [] }),
  captions: Schema.array(Schema.string({ maxLength: 40 }), { maxItems: 6, default: [] }),
  ending: Schema.string({ maxLength: 36, default: "Until next year" }),
});

type Props = ReturnType<typeof slideshowSchema.parse>;

const CLAMP = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;

function Photo(props: { src: string; index: number; frames: number }) {
  const frame = useCurrentFrame();
  const { width, height } = useVideoConfig();
  const drift = () => interpolate(frame(), [0, props.frames], [0, 1], CLAMP);
  const scale = () => (props.index % 2 === 0 ? 1.04 + 0.1 * drift() : 1.14 - 0.1 * drift());
  const shift = () => (props.index % 4 < 2 ? 1 : -1) * (drift() - 0.5) * width * 0.02;
  return (
    <AbsoluteFill style={{ opacity: props.index === 0 ? 1 : interpolate(frame(), [0, FADE_FRAMES], [0, 1], CLAMP) }}>
      <Image src={props.src} style={{ width, height, objectFit: "cover", transform: `translateX(${shift()}px) scale(${scale()})` }} />
    </AbsoluteFill>
  );
}

function Plate(props: { children: JSX.Element | JSX.Element[] | (JSX.Element | null)[]; bottom: number; frames: number }) {
  const px = useUnit();
  const frame = useCurrentFrame();
  const shown = () => interpolate(frame(), [0, 10, props.frames - 10, props.frames], [0, 1, 1, 0], CLAMP);
  return (
    <View style={{ position: "absolute", left: 0, right: 0, bottom: props.bottom, alignItems: "center", opacity: shown(), transform: `translateY(${(1 - shown()) * px(30)}px)` }}>
      <View style={{ maxWidth: "88%", alignItems: "center", gap: px(12), paddingHorizontal: px(56), paddingVertical: px(28), borderRadius: px(36), backgroundColor: PAPER, boxShadow: `0 ${px(16)}px ${px(48)}px rgba(0, 0, 0, 0.3)` }}>
        {props.children}
      </View>
    </View>
  );
}

function Video(props: Props) {
  const px = useUnit();
  const { width, height } = useVideoConfig();
  const photos = props.photos.length === 0 ? SAMPLE_PHOTOS : props.photos;
  const captions = props.photos.length === 0 && props.captions.length === 0 ? SAMPLE_CAPTIONS : props.captions;
  const slot = (PHOTO_END - TITLE_FRAMES) / photos.length;
  const start = (index: number): number => (index === 0 ? 0 : Math.round(TITLE_FRAMES + index * slot));
  const next = (index: number): number => (index === photos.length - 1 ? DURATION : start(index + 1));
  const bottom = px(height > width ? 280 : 96);
  return (
    <AbsoluteFill style={{ backgroundColor: PAPER }}>
      {photos.map((src, index) => (
        <Sequence from={start(index)} durationInFrames={Math.min(DURATION, next(index) + FADE_FRAMES) - start(index)}>
          <Photo src={src} index={index} frames={next(index) - start(index) + FADE_FRAMES} />
        </Sequence>
      ))}
      <Sequence durationInFrames={TITLE_FRAMES}>
        <Plate bottom={bottom} frames={TITLE_FRAMES}>
          <Text style={{ color: INK, fontFamily: DISPLAY, fontSize: px(height > width ? 96 : 108), fontWeight: S.typography.displayWeight, textAlign: "center" }}>{props.title}</Text>
          {props.subtitle === "" ? null : <Text style={{ color: ACCENT, fontFamily: BODY, fontSize: px(52), fontWeight: 600, textAlign: "center" }}>{props.subtitle}</Text>}
        </Plate>
      </Sequence>
      {photos.map((_, index) => {
        const from = index === 0 ? TITLE_FRAMES : start(index) + FADE_FRAMES;
        const frames = Math.min(PHOTO_END, next(index)) - from;
        const caption = captions[index] ?? "";
        return caption === "" ? null : (
          <Sequence from={from} durationInFrames={frames}>
            <Plate bottom={bottom} frames={frames}>
              <Text style={{ color: INK, fontFamily: BODY, fontSize: px(60), fontWeight: 600, textAlign: "center" }}>{caption}</Text>
            </Plate>
          </Sequence>
        );
      })}
      <Sequence from={PHOTO_END} durationInFrames={END_FRAMES}>
        <End text={props.ending} width={width} />
      </Sequence>
    </AbsoluteFill>
  );
}

function End(props: { text: string; width: number }) {
  const px = useUnit();
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: PAPER, alignItems: "center", justifyContent: "center", padding: px(96), opacity: interpolate(frame(), [0, FADE_FRAMES], [0, 1], CLAMP) }}>
      <Animate in="fade-up" inFrames={18} delay={10}>
        <Text style={{ color: INK, fontFamily: DISPLAY, fontSize: px(96), fontWeight: S.typography.displayWeight, textAlign: "center" }}>{props.text}</Text>
      </Animate>
    </AbsoluteFill>
  );
}

function Styled(props: Props) {
  return (
    <ThemeProvider theme={STYLE}>
      <Video {...props} />
    </ThemeProvider>
  );
}

mount(() => (
  <Composition id="main" width={WIDTH} height={HEIGHT} fps={FPS} durationInFrames={DURATION} schema={slideshowSchema} component={Styled} />
));
