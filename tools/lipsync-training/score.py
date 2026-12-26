"""Scores the finished library on aligned speech, next to what a mouth that only
follows the loudness would do.

    score.py CLIPS ALIGNMENTS PROGRAM

For the format of CLIPS and ALIGNMENTS and for PROGRAM see prepare.py.
"""
import struct, subprocess, sys
from pathlib import Path

import numpy as np
import soundfile

from sounds import CLASSES, label, read_phones

AA, LIPS = CLASSES.index("aa"), CLASSES.index("lips")


def shapes_of(program, sound, rate):
    program.stdin.write(struct.pack("<II", rate, len(sound)) + sound.astype("<f4").tobytes())
    program.stdin.flush()
    n = struct.unpack("<I", program.stdout.read(4))[0]
    return np.frombuffer(program.stdout.read(n * 20), "<f4").reshape(n, 5)


def loudness_only(sound, rate, n):
    size = rate // 40
    power = [np.mean(sound[i * rate // 100 :][:size] ** 2) if i * rate // 100 < len(sound) else 0 for i in range(n)]
    loud = np.sqrt(power)
    return np.stack([np.clip(loud / np.percentile(loud, 95), 0, 1)] + [np.zeros(n)] * 4, 1)


def score(shapes, phones, tally):
    n = len(shapes)
    classes = label(phones, np.arange(n) / 100 + 0.0125)
    opening = shapes.sum(1)
    vowel = classes >= AA
    tally["vowel shape right"] += list(shapes[vowel].argmax(1) == classes[vowel] - AA)
    tally["open in vowels"] += list(opening[vowel] > 0.3)
    tally["closed in pauses"] += list(opening[classes == 0] < 0.15)
    # A closure is right if the mouth is nearly shut at some point of it.
    edges = np.flatnonzero(np.diff(classes == LIPS, prepend=False, append=False))
    for start, end in zip(edges[::2], edges[1::2]):
        tally["shut for p, b, m"].append(opening[start:end].min() < 0.2)


def main(clips, alignments, program):
    program = subprocess.Popen([program, "shapes"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    results = {}
    for number, path in enumerate(sorted(Path(alignments).glob("*/*.csv"))):
        name = path.stem
        sound, rate = soundfile.read(Path(clips) / name / f"{name}.wav")
        sound = sound * 0.1 / sound.std()
        noise = np.random.default_rng(number).standard_normal(len(sound)) * 0.1 * 10 ** (-10 / 20)
        phones = read_phones(alignments, name)
        clean = shapes_of(program, sound, rate)
        for kind, shapes in [
            ("oxivrm-lipsync", clean),
            ("  with loud noise", shapes_of(program, sound + noise, rate)),
            ("loudness only", loudness_only(sound, rate, len(clean))),
        ]:
            tally = results.setdefault(kind, {k: [] for k in ["vowel shape right", "open in vowels", "closed in pauses", "shut for p, b, m"]})
            score(shapes, phones, tally)
    for kind, tally in results.items():
        print(f"{kind:20}", "  ".join(f"{name} {100 * np.mean(hits):.0f}%" for name, hits in tally.items()))


main(*sys.argv[1:])
