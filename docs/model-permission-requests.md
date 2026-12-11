# Asking model authors for permission to redistribute

Two models Prisjam uses have no licence that allows sharing them:

| Model | Where to ask | Current terms |
|---|---|---|
| becruily, Mel-Band RoFormer guitar | https://huggingface.co/becruily/mel-band-roformer-guitar/discussions (new discussion) | "free for non-commercial use" in a comment, no licence file |
| listra92, Mel-Band RoFormer lead/rhythm guitar | https://huggingface.co/listra92/MyModels/discussions (new discussion) | the author's own repository is marked OpenRAIL++ (found 2026-12-11; the file is `misc/model_mel_band_roformer_ep_72_sdr_3.2232.ckpt`) |

Meanwhile neither model's weights are hosted by us: we publish only the ONNX graph, and the app
downloads the weights from the author's own page and builds the model locally (`upstream` in
models.json, see tools/model-lab/export_roformer.py --graph-only). If an author agrees to
redistribution, the full model can be uploaded instead (`shareable=True` in
tools/release/models_manifest.py); keep the author's reply (a link to it) next to the release.
OpenRAIL++ may already allow redistribution with its use restrictions passed on; check its text
before relying on that.

Fill in `<…>` before sending.

---

## To becruily

**Title:** Permission to redistribute the guitar model in an open-source practice app

Hi becruily,

thank you for the Mel-Band RoFormer guitar model. In a blind listening test on several songs it gave clearly the cleanest guitar of everything we tried, including htdemucs_6s and another guitar RoFormer.

I'm building Prisjam, a free, open-source practice app for musicians (<repo link>). It splits a song into stems so you can mute your own part, loop a passage, slow it down and so on. Everything runs locally; nothing is uploaded.

I'd like to offer your model as an optional download inside the app. To run it without Python, the app uses it converted to ONNX: same weights, no retraining or fine-tuning. The app would credit you by name with a link to this page wherever the model is shown.

I saw your comment that the model is free for non-commercial use. Could you confirm which of these you're happy with?

1. Redistributing the converted ONNX file (hosted by the project, e.g. on Hugging Face) for anyone to download from the app, free of charge. Ideally under a named licence such as CC BY 4.0 or CC BY-NC 4.0, so users know where they stand.
2. If you'd rather not have it rehosted: the app downloading the original checkpoint from your repository and converting it on the user's machine.
3. Neither: then the app will keep it as "bring your own copy" only.

Whatever you choose, thank you again for sharing it.

<name>

---

## To listra92

**Title:** Permission to use your lead/rhythm guitar model in an open-source practice app

Hi listra92,

thank you for the Mel-Band RoFormer model that separates lead and rhythm guitar. It is the only model I found that does this, and it works well for guitar practice.

I'm building Prisjam, a free, open-source practice app for musicians (<repo link>). It splits songs into stems, and with your model it can also split the guitar into lead and rhythm parts, so you can practise one against the other. Everything runs locally.

I found it in your MyModels repository, marked OpenRAIL++. For now Prisjam downloads it from there directly, but I'd like to ask before going further. The app uses it converted to ONNX: same weights, no changes. You would be credited by name wherever the model is shown.

Would you be happy with:

1. Redistributing the converted file for anyone to download free of charge from the app, ideally under a named licence (for example CC BY 4.0, or CC BY-NC 4.0 if you want to rule out commercial use)?
2. If not: is downloading it from your MyModels repository, as the app does now, fine with you?

If you'd prefer it not be used at all, that's fine too, and I'll leave it out.

Thanks a lot,

<name>
