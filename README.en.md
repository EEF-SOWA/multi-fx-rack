# Pocket23

[한국어](README.md) | **English**

A 23-slot stereo multi-effect in a handheld-console shell, by EON Audio. Every
module sits on one screen in a fixed serial chain: switch on the ones you want,
or roll the dice and see what comes out. Written in Rust with
[nih-plug](https://github.com/robbert-vdh/nih-plug) and egui, for VST3, CLAP
and standalone.

![Pocket23: 22 effect modules in a grid, seven switched on, with the Output and Random cards at the bottom](docs/pocket23-ui.png)

*Rendered by the plug-in's own UI code with seven modules switched on at their
default settings.*

## Download

**[Download the latest release](https://github.com/EEF-SOWA/pocket23/releases/latest)**

| File | Contents |
| --- | --- |
| **macOS ZIP** (`Pocket23-macOS.zip`, Apple Silicon) | `VST3` / `CLAP` / `Standalone` + `INSTALL.txt` |
| **Windows x64 ZIP** (`Pocket23-Windows-x64.zip`) | `VST3` / `CLAP` / `Standalone` + `INSTALL.txt` |

Quit your DAW, copy the files to the folders below, then rescan plug-ins.

**macOS**

- VST3: `~/Library/Audio/Plug-Ins/VST3/`
- CLAP: `~/Library/Audio/Plug-Ins/CLAP/`
- Standalone (`.app`): `/Applications/`

To install for all users, use `/Library` instead of `~/Library`.

**Windows**

- VST3: `C:\Program Files\Common Files\VST3\`
- CLAP: `C:\Program Files\Common Files\CLAP\`
- Standalone (`.exe`): run it from any folder

The macOS build is ad-hoc signed and not notarized, so macOS may block it the first time.
`INSTALL.txt` in the ZIP explains how to allow it.

## Effects

The signal runs through the slots in number order. The order is fixed.

| Group | Modules (slot) |
| --- | --- |
| **Tone** | Amp (01), Filter (08), Widener (21) |
| **Sat** | Tube (02), Dual Triode (03), Drive (04), Tape (06), Clipper (07), Bitcrush (20) |
| **Dyn** | Comp (05), Beat Repeat (10), Gated Verb (15), Tape Stop (22) |
| **Time** | Granulizer (09), Reverser (11), Doubler (12), Slap (13), Delay (14), Shimmer (16), Chorus (17), Flanger (18), Phaser (19) |
| **Out** | Output (23): level, group mix and shelf EQ |

[EFFECT_TYPES.md](EFFECT_TYPES.md) (in Korean) describes each effect type and
marks the ones in this rack.

## Controls

A new instance has every module bypassed. With all modules off and Output and
the shelf EQ at 0 dB, audio passes through bit for bit.

| Action | Result |
| --- | --- |
| Click a card | Turns the module on or off |
| Click a number in the bottom rail | Same, without moving to the card |
| Drag across the rail | Gives every number you cross the state the first one got |
| Drag a knob up or down | Changes the value |
| Double-click a knob | Resets it to its default |
| Hover over a bypassed card | Shows its values |
| Click the RANDOM card, or **A** | Rolls new settings |
| **B** | Undoes the last roll, up to 16 back |

### Output

- **Output**: final level, −30 to +12 dB.
- **Group mix**: Tone, Sat, Dyn and Time scale the effect of every switched-on
  module in that color group. 100% leaves them as set, 0% takes them out. Tape
  Stop is not affected, since it stops playback instead of mixing in an effect.
- **Shelf EQ**: Low / LoHz (±12 dB at 40–400 Hz) and High / HiHz (±12 dB at
  2–16 kHz).

### Random

- **Amount**: how far each knob moves toward its random value.
- **Range**: how much of each knob's span random values can land in, centered on
  its middle.
- **Chance**: how many knobs change at all.
- **Mods**: the chance that each module's on/off state flips, 0% by default.

A roll never changes the level trims (Output, Amp Level, Comp Makeup, Drive),
the group mix, the shelf EQ or the Tape Stop switch.

## Build and test

Needs a [Rust toolchain](https://rustup.rs).

```sh
cargo xtask bundle multi_fx_rack --release   # target/bundled/
cargo test
cargo clippy --lib --tests
```

On Linux, nih-plug also needs development packages for X11, XCB, OpenGL, ALSA
and JACK.

To open the rack without a DAW:

```sh
cargo build --release && ./target/release/multi_fx_rack --backend dummy
```

The UI tests run the real editor code without a window. They fail if any text is
cut off, overlapping or painted over. To redraw the screenshot above after a UI
change:

```sh
UPDATE_SCREENSHOT=1 cargo test --lib ui_snapshot
```

## Validation

| Check | Status |
| --- | --- |
| `cargo test` | 72 passed on macOS arm64 and Linux x86_64 |
| `cargo clippy --lib --tests` | No errors; pre-existing style warnings remain |
| Release bundle | Built on macOS arm64 (`VST3`, `CLAP`, standalone) |
| `pluginval --strictness-level 10` (VST3) | Passed on macOS arm64 |
| `clap-validator` (CLAP) | 34 passed, 0 failed, 10 skipped on macOS arm64 |
| Loading in a DAW, listening | Not yet checked on this version |

To validate a bundle:

```sh
clap-validator validate --only-failed "target/bundled/Pocket23.clap"
pluginval --strictness-level 10 --validate "target/bundled/Pocket23.vst3"
```

The build pins a fork of nih-plug: revision `de421011` plus the CLAP state fixes
from [nih-plug#286](https://github.com/robbert-vdh/nih-plug/pull/286). See
`Cargo.toml`.

## DSP notes

- Amp through Clipper run as one block at 4x (2x at 88.2/96 kHz, 1x above) with first-order ADAA on top. The filters are minimum-phase polyphase IIR halfbands, so there is no latency to report, but the block adds about 4 samples of group delay at 44.1/48 kHz while any of those modules is on.
- The Clipper clips 3 dB under its ceiling and clamps at the ceiling after downsampling. Without the margin the downsampler overshoots by up to +3 dB on dense material; with a clamp alone it loses the oversampling's alias rejection.
- Every module bypass crossfades over 10 ms, then its state is cleared so re-enabling never replays old audio. Beat Repeat loops crossfade over 4 ms (sin/cos).
- Host samples are checked once on input: a NaN or Inf becomes silence instead of sticking in every filter and delay line.
- Pitch-up grains (above +5 st) and the shimmer's octave-up shifter read through a quarter-band lowpass (the oversampler's halfband run at full rate, -103 dB from 0.273 fs). Reading at double speed would otherwise fold everything above a quarter of the sample rate back into the audio band.
- Parameter smoothers only advance for modules that are on or fading out; stepping all of them every sample cost about 0.6% of a core with everything bypassed.
- Shimmer's pitch-shifted feedback is scaled by `1 - comb feedback`, so the loop gain stays under one at every Decay and the tail always dies away. Unscaled, the loop grew until its tanh caught it and droned forever.
- The compressor's detector holds each peak for 12 ms, so the gain no longer rides bass waveforms (THD at 50 Hz with the default times went from 0.75% to unmeasurable). It also reacts to peaks rather than the instantaneous level, so noisy material is compressed a few dB harder than before at the same threshold.
- Chorus and Granulizer mix wet and dry with equal-power gains, and grains are normalized for their Hann window; Amp output is divided by sqrt(gain) like the other drive stages. Switching these on at their defaults changes the level by under 2 dB at -18 dBFS.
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

The code in this repository is licensed under the ISC License; see
[LICENSE](LICENSE) (also declared in `Cargo.toml`).

- **VST3 builds**: nih-plug's VST3 bindings are GPLv3, so any VST3 build you
  distribute must comply with the GPLv3.
- **Silkscreen** (`assets/Silkscreen-Regular.ttf`): SIL Open Font License 1.1,
  see [`assets/Silkscreen-OFL.txt`](assets/Silkscreen-OFL.txt). Source:
  [google/fonts](https://github.com/google/fonts/tree/main/ofl/silkscreen).
- **Knob labels and tooltips** use the fonts that egui bundles (Hack,
  Ubuntu Light and two emoji fonts), under the licenses shipped with
  [`epaint_default_fonts`](https://crates.io/crates/epaint_default_fonts).
- `.claude/skills/plugindev` is MIT, from
  [Hornfisk/plugindev-plugin](https://github.com/Hornfisk/plugindev-plugin).

VST is a registered trademark of Steinberg Media Technologies GmbH.
