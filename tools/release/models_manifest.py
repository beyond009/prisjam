"""Writes app/src-tauri/models.json: the models the app can use, with sizes and SHA-256 of the
files in models/ (run after exporting or re-exporting any of them).

    python3 tools/release/models_manifest.py [--base-url https://huggingface.co/OWNER/REPO/resolve/main]

--base-url is where the shareable files are uploaded (as they are named in models/). A model
exported with export_roformer.py --graph-only (its .json has "weights") gets a built .weights
file and an "upstream" entry: the author's checkpoint the app builds the weights from; then
the .onnx and .json are uploaded even when the weights are not shareable. Leave it out
to keep the one already in models.json. Licence notes were checked on 2026-12-10 (listra92: 2026-12-11); recheck them
before a release.
"""
import argparse, hashlib, json, pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
OUT = ROOT / "app/src-tauri/models.json"

MODELS = [
    dict(id="htdemucs_6s", title="Stem splitter", required=True, shareable=True,
         purpose="Splits a song into vocals, drums, bass, guitar, piano and everything else.",
         author="Alexandre Défossez / Meta AI (Hybrid Transformer Demucs)",
         source="https://github.com/facebookresearch/demucs",
         license="MIT (the Demucs licence; no separate terms for the weights)",
         license_url="https://github.com/facebookresearch/demucs/blob/main/LICENSE"),
    dict(id="htdemucs_ft_bass", title="Better bass", required=False, shareable=True,
         purpose="Redoes the bass with a model trained only on bass: less bleed from other instruments.",
         author="Alexandre Défossez / Meta AI (htdemucs_ft)",
         source="https://github.com/facebookresearch/demucs",
         license="MIT (the Demucs licence; no separate terms for the weights)",
         license_url="https://github.com/facebookresearch/demucs/blob/main/LICENSE"),
    dict(id="guitar_becruily", title="Better guitar", required=False, shareable=False,
         purpose="Redoes the guitar with a model trained only on guitar: cleaner, fuller guitar.",
         author="becruily (Mel-Band RoFormer)",
         source="https://huggingface.co/becruily/mel-band-roformer-guitar",
         license="Free for non-commercial use (the author's comment); no licence file",
         license_url="https://huggingface.co/becruily/mel-band-roformer-guitar/discussions/9"),
    dict(id="guitar_lead", title="Lead and rhythm guitar", required=False, shareable=False,
         purpose="Splits the guitar into lead and rhythm parts.",
         author="listra92 (Mel-Band RoFormer)",
         source="https://huggingface.co/listra92/MyModels",
         license="OpenRAIL++ (as the author's Hugging Face repository states)",
         license_url="https://huggingface.co/listra92/MyModels"),
    dict(id="chords_lvc", title="Chords", required=False, shareable=True,
         purpose="Works out the chords, including sevenths, suspended chords and inversions.",
         author="Junyan Jiang, Ke Chen, Wei Li, Gus Xia / Music X Lab (Large-Vocabulary Chord Recognition)",
         source="https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition",
         license="MIT (code and the weights published in the repository)",
         license_url="https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition/blob/master/LICENSE"),
    dict(id="basic_pitch", title="Note finder", required=False, shareable=True,
         purpose="Writes out the notes of the guitar, bass and piano stems: shown as a piano roll or tablature, saved as MIDI or Guitar Pro.",
         author="Bittner, Bosch, Rubinstein, Meseguer-Brocal, Ewert / Spotify (Basic Pitch)",
         source="https://github.com/spotify/basic-pitch",
         license="Apache-2.0 (code and the model published in the repository)",
         license_url="https://github.com/spotify/basic-pitch/blob/main/LICENSE"),
    dict(id="adtof", title="Drum finder", required=False, shareable=True,
         purpose="Writes out the drums stem: kick, snare, toms, hi-hat and cymbals, shown as hits in the drums lane, saved as MIDI or Guitar Pro.",
         author="Mickaël Zehren, Marco Alunno, Paolo Bientinesi (ADTOF Frame_RNN); PyTorch conversion by Xavier Riley",
         source="https://github.com/MZehren/ADTOF",
         license="CC BY-NC-SA 4.0 (non-commercial; adaptations under the same licence)",
         license_url="https://github.com/MZehren/ADTOF/blob/master/LICENSE"),
    dict(id="beat_this", title="Beats and key", required=False, shareable=True,
         purpose="Finds the beats, bars, tempo and key, for the bar numbers, loops and count-in.",
         author="Foscarin, Schlüter, Widmer / JKU Linz (Beat This!)",
         source="https://github.com/CPJKU/beat_this",
         license="MIT (code and published weights)",
         license_url="https://github.com/CPJKU/beat_this/blob/main/LICENSE"),
]


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base-url")
    ap.add_argument("--models", default=str(ROOT / "models"))
    a = ap.parse_args()
    old = json.loads(OUT.read_text()) if OUT.exists() else {}
    base = a.base_url if a.base_url is not None else old.get("base_url", "")
    out = {"base_url": base, "models": []}
    for m in MODELS:
        files, upstream = [], None
        for name in (f"{m['id']}.onnx", f"{m['id']}.json"):
            p = pathlib.Path(a.models) / name
            if p.exists():
                files.append({"name": name, "size": p.stat().st_size, "sha256": sha256(p)})
            else:
                print(f"warning: {p} missing, size and checksum left empty")
                files.append({"name": name, "size": 0, "sha256": ""})
        meta = pathlib.Path(a.models) / f"{m['id']}.json"
        w = json.loads(meta.read_text()).get("weights") if meta.exists() else None
        if w:
            files.append({"name": w["file"], "size": w["file_size"], "sha256": w["file_sha256"], "built": True})
            upstream = {"url": w["url"], "size": w["size"], "sha256": w["sha256"]}
        entry = {**{k: m[k] for k in ("id", "title", "purpose", "author", "source", "license")},
                 "licenseUrl": m["license_url"], "shareable": m["shareable"],
                 "required": m["required"], "files": files}
        if upstream:
            entry["upstream"] = upstream
        out["models"].append(entry)
    OUT.write_text(json.dumps(out, indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {OUT}: {len(out['models'])} models, base_url={base or '(none)'}")


if __name__ == "__main__":
    main()
