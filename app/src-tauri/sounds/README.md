# Built-in sounds

`basic.sf2` is cut from **GeneralUser GS v2.0.3** by S. Christian Collins
(https://www.schristiancollins.com/generaluser), under its licence
(`GeneralUser-GS-LICENSE.txt`), which allows changing its packaging. It holds the presets:

- 128:0 Standard 1 (drum kit)
- 0:25 Steel Guitar, 0:27 Clean Guitar, 0:30 Distortion Guitar
- 0:33 Finger Bass, 0:34 Pick Bass

Made with:

    python3 tools/soundfont/subset.py GeneralUser-GS.sf2 app/src-tauri/sounds/basic.sf2 \
        128:0 0:25 0:27 0:30 0:33 0:34

The whole set is downloaded on demand (models.json: `sounds_gugs`) from a copy on Hugging Face,
not from the author's own download links, as the licence asks.
