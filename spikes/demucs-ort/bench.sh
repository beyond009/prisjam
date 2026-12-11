#!/usr/bin/env bash
# Correctness + speed benchmark: PyTorch Demucs vs the Rust/ONNX engine on one song.
# Usage: spikes/demucs-ort/bench.sh INPUT_AUDIO [NAME]     (run from the repo root)
set -euo pipefail
input=$1
name=${2:-bench}
root=$(pwd)
uv=${UV:-uv}
bin=$root/spikes/demucs-ort/target/release/demucs-ort
out=$root/data/$name

cargo build --release -q --manifest-path spikes/demucs-ort/Cargo.toml

cd tools/model-lab
echo "== pytorch cpu";  $uv run reference.py "$input" --out "$out/ref"     --device cpu 2>&1 | grep -E "mix:|pytorch"
echo "== pytorch mps";  $uv run reference.py "$input" --out "$out/ref_mps" --device mps 2>&1 | grep -E "pytorch"
cd "$root"

run() { # label ep units outdir
  echo "== rust $1"
  DEMUCS_COREML_UNITS=$3 "$bin" --model models/htdemucs.onnx --input "$out/ref/mix.wav" --out "$out/$4" --ep "$2" 2>&1 \
    | tr '\r' '\n' | grep -E "load|separate|rror"
  (cd tools/model-lab && $uv run compare.py "$out/ref" "$out/$4" | tail -1) || true
}
run cpu            cpu    -   rust_cpu
run "coreml gpu"   coreml gpu rust_coreml_gpu
run "coreml gpu (cached)" coreml gpu rust_coreml_gpu
run "coreml ane"   coreml ane rust_coreml_ane
