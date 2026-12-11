# Spike: Demucs (HTDemucs) separation in Rust

Goal: prove the "Rust-only product" route for the riskiest step, source separation.
Status (2026-12-10): **works**. The Rust output matches PyTorch Demucs to within float noise,
and it is faster on CPU.

## How it is split

| Part | Where |
|---|---|
| Neural core (encoders, cross-transformer, decoders) | ONNX, `models/htdemucs.onnx` (174 MB), exported by `tools/model-lab/export_htdemucs.py` |
| STFT / iSTFT (`HTDemucs._spec/_ispec`, torch.stft/istft semantics) | Rust, `realfft` |
| Global normalisation, 7.8 s chunks, 25 % overlap, triangular cross-fade (`apply_model`, shifts=0) | Rust |
| Inference | `ort` 2.0.0-rc.15 (ONNX Runtime 1.31, statically linked), CPU or CoreML |

## Results on an M3 Max, 3-minute song (180 s, 44.1 kHz stereo)

| Engine | Separation time | Realtime factor | Model load | Match vs PyTorch (worst stem SDR) |
|---|---|---|---|---|
| PyTorch CPU | 59.7 s | 3.0× | – | reference |
| PyTorch MPS (GPU) | 7.4 s | 24× | – | – |
| **Rust + ORT CPU** | **26.7 s** | **6.7×** | 0.27 s | 54 dB ✅ |
| Rust + CoreML GPU (first run) | 12.4 s | 14.5× | 32.7 s (compiles the model) | 78 dB ✅ |
| **Rust + CoreML GPU (cached)** | **7.5 s** | **24×** | 8.0 s | 78 dB ✅ |
| Rust + CoreML Neural Engine | 16.0 s | 11× | 23.5 s | 70 dB ✅ |

SDR here measures how close Rust is to PyTorch, not separation quality. Anything above 40 dB
means the two are numerically the same. STFT and iSTFT take 0.9 s of the total and run on one thread.

## Pitfalls found (keep these)

1. **`ort` ≥ api-22 silently overrides the EP you choose.** `SessionBuilder::new` always sets
   ONNX Runtime's `MaxEfficiency` device policy. With it, the CPU session returned all-zero / NaN
   outputs and took 15 s to load, even with an explicit CPU EP and even with Microsoft's official
   dylib. Fix: build with `api-21` (see `Cargo.toml`). `tools/model-lab/dump_check.py` proves it
   by running the inputs Rust dumped (`DEMUCS_DUMP=dir`) through Python onnxruntime.
2. `nn.MultiheadAttention`'s fast path cannot be exported. Call `torch.backends.mha.set_fastpath_enabled(False)` first.
3. Pin `demucs==4.0.1`, `torch==2.6.*` in the model lab (4.1 needs `sphn`, torchaudio 2.7 dropped `save`).
4. Network on this machine: the global git config sets `http.proxy socks5://127.0.0.1:7891`,
   which Cargo also uses. Run Cargo with `CARGO_HTTP_PROXY=""` when that proxy is off.
   huggingface.co is not reachable but hf-mirror.com is. raw.githubusercontent.com fails TLS.

## Reproduce

```sh
# once: python env for the model lab (dev only, never shipped)
cd tools/model-lab && uv sync && uv run export_htdemucs.py --model htdemucs --out ../../models && cd ../..

# correctness + speed on any song
spikes/demucs-ort/bench.sh /path/to/song.mp3 mysong      # results in data/mysong/

# or just separate
cargo run --release --manifest-path spikes/demucs-ort/Cargo.toml -- \
  --model models/htdemucs.onnx --input data/mysong/ref/mix.wav --out data/mysong/rust --ep coreml
```

Debug env vars: `DEMUCS_DEBUG=1` (tensor stats), `DEMUCS_DUMP=dir` (first chunk I/O),
`DEMUCS_OPT=0..3`, `DEMUCS_THREADS=n`, `DEMUCS_CFG=k=v,...`, `DEMUCS_COREML_UNITS=gpu|ane|all|cpu`.

## Not done yet

- Input decoding is WAV only, 44.1 kHz. Next: `symphonia` for mp3/flac/m4a and `rubato` for resampling.
- `htdemucs_6s` (guitar/piano stems): same exporter, `--model htdemucs_6s`, not tested yet.
- The CoreML compile cache should live in the app's cache dir. The second load still takes 8 s, so the session should be created once and kept warm.
- STFT/iSTFT could run per channel/source in parallel (`rayon`).
