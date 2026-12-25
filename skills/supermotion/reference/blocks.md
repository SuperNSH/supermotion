# UI Blocks, Code, Text & TeX Maths

Reusable motion UI blocks, syntax-highlighted code and terminals, renderer-measured typography, and RaTeX maths. Every component is a pure function of its frame and inherits `<ThemeProvider>` automatically unless overridden.

## 1. UI Blocks & Device Frames

Common props (`BlockBase`): `durationInFrames` (fades out over its last 12 frames), `theme` (`{ accent, foreground, background, fontFamily }`, defaulting to `toBlockTheme(useTheme())` or `DEFAULT_BLOCK_THEME`), and `style` (merged onto root). Colors must be `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, or `rgba()`. Text and strokes scale with `min(width, height) / 1080`.

### Taste Rules for Device Frames & KPI Cards
- **`<BrowserFrame theme="auto" | "dark" | "light">`:** Default `"auto"` inspects `useTheme().palette.ground` luminance so dark scenes automatically receive sleek dark macOS chrome (`#0f172a` bar, subtle hairline border) instead of bright white `#e5e7eb`. Pass `theme="dark"` explicitly on dark scenes outside a dark `<ThemeProvider>`. **Never wrap `<BrowserFrame>` inside `<Effects>`** — apply `<Effects split={...}>` inside its children around the viewport media only.
- **`<PhoneFrame theme="auto" | "dark" | "light">`:** Matches scene ground luminance by default.
- **`<StatCard>`:** Respects `useTheme().surface`: on flat/editorial styles (`shadow === "none"`), renders a crisp `1px` hairline card with zero muddy drop shadow and clean `KICKER / BIG NUMERAL / FOOTNOTE` hierarchy. Prefer uniform hairline `<StatCard>` / `<Counter>` rows over `<CountFlip>` split-flap tiles in editorial grids.

### Scrolling inside a laptop

`Scrolly` needs its height in pixels, so fix the laptop width and derive the screen height from it:

```tsx
const px = useUnit();
const width = Math.round(useVideoConfig().width * 0.74);
const screen = Math.round(width * 0.55 - 2 * px(16) - 4);
<LaptopFrame style={{ width }}>
  <Scrolly height={screen} anchors={[{ at: 0, y: 0 }, { at: 60, y: px(520) }]}>
    <Page />
  </Scrolly>
</LaptopFrame>
```

### Block Exports

| Export | Key Props | Draws |
|---|---|---|
| `DEFAULT_BLOCK_THEME` | `BlockTheme` | Default fallback block palette. |
| `useUnit` | — | Returns `(points) => pixels` for this frame; see below. |
| `BrowserFrame` | `url?, theme?: "auto" \| "dark" \| "light", children?` | Browser window with traffic lights and address bar around `children`. |
| `PhoneFrame` | `theme?: "auto" \| "dark" \| "light", variant?: "notch" \| "island" \| "punch-hole", children?` | Phone bezel around `children`, with a camera cutout. Default `"island"`. Content taller than the screen is not clipped, so put it in a `<Scrolly>`. |
| `TabletFrame` | `theme?: "auto" \| "dark" \| "light", children?` | 4:3 tablet around `children`: wide in a wide composition, otherwise tall. Clips to its screen. |
| `LaptopFrame` | `children?` | Laptop lid and base around `children`. |
| `StatCard` | `value, label, prefix?, suffix?, decimals?, countFrames? = 48, kicker?, footnote?, accentRule?` | Animated KPI card; hairline editorial styling under flat themes, responsive to numeric `style.width`. The numeral uses tabular figures. |
| `TitleCard` | `title, subtitle?, eyebrow?, align?` | Full-frame title with accent rule, eyebrow, and subtitle. |
| `LowerThird` | `name, title?, side?` | Left or right name/role lower third. |
| `QuoteCard` | `quote, author?, role?` | Full-frame pull quote with accent mark and attribution. |
| `ListReveal` | `items, numbered?, stagger? = 10` | Staggered rows (7 items max). |
| `Countdown` | `seconds` (`0.001..99`), `label?, doneLabel? = "Go"` | Ring countdown; `doneLabel` replaces numeral at 0. |
| `CallToAction` | `label, url?` | CTA pill with optional URL line. |
| `ProgressBar` | `position?, height?, color?, markers?, theme?, style?` | Composition progress bar (`markers`: frame numbers). |
| `Cursor` | `path: { frame, x, y }[], clicks?: number[], size?, color?` | Animated pointer in parent box with click ripples. |
| `cursorZoom` | `(path, clicks, frame, { scale? = 1.6, ramp? = 12, hold? = 30 }) => { scale, x, y }` | Zooms into each click of a `Cursor` path. It eases in over the `ramp` frames before a click, holds `hold` frames and eases out over `ramp`. Clicks less than `hold + 2 * ramp` frames apart stay zoomed and pan from one to the next. |
| `Connector` | `from, to, bend?, drawFrames?, delay?, color?, width?, arrow?` | Curved connector in parent box. |
| `Watermark` | `text? \| src?, corner?, opacity?` | Subtle corner mark. |
| `SafeArea` | `format: "reels" \| "landscape" \| "square", guides?, children?` | Platform-safe margin container (`guides` overlays boundary lines). |
| `Badge` | `label, tone?: "accent" \| "neutral" \| "success" \| "warning"` | Pill badge. |
| `Milestones` | `items: MilestoneItem[], orientation?, stagger? = 14` | Dated steps (max 6 horizontal, 5 vertical). |
| `Comparison` | `before, after, labels?, split?: Animatable<number>` | Full-frame split-wipe comparison handle. |
| `Testimonial` | `quote, name, role?, avatar?, rating?` | Review card with stars and avatar. |
| `SocialPost` | `name, handle, body, avatar?, image?, likes?, time?` | Social card with optional image and engagement counts. |
| `Chat` | `messages: ChatMessage[], interval? = 40, typing? = 22` | Sequential chat bubbles with typing indicator. |
| `Notification` | `title, body?, app?` | System notification banner near top. |
| `EndScreen` | `title, subtitle?, actions?, logo?` | Closing title with action pills entering ~30 f in. |
| `LogoReveal` | `name, tagline?, markPath?` | Springing mark + word-by-word fitted name. |
| `SplitScreen` | `left, right, ratio?` (`0.05..0.95`) | Side-by-side full-frame split. |
| `PictureInPicture` | `children?, corner?, size? (0.05..0.9), inset?, aspect?` | Rounded PiP inset. |
| `Marquee` | `items, speed? = 4, size?, weight?` | Continuous looping marquee. |
| `Spotlight` | `x, y, radius, dim?, feather?, children?` | Full-frame dim overlay with soft circular cutout (`x`, `y` animatable frame pixels). |
| `Icon` | `name? \| path? \| svg?, size? = 64, color?, strokeWidth? = 2, filled?, drawFrames?` | A Lucide icon by `name`, or a 24-unit SVG path or markup of your own (`drawFrames` traces the stroke in). See below. |
| `QrCode` | `value, ecc?: "L"\|"M"\|"Q"\|"H", size?, foreground?, background?, quietZone? = 4` | Byte-mode QR code (versions 1–10). |
| `qrMatrix` | `(value, ecc?) => boolean[][]` | Raw QR boolean matrix. |

Limits: `ListReveal` caps at 7 rows, `Milestones` at 5 vertical / 6 horizontal, `Countdown` at 99 s, `QrCode` at version 10. Place `Cursor` and `Connector` in the same parent as the targets they point at.

Put `cursorZoom` on a wrapper around the content and its `Cursor`, in the same coordinates as the path:

```tsx
const zoom = () => cursorZoom(path, clicks, frame());
<View style={{ width: 1920, height: 1080, transformOrigin: "0px 0px", transform: `translate(${zoom().x}px, ${zoom().y}px) scale(${zoom().scale})` }}>
```

Types: `CursorZoomOptions`, `CursorZoom`.

### Icons by name

```tsx
<Icon name="rocket" size={160} color="#38bdf8" drawFrames={30} />
<Icon name="heart" size={160} color="#f43f5e" filled />
```

`name` is one of 2,207 icons of Lucide 1.96.0, built into the program, or one of the 325 older names Lucide still accepts (`home` is `house`). Names are lower case with hyphens, as listed at https://lucide.dev/icons. A name that is not there stops the render with the nearest ones: `Icon: no icon "rocet"; did you mean "rocket"?`.

- Give exactly one of `name`, `path` and `svg`. `color`, `strokeWidth`, `filled` and `drawFrames` apply to `name` and `path`; `svg` markup keeps its own paint.
- With `drawFrames`, all lines start together at the same speed, so the longest line ends last. A filled icon fades in instead.
- `filled` with `name` fills the shape and strokes its outline. It suits closed shapes such as `heart`, `star` or `house`. Open lines, as in `shopping-cart`, are closed with a straight edge. For a see-through filled icon, set `style={{ opacity: 0.5 }}` on an opaque color: a see-through `color` shows where the outline overlaps the fill.
- Lucide has no company logos. The Bluetooth and Creative Commons marks it does have are left out; use `svg` with the owner's file for a logo.
- Names work in renders and in `supermotion preview`. In your own app with a `<Player>`, a `name` throws; give `path` or `svg` there.

### Copy-in items (`supermotion add`)

`supermotion add <name>` writes an item's source to `components/` and records it in `supermotion.lock.json`; the file is yours to edit. `--list` shows what there is, `--dry-run` writes nothing, `--force` replaces a file you changed or one another item (or the same name from another source) installed, `--diff` prints how your files differ from the incoming ones. A folder with an `item.json`, or its http(s) address (`--allow-network`), works in place of a name; `--allow-license <id>` accepts another licence. That code runs when you render.

The `text-*` items paint only their letters, so they sit over a background, a picture or a video. `backdrop` also fills the frame with `theme.background`.

| Item | Import | Draws |
|---|---|---|
| `divider` | `import { Divider } from "./components/divider"` | A rounded line that draws itself from the middle: `color?, width? = 480, thickness? = 4, drawInFrames? = 20`. |
| `caption-box` | `import { CaptionBox } from "./components/caption-box"` | The spoken word gets a filled box: `words, variant? = box\|marker\|underline, theme?, placement?`. |
| `caption-bounce` | `import { CaptionBounce } from "./components/caption-bounce"` | Each word comes in as spoken: `words, variant? = pop\|drop\|rise\|stamp, theme?, placement?`. |
| `caption-one-word` | `import { CaptionOneWord } from "./components/caption-one-word"` | One huge word at a time: `words, theme?, placement? = center`. |
| `caption-speaker` | `import { CaptionSpeaker } from "./components/caption-speaker"` | Colours and names per speaker: `words` (each with `speaker`, at most 8 speakers), `names?, theme?, placement?`. One speaker shows at a time: a word ends when the next one starts. |
| `caption-subtitle` | `import { CaptionSubtitle } from "./components/caption-subtitle"` | Calm two-line subtitle on a dark strip: `words, theme?, placement?`. |
| `lower-third-bar` | `import { LowerThirdBar } from "./components/lower-third-bar"` | Name and role with an accent: `name, role?, variant? = bar\|underline\|side-rule, theme?, durationInFrames?`. |
| `lower-third-block` | `import { LowerThirdBlock } from "./components/lower-third-block"` | Name in colour blocks: `name, role?, variant? = block\|stacked\|kicker, theme?, durationInFrames?`. |
| `lower-third-pill` | `import { LowerThirdPill } from "./components/lower-third-pill"` | Rounded name pill: `name, role?, avatar?, variant? = soft\|glass\|outline, theme?, durationInFrames?`. |
| `lower-third-reveal` | `import { LowerThirdReveal } from "./components/lower-third-reveal"` | Name wiped up from behind a mask: `name, role?, theme?, durationInFrames?`. |
| `headline-slam` | `import { HeadlineSlam } from "./components/headline-slam"` | Full-frame headline that slams in: `headline` (at most 40 characters), `theme?, durationInFrames?`. |
| `title-lockup` | `import { TitleLockup } from "./components/title-lockup"` | Full-frame label, headline and subline: `headline, label?, subline?, theme?, durationInFrames?`. |
| `chapter-card` | `import { ChapterCard } from "./components/chapter-card"` | Full-frame section number and title: `number` (0 to 99), `title, theme?, durationInFrames?`. |
| `callout-circle` | `import { CalloutCircle } from "./components/callout-circle"` | Hand-drawn mark on a spot: `target` {x, y, width, height} as fractions of the frame, `label?` (at most 80 characters), `variant? = ring\|box\|underline\|arrow, theme?, durationInFrames?`. |
| `step-badge` | `import { StepBadge } from "./components/step-badge"` | Numbered markers over a screenshot: `steps` (1 to 8 of {x, y, label?}, fractions), `everyFrames? = 15, theme?, durationInFrames?`. |
| `click-ripple` | `import { ClickRipple } from "./components/click-ripple"` | Pointer that ripples on each click: `clicks` (1 to 20 of {x, y, frame}), `variant? = click\|tap, theme?, durationInFrames?`. |
| `zoom-callout` | `import { ZoomCallout } from "./components/zoom-callout"` | Magnified inset of a region of its children: `region` {x, y, width, height} as fractions, `zoom? = 2.5, label?, theme?, durationInFrames?`. The children are drawn twice. |
| `keystroke` | `import { Keystroke } from "./components/keystroke"` | Keys pressed one after another: `keys` (1 to 5, at most 10 characters each), `label?, theme?, durationInFrames?`. |
| `cta-lockup` | `import { CtaLockup } from "./components/cta-lockup"` | Full-frame ending with a button, the link and its QR code: `label, url, title?, theme?, durationInFrames?`. |
| `progress-chapters` | `import { ProgressChapters } from "./components/progress-chapters"` | Progress bar split into chapters: `chapters` (1 to 8 of {label, from}, the first from 0), `theme?, durationInFrames?`. |
| `ai-chat` | `import { AiChat } from "./components/ai-chat"` | A prompt typed and sent, then the answer streams in: `prompt` (at most 160 characters), `answer` (at most 420), `assistant? = "Assistant", theme?, durationInFrames?`. |
| `agent-run` | `import { AgentRun } from "./components/agent-run"` | Steps going from waiting to done: `steps` (1 to 6 of {label, detail?}), `title?, theme?, durationInFrames?`. |
| `file-tree` | `import { FileTree } from "./components/file-tree"` | Folders opening down to one file: `paths` (end a folder with `/`, at most 14 visible rows), `highlight, title?, theme?, durationInFrames?`. |
| `bento-grid` | `import { BentoGrid } from "./components/bento-grid"` | Unequal tiles arriving in turn: `tiles` (2 to 6 of {title, stat?, body?}), `theme?, durationInFrames?`. |
| `feature-list` | `import { FeatureList } from "./components/feature-list"` | Icon, title and line rows: `features` (1 to 5 of {title, line?, icon?}, icon is SVG path data in a 24-unit box), `heading?, theme?, durationInFrames?`. |
| `pricing-cards` | `import { PricingCards } from "./components/pricing-cards"` | Plans with one raised: `plans` (2 or 3 of {name, price, period?, features, action?}, at most 4 features), `highlight? = 1, theme?, durationInFrames?`. |
| `toast-stack` | `import { ToastStack } from "./components/toast-stack"` | Notifications piling up, newest on top: `toasts` (1 to 5 of {title, body?, icon?}), `theme?, durationInFrames?`. |
| `search-type` | `import { SearchType } from "./components/search-type"` | A query typed into a search field with results appearing under it: `query` (at most 40 characters), `results` (1 to 5 of {title, detail?}), `placeholder? = "Search", theme?, durationInFrames?`. |
| `toggle-settings` | `import { ToggleSettings } from "./components/toggle-settings"` | Settings rows whose switches flip one by one: `settings` (1 to 6 of {label, detail?, on? = true}), `title?, theme?, durationInFrames?`. |
| `diff-view` | `import { DiffView } from "./components/diff-view"` | Removed lines turn red and added lines open in green: `lines` (1 to 14 strings starting with `+`, `-` or a space, at most 45 characters), `title? = "Changes", theme?, durationInFrames?`. |
| `node-beam` | `import { NodeBeam } from "./components/node-beam"` | Boxes joined to a hub by lines with light travelling along them: `sources` (1 to 4 names), `hub, targets?` (0 to 4), `theme?, durationInFrames?`. |
| `orbit-icons` | `import { OrbitIcons } from "./components/orbit-icons"` | Icons circling a name: `center` (at most 10 characters), `icons?` (2 to 10 SVG paths in a 24-unit box), `theme?, durationInFrames?`. |
| `card-stack` | `import { CardStack } from "./components/card-stack"` | Cards brought to the front one by one: `cards` (2 to 5 of {title, body?}), `variant? = "stack" \| "fan" \| "swipe", theme?, durationInFrames?`. |
| `carousel` | `import { Carousel } from "./components/carousel"` | Slides turning one step at a time: `slides` (3 to 8 of {title?, image?}; import a picture and pass it as `image`), `variant? = "flat" \| "ring" \| "arc", theme?, durationInFrames?`. |
| `post-card` | `import { PostCard } from "./components/post-card"` | A post whose counts tick up: `author` (at most 30 characters), `text` (at most 240), `handle?, avatar?` (an imported picture), `likes?, replies?, reposts?` (whole numbers), `theme?, durationInFrames?`. |
| `comment-thread` | `import { CommentThread } from "./components/comment-thread"` | A comment, then its replies: `comment` ({author, text}, text at most 120), `replies` (1 to 3 of {author, text}, text at most 90), `theme?, durationInFrames?`. |
| `rating-stars` | `import { RatingStars } from "./components/rating-stars"` | Stars filling to a score: `score` (0 to 5), `count?, label?, theme?, durationInFrames?`. |
| `logo-wall` | `import { LogoWall } from "./components/logo-wall"` | Names or logos in a grid or moving rows: `logos` (3 to 12 of {name, image?}, name at most 14 characters), `heading?, variant? = "grid" \| "rows", theme?, durationInFrames?`. |
| `avatar-cluster` | `import { AvatarCluster } from "./components/avatar-cluster"` | Overlapping faces with `+N`: `people` (2 to 7 of {name, image?}; initials without a picture), `more?, caption?, theme?, durationInFrames?`. |
| `big-stat` | `import { BigStat } from "./components/big-stat"` | One large number counting up: `value, label, prefix?, suffix?, decimals?` (0 to 2), `change?` (a percentage, its sign picks the arrow), `theme?, durationInFrames?`. |
| `contribution-grid` | `import { ContributionGrid } from "./components/contribution-grid"` | Calendar of activity squares, one column per week, four shades of the accent: `values` (1 to 371 days), `start?` (`"YYYY-MM-DD"`, sets the weekday rows and month names), `title?, theme?, durationInFrames?`. |
| `price-tag` | `import { PriceTag } from "./components/price-tag"` | The old price is struck through, then the new one pops: `price` (at most 14 characters), `was?, label?, theme?, durationInFrames?`. |
| `sale-burst` | `import { SaleBurst } from "./components/sale-burst"` | Discount badge at the top: `text` (at most 10 characters), `caption?` (at most 18 characters, not on `corner`)`, variant? = starburst\|ribbon\|corner, theme?, durationInFrames?`. |
| `photo-card` | `import { PhotoCard } from "./components/photo-card"` | Photo with a caption and a slow zoom: `src, caption?, variant? = polaroid\|frame, tilt?` (-15 to 15)`, theme?, durationInFrames?`. |
| `photo-grid` | `import { PhotoGrid } from "./components/photo-grid"` | Collage that moves between three layouts (two photos: side by side and stacked): `photos` (2 to 6), `caption?, everyFrames? = 45, theme?, durationInFrames?`. |
| `spec-row` | `import { SpecRow } from "./components/spec-row"` | Icons with numbers: `specs` (1 to 5 of {value, label, icon? = bed\|bath\|area\|car\|calendar\|pin, path?}), `theme?, durationInFrames?`. |
| `text-shimmer` | `import { TextShimmer } from "./components/text-shimmer"` | A light in the accent colour passes across the letters: `text` (at most 24 characters), `everyFrames? = 45, backdrop?, theme?, durationInFrames?`. |
| `text-swap` | `import { TextSwap } from "./components/text-swap"` | One word of a sentence keeps changing: `words` (2 to 6, at most 16 characters each), `before?, after?` (at most 30), `everyFrames? = 30, backdrop?, theme?, durationInFrames?`. A sentence too long for one row is stacked. |
| `text-echo` | `import { TextEcho } from "./components/text-echo"` | Fading outline copies above and below a word: `text` (at most 14 characters), `copies? = 3` (1 to 5 on each side), `backdrop?, theme?, durationInFrames?`. Each copy is filled with `theme.background`, so over another layer set that to a colour that suits it. |
| `text-fold` | `import { TextFold } from "./components/text-fold"` | Letters swing down into place one after another: `text` (at most 24 characters), `stagger? = 2, backdrop?, theme?, durationInFrames?`. |
| `text-wave` | `import { TextWave } from "./components/text-wave"` | Letters ride a wave: `text` (at most 24 characters), `variant? = wave\|warp` (`warp` also bunches and spreads them), `periodFrames? = 30, backdrop?, theme?, durationInFrames?`. |
| `bg-grid` | `import { BgGrid } from "./components/bg-grid"` | Full-frame drifting pattern with a soft glow: `variant? = grid\|dots\|hexagons\|stripes\|checks, loopFrames? = 180, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-floor-grid` | `import { BgFloorGrid } from "./components/bg-floor-grid"` | Full-frame grid floor running to a glowing horizon: `loopFrames? = 180, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-streaks` | `import { BgStreaks } from "./components/bg-streaks"` | Full-frame moving streaks: `variant? = meteors\|beams\|speed-lines, loopFrames? = 180, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-flow` | `import { BgFlow } from "./components/bg-flow"` | Full-frame slow liquid colour: `variant? = silk\|liquid-metal\|domain-warp, loopFrames? = 240, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-topo` | `import { BgTopo } from "./components/bg-topo"` | Full-frame drifting contour lines like a map: `loopFrames? = 240, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-rings` | `import { BgRings } from "./components/bg-rings"` | Full-frame expanding rings or a radar sweep: `variant? = ripple\|radar, loopFrames? = 180, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `bg-bokeh` | `import { BgBokeh } from "./components/bg-bokeh"` | Full-frame soft out-of-focus lights drifting: `loopFrames? = 240, theme?, durationInFrames?`. Frame `loopFrames` equals frame 0; `durationInFrames` adds a fade in and out. |
| `kinetic-stack` | `import { KineticStack } from "./components/kinetic-stack"` | Words stack into a block, one per beat: `words` (1 to 8, at most 16 characters each), `everyFrames? = 12, theme?, durationInFrames?`. |
| `spotlight-steps` | `import { SpotlightSteps } from "./components/spotlight-steps"` | Dims all but one area, then moves on: `areas` (1 to 8 of {x, y, width, height, label?}, fractions), `everyFrames? = 45` (above 12), `dim? = 0.72, theme?, durationInFrames?, children?`. |
| `logo-sting` | `import { LogoSting } from "./components/logo-sting"` | Full-frame logo animation with a name: `name` (at most 24 characters), `path?` (SVG path in a 24-unit box, filled), `variant? = draw-on\|assemble\|flash\|rings, theme?, durationInFrames?`. |
| `stage-3d` | `import { Stage3D } from "./components/stage-3d"` | Full-frame studio for a product shot: a round floor, a soft shadow and two lights around its 3D children, which stand at `y = 0`. `size? = 2` (scene units the camera frames), `theme?, durationInFrames?`. |
| `float-3d` | `import { Float3D } from "./components/float-3d"` | Inside `Scene3D` or `Stage3D`: its children hover and tilt, repeating exactly. `position?, lift? = 0.12` (scene units), `tilt? = 5` (degrees), `loopFrames? = 120`. |
| `sparkles-3d` | `import { Sparkles3D } from "./components/sparkles-3d"` | Inside `Scene3D` or `Stage3D`: four-point stars twinkling around a spot, repeating exactly. `position?, radius? = 1.4, count? = 40` (1 to 300), `size? = 0.16, seed? = 1, loopFrames? = 60, theme?, durationInFrames?`. Stars do not show in `quality={{ mode: "path" }}`, which refuses them. |
| `follow-card` | `import { FollowCard } from "./components/follow-card"` | Full-frame profile card whose button gets pressed: `name, handle, avatar?, buttonLabel? = Follow, pressedLabel? = Following, pressAt? = 45, theme?, durationInFrames?`. |
| `outro-grid` | `import { OutroGrid } from "./components/outro-grid"` | Full-frame end screen: `videos` (1 to 3 of {title, image?}), `heading? = Watch next, buttonLabel? = Subscribe, theme?, durationInFrames?`. |

### Sizes: `useUnit()`

`const px = useUnit(); px(48)` gives 48 points on a frame whose short side is 1080, scaled with `min(width, height) / 1080` and rounded, as the blocks above are.

## 2. Code & Terminal

Tokenization runs in the renderer via syntect (`code-tokenize` kit call) over bat's two-face grammars (`ts`, `tsx`, `js`, `rust`, `python`, `go`, `json`, `css`, `html`, `sql`, `bash`, `java`, `c`, `swift`, `kotlin`, `yaml`, `toml`, `diff`; anything else is plain text). Max 500 lines; tabs expand to 4 columns. Default font is bundled `JetBrains Mono` (`charWidth: 0.6` em, ligatures enabled on Latin tokens).

| Export | Key Props / Signature | Notes |
|---|---|---|
| `CodeWindow` | `title?, theme?: CodeTheme \| "auto", badge?, status?, statusRight?, accentColor?, style?, children` | Window chrome with 3 dots, clipping children. `theme="auto"` inherits `<ThemeProvider>` border, shadow, bar, monochrome dots, and accent; optional pulsing status bar. |
| `Code` | `source, lang?, theme? \| "auto", lineNumbers?, highlight?, activeLine?, activeLineSpan? = 1, accentColor?, focus?, diff?, fontSize?, charWidth? = 0.6, lineHeight?, fontFamily?` | All props reactive! Prefer fractional `activeLine={line()}` driven by `Easing.inOut(Easing.cubic)` so the translucent focus band and accent bar glide smoothly between lines instead of snapping `highlight`. |
| `CodeMorph` | `steps: string[], lang?, at: number, theme?, fontSize?, ...` | LCS word-level morph between `steps` (`at` in `0..steps.length - 1`); sized to the largest step so the panel never jumps. |
| `CodeTyping` | `source, lang?, cps? = 28, theme?, fontSize?` | Code-point typing with cursor; panel pre-sized to full source. |
| `Terminal` | `lines: { command, output? }[], prompt? = "$", cps?, outputDelay?, pause?, theme?, fontSize?` | Types commands then prints outputs sequentially. |
| `TerminalReplay` | `src, speed? = 1, idleLimit? = 2, theme?, fontSize?, charWidth?, lineHeight?, fontFamily?, style?` | Replays an asciicast v2 or v3 recording with its colours and timing. See below. |
| `codeThemes` | `Record<"dark" \| "light" \| "dracula" \| "nord" \| "github" \| "monokai", CodePalette>` | Built-in code palettes. |
| `parseCodeHighlight` | `(spec: string \| undefined, lineCount: number) => Set<number>` | Parses 1-based specs (`"3"`, `"3-5"`, `"1, 4-6"`). |
| `useCodeTokens` | `(source: string, lang: string) => () => CodeLine[]` | Reactive token accessor (plain text in live preview). |

```tsx
<CodeWindow theme="auto" title="render.tsx" badge="GPU" status="Deterministic">
  <Code theme="auto" lang="tsx" source={SRC} lineNumbers activeLine={interpolate(frame(), [20, 80], [2, 6], { easing: Easing.inOut(Easing.cubic), extrapolateLeft: "clamp", extrapolateRight: "clamp" })} fontSize={28} />
</CodeWindow>
```

### Replaying a recording

`asciinema rec demo.cast` writes the file. Check it for passwords, tokens and private paths before you publish the video: everything printed is in it.

```tsx
import demo from "./demo.cast?url";

<TerminalReplay src={demo} speed={1.5} idleLimit={2} fontSize={32} />
```

- `speed` is 0.1 to 20. `idleLimit` cuts every pause to that many seconds before the speed applies; left out, it is the recording's own `idle_time_limit`, else 2. The last screen stays once the recording ends.
- Drawn: text, 16, 256 and true colours, reverse video, the cursor, cursor movement, clearing, scroll regions and the alternate screen. Bold, italic and underline are drawn as plain text, and other control codes are ignored.
- The panel is as large as the recording: its columns times `charWidth * fontSize`, its rows times `lineHeight * fontSize`. Set `fontSize` to make it larger; `style` places the block and its width does not scale the panel.
- Limits: a 32 MB file (gzip is read too), 300 columns, 100 rows. A bad line fails the render: `TerminalReplay: line 12 is not an asciicast event`.
- Characters the registered fonts lack, such as Chinese and emoji, need a registered font to look the same on every machine (emoji: see `review`, section 4).

## 3. Measured & Kinetic Text

Layout and splitting run through the renderer's own font shaping so animated glyphs land exactly where a static paragraph puts them. Every component accepts `TextFont` props (`fontFamily`, `fontSize = 48`, `fontWeight = 400`, `fontStyle`, `fontVariant`, `letterSpacing`, `lineHeight`, `textAlign`, `color`). `fontVariant` takes what an NSH `<Text>` takes (`"small-caps"`, `"oldstyle-nums"`, `"lining-nums"`, `"tabular-nums"`, `"proportional-nums"`, one string or an array); measuring and painting both use it. `Counter`, `NumberWheel` and `CountFlip` default to `tabular-nums`, so a counting number does not shift what follows it; pass `["proportional-nums"]` for the font's own spacing.

| Export | Signature / Props | Notes |
|---|---|---|
| `useMeasureText` | `(options: MeasureOptions) => () => TextMeasure` | Returns `{ width, height, ascent, descent, lines }`. `fontVariationSettings` (`'"wdth" 75'`) measures at those axes of a variable font, as a `<Text>` with that style paints it. |
| `measureTextUnits` | `(component, font, text, by: "line" \| "word" \| "char") => () => TextLayout` | Renderer glyph/word/line boxes. |
| `textFit` | `(text, maxWidth, style?, overflow?: "clip" \| "ellipsis" \| string) => () => TextFitResult` | Truncates to fit one line of `maxWidth`. |
| `useTextFit` | `({ text, maxWidth, overflow?, ...font }) => () => TextFitResult` | Object-options form of `textFit`. |
| `breakLines` | `(text, maxWidth, style?, { balance?, hyphenate? }?) => () => string[]` | Wrapped line strings at `maxWidth`. `balance` wraps at the narrowest width that keeps the line count, so the lines come out even. `hyphenate: "en-US"` (American English only) splits a word at a dictionary point when the whole word does not fit, and ends the line with `-`. `useMeasureText` takes both too. Types: `BreakLinesOptions`. |
| `FitText` | `<FitText within max min lines? = 1 balance?>text</FitText>` | Largest font size in `[min, max]` fitting `within` on `<= lines` lines. `balance` evens out two or more lines. |
| `AnimatedText` | `<AnimatedText by? = "word" preset? = "rise" stagger? duration? = 18 delay? maxWidth? maxLines?>text</AnimatedText>` | Splits by `char`, `word`, or `line` (`textPresets`: `rise`, `fade`, `drop`, `scale`, `blur`, `wave`, `flip`, `slide`, `typewriter`, `bounce`). |
| `textPresets` | `readonly TextPreset[]` | The 10 `AnimatedText` presets. |
| `TextAnimator` | `<TextAnimator by? = "char" selectors change axes? ...font>text</TextAnimator>` | Changes each letter (or `word`, `line`) by its weight from 0 to 1. `change` adds to the rest pose: `x`, `y`, `rotate` (degrees), `scale` (0.5 is 1.5x), `opacity` (-1 hides), `color` (needs the `color` prop), `tracking`, `wordSpacing`, `axes` (`{ wght: 400 }` adds to each axis of a variable font; `wght` starts from `fontWeight`, any other axis needs its starting value in the `axes` prop). Several `selectors` multiply; `(index, total, frame) => weight` is a selector too. Layout is measured at mount, so letters that move do not rewrap the line. |
| `rangeSelector` | `rangeSelector({ start? = 0, end? = 100, shape? = "square", smoothness? = 100, easeHigh?, easeLow?, random? })` | `start`, `end` in percent of the letters, spaces not counted; `start`, `end`, `smoothness` may be functions. `shape`: `square`, `ramp-up`, `ramp-down`, `triangle`, `round`, `smooth`. `random` is a seed that shuffles the order. |
| `wigglySelector` | `wigglySelector({ frequency? = 0.05, seed? = 0 })` | Seeded noise per letter; `frequency` is per frame, as in `wiggle`. |
| `Typewriter` | `<Typewriter speed cursor delay maxWidth>text</Typewriter>` | Fixed-position character reveal (no layout jitter). |
| `Counter` | `<Counter from? to durationInFrames? decimals? separators? prefix? suffix? format? easing? />` | Animated counter in tabular figures (`format` overrides `prefix`/`suffix`). |
| `NumberWheel` | `<NumberWheel from? to durationInFrames? decimals? digitWidth? = 0.62 separators? = "," />` | Rolling digit wheels (`>= 0`, max `value * 10^decimals < 2^53`). **`digitWidth` is an em-multiplier in `(0, 4]` (default `0.62`), NOT pixels!** Passing `digitWidth={60}` throws. |
| `Scramble` | `<Scramble delay? durationInFrames? charset? from? = "start" seed? by? = "char">text</Scramble>` | Random glyphs settling in order: `from` is `start`, `end`, `center` (outwards from the middle) or `random`. `by="word"` settles each word at once. `seed` (a whole number from 0) picks the random order and the glyphs. Text and `charset` split by grapheme cluster, so an emoji or an accented letter settles whole. |
| `MotionText` | `<MotionText style? outline? enter? leave? durationInFrames?>text</MotionText>` | Text that enters and leaves by `unit` (`"character"` (default), `"word"`, `"line"`). A step is `{ kind, unit?, duration, stagger?, easing? }` in frames; `kind`: `"fade"`, `"rise"`, `"drop"`, `"pop"`, `"blur"`, `"typewriter"`. `outline`: `{ color, width }` drawn outside the fill. `leave` ends at `durationInFrames` (default: the enclosing `<Sequence>`'s length). |
| `OutlineText` | `<OutlineText strokeColor strokeWidth color>text</OutlineText>` | Round-join stroked text behind fill. |
| `LayeredText` | `<LayeredText strokes? shadows? color? style? ...font>text</LayeredText>` | One line or block with several outlines and shadows. `strokes`: `{ width, color }[]`, `width` in px outside the letter; the widest is painted first. `shadows`: `{ color, x?, y?, blur? }[]`, the first on top. Types: `LayeredTextProps`, `TextStrokeLayer`, `TextShadowLayer`. |
| `GradientText` | `<GradientText colors angle? shift?>text</GradientText>` | Linear gradient fill (`shift` loops in pt/frame). When the last colour of a list of four or more is far from the first, as with `oklabStops`, a shifting gradient mixes a few colours between them so the loop has no hard edge. |
| `HighlightText` | `<HighlightText highlight delay? stagger? duration?>text</HighlightText>` | Sweeping highlight behind each word. |
| `TextBox` | `<TextBox text maxWidth? radius? padding? background? ...font />` | One rounded shape that follows the width of each line, such as a caption highlight. `maxWidth` wraps the text and does not count `padding`. An empty line splits the shape. Default: white text on `rgba(0, 0, 0, 0.8)`. |
| `UnderlineText` | `<UnderlineText lineColor thickness? offset? delay? stagger? duration?>text</UnderlineText>` | Left-to-right word underlines. |
| `RollingText` | `<RollingText from to delay? stagger? duration? />` | Character-by-character vertical roll from `from` to `to`. |
| `TextPath` | `<TextPath points\|d width height progress offset?>text</TextPath>` | Characters centred on a polyline (`points`) or any path (`d`: an SVG path string or `PathData`, such as `word().d` after `const word = useTextOutline({ text, fontSize })`). Give one of the two. `progress` accessor to animate; fails if text exceeds path length. |

Limits: Arabic, Indic, Khmer, Myanmar, and Tibetan split by word rather than character to preserve shaping; everything else splits by Unicode grapheme cluster (UAX #29), never inside an emoji sequence, a flag or a combining mark. Live preview has no renderer layout kit and falls back to ~0.56 em width estimates.

## 4. TeX Maths (`Tex`, `TexWrite`, `TexMorph`)

Uses RaTeX (`ratex-*`) and bundled KaTeX fonts (SIL OFL 1.1) laid out once per distinct formula in the renderer.

| Export | Props / Signature | Notes |
|---|---|---|
| `Tex` | `<Tex size? = 96 color? = "#ffffff" display? = true align? = "center" width? texColors? style?>{"tex"}</Tex>` | Static formula. `texColors` tints single letters, digits, or Greek commands (`\\alpha`, `\\Omega`, `\\infty`, `\\partial`, `\\nabla`, `\\hbar`, `\\ell`, `\\emptyset`). Use `\\color{...}` in TeX for operators. |
| `TexWrite` | `<TexWrite in stagger? = 4 duration? = 24 ...TexProps>{"tex"}</TexWrite>` | Draws each glyph outline then fills it. |
| `TexMorph` | `<TexMorph steps at durationInFrames? = 30 ...TexProps />` | Morphs `>= 2` TeX strings (`at[i+1] - at[i] >= durationInFrames`); matched glyphs glide smoothly. |
| `texLayout` | `(source, { display?, color?, texColors? }) => () => TexLayout \| null` | Reactive layout accessor (`width`, `height`, `depth`, `paths` in ems). |

Types: `TexStyle`, `TexProps`, `TexWriteProps`, `TexMorphProps`, `TexLayoutOptions`, `TexPath`, `TexLayout`, `TexColors`, `TexAlign`.

Limits: `color` and `texColors` must be opaque CSS colors (fade with `style.opacity`). Empty TeX, Chinese, Japanese or Korean text, commands outside KaTeX (`\multicolumn`, `\ref`, `\eqref`, `\includegraphics`, the `tabular`, `multline` and `eqnarray` environments), an `@{}` column, or `width` narrower than the formula fail the render naming the command/position.

```tsx
<TexWrite size={140} in={10} stagger={4} texColors={{ a: "#38bdf8", b: "#fbbf24", c: "#a3e635" }}>
  {"x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}"}
</TexWrite>
```
