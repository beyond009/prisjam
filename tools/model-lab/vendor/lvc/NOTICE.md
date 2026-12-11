Source: https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition
Revision: 481f4ce703f8822b99f4037e9104ba1760e21ea3

Large-Vocabulary Chord Transcription via Chord Structure Decomposition (Junyan Jiang, Ke Chen,
Wei Li, Gus Xia; ISMIR 2019), vendored under MIT (see LICENSE). Kept: complex_chord.py (chord
names and their structure arrays, unchanged) and data/submission_chord_list.txt (the chord
dictionary used by the authors' default decoding). net.py restates the network from
chordnet_ismir_naive.py (CNNFeatureExtractor, ChordNet.forward and inference) without the
training framework; same layers and parameter names, so the published state dicts load.
Weights: cache_data/joint_chord_net_ismir_naive_v1.0_reweight(0.0,10.0)_s{0..4}.best.sdict
from the repository.
