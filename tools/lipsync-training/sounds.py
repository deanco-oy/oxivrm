"""Which mouth shape belongs to which speech sound."""

import csv
from pathlib import Path

import numpy as np

# The order is the order of the model's outputs. See SHAPES in model.rs.
CLASSES = ["silence", "lips", "teeth", "narrow", "round", "middle", "aa", "ih", "ou", "ee", "oh"]

_TABLE = {
    "lips": "p b m pʰ pʲ bʲ mʲ pʷ β pː bː mː m̩ mʲː pʲː bʲː",
    "teeth": "f v fʲ vʲ fʷ vʷ ɸ ɸʲ ɸː ɱ ʋ",
    "narrow": "s z t d n l ɫ k ɡ c ɟ ɲ ŋ tʲ dʲ tʰ kʰ cʰ t̪ d̪ θ ð ɾ ɾʲ ɾ̃ r ʎ ts dz tɕ dʑ ɕ ʑ ɴ n̩ ɫ̩ ç j x ɣ ʝ ɟʝ"
    " i̥ ɨ̥ sː tː kː ɕː tsː tɕː dː ɡː cː nː ɲː ɾː tʲː dzː dʑː zː ɟː",
    "round": "w ʃ ʒ tʃ dʒ ɹ kʷ ɡʷ tʷ cʷ ɟʷ ɥ ɯ̥",
    "middle": "ə ɚ ɝ ɜ ɜː",
    "aa": "a aː æ ɐ ɑ ɑː",
    "ih": "i iː ɪ",
    "ou": "u uː ʊ ʉ ʉː ɯ ɯː ɨ ɨː",
    "ee": "e eː ɛ ɛː",
    "oh": "o oː ɔ ɔː ɒ ɒː",
}
CLASS_OF = {sound: CLASSES.index(name) for name, sounds in _TABLE.items() for sound in sounds.split()}
# Vowels that move from one shape to another.
GLIDES = {"aj": ("aa", "ih"), "ej": ("ee", "ih"), "ow": ("oh", "ou"), "əw": ("oh", "ou"),
          "aw": ("aa", "ou"), "ɔj": ("oh", "ih")}
UNKNOWN = -1


def label(phones, times):
    """Class of each moment in `times`, from (start, end, sound). `h`, unknown
    words and anything not listed say nothing about the mouth."""
    out = np.zeros(len(times), "i1")
    for start, end, sound in phones:
        first, last = np.searchsorted(times, [start, end])
        if end - start > (0.8 if CLASS_OF.get(sound, 6) > 5 else 0.35):
            out[first:last] = UNKNOWN  # The aligner lost its way.
        elif sound in GLIDES:
            change = np.searchsorted(times, start + 0.6 * (end - start))
            before, after = GLIDES[sound]
            out[first:change] = CLASSES.index(before)
            out[change:last] = CLASSES.index(after)
        else:
            out[first:last] = CLASS_OF.get(sound, UNKNOWN)
    return out


def read_phones(alignments, name):
    with open(Path(alignments) / name / f"{name}.csv", encoding="utf8") as file:
        rows = [row for row in csv.DictReader(file) if row["Type"] == "phones"]
    return [(float(r["Begin"]), float(r["End"]), r["Label"]) for r in rows]
