# Audio Mixing, Voice-Over, Reactive Visuals & Captions

Audio mixing, automatic voice ducking, local speech synthesis and transcription, beat/spectrum visuals, and word-timed captions. Every mix and visual is deterministic.

## 1. Audio Mixing & `VoiceDuck`

`<Audio>` and unmuted `<Video>` share `SoundProps`:

| Prop | Range / Values | Meaning |
|---|---|---|
| `volume` | `0..4` or `(clipFrame) => number` | Gain (`1` = file level). Function sampled per frame (up to 1024 control points). |
| `fadeIn`, `fadeOut` | frames (`>= 0`) | Raised-cosine fades folded into gain (`fadeOut` ends at `trimEnd`, sequence end, or composition end). |
| `pan` | `-1..1` | Stereo pan (constant-power mono, balance stereo). |
| `playbackRate` | `0.01..100` | Speed (multiplies with enclosing `<Sequence playbackRate>`). |
| `preservePitch` | `boolean` (default `true`) | `false` shifts pitch like tape. |
| `pitch` | `-12..12` semitones | Pitch shift keeping duration. |
| `lowpass`, `highpass` | `1..23999` Hz | Filter cutoffs (12 dB per octave). |
| `eq` | up to 8 `EqBand` | Tone. See Sound shaping below. |
| `compress` | `true` or `CompressOptions` | Evens out loud and quiet parts. |
| `reverb` | `true` or `ReverbOptions` | The sound of a room. |
| `loopVolumeCurveBehavior` | `"extend"` (default) \| `"repeat"` | How a looped `volume` function reads across passes. |
| `audioStreamIndex` | `0..64` | Selects audio stream index in multi-track files. |
| `voice` | `boolean` | Marks clip as speech (`<Narration>` sets `voice={true}` by default). Never ducked. |
| `duckUnderVoice` | `true` or `VoiceDuck` | Ducks clip whenever any `voice` clip plays. Exact `VoiceDuck` keys: `{ depthDb?: -60..0 (-12), attack?: 0..60 (0.2s), hold?: 0..60 (0.3s), release?: 0..60 (0.8s), mergeGap?: 0..60 (0.8s) }`. |

| Export | Signature | Purpose |
|---|---|---|
| `duck` | `({ under: { from, to }[], to: 0..1, fade? = 8 }) => VolumeCurve` | Manual frame-based ducking curve. |
| `crossfade` | `({ at, duration }) => { fadeOut: VolumeCurve, fadeIn: VolumeCurve }` | Equal-power crossfade curves over `duration` frames. |

- **Master limiter & loudness:** All mixes pass through a stereo-linked -1 dBFS limiter (5 ms lookahead) and 5 ms edge anti-click fades. `<Composition audio={{ loudness: -14 }}>` sets one gain for the whole mix to reach that integrated loudness (`-70..-5` LUFS). It never compresses: when peaks would pass -1.5 dBTP the gain stops there and the render warns with the LUFS it got. A `--frames` range gets the gain of the whole composition.
- **Encoders:** every sound feature works with `--encoder ffmpeg` and with `--encoder native` on macOS, Windows and Linux; the native encoders share one mixer. Opus clips with a native encoder need macOS. `src` takes a file, an import (`.wav`, `.mp3`, `.m4a`, `.aac`; other types as `"./tone.flac?url"`), a `data:` URI, or an `http(s)` URL with `--allow-network`. Inside `<Loop>`, max 1,000 passes; nested `<Loop>` refuses audio.

```tsx
<Audio src="assets/music.wav" loop volume={0.35} duckUnderVoice={{ depthDb: -12, attack: 0.2, hold: 0.3, release: 0.8, mergeGap: 0.8 }} />
<Narration src="assets/voice.wav" timings={timings} />
```

### Sound shaping

`eq`, `compress` and `reverb` work on `<Audio>`, `<Video>` sound and `<Narration>`.

```tsx
<Audio src="assets/vo.wav" eq={[{ type: "highShelf", hz: 6000, gainDb: 3 }]} compress reverb={{ room: 0.4, mix: 0.15 }} />
```

| Prop | Keys, range (default) |
|---|---|
| `eq` | Up to 8 bands of `{ type, hz, gainDb, q? }`: `type` is `"bell"`, `"lowShelf"` or `"highShelf"`, `hz` 20..20000, `gainDb` -24..24, `q` 0.1..10 (0.707). |
| `compress` | `thresholdDb` -60..0 (-18), `ratio` 1..20 (4), `attackMs` 0..1000 (5), `releaseMs` 1..5000 (120), `makeupDb` 0..24 (0). |
| `reverb` | `room`, `damp`, `mix`, each 0..1 (0.5, 0.5, 0.2). |

- The order is eq, compress, reverb, applied to the whole source file before trim, speed and volume. A `trimEnd` therefore cuts the reverb's ring.
- A reverb rings on for up to 2 s after the file ends; a clip with `loop` keeps the file's length. The ring of a `voice` clip also holds down the clips that duck under it.
- Because the whole file is processed, a source longer than 20 minutes (1200 s) fails the render, however short the trim. Cut the part you need into its own file first.
- The processed sound keeps one or two channels (surround is mixed down to stereo) and is kept in the media cache, so it is made once.
- `useAudioData` and the other analysis hooks read the file without these effects.
- To lower music under speech use `duckUnderVoice`; there is no sidechain compressor.

### Generated sound effects

`sfx` gives a `src` for a sound made on the spot, as `sfx(name, { seed? = 0, seconds? })`: no files and no licences.

```tsx
<Sequence from={cut - 9}>
  <Audio src={sfx("whoosh", { seed: 2 })} />
</Sequence>
<Sequence from={cut}>
  <Audio src={sfx("impact")} volume={0.8} />
</Sequence>
```

| Name | Default length | Loudest at | Peak |
|---|---|---|---|
| `whoosh` | 0.5 s | 60% of its length | -6 dBFS |
| `impact` | 1 s | its start | -2 dBFS |
| `tick` | 0.05 s | its start | -9 dBFS |
| `click` | 0.03 s | its start | -8 dBFS |
| `pop` | 0.12 s | its start | -6 dBFS |
| `ding` | 1.2 s | its start | -8 dBFS |
| `riser` | 2 s | its end | -6 dBFS |
| `braam` | 2 s | swells over its first 5% | -3 dBFS |

- A sound that is loudest later than its start must be placed early by that much: a 2 s `riser` starts 2 s before the drop.
- `seconds` is 0.02 to 10. `seed` is a whole number from 0 to 4294967295; another seed gives another take.
- The result is a mono 48 kHz WAV, so `volume`, `pan`, `pitch`, the filters and `useAudioData` work on it.
- `supermotion audio sfx <name> -o out.wav [--seed N] [--seconds S]` writes one to a file.

## 2. Local Voice-Over & Transcription

Offline speech synthesis and transcription using local tools (`supermotion doctor` lists available engines):

- **`supermotion voice SCRIPT -o voice.wav`**: Generates 48 kHz mono 16-bit WAV + timings JSON (`--timings voice.json`, `--voice NAME`, `--rate 50..600`, `--engine auto|say|espeak|piper|powershell|command`, `--command "tool {text} {out}"`). Scripts: `.txt`/`.md` paragraphs (`scene-1`, ...) or `.json` (`[{"id", "text", "voice"?, "pauseAfter"?, "maxSeconds"?}]`). A scene that speaks for longer than `maxSeconds` is sped up without changing pitch, at most 1.25x; past that the command fails with `scene "intro" is 9.1 s; it cannot fit 6 s at 1.25x`. Scenes cache by blake3 hash in `.supermotion/voice-cache`.
- **`--align`** (on `voice`): runs a transcriber on the finished WAV and moves each script word to the time it was heard; the timings then say `"wordTiming": "aligned"` instead of `"estimated"`. Takes `--model` as `transcribe` does, or `--align-command "tool {audio} {out}"`. Needs ffmpeg. Words are matched by their letters and digits, ignoring case; an unmatched word (`3` heard as `three`, or a misheard name) is placed between its matched neighbours. A scene with no match keeps its estimates; if nothing matches at all the command fails and writes nothing.
- **`supermotion voices`**: Lists installed voices per engine.
- **`supermotion transcribe AUDIO -o captions.json|.srt|.vtt`**: Runs `whisper-cli` (`whisper-cpp`, requires `--model`) or `whisper` (`openai`) to produce word-timed captions (drops `[BLANK_AUDIO]`/`(music)` annotations).

| Export | Signature | Use |
|---|---|---|
| `Narration` | `<Narration src timings? voice? = true ...SoundProps>children</Narration>` | Plays narration WAV from frame 0 with `voice={true}` by default (so `<Audio duckUnderVoice>` ducks automatically) and provides optional `timings` to children. Refuses `playbackRate`. |
| `NarrationScene` | `<NarrationScene id="intro">children</NarrationScene>` | Mounts children as a `<Sequence>` during scene `id`'s window. |
| `useScene` | `(id: string) => { from: number, durationInFrames: number }` | Scene window in frames inside `<Narration>`. |
| `sceneSequence` | `(timings: VoiceTimings, fps: number, { pad? }?) => SceneSlot[]` | Builds `series()` slots from voice timings. |
| `narrationDuration` | `(timings: VoiceTimings, fps: number) => number` | Whole composition frames (use in `calculateMetadata`). |
| `narrationWords` | `(timings: VoiceTimings) => CaptionWord[]` | Extracts `CaptionWord[]` for `<Captions words={...} />`. |

Types: `VoiceTimings`, `VoiceSceneTiming`, `SceneWindow`, `SceneSlot`, `NarrationProps`, `NarrationSceneProps`.

### Mouth cues

A viseme is the mouth shape for a group of sounds. These give a drawn or 3D character a mouth that follows the words.

```tsx
const cues = visemes(narrationWords(timings));
const weights = mouthWeights(cues, frame(), { fps, blend: 2 });
```

| Export | Signature | Gives |
|---|---|---|
| `visemes` | `(words: CaptionWord[]) => VisemeCue[]` | `{ fromMs, toMs, shape }` in time order. `shape`: `rest`, `open`, `wide`, `round`, `closed`, `teeth`. |
| `mouthWeights` | `(cues, frame, { fps, blend? = 2 }) => MouthWeights` | How much of each shape is in the frame: six numbers, `0..1`, adding to 1. `blend` is the number of frames a change is spread over; `0` gives one shape. |

- Shapes come from the spelling, with English rules: `map` is `closed`, `open`, `closed`. Other languages are rough, and a word in another script or in digits only opens the mouth.
- Each word's time is shared among its shapes, vowels twice as long as consonants. No sound file is read.
- `frame` counts from the start of the timings. Draw a mouth per shape, or mix sizes by the weights (`examples/features/voice.tsx`).

Types: `MouthShape`, `VisemeCue`, `MouthWeights`, `MouthWeightsOptions`.

For cues heard in the sound itself, run `supermotion lipsync vo.wav -o cues.json`. It runs [Rhubarb Lip Sync](https://github.com/DanielSWolf/rhubarb-lip-sync) (MIT), which you install yourself and put on `PATH` or name in `RHUBARB`; it also needs ffmpeg. A render never runs it.

Rhubarb's default recognizer understands only English. For another language add `--language de`, which runs it with `-r phonetic`. For English, `--script words.txt` (a text file of the words spoken, Rhubarb's `-d`) makes the cues more exact.

```tsx
import lips from "./cues.json";

const weights = mouthWeights(lips.cues as VisemeCue[], frame(), { fps });
```

Rhubarb's shapes become ours: A `closed`; B and G `teeth`; C `wide`; D and H `open`; E and F `round`; its pauses (X) are left out, so they read as `rest`.

## 3. Audio-Reactive Visuals & Mix Analysis

Analysis hooks decode the first audio stream via `ffmpeg` (mono 22.05 kHz, max 20 min, up to 4 cached files per process) starting from file sample 0 at the component's local frame 0.

| Export | Signature | Gives |
|---|---|---|
| `useAudioData` | `(src, { bands? = 32 }?) => () => AudioData` | `at(frame)` returns `{ volume, peak, bands }` for any frame of the file, even past the composition's end (`0..1`, log-spaced 40 Hz..11 kHz, 1..64 bands). |
| `useWaveform` | `(src, { points? = 1024 }?) => () => WaveformData` | Min/max peak pairs (`points <= 4096`) + `seconds`. |
| `getWaveformPortion` | `(data, { startTimeInSeconds, durationInSeconds, numberOfSamples }) => WaveformBar[]` | `{ index, low, high, amplitude }` slice for zoomed waveforms. |
| `smoothedBands` | `(data, frame, { fps, release? = 0.12 }) => number[]` | Band levels with exponential peak release (seconds). |
| `smoothedVolume` | `(data, frame, { fps, release? = 0.12 }) => number` | Volume with peak release. |
| `useBeats` | `(src) => Beats` | `{ bpm, beats, beatAt(frame), pulse(frame, decay?), onsets, onsetAt(frame), onsetPulse(frame, decay?) }`. `beats` is the steady grid of a 60–180 BPM track; `onsets` is every hit, in seconds. |
| `useSilences` | `(src, { threshold? = -50, minSeconds? = 0.5 }?) => () => readonly SilenceSpan[]` | Quiet `{ start, end }` spans in seconds. |
| `Spectrum` | `<Spectrum src bands? = 32 kind?: "bars"\|"line"\|"circle"\|"mirror" color? release? = 0.12 style? />` | Log-spaced spectrum canvas (default `960x320`). |
| `Waveform` | `<Waveform src points? = 160 progress color? style? />` | Full waveform highlighted up to `progress()`. |
| `VolumeMeter` | `<VolumeMeter src orientation?: "vertical"\|"horizontal" release? = 0.15 style? />` | `-50..0` dBFS meter with 0.6 s peak hold. |
| `BeatPulse` | `<BeatPulse src size? = 240 color? style? />` | Disc pulsing on detected beats. |

### Checking a Mix from CLI
- `supermotion audio analyze <entry-or-file> [--frames RANGE] [--waveform out.png] [--json]`: ITU-R BS.1770 / EBU R128 integrated LUFS, LRA, momentary/short-term max, sample & 4× true peak, clipped samples, silent ranges, and per-`<Sequence>` loudness.
- `supermotion audio at <entry> <TIMES> [--json]`: Lists active clips, file time, gain, `voice`, ducked dB, rate, and pan at any time spec (`0.5s,Intro@50%,end`).
- `supermotion audio beats <file> [--json]`: Prints detected BPM, beat timestamps, and onset timestamps.
- `supermotion audio sfx <name> -o out.wav`: Writes a generated sound effect (section 1).

## 4. Word-Timed Captions

`<Captions>` renders word-timed pages without reflowing lines as active words change. Counts time from its enclosing `<Sequence>`.

### Subtitle tracks

`<Captions>` paints words into the picture. For subtitles the viewer switches on and off, pass files to `render`:

```sh
supermotion render main.tsx -o out.mp4 --subtitles eng=en.srt --subtitles fra=fr.vtt
```

- The code is three lower-case letters. The file is `.srt` or `.vtt`, and `serializeSrt` writes one.
- `.mp4` and `.mov` get `mov_text` tracks, `.webm` gets `webvtt`, `.mkv` gets `srt`. Other outputs are refused.
- ffmpeg adds the tracks after encoding and copies picture and sound, also after `--encoder native`.
- Not with `--frames`, and not with `hevc-alpha`: the copy would drop its transparency.
- A cue that ends after the video makes a `.webm` or `.mkv` report that longer length.
- The MCP `render` tool takes the same list as `subtitles: ["eng=en.srt"]`.

### Taste Rule for Captions
- **Never ship loud yellow `<Captions preset="bold">` on warm parchment or dark cinematic acts.**
- Use `preset="glass"` (dark translucent scrim `rgba(10,15,28,0.84)`, crisp `1px` border, subtle accent-tinted active word) or omit `preset` inside `<ThemeProvider>` to inherit the style's contrast-checked caption styling automatically.

| Export | Signature | Notes |
|---|---|---|
| `Captions` | `<Captions words mode? preset? stylePreset? placement? = "bottom" safeArea? = true maxLines? = 2 maxWords? = 4 maxGapMs? = 600 offsetMs? style? wordStyle? activeStyle? spokenStyle? upcomingStyle? renderWord? />` | `mode`: `"page"`, `"word"`, `"highlight"`, `"karaoke"`, `"reveal"`, `"pop"`, `"pill"`. `preset`: `"glass"`, `"clean"`, `"bold"`, `"news"`, `"neon"`, `"tiktok"`. Explicit `preset` overrides `stylePreset` and `<ThemeProvider>`. |
| `CueText` | `<CueText cues mode? = "plain" activeColor? = "#ffd54a" style? outline? />` | `cues`: `{ from, to, text, words? }[]` in frames from the enclosing `<Sequence>`, one shown at a time. `mode`: `"plain"`, `"karaoke"` (words stay lit), `"word"` (the spoken word is lit), `"pop"` (it also scales). `outline`: `{ color, width }`. The studio's Copy TSX writes it for caption layers. |
| `captionPages` | `(words, { maxWords?, maxGapMs?, maxEm? }?) => CaptionPage[]` | Groups words into pages (`spaceBefore: false` glues tokens without counting toward `maxWords`). |
| `captionPageAt` / `captionWordAt` | `(pages, ms) => number` / `(words, ms) => number` | Active page/word index at `ms` (`-1` if none). |
| `startsRightToLeft` | `(words) => boolean` | Detects RTL script on a page (flips karaoke sweep). |
| `parseSrt` / `parseVtt` | `(text: string) => CaptionWord[]` | Parses SRT / WebVTT (`WEBVTT` header required; inline VTT word times preserved). |
| `chunkCaptions` | `(words, { maxChars? = 42, maxMs? = 4000, gapMs? = 800 }?) => CaptionCue[]` | Groups words into exportable cues (splits on speaker change). |
| `serializeSrt` / `serializeVtt` | `(cues: CaptionCue[]) => string` | Writes SRT or WebVTT. |
| `captionsFromWhisper` | `(json: unknown) => CaptionWord[]` | Reads Whisper `segments[].words` or segments. |
| `captionsFromOpenAi` | `(json: unknown) => CaptionWord[]` | Reads OpenAI transcription `verbose_json`. |
| `captionsFromElevenLabs` | `(json: unknown) => CaptionWord[]` | Reads ElevenLabs STT `words` (drops spacing/events). |

```tsx
<Captions words={narrationWords(timings)} mode="highlight" preset="glass" placement="bottom" maxLines={2} />
```
