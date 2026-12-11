"""GuitarSet annotations as test cases for the tablature (`prisjam tab-eval`): per take, the
notes with the string each was played on (1 = high E, as in Guitar Pro), and the beats and
downbeats.

    python tools/model-lab/guitarset_tabs.py data/guitarset/annotation data/guitarset_tab

GuitarSet (Xi et al., ISMIR 2018) is CC BY 4.0. The hexaphonic pickup gives a note list per
string, which is what the string numbers come from.
"""

import json
import sys
from pathlib import Path


def convert(jams_path: Path) -> dict:
    j = json.loads(jams_path.read_text())
    notes, beats, downbeats, per_bar = [], [], [], []
    for a in j["annotations"]:
        if a["namespace"] == "note_midi":
            # data_source 0 is the low E string
            string = 6 - int(a["annotation_metadata"]["data_source"])
            for d in a["data"]:
                notes.append(
                    {
                        "start": d["time"],
                        "end": d["time"] + d["duration"],
                        "pitch": round(d["value"]),
                        "amplitude": 0.5,
                        "string": string,
                    }
                )
        elif a["namespace"] == "beat_position":
            for d in a["data"]:
                beats.append(d["time"])
                if d["value"]["position"] == 1:
                    downbeats.append(d["time"])
                per_bar.append(d["value"]["num_beats"])
    notes.sort(key=lambda n: (n["start"], n["pitch"]))
    return {
        "notes": notes,
        "beats": beats,
        "downbeats": downbeats,
        "beatsPerBar": max(set(per_bar), key=per_bar.count) if per_bar else 4,
    }


def main() -> None:
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    dst.mkdir(parents=True, exist_ok=True)
    n = 0
    for p in sorted(src.glob("*.jams")):
        (dst / (p.stem + ".json")).write_text(json.dumps(convert(p)))
        n += 1
    print(f"{n} takes -> {dst}")


if __name__ == "__main__":
    main()
