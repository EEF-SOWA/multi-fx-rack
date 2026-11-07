# Multi FX Rack

nih-plug (Rust) 21-slot multi-effect: Amp → Tube → Dual Triode → Drive → Comp → Tape → Clipper → Filter →
Granulizer → Beat Repeat → Doubler → Slap → Delay → Gated Reverb → Shimmer → Chorus → Flanger → Phaser →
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

- Amp through Clipper run as one block at 4x (2x at 88.2/96 kHz, 1x above) with first-order ADAA on top. The filters are minimum-phase polyphase IIR halfbands, so there is no latency to report, but the block adds about 4 samples of group delay at 44.1/48 kHz while any of those modules is on.
- With every module off, the host's samples pass through bit-exact.
- The Clipper clips 3 dB under its ceiling and clamps at the ceiling after downsampling. Without the margin the downsampler overshoots by up to +3 dB on dense material; with a clamp alone it loses the oversampling's alias rejection.
- Every module bypass crossfades over 10 ms, then its state is cleared so re-enabling never replays old audio. Beat Repeat loops crossfade over 4 ms (sin/cos).
- Host samples are checked once on input: a NaN or Inf becomes silence instead of sticking in every filter and delay line.
- Delay lines use 4-point Hermite interpolation. Delay time is smoothed (tape-style glide, no clicks).
- Delay/Shimmer on → `ProcessStatus::KeepAlive` so tails aren't cut when input stops.
- Chorus: 12 ms base delay, 2 voices with LFOs 90° apart.
- Flanger: 0.5-8 ms swept delay with feedback from -70% to +70% (negative moves the comb peaks onto its notches).
- Phaser: 4 allpass stages per channel, feedback capped at 70%.
- Bitcrusher: 2–16 bit, 1–32x sample-hold, intentionally aliasing.
- Widener: mid/side width 0–200%.

## License

ISC for this code. nih-plug's VST3 bindings are GPLv3, so distributed VST3 builds must comply
with GPLv3. `.claude/skills/plugindev` is MIT, from https://github.com/Hornfisk/plugindev-plugin.
