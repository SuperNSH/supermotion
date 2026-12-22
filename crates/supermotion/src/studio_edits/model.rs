use std::sync::Arc;

use nsh_core::{BlendMode, TextAlign, TextDecoration, TextTransform};
use nsh_scene::display::{ImageFit, Radii, Rgba};
use serde_json::{Map, Value};

use super::easing::Easing;

pub(super) const DEFAULT_STAR_POINTS: u32 = 5;
pub(super) const DEFAULT_STAR_INNER: f32 = 0.45;
pub(super) const DEFAULT_HEAD_LENGTH: f32 = 24.0;
pub(super) const DEFAULT_HEAD_ANGLE: f32 = 30.0;
pub(super) const DEFAULT_ACTIVE_COLOR: Color = Color(0xffd54aff);
pub(super) const DEFAULT_LINE_WIDTH: f32 = 4.0;
pub(super) const DEFAULT_LINE_COLOR: Color = Color(0xffffffff);
pub(super) const INVERTED_MASK_REACH: u32 = 256;
pub(super) const CORNERS: [&str; 4] = ["topLeft", "topRight", "bottomRight", "bottomLeft"];
pub(super) const MAX_RADIUS: f32 = 400.0;
pub(super) const MIN_FRAMING_ZOOM: f32 = 0.1;
pub(super) const MAX_FRAMING_ZOOM: f32 = 20.0;

macro_rules! named {
    ($($type:ident { $($variant:ident = $name:literal),+ $(,)? })+) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $type {
            $($variant),+
        }

        impl $type {
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }

            pub(super) fn parse(text: &str) -> Option<Self> {
                match text {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    )+};
}

named! {
    Kind {
        Text = "text",
        Shape = "shape",
        Badge = "badge",
        Image = "image",
        Video = "video",
        Audio = "audio",
        Group = "group",
        Caption = "caption",
    }
    Shape {
        Rect = "rect",
        Ellipse = "ellipse",
        Triangle = "triangle",
        Star = "star",
        Line = "line",
        Arrow = "arrow",
    }
    Align { Left = "left", Center = "center", Right = "right" }
    VerticalAlign { Top = "top", Middle = "middle", Bottom = "bottom" }
    TransitionKind {
        Fade = "fade",
        SlideUp = "slideUp",
        SlideDown = "slideDown",
        SlideLeft = "slideLeft",
        SlideRight = "slideRight",
        ScalePop = "scalePop",
        Blur = "blur",
        Wipe = "wipe",
        CircleIris = "circleIris",
    }
    Fit { Fill = "fill", Cover = "cover", Contain = "contain", None = "none", ScaleDown = "scale-down" }
    FontStyle { Normal = "normal", Italic = "italic" }
    Decoration { None = "none", Underline = "underline", LineThrough = "line-through" }
    Label {
        Red = "red",
        Orange = "orange",
        Yellow = "yellow",
        Green = "green",
        Teal = "teal",
        Blue = "blue",
        Violet = "violet",
        Pink = "pink",
    }
    MaskShape { Rect = "rect", Ellipse = "ellipse" }
    CaptionStyle { Plain = "plain", Karaoke = "karaoke", Word = "word", Pop = "pop" }
    AnimationKind {
        Typewriter = "typewriter",
        Fade = "fade",
        Rise = "rise",
        Drop = "drop",
        Pop = "pop",
        Blur = "blur",
    }
    TextUnit { Character = "character", Word = "word", Line = "line" }
    Property {
        X = "x",
        Y = "y",
        Scale = "scale",
        Rotation = "rotation",
        Opacity = "opacity",
        Width = "width",
        Height = "height",
        ScaleX = "scaleX",
        ScaleY = "scaleY",
        Blur = "blur",
        Radius = "radius",
        StrokeWidth = "strokeWidth",
        FontSize = "fontSize",
        LetterSpacing = "letterSpacing",
        Volume = "volume",
        Brightness = "brightness",
        Contrast = "contrast",
        Saturate = "saturate",
        Hue = "hue",
        RadiusTopLeft = "radiusTopLeft",
        RadiusTopRight = "radiusTopRight",
        RadiusBottomRight = "radiusBottomRight",
        RadiusBottomLeft = "radiusBottomLeft",
        FramingX = "framingX",
        FramingY = "framingY",
        FramingZoom = "framingZoom",
    }
    FilterName {
        Brightness = "brightness",
        Contrast = "contrast",
        Saturate = "saturate",
        Hue = "hue",
        Grayscale = "grayscale",
        Sepia = "sepia",
        Invert = "invert",
    }
    Tone { Auto = "auto", None = "none" }
    ColorProperty { Fill = "fill", Stroke = "stroke", Color = "color" }
}

impl Kind {
    pub(super) fn in_format_1(self) -> bool {
        matches!(self, Self::Text | Self::Shape | Self::Badge | Self::Image)
    }

    pub(super) fn has_text(self) -> bool {
        matches!(self, Self::Text | Self::Badge)
    }

    pub(super) fn styles_text(self) -> bool {
        self.has_text() || self == Self::Caption
    }

    pub(super) fn has_box(self) -> bool {
        matches!(self, Self::Shape | Self::Badge | Self::Image | Self::Video)
    }

    pub(super) fn rounds_box(self) -> bool {
        matches!(self, Self::Badge | Self::Image | Self::Video)
    }

    pub(super) fn fits_media(self) -> bool {
        matches!(self, Self::Image | Self::Video)
    }

    pub(super) fn plays(self) -> bool {
        matches!(self, Self::Video | Self::Audio)
    }

    pub(super) fn names_file(self) -> bool {
        self.plays() || self == Self::Image
    }

    pub(super) fn is_visual(self) -> bool {
        self != Self::Audio
    }

    pub(super) fn default_vertical_align(self) -> VerticalAlign {
        if self == Self::Caption { VerticalAlign::Top } else { VerticalAlign::Middle }
    }
}

impl Shape {
    pub(super) fn is_stroke(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }

    pub(super) fn tag(self) -> &'static str {
        match self {
            Self::Rect => "Rect",
            Self::Ellipse => "Ellipse",
            Self::Triangle => "Triangle",
            Self::Star => "Star",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
        }
    }
}

impl Align {
    pub(super) fn text_align(self) -> TextAlign {
        match self {
            Self::Left => TextAlign::Left,
            Self::Center => TextAlign::Center,
            Self::Right => TextAlign::Right,
        }
    }
}

impl Fit {
    pub(super) fn scene(self) -> ImageFit {
        match self {
            Self::Fill => ImageFit::Stretch,
            Self::Cover => ImageFit::Cover,
            Self::Contain => ImageFit::Contain,
            Self::None => ImageFit::Center,
            Self::ScaleDown => ImageFit::ScaleDown,
        }
    }
}

impl Decoration {
    pub(super) fn core(self) -> TextDecoration {
        match self {
            Self::None => TextDecoration::default(),
            Self::Underline => TextDecoration { underline: true, line_through: false },
            Self::LineThrough => TextDecoration { underline: false, line_through: true },
        }
    }
}

impl Property {
    pub(super) const CORNERS: [Self; 4] =
        [Self::RadiusTopLeft, Self::RadiusTopRight, Self::RadiusBottomRight, Self::RadiusBottomLeft];

    pub(super) fn in_format_1(self) -> bool {
        matches!(self, Self::X | Self::Y | Self::Scale | Self::Rotation | Self::Opacity)
    }

    pub(super) fn is_on(self, kind: Kind, shape: Option<Shape>) -> bool {
        match self {
            Self::X | Self::Y | Self::Scale | Self::Rotation | Self::Opacity => true,
            Self::Radius
            | Self::RadiusTopLeft
            | Self::RadiusTopRight
            | Self::RadiusBottomRight
            | Self::RadiusBottomLeft => kind.rounds_box() || shape == Some(Shape::Rect),
            Self::FramingX | Self::FramingY | Self::FramingZoom => kind.fits_media(),
            Self::StrokeWidth => kind.has_box() || kind.styles_text(),
            Self::FontSize | Self::LetterSpacing => kind.styles_text(),
            Self::Volume => kind.plays(),
            Self::Width
            | Self::Height
            | Self::ScaleX
            | Self::ScaleY
            | Self::Blur
            | Self::Brightness
            | Self::Contrast
            | Self::Saturate
            | Self::Hue => kind.is_visual(),
        }
    }

    pub(super) fn range(self, kind: Kind) -> (f32, f32) {
        match self {
            Self::X | Self::Y | Self::Rotation => (f32::MIN, f32::MAX),
            Self::Scale => (0.01, 100.0),
            Self::Opacity | Self::FramingX | Self::FramingY => (0.0, 1.0),
            Self::FramingZoom => (MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM),
            Self::Width | Self::Height => (0.0, f32::MAX),
            Self::ScaleX | Self::ScaleY => (-100.0, 100.0),
            Self::Blur => (0.0, 100.0),
            Self::Radius
            | Self::RadiusTopLeft
            | Self::RadiusTopRight
            | Self::RadiusBottomRight
            | Self::RadiusBottomLeft => (0.0, MAX_RADIUS),
            Self::StrokeWidth => (0.0, if kind.has_box() { 200.0 } else { 100.0 }),
            Self::FontSize => (1.0, 2000.0),
            Self::LetterSpacing => (-20.0, 40.0),
            Self::Volume | Self::Brightness | Self::Contrast | Self::Saturate => (0.0, 4.0),
            Self::Hue => (-360.0, 360.0),
        }
    }

    pub(super) fn takes_zero(self) -> bool {
        !matches!(self, Self::Width | Self::Height | Self::ScaleX | Self::ScaleY)
    }
}

impl ColorProperty {
    pub(super) fn is_on(self, kind: Kind) -> bool {
        match self {
            Self::Fill => matches!(kind, Kind::Shape | Kind::Badge),
            Self::Stroke => kind.has_box() || kind.styles_text(),
            Self::Color => kind.styles_text(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        let (rgb, alpha) = match hex.len() {
            6 => (hex, "ff"),
            8 => hex.split_at(6),
            _ => return None,
        };
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self((u32::from_str_radix(rgb, 16).ok()? << 8) | u32::from_str_radix(alpha, 16).ok()?))
    }

    pub fn hex(self) -> String {
        if self.0 & 0xff == 0xff { format!("#{:06x}", self.0 >> 8) } else { format!("#{:08x}", self.0) }
    }

    pub(super) fn rgba(self) -> Rgba {
        Rgba::new((self.0 >> 24) as u8, (self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    pub(super) fn core(self) -> nsh_core::Color {
        nsh_core::Color(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub angle: f32,
    pub stops: Vec<Stop>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    Gradient(Gradient),
}

impl Fill {
    pub(super) fn solid(&self) -> Option<Color> {
        match self {
            Self::Solid(color) => Some(*color),
            Self::Gradient(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub frame: u32,
    pub value: f32,
    pub easing: Easing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorKeyframe {
    pub frame: u32,
    pub value: Color,
    pub easing: Easing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tracks<P, K>(pub(super) Arc<Vec<(P, Vec<K>)>>);

pub type Keyframes = Tracks<Property, Keyframe>;
pub type ColorKeyframes = Tracks<ColorProperty, ColorKeyframe>;

impl<P, K> Default for Tracks<P, K> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<P: Copy + Ord, K> Tracks<P, K> {
    pub(super) fn new(mut tracks: Vec<(P, Vec<K>)>) -> Self {
        tracks.sort_by_key(|(property, _)| *property);
        Self(Arc::new(tracks))
    }

    pub fn of(&self, property: P) -> &[K] {
        self.0.iter().find(|(name, _)| *name == property).map_or(&[], |(_, frames)| frames)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (P, &[K])> {
        self.0.iter().map(|(property, frames)| (*property, frames.as_slice()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: u32,
    pub delay: u32,
    pub easing: Easing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Color,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const CENTER: Self = Self { x: 0.5, y: 0.5 };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framing {
    pub at: Point,
    pub zoom: f32,
}

impl Default for Framing {
    fn default() -> Self {
        Self { at: Point::CENTER, zoom: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterOrder(pub(super) [FilterName; 7]);

impl Default for FilterOrder {
    fn default() -> Self {
        Self([
            FilterName::Brightness,
            FilterName::Contrast,
            FilterName::Saturate,
            FilterName::Hue,
            FilterName::Grayscale,
            FilterName::Sepia,
            FilterName::Invert,
        ])
    }
}

impl FilterOrder {
    pub(super) fn starting_with(first: &[FilterName]) -> Self {
        let mut order = Self::default();
        order.0.sort_by_key(|name| first.iter().position(|named| named == name).unwrap_or(first.len()));
        order
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filters {
    pub brightness: f32,
    pub contrast: f32,
    pub saturate: f32,
    pub hue: f32,
    pub grayscale: f32,
    pub sepia: f32,
    pub invert: f32,
}

impl Filters {
    pub(super) fn of(&self, name: FilterName) -> f32 {
        match name {
            FilterName::Brightness => self.brightness,
            FilterName::Contrast => self.contrast,
            FilterName::Saturate => self.saturate,
            FilterName::Hue => self.hue,
            FilterName::Grayscale => self.grayscale,
            FilterName::Sepia => self.sepia,
            FilterName::Invert => self.invert,
        }
    }
}

impl Default for Filters {
    fn default() -> Self {
        Self { brightness: 1.0, contrast: 1.0, saturate: 1.0, hue: 0.0, grayscale: 0.0, sepia: 0.0, invert: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mask {
    pub shape: MaskShape,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub feather: f32,
    pub invert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitAnimation {
    pub kind: AnimationKind,
    pub unit: TextUnit,
    pub duration: u32,
    pub stagger: u32,
    pub easing: Easing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextAnimation {
    pub enter: Option<UnitAnimation>,
    pub exit: Option<UnitAnimation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: u16,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub align: Align,
    pub color: Color,
    pub style: FontStyle,
    pub transform: TextTransform,
    pub decoration: Decoration,
    pub max_width: Option<f32>,
    pub stroke: Option<Color>,
    pub stroke_width: f32,
    pub vertical_align: VerticalAlign,
    pub animation: TextAnimation,
}

impl TextStyle {
    pub(super) fn outline(&self) -> Option<(Color, f32)> {
        self.stroke.filter(|_| self.stroke_width > 0.0).map(|color| (color, self.stroke_width))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxStyle {
    pub fill: Option<Fill>,
    pub stroke: Option<Color>,
    pub stroke_width: f32,
    pub radius: Option<f32>,
    pub corners: [Option<f32>; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub trim: f64,
    pub rate: f64,
    pub looped: bool,
    pub volume: f32,
    pub muted: bool,
    pub fade_in: u32,
    pub fade_out: u32,
    pub pan: f32,
    pub lowpass: Option<f32>,
    pub highpass: Option<f32>,
    pub reverse: bool,
    pub tone: Tone,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            trim: 0.0,
            rate: 1.0,
            looped: false,
            volume: 1.0,
            muted: false,
            fade_in: 0,
            fade_out: 0,
            pan: 0.0,
            lowpass: None,
            highpass: None,
            reverse: false,
            tone: Tone::Auto,
        }
    }
}

impl Media {
    pub(super) fn is_silent(&self) -> bool {
        self.muted || self.reverse
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueWord {
    pub from: u32,
    pub to: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub from: u32,
    pub to: u32,
    pub text: String,
    pub words: Vec<CueWord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captions {
    pub cues: Arc<Vec<Cue>>,
    pub style: CaptionStyle,
    pub active_color: Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub frame: u32,
    pub label: String,
    pub color: Option<Label>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub parent: Option<String>,
    pub label: Option<Label>,
    pub from: u32,
    pub duration: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub opacity: f32,
    pub scale: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub anchor: Point,
    pub blend: BlendMode,
    pub blur: f32,
    pub backdrop_blur: f32,
    pub filters: Filters,
    pub filter_order: FilterOrder,
    pub mask: Option<Mask>,
    pub src: Option<String>,
    pub fit: Fit,
    pub framing: Framing,
    pub star_points: u32,
    pub star_inner: f32,
    pub head_length: f32,
    pub head_angle: f32,
    pub text: Option<TextStyle>,
    pub box_style: Option<BoxStyle>,
    pub shape: Option<Shape>,
    pub padding: Option<f32>,
    pub shadows: Vec<Shadow>,
    pub media: Option<Media>,
    pub captions: Option<Captions>,
    pub keyframes: Keyframes,
    pub color_keyframes: ColorKeyframes,
    pub transition_in: Option<Transition>,
    pub transition_out: Option<Transition>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guides {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditDocument {
    pub layers: Vec<Layer>,
    pub markers: Vec<Marker>,
    pub guides: Guides,
    pub props: Map<String, Value>,
}

impl Layer {
    pub(super) fn with_kind(kind: Kind, fps: f64) -> Self {
        let large = matches!(kind, Kind::Text | Kind::Caption);
        let text = kind.styles_text().then(|| TextStyle {
            text: match kind {
                Kind::Badge => "Badge",
                Kind::Text => "Text",
                _ => "",
            }
            .to_owned(),
            font_family: "Inter".to_owned(),
            font_size: if large { 48.0 } else { 20.0 },
            font_weight: if large { 700 } else { 600 },
            letter_spacing: 0.0,
            line_height: 1.2,
            align: if kind == Kind::Text { Align::Left } else { Align::Center },
            color: if large { Color(0xffffffff) } else { Color(0x0b0d11ff) },
            style: FontStyle::Normal,
            transform: TextTransform::None,
            decoration: Decoration::None,
            max_width: None,
            stroke: None,
            stroke_width: 0.0,
            vertical_align: kind.default_vertical_align(),
            animation: TextAnimation::default(),
        });
        let box_style = kind.has_box().then(|| BoxStyle {
            fill: matches!(kind, Kind::Shape | Kind::Badge)
                .then(|| Fill::Solid(if kind == Kind::Badge { Color(0xffffffff) } else { Color(0x86aaffff) })),
            stroke: None,
            stroke_width: 0.0,
            radius: Some(match kind {
                Kind::Badge => 8.0,
                Kind::Video => 0.0,
                _ => 12.0,
            }),
            corners: [None; 4],
        });
        let (name, width, height) = match kind {
            Kind::Text => ("Text", 320.0, 80.0),
            Kind::Shape => ("Shape", 240.0, 240.0),
            Kind::Badge => ("Badge", 360.0, 56.0),
            Kind::Image => ("Image", 240.0, 240.0),
            Kind::Video => ("Video", 640.0, 360.0),
            Kind::Audio => ("Audio", 1.0, 1.0),
            Kind::Group => ("Group", 320.0, 240.0),
            Kind::Caption => ("Caption", 960.0, 160.0),
        };
        Self {
            id: String::new(),
            kind,
            name: name.to_owned(),
            visible: true,
            locked: false,
            parent: None,
            label: None,
            from: 0,
            duration: (fps.round() as u32).max(1),
            x: 0.0,
            y: 0.0,
            width,
            height,
            rotation: 0.0,
            opacity: 1.0,
            scale: 1.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor: Point::CENTER,
            blend: BlendMode::Normal,
            blur: 0.0,
            backdrop_blur: 0.0,
            filters: Filters::default(),
            filter_order: FilterOrder::default(),
            mask: None,
            src: None,
            fit: Fit::Fill,
            framing: Framing::default(),
            star_points: DEFAULT_STAR_POINTS,
            star_inner: DEFAULT_STAR_INNER,
            head_length: DEFAULT_HEAD_LENGTH,
            head_angle: DEFAULT_HEAD_ANGLE,
            text,
            box_style,
            shape: (kind == Kind::Shape).then_some(Shape::Rect),
            padding: (kind == Kind::Badge).then_some(16.0),
            shadows: Vec::new(),
            media: kind.plays().then(Media::default),
            captions: (kind == Kind::Caption).then(|| Captions {
                cues: Arc::default(),
                style: CaptionStyle::Plain,
                active_color: DEFAULT_ACTIVE_COLOR,
            }),
            keyframes: Keyframes::default(),
            color_keyframes: ColorKeyframes::default(),
            transition_in: None,
            transition_out: None,
        }
    }

    pub(super) fn rounds(&self) -> bool {
        self.kind.rounds_box() || self.shape == Some(Shape::Rect)
    }

    pub(super) fn casts_as_a_whole(&self) -> bool {
        !self.shadows.is_empty() && (self.kind == Kind::Group || (!self.rounds() && self.shadows.len() > 1))
    }

    pub(super) fn own_shadow(&self) -> Option<Shadow> {
        self.shadows.first().copied().filter(|_| !self.rounds() && !self.casts_as_a_whole())
    }

    pub(super) fn radii(&self, (width, height): (f32, f32), pr: f32, device_inset: f32) -> Radii {
        let Some(style) = &self.box_style else { return Radii::default() };
        let radius = style.radius.unwrap_or(0.0);
        if style.corners.iter().all(Option::is_none) {
            return Radii::uniform((radius.min(width / 2.0).min(height / 2.0) * pr - device_inset).max(0.0));
        }
        let [top_left, top_right, bottom_right, bottom_left] =
            style.corners.map(|corner| (corner.unwrap_or(radius) * pr - device_inset).max(0.0));
        Radii { top_left, top_right, bottom_right, bottom_left, continuous: false }
            .fitted(width * pr - 2.0 * device_inset, height * pr - 2.0 * device_inset)
    }

    pub(super) fn line(&self) -> (Color, f32) {
        let style = self.box_style.as_ref().expect("a shape box");
        let color = style.stroke.or(style.fill.as_ref().and_then(Fill::solid)).unwrap_or(DEFAULT_LINE_COLOR);
        let width =
            if style.stroke.is_some() && style.stroke_width > 0.0 { style.stroke_width } else { DEFAULT_LINE_WIDTH };
        (color, width)
    }

    pub(super) fn border(&self) -> Option<(Color, f32)> {
        let style = self.box_style.as_ref()?;
        let color = style.stroke.filter(|_| style.stroke_width > 0.0)?;
        Some((color, style.stroke_width))
    }
}
