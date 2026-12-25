import { Text, View } from "nsh";
import { Icon, Easing, interpolate, toBlockTheme, useCurrentFrame, useMeasureText, useTheme, useUnit, useVideoConfig, type BlockTheme } from "supermotion";

const MAX_LINES = 4;

export type PricingCardsProps = {
  plans: { name: string; price: string; period?: string; features: string[]; action?: string }[];
  highlight?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

function textOf(prop: string, value: unknown, max: number): string {
  if (typeof value !== "string" || value.trim() === "" || value.length > max) {
    throw new Error(`PricingCards: ${prop} must be a non-empty string of at most ${max} characters`);
  }
  return value;
}

function ramp(frame: number, start: number, length: number): number {
  return interpolate(frame, [start, start + length], [0, 1], {
    easing: Easing.out(Easing.cubic),
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
}

function leave(frame: number, duration: number | undefined): number {
  if (duration === undefined) return 1;
  return interpolate(frame, [duration - 12, duration], [1, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

export function PricingCards(props: PricingCardsProps) {
  const px = useUnit();
  const video = useVideoConfig();
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  if (!Array.isArray(props.plans) || props.plans.length < 2 || props.plans.length > 3) {
    throw new Error("PricingCards: plans must list 2 or 3 plans");
  }
  const plans = props.plans.map((plan, index) => {
    if (!Array.isArray(plan.features) || plan.features.length > MAX_LINES) {
      throw new Error(`PricingCards: plans[${index}].features must list at most ${MAX_LINES} lines`);
    }
    return {
      name: textOf(`plans[${index}].name`, plan.name, 20),
      price: textOf(`plans[${index}].price`, plan.price, 8),
      period: plan.period === undefined ? undefined : textOf(`plans[${index}].period`, plan.period, 12),
      features: plan.features.map((line, at) => textOf(`plans[${index}].features[${at}]`, line, 32)),
      action: textOf(`plans[${index}].action`, plan.action ?? "Choose", 18),
    };
  });
  const highlight = props.highlight ?? 1;
  if (!Number.isInteger(highlight) || highlight < 0 || highlight >= plans.length) {
    throw new Error(`PricingCards: highlight must be a plan index from 0 to ${plans.length - 1}`);
  }
  const stacked = video.height > video.width;
  const gap = px(32);
  const across = stacked ? 1 : plans.length;
  const cardWidth = Math.min((video.width - px(120) - gap * (across - 1)) / across, px(stacked ? 860 : 500));
  const narrow = cardWidth < px(400);
  const font = { fontFamily: theme.fontFamily, color: theme.foreground } as const;
  const inner = cardWidth - px(narrow ? 52 : 84);
  const priceSize = px(narrow ? 66 : 84);
  const amounts = plans.map((plan) => ({
    price: useMeasureText({ text: plan.price, fontFamily: theme.fontFamily, fontSize: priceSize, fontWeight: 800 }),
    period: plan.period === undefined ? undefined : useMeasureText({ text: `/ ${plan.period}`, fontFamily: theme.fontFamily, fontSize: px(26) }),
  }));
  const below = (index: number): boolean => {
    const { price, period } = amounts[index];
    return period !== undefined && price().width + px(10) + period().width > inner;
  };
  const shrunk = (index: number): number => priceSize * Math.min(1, inner / amounts[index].price().width);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: video.width, height: video.height, alignItems: "center", justifyContent: "center", flexDirection: stacked ? "column" : "row", gap, opacity: leave(frame(), props.durationInFrames) }}>
      {plans.map((plan, index) => {
        const raised = index === highlight;
        const at = 2 + index * 6;
        return (
          <View
            style={{
              width: cardWidth,
              gap: px(stacked ? 10 : 20),
              paddingHorizontal: px(narrow ? 24 : 40),
              paddingVertical: px(stacked ? 26 : 44) + (raised && !stacked ? px(36) : 0),
              borderRadius: px(36),
              borderWidth: px(raised ? 6 : 2),
              borderColor: raised ? theme.accent : "rgba(127, 127, 127, 0.3)",
              backgroundColor: theme.background,
              boxShadow: `0 ${px(26)}px ${px(70)}px rgba(0, 0, 0, ${raised ? 0.45 : 0.25})`,
              opacity: ramp(frame(), at, 10),
              transform: `translateY(${(1 - ramp(frame(), at, 16)) * px(60)}px)`,
            }}
          >
            <Text style={{ ...font, fontSize: px(34), fontWeight: 700, color: raised ? theme.accent : theme.foreground }}>{plan.name}</Text>
            <View style={{ flexDirection: below(index) ? "column" : "row", alignItems: below(index) ? "flex-start" : "flex-end", gap: px(below(index) ? 0 : 10) }}>
              <Text style={{ ...font, fontSize: shrunk(index), fontWeight: 800 }}>{plan.price}</Text>
              {plan.period === undefined ? null : (
                <Text style={{ ...font, fontSize: px(26), opacity: 0.6, paddingBottom: px(below(index) ? 0 : 16) }}>{`/ ${plan.period}`}</Text>
              )}
            </View>
            {plan.features.map((line) => (
              <View style={{ flexDirection: "row", alignItems: "center", gap: px(14) }}>
                <Icon path="M5 12.5l4.5 4.5L19 7.5" size={28} strokeWidth={3} color={theme.accent} />
                <View style={{ flexShrink: 1 }}>
                  <Text style={{ ...font, fontSize: px(narrow ? 24 : 29), fontWeight: 500 }}>{line}</Text>
                </View>
              </View>
            ))}
            <View
              style={{
                marginTop: px(stacked ? 8 : 18),
                alignItems: "center",
                paddingVertical: px(stacked ? 14 : 20),
                paddingHorizontal: px(16),
                borderRadius: px(50),
                borderWidth: px(3),
                borderColor: raised ? theme.accent : "rgba(127, 127, 127, 0.45)",
                backgroundColor: raised ? theme.accent : "rgba(127, 127, 127, 0)",
              }}
            >
              <Text style={{ ...font, fontSize: px(30), fontWeight: 700, textAlign: "center", color: raised ? theme.background : theme.foreground }}>
                {plan.action}
              </Text>
            </View>
          </View>
        );
      })}
    </View>
  );
}
