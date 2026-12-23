import { Text } from "nsh";
import { Button } from "nsh/base";

import { RADIUS, TYPE, UI } from "../../../../tsx/native-studio-kit";

export function StudioButton(props: { label: string; onPress: () => void; children: string; width?: number }) {
  return (
    <Button
      accessibilityLabel={props.label}
      onPress={props.onPress}
      style={{ minWidth: props.width, height: 28, paddingHorizontal: 10, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line, backgroundColor: UI.raised, alignItems: "center", justifyContent: "center" }}
    >
      <Text style={{ ...TYPE.strong, color: UI.textSecondary }}>{props.children}</Text>
    </Button>
  );
}
