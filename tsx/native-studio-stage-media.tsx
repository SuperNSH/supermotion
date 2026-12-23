import { AudioPlayer, cleanup, computed, effect, Image, signal, Text, untracked, Video, View, type ImageStyle, type VideoRef, type ViewStyle } from "nsh";

import type { PlayerState } from "./player";
import type { Box } from "./native-studio-stage-geometry";
import { isFramed, pictureWithin } from "./native-studio-stage-picture";
import { borderOf, imageItemStyle, percentages, pictureClipStyle } from "./native-studio-stage-style";
import type { StudioStore } from "./native-studio-store";
import { DEFAULT_MEDIA, gainAt, mediaAtFrame, mediaTimeAt, type StudioLayer } from "./native-studio-state";
import { UI } from "./native-studio-kit";
import { timelineOf } from "./native-studio-timeline-model";

type Seconds = number;

const FRAME_INSET: Seconds = 0.001;
const VIDEO_DRIFT: Seconds = 0.08;
const AUDIO_DRIFT: Seconds = 0.12;
const JUMP: Seconds = 0.3;
const PROGRESS_MS = 200;
const AUDIO_RATES = { min: 0.5, max: 2 };
const FULL: ViewStyle = { width: "100%", height: "100%" };

function assetUrl(src: string | null): string {
  return `asset:/${src ?? ""}`;
}

function fileName(src: string | null): string {
  return src === null || src === "" ? "No file" : src.slice(src.lastIndexOf("/") + 1);
}

const NOT_FOUND = /not found|no such file|failed to load|404/i;

export function whyMissing(message: string): string {
  return NOT_FOUND.test(message) ? "The file is not where the project expects it. Relink it in the Media panel." : message;
}

export function MissingMedia(props: { layer: () => StudioLayer; reason: () => string; hold?: () => () => void }) {
  const release = untracked(() => props.hold?.());
  if (release !== undefined) cleanup(release);
  const size = () => Math.min(props.layer().width, props.layer().height);
  const fontSize = () => Math.max(6, Math.min(48, size() / 9));
  return (
    <View
      testID={`overlay-missing-${props.layer().id}`}
      accessibilityLabel={`Missing media: ${fileName(props.layer().src)}`}
      style={{ ...FULL, position: "absolute", left: 0, top: 0, alignItems: "center", justifyContent: "center", gap: fontSize() / 3, padding: fontSize() / 2, overflow: "hidden", backgroundColor: "#3a1620", borderWidth: Math.max(1, size() / 120), borderColor: UI.danger, borderStyle: "dashed" }}
    >
      <Text style={{ color: UI.danger, fontSize: fontSize(), fontWeight: 700, textAlign: "center", numberOfLines: 1 }}>Media missing</Text>
      <Text style={{ color: "#ffffffcc", fontSize: fontSize() * 0.8, textAlign: "center", numberOfLines: 1 }}>{fileName(props.layer().src)}</Text>
      <If when={size() > 120}>{() => <Text style={{ color: "#ffffffd9", fontSize: fontSize() * 0.8, textAlign: "center", numberOfLines: 2 }}>{whyMissing(props.reason())}</Text>}</If>
    </View>
  );
}

function framedImageStyle(layer: StudioLayer): ImageStyle {
  if (!isFramed(layer)) return {};
  const at = percentages(layer.framing);
  return { objectPosition: at, ...(layer.framing.zoom === 1 ? {} : { transform: `scale(${layer.framing.zoom})`, transformOrigin: at }) };
}

// why: nsh's Video ignores objectPosition, so a framed video is laid out from its own size.
function videoStyle(layer: StudioLayer, natural: Box | null): ViewStyle {
  if (!isFramed(layer) || natural === null) return imageItemStyle(layer);
  const border = borderOf(layer);
  const { base, left, top } = pictureWithin(layer, { width: Math.max(0, layer.width - 2 * border), height: Math.max(0, layer.height - 2 * border) }, natural);
  return { position: "absolute", left: 0, top: 0, width: base.width, height: base.height, objectFit: "fill", transform: `translate(${left}px, ${top}px) scale(${layer.framing.zoom})`, transformOrigin: "0% 0%" };
}

export function StageImage(props: { layer: () => StudioLayer; measured?: (size: Box) => void; unread?: () => () => void }) {
  const failure = signal<string | null>(null);
  return (
    <>
      <View style={pictureClipStyle(props.layer())}>
        <Image
          src={assetUrl(props.layer().src)}
          style={{ ...imageItemStyle(props.layer()), ...framedImageStyle(props.layer()) }}
          onLoad={({ size }) => {
            failure.set(null);
            props.measured?.(size);
          }}
          onError={(e) => failure.set(e.message)}
        />
      </View>
      <If when={failure() !== null}>{() => <MissingMedia layer={props.layer} reason={() => failure() ?? ""} hold={props.unread} />}</If>
    </>
  );
}

export type Playhead = { local: () => number; fps: () => number; player: PlayerState; audible: () => boolean; active: () => boolean };

export function StageVideo(props: { layer: () => StudioLayer; playhead: Playhead; measured?: (size: Box) => void; unread?: () => () => void }) {
  const { player, local, fps } = props.playhead;
  const layer = () => props.layer();
  const failure = signal<string | null>(null);
  const seconds = signal<Seconds | undefined>(undefined);
  const natural = signal<Box | null>(null);
  const reversed = computed(() => (layer().media ?? DEFAULT_MEDIA).reverse);
  const running = computed(() => player.playing() && props.playhead.active() && !reversed());
  const target = (): Seconds => (reversed() ? Math.min(mediaTimeAt(layer(), local(), fps(), seconds()), seconds() ?? Infinity) : mediaTimeAt(layer(), local(), fps(), seconds()) + FRAME_INSET);
  const volume = computed(() => (running() && !player.muted() && props.playhead.audible() ? Math.min(1, gainAt(layer(), Math.floor(local())) * player.volume()) : 0));
  let node: VideoRef | undefined;
  let last: Seconds | null = null;
  const jumpTo = (at: Seconds): void => {
    last = at;
    node?.seek(at);
  };
  effect(() => {
    const at = target();
    const playing = running();
    untracked(() => {
      if (!playing) {
        if (at !== last) jumpTo(at);
        return;
      }
      const step = at - (last ?? Infinity);
      if (step < 0 || step > JUMP * Math.max(1, player.rate() * (layer().media ?? DEFAULT_MEDIA).rate)) jumpTo(at);
      else last = at;
    });
  });
  effect(() => {
    if (running()) untracked(() => jumpTo(target()));
  });
  return (
    <>
      <View style={pictureClipStyle(layer())}>
        <Video
          src={assetUrl(layer().src)}
          ref={(made: VideoRef | null) => {
            node = made ?? undefined;
            if (made !== null) untracked(() => jumpTo(target()));
          }}
          paused={!running()}
          rate={player.rate() * (layer().media ?? DEFAULT_MEDIA).rate}
          muted={volume() === 0}
          volume={volume()}
          progressUpdateInterval={PROGRESS_MS}
          onLoad={({ duration, size }) => {
            failure.set(null);
            natural.set(size);
            props.measured?.(size);
            if (Number.isFinite(duration) && duration > 0) seconds.set(duration);
            untracked(() => jumpTo(target()));
          }}
          onProgress={({ currentTime }) => {
            if (running() && Math.abs(currentTime - target()) > VIDEO_DRIFT * Math.max(1, player.rate())) jumpTo(target());
          }}
          onError={(e) => failure.set(e.message)}
          style={videoStyle(layer(), natural())}
        />
      </View>
      <If when={failure() !== null}>{() => <MissingMedia layer={layer} reason={() => failure() ?? ""} hold={props.unread} />}</If>
    </>
  );
}

type Voice = { src: string; sound: AudioPlayer; stop: () => void; failed: boolean };

export function usesAudioRate(rate: number): boolean {
  return rate >= AUDIO_RATES.min && rate <= AUDIO_RATES.max;
}

export function useStageSound(store: StudioStore): void {
  const { player } = store;
  const voices = new Map<string, Voice>();
  const available = signal(true);
  const tracks = computed(() => store.layers().filter((layer) => layer.kind === "audio" && layer.src !== null && layer.src !== ""));
  const fps = () => store.comp()?.fps ?? 30;
  const stateOf = (layer: StudioLayer) => mediaAtFrame(store.layers(), layer, player.frame(), fps(), durationOf(voices.get(layer.id)));
  const drop = (id: string): void => {
    const voice = voices.get(id);
    voices.delete(id);
    if (voice === undefined) return;
    voice.stop();
    voice.sound.dispose();
  };
  const open = (layer: StudioLayer): Voice | null => {
    const src = layer.src as string;
    const known = voices.get(layer.id);
    if (known !== undefined && known.src === src) return known;
    drop(layer.id);
    try {
      const sound = new AudioPlayer(assetUrl(src), { volume: 0 });
      const voice: Voice = { src, sound, failed: false, stop: () => {} };
      const stops = [
        sound.on("error", () => {
          voice.failed = true;
        }),
        sound.on("progress", ({ currentTime }) => {
          if (!player.playing() || sound.state !== "playing") return;
          const at = store.layers().find((item) => item.id === layer.id);
          const now = at === undefined ? null : stateOf(at);
          if (now !== null && Math.abs(now.time - currentTime) > AUDIO_DRIFT) sound.seek(now.time);
        }),
      ];
      voice.stop = () => stops.forEach((stop) => stop());
      voices.set(layer.id, voice);
      return voice;
    } catch {
      available.set(false);
      return null;
    }
  };
  const follow = (layer: StudioLayer, playing: boolean, moved: boolean): void => {
    const now = stateOf(layer);
    const rate = player.rate() * (layer.media ?? DEFAULT_MEDIA).rate;
    const heard = playing && now !== null && usesAudioRate(rate);
    const voice = heard ? open(layer) : voices.get(layer.id);
    if (voice === undefined || voice === null || voice.failed) return;
    const { sound } = voice;
    if (!heard || now === null) {
      if (sound.state === "playing" || sound.state === "loading") sound.pause();
      return;
    }
    const volume = player.muted() || !timelineOf(store).audible(layer) ? 0 : Math.min(1, now.gain * player.volume());
    if (sound.volume !== volume) sound.volume = volume;
    if (sound.rate !== rate) sound.rate = rate;
    if (moved || sound.state !== "playing") sound.seek(now.time);
    if (sound.state !== "playing" && sound.state !== "loading") void sound.play().catch(() => {});
  };
  let previous = -1;
  let ran = 0;
  // why: nsh frees an AudioPlayer with the effect run that made it, so players are made in a microtask, outside any owner.
  effect(() => {
    const frame = player.frame();
    const playing = player.playing();
    const layers = tracks();
    player.muted();
    player.volume();
    timelineOf(store).soloed();
    const rate = player.rate();
    const step = frame - previous;
    const moved = step < 0 || step > Math.max(6, Math.ceil(rate * 6));
    previous = frame;
    if (layers.length === 0 && voices.size === 0) return;
    ran += 1;
    const run = ran;
    queueMicrotask(() => {
      if (run !== ran || !untracked(available)) return;
      untracked(() => {
        const ids = new Set(layers.map((layer) => layer.id));
        for (const id of [...voices.keys()]) if (!ids.has(id)) drop(id);
        for (const layer of layers) follow(layer, playing, moved);
      });
    });
  });
  cleanup(() => {
    ran += 1;
    for (const id of [...voices.keys()]) drop(id);
  });
}

function durationOf(voice: Voice | undefined): Seconds | undefined {
  const seconds = voice?.sound.duration;
  return seconds !== undefined && Number.isFinite(seconds) && seconds > 0 ? seconds : undefined;
}
