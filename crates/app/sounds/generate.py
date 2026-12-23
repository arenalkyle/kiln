"""Writes Kiln's chimes beside this file: two soft sine notes each, made here, no third-party audio.

Run `python crates/app/sounds/generate.py` after changing a note; the .wav files are committed.
"""

import math
import pathlib
import struct
import wave

RATE = 22050

# name: (first note Hz, second note Hz, loudness 0..1)
CHIMES = {
    "permission": (659.25, 987.77, 0.45),  # rising: E5, B5
    "idle": (783.99, 523.25, 0.45),  # falling: G5, C5
    "finished": (523.25, 659.25, 0.18),  # soft: C5, E5
}


def note(freq, seconds, loud):
    for i in range(int(RATE * seconds)):
        t = i / RATE
        # A short attack and a bell-like decay, faded out so the end does not click.
        env = min(1.0, t / 0.008) * math.exp(-t * 9.0) * min(1.0, (seconds - t) / 0.02)
        tone = math.sin(2 * math.pi * freq * t) + 0.25 * math.sin(4 * math.pi * freq * t)
        yield int(32767 * loud * env * tone / 1.25)


def main():
    here = pathlib.Path(__file__).resolve().parent
    for name, (first, second, loud) in CHIMES.items():
        samples = [*note(first, 0.16, loud), *note(second, 0.34, loud)]
        with wave.open(str(here / f"{name}.wav"), "wb") as out:
            out.setnchannels(1)
            out.setsampwidth(2)
            out.setframerate(RATE)
            out.writeframes(struct.pack(f"<{len(samples)}h", *samples))


if __name__ == "__main__":
    main()
