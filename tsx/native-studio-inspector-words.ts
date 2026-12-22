import type { BASE_EASINGS, StudioBlendMode, StudioEasingName, StudioFit, StudioFontStyle, StudioKind, StudioShape, StudioTextDecoration, StudioTextTransform, StudioToneMapping, TransitionKind } from "./native-studio-state";
import type { CueStyle, TextMotionKind, TextMotionUnit } from "./text-motion";

export const BLEND_CAPTIONS: Record<StudioBlendMode, string> = {
  normal: "Normal", multiply: "Multiply", screen: "Screen", overlay: "Overlay", darken: "Darken", lighten: "Lighten", "color-dodge": "Color dodge", "color-burn": "Color burn",
  "hard-light": "Hard light", "soft-light": "Soft light", difference: "Difference", exclusion: "Exclusion", hue: "Hue", saturation: "Saturation", color: "Color", luminosity: "Luminosity",
  "plus-darker": "Plus darker", "plus-lighter": "Plus lighter",
};
export const FIT_CAPTIONS: Record<StudioFit, string> = { fill: "Fill (stretch)", cover: "Cover (crop)", contain: "Contain (letterbox)", none: "None (natural size)", "scale-down": "Scale down" };
export const TONE_CAPTIONS: Record<StudioToneMapping, string> = { auto: "HDR to SDR", none: "As recorded" };
export const STYLE_CAPTIONS: Record<StudioFontStyle, string> = { normal: "Normal", italic: "Italic" };
export const TRANSFORM_CAPTIONS: Record<StudioTextTransform, string> = { none: "None", uppercase: "UPPERCASE", lowercase: "lowercase", capitalize: "Capitalize" };
export const DECORATION_CAPTIONS: Record<StudioTextDecoration, string> = { none: "None", underline: "Underline", "line-through": "Line through" };
export const TRANSITION_CAPTIONS: Record<TransitionKind, string> = { fade: "Fade", slideUp: "Slide Up", slideDown: "Slide Down", slideLeft: "Slide Left", slideRight: "Slide Right", scalePop: "Scale Pop", blur: "Blur", wipe: "Wipe", circleIris: "Circle Iris" };
export const EASING_CAPTIONS: Record<(typeof BASE_EASINGS)[number], string> = { linear: "Linear", easeIn: "Ease in", easeOut: "Ease out", easeInOut: "Ease in out", spring: "Spring" };
export const EVERY_EASING_CAPTION: Record<StudioEasingName, string> = { ...EASING_CAPTIONS, hold: "Hold", bounceOut: "Bounce", elasticOut: "Elastic" };
export const SHAPE_CAPTIONS: Record<StudioShape, string> = { rect: "Rectangle", ellipse: "Ellipse", triangle: "Triangle", star: "Star", line: "Line", arrow: "Arrow" };
export const KIND_CAPTIONS: Record<StudioKind, string> = { text: "Text", shape: "Shape", badge: "Badge", image: "Image", video: "Video", audio: "Audio", group: "Group", caption: "Captions" };
export const WEIGHT_CAPTIONS: Record<string, string> = { 100: "Thin", 200: "Extra light", 300: "Light", 400: "Regular", 500: "Medium", 600: "Semibold", 700: "Bold", 800: "Extra bold", 900: "Black" };
export const CUE_STYLE_CAPTIONS: Record<CueStyle, string> = { plain: "None", karaoke: "Karaoke", word: "Current word", pop: "Word pop" };
export const MOTION_CAPTIONS: Record<TextMotionKind, string> = { typewriter: "Typewriter", fade: "Fade", rise: "Rise", drop: "Drop", pop: "Pop", blur: "Blur" };
export const UNIT_CAPTIONS: Record<TextMotionUnit, string> = { character: "Letters", word: "Words", line: "Lines" };
