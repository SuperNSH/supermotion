import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Icon } from "supermotion";

function Misspelled() {
  try {
    Icon({ name: "rocet" });
  } catch (error) {
    return <Text>{(error as Error).message}</Text>;
  }
  return <Text>no error</Text>;
}

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#101820" }}>
      <Icon name="home" size={64} color="#123456" />
      <Misspelled />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={640} height={360} fps={30} durationInFrames={10} component={Scene} />);
