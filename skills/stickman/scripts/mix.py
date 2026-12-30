import argparse
import json
from pathlib import Path

import numpy as np

import dsp
from dsp import SR

FPS = 30
SFX_CEILING = 0.56
VOICE_CEILING = 0.62
VOICE_RMS = 0.27


def repitch(x, semitones):
    if not semitones:
        return x
    at = np.arange(0, len(x) - 1, 2 ** (semitones / 12))
    return np.stack([np.interp(at, np.arange(len(x)), x[:, c]) for c in range(x.shape[1])], axis=1)


def place(bus, x, frame, gain=1.0, pan=0.0):
    start = int(frame * SR / FPS)
    x = x[: max(0, len(bus) - start)]
    stereo = x if x.shape[1] == 2 else np.repeat(x, 2, axis=1)
    angle = (pan + 1) * np.pi / 4
    bus[start : start + len(x)] += stereo * gain * np.array([np.cos(angle), np.sin(angle)]) * np.sqrt(2)


def level_voice(x):
    x = x.mean(axis=1, keepdims=True)
    return dsp.limit(dsp.band(x / np.sqrt(np.mean(x**2)) * VOICE_RMS, high=12500, order=8), VOICE_CEILING)


def loudness_by_frame(x):
    hop = SR // FPS
    rms = np.array([np.sqrt(np.mean(x[k : k + hop] ** 2)) for k in range(0, len(x), hop)])
    return [round(float(v), 2) for v in np.clip(rms / np.percentile(rms, 92), 0, 1)]


def main():
    parser = argparse.ArgumentParser(description="Mix a cue sheet into assets/sfx.wav, level the voices and write the lip-sync table.")
    parser.add_argument("cues", type=Path)
    parser.add_argument("--sounds", type=Path, required=True)
    parser.add_argument("--voices", type=Path, help="folder with the raw voice recordings named in the cue sheet")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--loudness", type=Path, help="TypeScript lip-sync table to write")
    args = parser.parse_args()

    cues = json.loads(args.cues.read_text())
    args.out.mkdir(parents=True, exist_ok=True)
    samples = int(cues["seconds"] * SR)
    effects = np.zeros((samples, 2))
    speech = np.zeros((samples, 2))

    for cue in cues["sounds"]:
        place(effects, repitch(dsp.read(args.sounds / cue["file"]), cue.get("pitch", 0)), cue["frame"], cue.get("gain", 1), cue.get("pan", 0))
    effects = dsp.limit(dsp.band(np.tanh(effects * 1.9), high=12500, order=8), SFX_CEILING)
    dsp.write(args.out / "sfx.wav", effects)

    table = {}
    if args.voices:
        for cue in cues.get("voices", []):
            voice = level_voice(dsp.read(args.voices / cue["file"]))
            dsp.write(args.out / cue["file"], voice)
            place(speech, voice, cue["frame"])
            table[Path(cue["file"]).stem] = loudness_by_frame(voice)
            print(f"{cue['file']}: frames {cue['frame']} to {cue['frame'] + round(len(voice) / SR * FPS)}")
    if args.loudness and table:
        args.loudness.write_text(f'import type {{ Loudness }} from "../kit/index";\n\nexport const LOUDNESS: Loudness = {json.dumps(table)};\n')

    mix = effects + speech
    level = dsp.lufs(mix)
    peak = dsp.true_peak_db(mix)
    print(f"mix without music: {level:.1f} LUFS, {peak:.1f} dBTP; at -14 LUFS the true peak is {peak - 14 - level:.1f} dBTP")
    if peak - 14 - level > -3:
        print("too peaky: aim for -3 dBTP or lower here, since AAC encoding adds about 2 dB")


if __name__ == "__main__":
    main()
