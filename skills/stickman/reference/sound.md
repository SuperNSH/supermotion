# Sound

## The set

`assets/sounds` holds `shot1` to `shot4`, `boom`, `ricochet`, `rack`, `smack`, `thud`, `shatter`, `lick`, `step1`, `step2` and `ring`. `scripts/sounds.py OUT` wrote them from arithmetic, so they carry no outside licence; edit it to add more. For a whoosh, ding or riser use `sfx()` from supermotion.

A shot is four layers: `shotN` on the frame, `smack` one frame later, sometimes `ricochet` 5 to 7 frames later, and `rack` 20 frames or more before it. Change `shotN` and `pitch` in a barrage so that no two neighbours match. Put `ring` after the last one.

## The cue sheet

```json
{ "seconds": 8,
  "sounds": [{ "file": "shot1.wav", "frame": 15, "gain": 1.1, "pan": 0.35, "pitch": 0 }],
  "voices": [{ "file": "v1.wav", "frame": 44 }] }
```

```sh
python3 "$SKILL/scripts/mix.py" short/cues.json --sounds "$SKILL/assets/sounds" \
  --voices voices --out assets --loudness short/loudness.ts
```

It writes `assets/sfx.wav`, levels each voice, prints the frames each line fills, and writes the table that opens the mouths. Without voices the mouths move by the length of the text. Do not write into the folder that holds the raw voices.

One mixed effects track is deliberate. With about 60 separate `<Audio>` clips a render failed on ffmpeg 6.1 with `Unrecognized option '/filter_complex'`; with 12 clips it worked.

## Loudness

Set `audio={{ loudness: -14 }}` on the composition. Raw gunshots are nearly all peak, so an unlimited mix stops short of the target: ours reached -16.3 LUFS with a true peak of +0.7 dBTP after AAC. `mix.py` limits effects and voices first. Keep its predicted peak at -3 dBTP or lower, then confirm the finished file with `supermotion audio analyze`: -14 LUFS, true peak -1 dBTP or lower.

## Music

Add it as its own `<Audio>` with `duckUnderVoice={{ depthDb: -8, attack: 0.08, hold: 0.1, release: 0.3 }}` at about 0.6. Add a layer per beat, stop it before the barrage, and leave only a few plucks under the turn.

## Voices

Record voices as 48 kHz 16-bit WAV into `voices/`. One calm voice for the character causing the trouble and clearly different ones for the rest.

**Licence:** Apple's macOS licences that we found allow the built-in voices (the `say` command, and `supermotion voice` on a Mac) for personal, non-commercial projects and exclude publishing and public sharing. Use them for timing, and replace them before posting: record a person, or use a speech model whose licence allows publishing. Piper runs locally through `supermotion voice --engine piper`; each of its voices has its own licence.
