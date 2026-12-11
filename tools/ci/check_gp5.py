"""Reads Guitar Pro 5 files from `prisjam tab` back with PyGuitarPro and checks them: every bar's
beats add up to its time signature, frets are in range, and tied notes follow a note on the same
string. Prints a short summary per file.

    python tools/ci/check_gp5.py FILE.gp5 [FILE.gp5 ...] [--min-notes N] [--tracks N] [--min-chords N]

Needs `pip install pyguitarpro` (LGPL-3.0, used here only to read the files back).
"""

import argparse
import sys
from fractions import Fraction

import guitarpro


def beat_length(beat) -> Fraction:
    d = beat.duration
    length = Fraction(1, d.value)  # in whole notes
    if d.isDotted:
        length *= Fraction(3, 2)
    if d.tuplet.enters != d.tuplet.times:
        length *= Fraction(d.tuplet.times, d.tuplet.enters)
    return length


def check(path: str) -> tuple[int, int, int, list[str]]:
    song = guitarpro.parse(path)
    problems = []
    notes = 0
    texts = 0
    tempo_changes = 0
    for track in song.tracks:
        strings = {s.number: s.value for s in track.strings}
        held: dict[int, int] = {}
        for measure in track.measures:
            ts = measure.header.timeSignature
            want = Fraction(ts.numerator, ts.denominator.value)
            voice = measure.voices[0]
            got = sum((beat_length(b) for b in voice.beats), Fraction(0))
            if got != want:
                problems.append(f"{track.name} bar {measure.number}: beats add up to {got}, not {want}")
            for beat in voice.beats:
                if beat.text is not None:
                    texts += 1
                mix = beat.effect.mixTableChange
                if mix is not None and mix.tempo is not None:
                    tempo_changes += 1
                    if not 30 <= mix.tempo.value <= 300:
                        problems.append(f"{track.name} bar {measure.number}: tempo {mix.tempo.value}")
                sounding = {}
                for n in beat.notes:
                    if n.string not in strings:
                        problems.append(f"{track.name} bar {measure.number}: no string {n.string}")
                    if n.type == guitarpro.NoteType.tie:
                        if n.string not in held:
                            problems.append(f"{track.name} bar {measure.number}: tie on string {n.string} after nothing")
                        sounding[n.string] = held.get(n.string, 0)
                    else:
                        notes += 1
                        if not 0 <= n.value <= track.fretCount:
                            problems.append(f"{track.name} bar {measure.number}: fret {n.value}")
                        sounding[n.string] = n.value
                held = sounding
        tuning = " ".join(str(strings[k]) for k in sorted(strings, reverse=True))
        print(f"  {track.name}: {len(track.measures)} bars, {notes} notes, tuning {tuning}")
    markers = [h.marker.title for h in song.measureHeaders if h.marker is not None]
    print(f"  {song.title!r} at {song.tempo} bpm ({tempo_changes} changes), {texts} chord names, markers {markers}, {song.version}")
    return len(song.tracks), notes, texts, problems


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("files", nargs="+")
    ap.add_argument("--min-notes", type=int, default=1)
    ap.add_argument("--tracks", type=int, default=0, help="expected number of tracks (0: any)")
    ap.add_argument("--min-chords", type=int, default=0)
    args = ap.parse_args()
    bad = False
    for path in args.files:
        print(path)
        tracks, notes, texts, problems = check(path)
        if notes < args.min_notes:
            problems.append(f"only {notes} notes, expected at least {args.min_notes}")
        if args.tracks and tracks != args.tracks:
            problems.append(f"{tracks} tracks, expected {args.tracks}")
        if texts < args.min_chords:
            problems.append(f"only {texts} chord names, expected at least {args.min_chords}")
        for p in problems[:20]:
            print("  FAIL", p)
        bad |= bool(problems)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
