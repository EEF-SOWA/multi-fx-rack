# Multi FX Rack

nih-plug (Rust) 20-slot multi-effect: Amp → Tube → Dual Triode → Drive → Comp → Tape → Clipper → Filter →
Granulizer → Beat Repeat → Doubler → Slap → Delay → Gated Reverb → Shimmer → Chorus → Phaser →
Bitcrusher → Widener → Output.
CLAP / VST3 / standalone, GBA-style egui GUI.

## Build

```bash
cargo xtask bundle multi_fx_rack --release   # target/bundled/*.clap, *.vst3, *.app
cargo test
```

## Preview the GUI without a DAW

```bash
cargo build --release && ./target/release/multi_fx_rack --backend dummy
```

The header **RANDOM** button randomizes every knob except ON/BYP and the level trims (`out`, `amp_level`, `comp_makeup`, `drive`), keeping values within 10–90% of each knob's range.

## Validate

```bash
cargo install --locked --git https://github.com/free-audio/clap-validator.git   # once
clap-validator validate --only-failed "target/bundled/Multi FX Rack.clap"
```

Expected: 30 passed, 4 failed. The 4 failures (`state-invalid-random`, `state-reproducibility-*`)
also fail on nih-plug's own `gain` example at the pinned rev, so they come from the framework's
state handling, not this plugin.

## DSP notes

- Drive, Clipper, Tube, Dual Triode, Amp and Tape shapers use first-order ADAA (antiderivative anti-aliasing) instead of naive shaping.
- Every module bypass crossfades over 10 ms; Beat Repeat loops crossfade over 4 ms (sin/cos).
- Delay time is smoothed and read with linear interpolation (tape-style glide, no clicks).
- Delay/Shimmer on → `ProcessStatus::KeepAlive` so tails aren't cut when input stops.
- Chorus: 12 ms base delay, 2 voices with LFOs 90° apart.
- Phaser: 4 allpass stages per channel, feedback capped at 70%.
- Bitcrusher: 2–16 bit, 1–32x sample-hold, intentionally aliasing.
- Widener: mid/side width 0–200%.

## License

ISC for this code. nih-plug's VST3 bindings are GPLv3, so distributed VST3 builds must comply
with GPLv3. `.claude/skills/plugindev` is MIT, from https://github.com/Hornfisk/plugindev-plugin.
