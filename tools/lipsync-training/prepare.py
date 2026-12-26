"""Makes training data from aligned speech, with varied voices, rooms and noise.

    prepare.py CLIPS ALIGNMENTS PROGRAM OUT.npz VARIANTS

CLIPS holds name/name.wav (16 kHz) and ALIGNMENTS holds name/name.csv, as the
Montreal Forced Aligner writes them. PROGRAM is the built example training.rs. VARIANTS is how often to use each clip with
random changes, or 0 to use it once at a normal volume and otherwise as it is.
"""
import struct, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from math import gcd
from pathlib import Path

import numpy as np
import soundfile
from scipy.signal import fftconvolve, resample_poly

from sounds import label, read_phones

RATE = 16000


def noise(rng, n):
    """Steady noise such as wind, fans and hiss: a random smooth spectrum, sometimes with hum."""
    spectrum = np.fft.rfft(rng.standard_normal(n))
    f = np.maximum(np.fft.rfftfreq(n, 1 / RATE), 50)
    curve = np.interp(np.log(f), np.linspace(np.log(50), np.log(RATE / 2), 9), rng.normal(0, 0.9, 9))
    curve = np.exp(curve) / f ** rng.uniform(0, 1.6)
    if rng.random() < 0.3:
        curve = curve / (1 + (f / rng.uniform(800, 5000)) ** 8)
    out = np.fft.irfft(spectrum * curve, n)
    out /= out.std() + 1e-9
    if rng.random() < 0.3:
        t = np.arange(n) / RATE
        out += sum(rng.uniform(0, 0.8) * np.sin(2 * np.pi * rng.choice([50, 60]) * k * t) for k in (1, 2, 3, 5))
    return out / (out.std() + 1e-9)


def vary(rng, sound):
    """Returns the changed sound, its rate, and how much faster it became."""
    # Higher and lower voices, up to those of cartoon characters.
    up = int(round(100 * np.exp(rng.uniform(np.log(0.85), np.log(1.35)))))
    g = gcd(up, 100)
    sound = resample_poly(sound, 100 // g, up // g)
    f = np.fft.rfftfreq(len(sound), 1 / RATE)
    tilt = np.maximum(f, 60) / 1000
    curve = tilt ** rng.uniform(-0.4, 0.4) * np.exp(0.35 * np.cos(np.log(tilt) * rng.uniform(1, 4) + rng.uniform(0, 6)))
    sound = np.fft.irfft(np.fft.rfft(sound) * curve, len(sound))
    if rng.random() < 0.35:
        n = int(RATE * rng.uniform(0.1, 0.4))
        echo = rng.standard_normal(n) * np.exp(-6.9 * np.arange(n) / n) * rng.uniform(0.01, 0.06)
        echo[0] = 1
        sound = fftconvolve(sound, echo)[: len(sound)]
    level = np.sqrt(np.mean(sound**2)) + 1e-9
    if rng.random() < 0.8:
        sound = sound + noise(rng, len(sound)) * level * 10 ** (-rng.uniform(4, 45) / 20)
    sound = sound / level * 10 ** (rng.uniform(-38, -12) / 20)
    rate = int(rng.choice([RATE, RATE, RATE, 11025, 8000]))
    if rate != RATE:
        g = gcd(rate, RATE)
        sound = resample_poly(sound, rate // g, RATE // g)
    return np.clip(sound, -1, 1), rate, up / 100


def main(clips, alignments, program, out, variants):
    clips, alignments, variants = Path(clips), Path(alignments), int(variants)
    names = sorted(p.stem for p in alignments.glob("*/*.csv"))

    def work(part):
        measure = subprocess.Popen([program, "features"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        done = []
        for number, name in part:
            rng = np.random.default_rng(number)
            clean, rate = soundfile.read(clips / name / f"{name}.wav", dtype="float64")
            assert rate == RATE
            phones = read_phones(alignments, name)
            for _ in range(max(variants, 1)):
                spoken = phones
                if variants and rng.random() < 0.06:  # No voice at all, only noise.
                    spoken, sound = [], noise(rng, len(clean) // 2) * 10 ** (rng.uniform(-70, -15) / 20)
                    rate, faster = RATE, 1.0
                elif variants:
                    sound, rate, faster = vary(rng, clean)
                else:
                    sound, rate, faster = clean * 0.1 / clean.std(), RATE, 1.0
                measure.stdin.write(struct.pack("<II", rate, len(sound)) + sound.astype("<f4").tobytes())
                measure.stdin.flush()
                n = struct.unpack("<I", measure.stdout.read(4))[0]
                features = np.frombuffer(measure.stdout.read(n * 100), "<f4").reshape(n, 25)
                times = (np.arange(n) / 100 + 0.0125) * faster
                done.append((features.astype("f2"), label(spoken, times)))
        return done

    numbered = list(enumerate(names))
    with ThreadPoolExecutor(4) as pool:
        clips = [clip for part in pool.map(work, [numbered[i::4] for i in range(4)]) for clip in part]
    np.savez(out, x=np.concatenate([c[0] for c in clips]), y=np.concatenate([c[1] for c in clips]),
             lengths=np.array([len(c[1]) for c in clips]))
    print(out, len(clips), "clips", sum(len(c[1]) for c in clips), "frames")


main(*sys.argv[1:])
