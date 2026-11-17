# Multi FX Rack

nih-plug (Rust) 23-slot multi-effect: Amp → Tube → Dual Triode → Drive → Comp → Tape → Clipper → Filter →
Granulizer → Beat Repeat → Reverser → Doubler → Slap → Delay → Gated Reverb → Shimmer → Chorus → Flanger → Phaser →
Bitcrusher → Widener → Tape Stop → Output.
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

The OUTPUT card has a macro dry/wet knob per card color group: **Tone**, **Sat**, **Dyn** and **Time** scale the effect of every switched-on module in that group (100% leaves them as set, 0% takes them out). Tape Stop is not affected, since it stops playback rather than mixing in an effect. Next to those, a shelf EQ on the rack's output: **Low**/**LoHz** (low shelf, ±12 dB at 40–400 Hz) and **High**/**HiHz** (high shelf, ±12 dB at 2–16 kHz). At 0 dB it passes the signal through bit for bit. RANDOM leaves the group and EQ knobs alone.

The **RANDOM** card at the end of the last row rolls new settings when you click it (anywhere but its knobs). It never touches the level trims (`out`, `amp_level`, `comp_makeup`, `drive`). Its knobs: **Amount** (how far each knob moves toward its random value; 100% is a fresh setting), **Range** (how much of each knob's span random values can land in, centred on its middle), **Chance** (how many knobs change at all) and **Mods** (the chance each module's on/off state flips; 0% by default, and Tape Stop is never flipped).

Click a number in the rail under the cards to turn that module on or off; drag across the numbers to give each the same state the first one got.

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
- Pitch-up grains (above +5 st) and the shimmer's octave-up shifter read through a quarter-band lowpass (the oversampler's halfband run at full rate, -103 dB from 0.273 fs). Reading at double speed would otherwise fold everything above a quarter of the sample rate back into the audio band.
- Parameter smoothers only advance for modules that are on or fading out; stepping all of them every sample cost about 0.6% of a core with everything bypassed.
- Shimmer's pitch-shifted feedback is scaled by `1 - comb feedback`, so the loop gain stays under one at every Decay and the tail always dies away. Unscaled, the loop grew until its tanh caught it and droned forever.
- The compressor's detector holds each peak for 12 ms, so the gain no longer rides bass waveforms (THD at 50 Hz with the default times went from 0.75% to unmeasurable). It also reacts to peaks rather than the instantaneous level, so noisy material is compressed a few dB harder than before at the same threshold.
- Chorus and Granulizer mix wet and dry with equal-power gains, and grains are normalized for their Hann window; Amp output is divided by sqrt(gain) like the other drive stages. Switching these on at their defaults now changes the level by under 2 dB at -18 dBFS.
- Delay lines use 4-point Hermite interpolation. Delay time is smoothed (tape-style glide, no clicks).
- Delay/Shimmer on → `ProcessStatus::KeepAlive` so tails aren't cut when input stops.
- Chorus: 12 ms base delay, 2 voices with LFOs 90° apart.
- Flanger: 0.5-8 ms swept delay with feedback from -70% to +70% (negative moves the comb peaks onto its notches).
- Phaser: 4 allpass stages per channel, feedback capped at 70%.
- Reverser: plays the recent input backwards in Size-long chunks, through two readers half a chunk apart whose sin² windows sum to 1, so chunk edges never click.
- Tape Stop: turning it on slows playback to a halt over Stop ms (volume follows speed), bypassing it spins it back up over Start ms from the live signal and crossfades to it. The input is always recorded, so a stop can begin at any moment.
- Bitcrusher: 2–16 bit, 1–32x sample-hold, intentionally aliasing.
- Widener: mid/side width 0–200%.

## License

ISC for this code. nih-plug's VST3 bindings are GPLv3, so distributed VST3 builds must comply
with GPLv3. `.claude/skills/plugindev` is MIT, from https://github.com/Hornfisk/plugindev-plugin.
The screen font, `assets/Silkscreen-Regular.ttf`, is under the SIL Open Font License 1.1
(`assets/Silkscreen-OFL.txt`), from https://github.com/google/fonts/tree/main/ofl/silkscreen.
