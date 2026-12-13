"""Score one notes variant on the songs score_eval.py prepared:
    notes_exp.py DATA_DIR NAME [prisjam notes options...]
writes work/<song>/notes_<NAME>.json with `prisjam notes STEM --as guitar OPTIONS` (unless there)
and prints note F per song and pooled (onset 50 ms + pitch; pitch class; onsets)."""
import json
import pathlib
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from score_eval import PRISJAM, REPO, dedupe, match, onsets, prf  # noqa: E402

SONGS = "basket_case enter_sandman holiday smoke_on_the_water sweet_child teen_spirit wonderwall".split()
data, name, extra = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3:]
tot = [0] * 9
for song in SONGS:
    w = data / "work" / song
    out = w / f"notes_{name}.json"
    if not out.exists():
        stem = data / "stems" / song / "guitar.wav"
        subprocess.run([str(PRISJAM), "notes", str(stem), str(out), "--as", "guitar", "--model", "models/basic_pitch.onnx", *extra],
                       cwd=REPO, check=True, capture_output=True)
    ref = dedupe([(n["time"], n["pitch"]) for n in json.loads((w / "ref.json").read_text())["guitar"]])
    est = dedupe([(n["start"], n["pitch"]) for n in json.loads(out.read_text())])
    m = len(match(ref, est, 0.05))
    pc = len(match(ref, est, 0.05, key=lambda n: n[1] % 12))
    ro, eo = onsets(ref), onsets(est)
    mo = len(match(ro, eo, 0.05))
    row = [len(ref), len(est), m, pc, len(ro), len(eo), mo]
    tot = [a + b for a, b in zip(tot, row + [0, 0])]
    print(f"{song:20} pitch {prf(row[0], row[1], m)}  pc {prf(row[0], row[1], pc)['f']}  onsets {prf(row[4], row[5], mo)['f']}")
print(f"{'ALL':20} pitch {prf(tot[0], tot[1], tot[2])}  pc {prf(tot[0], tot[1], tot[3])['f']}  onsets {prf(tot[4], tot[5], tot[6])['f']}")
