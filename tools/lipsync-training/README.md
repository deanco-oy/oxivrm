# Training the lip sync model

Makes `crates/oxivrm-lipsync/src/model.bin`. You only need this to change the model.

1. Download `en_us` and `ja_jp` of [FLEURS](https://huggingface.co/datasets/google/fleurs) (CC BY 4.0). Put each recording
   and its text into a folder of its own, `clips/NAME/NAME.wav` and `clips/NAME/NAME.lab`. The model was made from 1400
   recordings per language of the training part, without digits in the text and under 18 seconds.
2. Time the sounds with the [Montreal Forced Aligner](https://montreal-forced-aligner.readthedocs.io) and its
   `english_mfa` and `japanese_mfa` 3.0.0 models (CC BY 4.0):
   `mfa align --clean --output_format csv clips english_mfa english_mfa alignments`
3. `cargo build --release -p oxivrm-lipsync --example training`
4. `prepare.py clips alignments target/release/examples/training en.npz 4`, and the same for Japanese
5. `train.py model.bin 15 en.npz ja.npz`, about 20 minutes on two processor cores
6. Copy `model.bin` into the crate, build the example again, and compare with
   `score.py test-clips test-alignments target/release/examples/training`, on the test part of FLEURS

The scripts need `numpy`, `scipy`, `soundfile` and `torch`. `sounds.py` decides which mouth shape belongs to which
sound, and `SHAPES` in `model.rs` how each shape looks.
