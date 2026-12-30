import argparse
from pathlib import Path

import numpy as np

import dsp
from dsp import SR, band

rng = np.random.default_rng(56)


def clock(seconds):
    return np.arange(int(seconds * SR)) / SR


def noise(t):
    return rng.uniform(-1, 1, len(t))


def drop(t, start, end, rate):
    return np.sin(2 * np.pi * np.cumsum(end + (start - end) * np.exp(-t * rate)) / SR)


def gunshot(pitch, room):
    t = clock(0.75)
    crack = band(noise(t), 1800, 14000) * np.exp(-t * 95) * 1.5
    body = band(noise(t), 180, 3800 * pitch) * np.exp(-t * 24) * 1.7
    boom = drop(t, 210 * pitch, 46 * pitch, 28) * np.exp(-t * 13) * 1.5
    knock = drop(t, 900 * pitch, 240 * pitch, 60) * np.exp(-t * 42) * 0.7
    echoes = np.zeros(len(t))
    for delay, gain in ((0.061, 0.34), (0.103, 0.22), (0.167, 0.13)):
        k = int(delay * SR)
        echoes[k:] += gain * band(noise(t[k:]), 200, 2200) * np.exp(-t[: len(t) - k] * 14) * room * 2
    return (np.tanh((crack + body + boom + knock) * 2.3) + echoes) * np.minimum(1, (t[-1] - t) / 0.1)


def boom():
    t = clock(1.4)
    rumble = band(noise(t), 40, 900) * np.exp(-t * 3.6) * 2.2
    return np.tanh(2.4 * (drop(t, 160, 34, 9) * np.exp(-t * 3.2) + rumble + band(noise(t), 1200, 9000) * np.exp(-t * 26))) * np.minimum(1, (t[-1] - t) / 0.2)


def ricochet():
    t = clock(0.7)
    f = 900 + 2900 * np.exp(-t * 3.4) + 90 * np.sin(2 * np.pi * 31 * t)
    whine = lambda ratio, decay: np.sin(2 * np.pi * np.cumsum(f * ratio) / SR) * np.exp(-t * decay)
    return whine(1, 5) + 0.35 * whine(1.51, 8) + band(noise(t), 2500, 9000) * np.exp(-t * 70)


def rack():
    out = np.zeros(int(0.3 * SR))
    for delay, gain, pitch in ((0, 0.8, 1), (0.085, 1, 0.78)):
        t = clock(0.13)
        ring = sum(np.sin(2 * np.pi * f * pitch * t) * np.exp(-t * d) for f, d in ((2100, 60), (3370, 80), (5230, 110)))
        k = int(delay * SR)
        out[k : k + len(t)] += gain * (0.35 * ring + band(noise(t), 1200, 9000) * np.exp(-t * 90))
    return out


def smack():
    t = clock(0.38)
    return band(noise(t), 150, 1500) * np.exp(-t * 17) * (1 + 0.7 * np.sin(2 * np.pi * (38 - 50 * t) * t)) + 0.7 * drop(t, 420, 90, 22) * np.exp(-t * 20)


def thud():
    t = clock(0.6)
    return np.tanh(2 * (drop(t, 150, 42, 18) * np.exp(-t * 9) + 0.5 * band(noise(t), 60, 700) * np.exp(-t * 24)))


def shatter():
    t = clock(0.4)
    glass = sum(np.sin(2 * np.pi * f * t) * np.exp(-t * d) for f, d in ((3100, 22), (4470, 30), (6230, 38), (7900, 50)))
    return 0.4 * glass + band(noise(t), 3000, 14000) * np.exp(-t * 30)


def lick():
    t = clock(0.3)
    swell = np.sin(np.pi * t / 0.3)
    return band(noise(t), 500, 3500) * swell**2 * (0.5 + 0.5 * np.sin(2 * np.pi * 24 * t)) + 0.6 * np.sin(2 * np.pi * np.cumsum(260 + 1100 * t) / SR) * swell**3


def footstep(pitch):
    t = clock(0.14)
    return drop(t, 260 * pitch, 90 * pitch, 40) * np.exp(-t * 34) + 0.5 * band(noise(t), 500, 3000) * np.exp(-t * 60)


def ear_ring():
    t = clock(1.6)
    return np.sin(2 * np.pi * 4200 * t) * np.exp(-t * 2.2) * np.minimum(1, t / 0.05)


SOUNDS = {
    "shot1": (lambda: gunshot(1.0, 0.6), 0.95),
    "shot2": (lambda: gunshot(1.13, 0.5), 0.95),
    "shot3": (lambda: gunshot(0.9, 0.6), 0.95),
    "shot4": (lambda: gunshot(1.26, 0.4), 0.95),
    "boom": (boom, 0.95),
    "ricochet": (ricochet, 0.6),
    "rack": (rack, 0.7),
    "smack": (smack, 0.8),
    "thud": (thud, 0.9),
    "shatter": (shatter, 0.5),
    "lick": (lick, 0.5),
    "step1": (lambda: footstep(1.0), 0.5),
    "step2": (lambda: footstep(1.18), 0.5),
    "ring": (ear_ring, 0.12),
}


def main():
    parser = argparse.ArgumentParser(description="Write the stickman sound set as 48 kHz mono WAV files.")
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out
    out.mkdir(parents=True, exist_ok=True)
    for name, (make, peak) in SOUNDS.items():
        x = make()
        dsp.write(out / f"{name}.wav", x / np.abs(x).max() * peak)
        print(name, f"{len(x) / SR:.2f}s")


if __name__ == "__main__":
    main()
