import struct
import wave
from pathlib import Path

import numpy as np

SR = 48000
PCM_FORMATS = {1, 0xFFFE}


def read(path):
    data = Path(path).read_bytes()
    chunks = {}
    at = 12
    while at + 8 <= len(data):
        name, size = struct.unpack_from("<4sI", data, at)
        chunks.setdefault(name, data[at + 8 : at + 8 + size])
        at += 8 + size + size % 2
    if data[:4] != b"RIFF" or b"fmt " not in chunks or b"data" not in chunks:
        raise ValueError(f"{path}: not a WAV file")
    kind, channels, rate, _, _, bits = struct.unpack_from("<HHIIHH", chunks[b"fmt "])
    if kind not in PCM_FORMATS or rate != SR or bits != 16:
        raise ValueError(f"{path}: need 48 kHz 16-bit PCM, found {rate} Hz {bits}-bit")
    samples = chunks[b"data"]
    return np.frombuffer(samples[: len(samples) // (2 * channels) * (2 * channels)], "<i2").reshape(-1, channels) / 32768


def write(path, x):
    x = np.asarray(x, float)
    x = x[:, None] if x.ndim == 1 else x
    with wave.open(str(path), "wb") as w:
        w.setnchannels(x.shape[1])
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())


def band(x, low=None, high=None, order=6):
    X = np.fft.rfft(x, axis=0)
    f = np.fft.rfftfreq(len(x), 1 / SR)
    gain = np.ones(len(f))
    if high:
        gain /= np.sqrt(1 + (f / high) ** order)
    if low:
        gain /= np.sqrt(1 + (low / np.maximum(f, 1)) ** order)
    return np.fft.irfft(X * (gain if x.ndim == 1 else gain[:, None]), len(x), axis=0)


def limit(x, ceiling, ms=4):
    w = int(ms * SR / 1000)
    level = np.pad(np.abs(x).max(axis=1), w)
    peak = np.lib.stride_tricks.sliding_window_view(level, 2 * w + 1).max(axis=1)
    gain = np.pad(np.minimum(1, ceiling / np.maximum(peak, 1e-9)), w, mode="edge")
    window = np.hanning(2 * w + 1)
    return x * np.convolve(gain, window / window.sum(), "valid")[:, None]


def true_peak_db(x):
    X = np.fft.rfft(x, axis=0)
    padded = np.zeros((2 * len(x) + 1, x.shape[1]), complex)
    padded[: len(X)] = X
    return 20 * np.log10(np.abs(np.fft.irfft(padded, 4 * len(x), axis=0) * 4).max() + 1e-12)


def _biquad(b, a, f):
    z = np.exp(-2j * np.pi * f / SR)
    return (b[0] + b[1] * z + b[2] * z * z) / (1 + a[0] * z + a[1] * z * z)


def lufs(x):
    f = np.fft.rfftfreq(len(x), 1 / SR)
    k_weight = _biquad((1.53512485958697, -2.69169618940638, 1.19839281085285), (-1.69065929318241, 0.73248077421585), f)
    k_weight = k_weight * _biquad((1, -2, 1), (-1.99004745483398, 0.99007225036621), f)
    power = np.fft.irfft(np.fft.rfft(x, axis=0) * k_weight[:, None], len(x), axis=0) ** 2
    hop = SR // 10
    n = len(x) // hop
    blocks = power[: n * hop].reshape(n, hop, -1).mean(axis=1).sum(axis=1)
    blocks = np.convolve(blocks, np.ones(4) / 4, "valid")
    loudness = lambda p: -0.691 + 10 * np.log10(p + 1e-12)
    loud = blocks[loudness(blocks) > -70]
    if not len(loud):
        return -np.inf
    return loudness(loud[loudness(loud) > loudness(loud.mean()) - 10].mean())
