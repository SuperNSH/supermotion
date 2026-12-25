import { Captions, useTheme, useUnit, useVideoConfig, type BlockTheme, type CaptionPlacement, type CaptionWord } from "supermotion";

export type CaptionSubtitleProps = { words: CaptionWord[]; theme?: Partial<BlockTheme>; placement?: CaptionPlacement };

export function CaptionSubtitle(props: CaptionSubtitleProps) {
  const style = useTheme();
  const px = useUnit();
  const video = useVideoConfig();
  const margin = video.width > video.height ? px(260) : px(60);
  if (!Array.isArray(props.words) || props.words.length === 0) throw new Error("CaptionSubtitle: words must be a non-empty array");
  const color = props.theme?.foreground ?? "#ffffff";
  const calm = { color, textDecorationLine: "none" as const };
  const look = {
    ...style,
    typography: { ...style.typography, scale: { ...style.typography.scale, h2: 46 } },
    caption: {
      ...style.caption,
      cardBg: props.theme?.background ?? "#0b0d12",
      cardBorder: "#262b36",
      cardShadow: "none",
      cardRadius: 14,
      fontFamily: props.theme?.fontFamily ?? style.typography.bodyFamily,
      fontWeight: 500,
      uppercase: false,
      tracking: 0,
    },
  };
  return (
    <Captions
      words={props.words}
      stylePreset={look}
      mode="page"
      maxWords={14}
      maxLines={2}
      placement={props.placement}
      style={{ alignItems: "stretch", paddingLeft: margin, paddingRight: margin }}
      wordStyle={calm}
      activeStyle={calm}
      spokenStyle={calm}
      upcomingStyle={calm}
    />
  );
}
