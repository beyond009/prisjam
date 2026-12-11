Vendored from https://github.com/spotify/basic-pitch at fa5997af0a8210982619003269994a1be25eddf3
(Apache-2.0, see LICENSE and NOTICE): `note_creation.py` and `constants.py` only, unchanged. They are the
reference post-processing that `crates/analyze/src/notes.rs` is checked against
(`tools/model-lab/basic_pitch_ref.py`). The model is `basic_pitch/saved_models/icassp_2022/nmp.onnx`
from the same commit (sha256 2c3c1d14…a0ec).
