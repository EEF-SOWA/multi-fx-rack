//! Chorus, phaser, bitcrusher and stereo widener. Buffers are sized in `new()`, so `process()` never allocates.

use crate::fx::{mix_equal_power, mix_into, Biquad, BiquadKind, DelayLine, Frame};
use std::f32::consts::PI;

// ---------------------------------------------------------------------------------------------
// Chorus: two sine-modulated short delays, LFOs 90 degrees apart
// ---------------------------------------------------------------------------------------------

const CHORUS_BASE_MS: f32 = 12.0;
const CHORUS_BUF_MS: f32 = 40.0;

pub struct Chorus {
    lines: [DelayLine; 2],
    phase: f32,
}

impl Chorus {
    pub fn new(sr: f32) -> Self {
        let len = (sr * CHORUS_BUF_MS * 0.001) as usize;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.phase = 0.0;
    }

    /// `depth_ms` swings the delay around the 12 ms base; `mix` 0..1.
    pub fn process(&mut self, frame: &mut Frame, rate_hz: f32, depth_ms: f32, mix: f32, sr: f32) {
        self.phase += rate_hz / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let (sin, cos) = (2.0 * PI * self.phase).sin_cos();
        let mut wet = [0.0; 2];
        for (ch, lfo) in [sin, cos].into_iter().enumerate() {
            // Keeps the read inside the buffer however deep the modulation is set
            let delay_ms = (CHORUS_BASE_MS + depth_ms * lfo).clamp(0.0, CHORUS_BUF_MS - 1.0);
            wet[ch] = self.lines[ch].read(delay_ms * 0.001 * sr);
            self.lines[ch].write(frame[ch]);
        }
        // The voice is a detuned copy, not in phase with the dry signal: a linear mix lost 2.6 dB at 50%
        mix_equal_power(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Flanger: a very short delay swept by an LFO and fed back into itself, so the comb notches ring
// ---------------------------------------------------------------------------------------------

const FLANGER_MIN_MS: f32 = 0.5;
const FLANGER_MAX_MS: f32 = 8.0;

pub struct Flanger {
    lines: [DelayLine; 2],
    phase: f32,
}

impl Flanger {
    pub fn new(sr: f32) -> Self {
        let len = (sr * 0.012) as usize;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.phase = 0.0;
    }

    /// `depth` 0..1 sweeps the delay exponentially around 2 ms (0.5..8 ms at full depth);
    /// `feedback` is -0.9..0.9, and a negative value moves the comb's peaks onto its notches.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        rate_hz: f32,
        depth: f32,
        feedback: f32,
        mix: f32,
        sr: f32,
    ) {
        self.phase += rate_hz / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let (lo, hi) = (FLANGER_MIN_MS.ln(), FLANGER_MAX_MS.ln());
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo) * depth.clamp(0.0, 1.0));
        let fb = feedback.clamp(-0.9, 0.9);
        let (sin, cos) = (2.0 * PI * self.phase).sin_cos();
        let mut wet = [0.0; 2];
        for (ch, lfo) in [sin, cos].into_iter().enumerate() {
            let delay_ms = (mid + half * lfo).exp();
            wet[ch] = self.lines[ch].read(delay_ms * 0.001 * sr);
            self.lines[ch].write(frame[ch] + fb * wet[ch]);
        }
        mix_into(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Phaser: four first-order allpass stages per channel, one feedback tap, LFO-swept break frequency
// ---------------------------------------------------------------------------------------------

const PHASER_LO_HZ: f32 = 200.0;
const PHASER_HI_HZ: f32 = 3000.0;

#[derive(Default, Clone, Copy)]
struct Allpass {
    x1: f32,
    y1: f32,
}

impl Allpass {
    /// H(z) = (a + z^-1) / (1 + a * z^-1)
    fn tick(&mut self, x: f32, a: f32) -> f32 {
        let y = a * x + self.x1 - a * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

#[derive(Default)]
pub struct Phaser {
    stages: [[Allpass; 4]; 2],
    phase: f32,
}

impl Phaser {
    pub fn new(_sr: f32) -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `depth` 0..1 sets how much of the 200..3000 Hz range is swept around its geometric centre.
    /// `feedback` is clamped to 0..0.9 to keep the loop gain below one.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        rate_hz: f32,
        depth: f32,
        feedback: f32,
        mix: f32,
        sr: f32,
    ) {
        self.phase += rate_hz / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let (lo, hi) = (PHASER_LO_HZ.ln(), PHASER_HI_HZ.ln());
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo) * depth.clamp(0.0, 1.0));
        let fb = feedback.clamp(0.0, 0.9);
        let (sin, cos) = (2.0 * PI * self.phase).sin_cos();
        let mut wet = [0.0; 2];
        for (ch, lfo) in [sin, cos].into_iter().enumerate() {
            let f = (mid + half * lfo).exp();
            let t = (PI * f / sr).tan();
            let a = (t - 1.0) / (t + 1.0);
            // The last stage's previous output is the feedback tap
            let mut x = frame[ch] + fb * self.stages[ch][3].y1;
            for stage in &mut self.stages[ch] {
                x = stage.tick(x, a);
            }
            wet[ch] = x;
        }
        mix_into(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Bitcrusher: bit-depth reduction with sample-and-hold, shared by both channels
// ---------------------------------------------------------------------------------------------

pub struct Bitcrusher {
    hold: Frame,
    count: usize,
    bits: f32,
    levels: f32,
}

impl Bitcrusher {
    pub fn new(_sr: f32) -> Self {
        Self {
            hold: [0.0; 2],
            count: 0,
            bits: f32::NAN,
            levels: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.hold = [0.0; 2];
        self.count = 0;
        self.bits = f32::NAN;
    }

    /// `bits` 2..16 and `downsample` 1..32 are rounded. The aliasing from holding samples is intentional.
    pub fn process(&mut self, frame: &mut Frame, bits: f32, downsample: f32, mix: f32) {
        // 2^(bits-1) - 1 steps per side: symmetric around 0, so no DC offset at low bit depths
        if bits != self.bits {
            self.bits = bits;
            self.levels = (bits.round().clamp(2.0, 16.0) - 1.0).exp2() - 1.0;
        }
        let period = downsample.round().clamp(1.0, 32.0) as usize;
        if self.count == 0 {
            self.hold = frame.map(|x| x.clamp(-1.0, 1.0));
        }
        self.count += 1;
        if self.count == period {
            self.count = 0;
        }
        let wet = self.hold.map(|x| (x * self.levels).round() / self.levels);
        mix_into(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Reverser: plays the recent input backwards in chunks, as two overlapping windowed readers
// ---------------------------------------------------------------------------------------------

const REVERSER_MAX_SIZE_MS: f32 = 1000.0;

pub struct Reverser {
    lines: [DelayLine; 2],
    phase: f32,
}

impl Reverser {
    pub fn new(sr: f32) -> Self {
        // A reader's delay grows to twice the chunk size before it wraps
        let len = (sr * REVERSER_MAX_SIZE_MS * 0.002) as usize + 8;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.phase = 0.0;
    }

    /// `size_ms` is the length of each reversed chunk. Each reader's delay grows by 2 samples per
    /// sample, so it walks backwards through the input; the two are half a chunk apart and their
    /// sin^2 windows sum to 1, so chunk boundaries never click.
    pub fn process(&mut self, frame: &mut Frame, size_ms: f32, mix: f32, sr: f32) {
        let size = (size_ms.min(REVERSER_MAX_SIZE_MS) * 0.001 * sr).max(2.0);
        self.phase += 1.0 / size;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let (sin, cos) = (PI * self.phase).sin_cos();
        let other = if self.phase < 0.5 {
            self.phase + 0.5
        } else {
            self.phase - 0.5
        };
        let windows = [sin * sin, cos * cos];
        let phases = [self.phase, other];
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            for (p, window) in phases.iter().zip(windows.iter().copied()) {
                wet[ch] += self.lines[ch].read(2.0 * size * *p) * window;
            }
            self.lines[ch].write(frame[ch]);
        }
        mix_into(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Tape stop: playback slows to a halt while engaged, then spins back up from the live signal
// ---------------------------------------------------------------------------------------------

const TAPE_STOP_BUFFER_SECONDS: f32 = 4.0;
const TAPE_STOP_LIVE_FADE_MS: f32 = 3.0;

pub struct TapeStop {
    lines: [DelayLine; 2],
    /// Playback speed: 1 is normal, 0 is stopped
    speed: f32,
    /// How many extra samples the read head trails the input by. It advances `speed` per sample
    /// while the input advances 1.
    lag: f32,
    /// Weight of the untouched input in the output. 1 means the module is fully out of the way.
    live: f32,
    max_lag: f32,
    stop_ms: f32,
    start_ms: f32,
    stop_step: f32,
    start_step: f32,
    fade_step: f32,
}

impl TapeStop {
    pub fn new(sr: f32) -> Self {
        let len = (sr * TAPE_STOP_BUFFER_SECONDS) as usize;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            speed: 1.0,
            lag: 0.0,
            live: 1.0,
            max_lag: len as f32 - 4.0,
            stop_ms: f32::NAN,
            start_ms: f32::NAN,
            stop_step: 0.0,
            start_step: 0.0,
            fade_step: 1.0 / (TAPE_STOP_LIVE_FADE_MS * 0.001 * sr).max(1.0),
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.speed = 1.0;
        self.lag = 0.0;
        self.live = 1.0;
    }

    /// `engaged` slows playback to a stop over `stop_ms`; releasing it spins back up over
    /// `start_ms`. The input is always recorded so a stop can begin at any moment.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        engaged: bool,
        stop_ms: f32,
        start_ms: f32,
        sr: f32,
    ) {
        let input = *frame;
        for ch in 0..2 {
            self.lines[ch].write(input[ch]);
        }
        // What played while stopped is skipped: the spin-up starts from the live signal
        if !engaged && self.speed == 0.0 {
            self.lag = 0.0;
        }
        if stop_ms != self.stop_ms {
            self.stop_ms = stop_ms;
            self.stop_step = 1.0 / (stop_ms * 0.001 * sr).max(1.0);
        }
        if start_ms != self.start_ms {
            self.start_ms = start_ms;
            self.start_step = 1.0 / (start_ms * 0.001 * sr).max(1.0);
        }
        self.speed = if engaged {
            (self.speed - self.stop_step).max(0.0)
        } else {
            (self.speed + self.start_step).min(1.0)
        };
        // Back to the live signal through a short crossfade once the spin-up is complete
        let target = if !engaged && self.speed >= 1.0 {
            1.0
        } else {
            0.0
        };
        self.live = if target > self.live {
            (self.live + self.fade_step).min(target)
        } else {
            (self.live - self.fade_step).max(target)
        };
        if self.live >= 1.0 {
            self.lag = 0.0;
            return;
        }
        self.lag = (self.lag + 1.0 - self.speed).min(self.max_lag);
        for ch in 0..2 {
            // Volume follows speed, so the stop also fades out like a motor winding down
            let delayed = self.lines[ch].read(1.0 + self.lag) * self.speed;
            frame[ch] = input[ch] * self.live + delayed * (1.0 - self.live);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Shelf EQ: a low and a high shelf on the rack's output
// ---------------------------------------------------------------------------------------------

/// How often moving EQ knobs update the filters; fewer frames between updates would zipper.
const SHELF_UPDATE_FRAMES: u32 = 8;

pub struct ShelfEq {
    sr: f32,
    low: [Biquad; 2],
    high: [Biquad; 2],
    settings: [f32; 4],
    wait: u32,
    used: bool,
}

impl ShelfEq {
    pub fn new(sr: f32) -> Self {
        Self {
            sr,
            low: [Biquad::default(); 2],
            high: [Biquad::default(); 2],
            // NaN never compares equal, so the first frame always sets the coefficients
            settings: [f32::NAN; 4],
            wait: 0,
            used: false,
        }
    }

    pub fn reset(&mut self) {
        self.low
            .iter_mut()
            .chain(&mut self.high)
            .for_each(Biquad::reset);
        self.used = false;
    }

    /// Gains in dB, corners in Hz. At 0 dB a shelf's coefficients cancel exactly, so a flat
    /// setting passes the signal through bit for bit.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        low_db: f32,
        low_hz: f32,
        high_db: f32,
        high_hz: f32,
    ) {
        if low_db == 0.0 && high_db == 0.0 && !self.used {
            return;
        }
        self.used |= low_db != 0.0 || high_db != 0.0;
        let settings = [low_db, low_hz, high_db, high_hz];
        if self.wait == 0 && settings != self.settings {
            for ch in 0..2 {
                self.low[ch].set(BiquadKind::LowShelf(low_db), low_hz, 0.707, self.sr);
                self.high[ch].set(BiquadKind::HighShelf(high_db), high_hz, 0.707, self.sr);
            }
            self.settings = settings;
            self.wait = SHELF_UPDATE_FRAMES;
        }
        self.wait = self.wait.saturating_sub(1);
        for ch in 0..2 {
            frame[ch] = self.high[ch].tick(self.low[ch].tick(frame[ch]));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Widener: mid/side width control
// ---------------------------------------------------------------------------------------------

pub struct Widener;

impl Widener {
    pub fn new(_sr: f32) -> Self {
        Self
    }

    pub fn reset(&mut self) {}

    /// `width` 0 = mono, 1 = unchanged, 2 = double side.
    pub fn process(&mut self, frame: &mut Frame, width: f32) {
        let mid = 0.5 * (frame[0] + frame[1]);
        let side = 0.5 * (frame[0] - frame[1]) * width;
        *frame = [mid + side, mid - side];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const SR: f32 = 48_000.0;

    #[test]
    fn chorus_silence_stays_silent() {
        let mut c = Chorus::new(SR);
        for _ in 0..2000 {
            let mut f = [0.0; 2];
            c.process(&mut f, 1.0, 5.0, 1.0, SR);
            assert!(f.iter().all(|x| x.abs() < 1e-6));
        }
    }

    #[test]
    fn chorus_stays_bounded_at_max_settings() {
        let mut c = Chorus::new(SR);
        for i in 0..20_000 {
            let mut f = [(2.0 * PI * 440.0 * i as f32 / SR).sin(); 2];
            c.process(&mut f, 10.0, 30.0, 1.0, SR);
            assert!(f.iter().all(|x| x.is_finite() && x.abs() < 4.0));
        }
    }

    #[test]
    fn chorus_at_half_mix_keeps_the_level() {
        let mut c = Chorus::new(SR);
        let mut seed = 0x1234_5678u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        };
        let (mut dry, mut out) = (0.0f64, 0.0f64);
        for i in 0..96_000 {
            let x = [noise(), noise()];
            let mut f = x;
            c.process(&mut f, 0.8, 3.0, 0.5, SR);
            if i > 4_800 {
                dry += (x[0] * x[0]) as f64;
                out += (f[0] * f[0]) as f64;
            }
        }
        let db = 10.0 * (out / dry).log10();
        assert!(db.abs() < 1.0, "level changed by {db} dB");
    }

    #[test]
    fn chorus_highs_do_not_wobble() {
        // Linear interpolation wobbled 2 dB at 10 kHz as the delay swept between samples
        let mut c = Chorus::new(SR);
        let w = 2.0 * PI * 10_000.0 / SR;
        let (mut lo, mut hi) = (f32::MAX, 0.0f32);
        let mut acc = 0.0f32;
        for i in 0..96_000 {
            let mut f = [(w * (i % 4800) as f32).sin(); 2];
            c.process(&mut f, 0.8, 3.0, 1.0, SR);
            acc += f[0] * f[0];
            if (i + 1) % 96 == 0 {
                if i > 4_800 {
                    let rms = (acc / 96.0).sqrt();
                    lo = lo.min(rms);
                    hi = hi.max(rms);
                }
                acc = 0.0;
            }
        }
        let wobble = 20.0 * (hi / lo).log10();
        assert!(wobble < 0.8, "wobble {wobble} dB");
    }

    #[test]
    fn flanger_silence_stays_silent() {
        let mut f = Flanger::new(SR);
        for _ in 0..2000 {
            let mut x = [0.0; 2];
            f.process(&mut x, 1.0, 1.0, -0.7, 1.0, SR);
            assert!(x.iter().all(|v| v.abs() < 1e-6));
        }
    }

    #[test]
    fn flanger_stays_bounded_at_max_feedback_either_way() {
        for fb in [0.7, -0.7] {
            let mut f = Flanger::new(SR);
            for i in 0..48_000 {
                let mut x = [(2.0 * PI * 440.0 * i as f32 / SR).sin(); 2];
                f.process(&mut x, 5.0, 1.0, fb, 1.0, SR);
                // A comb with feedback 0.7 peaks at 1 / (1 - 0.7) = 3.33
                assert!(x.iter().all(|v| v.is_finite() && v.abs() < 3.6), "fb {fb}");
            }
        }
    }

    #[test]
    fn flanger_cancels_the_frequency_whose_half_period_is_the_delay() {
        // Depth 0 holds the delay at 2 ms, so 250 Hz arrives exactly out of phase at mix 0.5
        let mut f = Flanger::new(SR);
        let mut peak = 0.0f32;
        for i in 0..24_000 {
            let mut x = [(2.0 * PI * 250.0 * i as f32 / SR).sin(); 2];
            f.process(&mut x, 0.3, 0.0, 0.0, 0.5, SR);
            if i > 4_800 {
                peak = peak.max(x[0].abs());
            }
        }
        assert!(peak < 0.01, "peak {peak}");
    }

    #[test]
    fn phaser_silence_stays_silent() {
        let mut p = Phaser::new(SR);
        for _ in 0..2000 {
            let mut f = [0.0; 2];
            p.process(&mut f, 1.0, 1.0, 0.9, 1.0, SR);
            assert!(f.iter().all(|x| x.abs() < 1e-6));
        }
    }

    #[test]
    fn phaser_stays_bounded_at_max_settings() {
        let mut p = Phaser::new(SR);
        for i in 0..20_000 {
            let mut f = [(2.0 * PI * 440.0 * i as f32 / SR).sin(); 2];
            p.process(&mut f, 10.0, 1.0, 0.9, 1.0, SR);
            // Loop gain 0.9 peaks at 1 / (1 - 0.9) = 10 on in-phase frequencies, so a 4.0 bound can't hold
            assert!(f.iter().all(|x| x.is_finite() && x.abs() < 10.5));
        }
    }

    /// Runs `frames` frames of a sine at `hz` and level `amp` through the module, returning the
    /// left channel.
    fn run_tape_stop(
        t: &mut TapeStop,
        hz: f32,
        amp: f32,
        engaged: bool,
        frames: usize,
        stop_ms: f32,
        start_ms: f32,
        offset: usize,
    ) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let s = amp * (2.0 * PI * hz * (offset + i) as f32 / SR).sin();
                let mut f = [s; 2];
                t.process(&mut f, engaged, stop_ms, start_ms, SR);
                f[0]
            })
            .collect()
    }

    fn rising_zero_crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    #[test]
    fn tape_stop_is_bit_exact_until_engaged() {
        let mut t = TapeStop::new(SR);
        for i in 0..4_800 {
            let x = [(i as f32 * 0.05).sin(), (i as f32 * 0.03).cos()];
            let mut f = x;
            t.process(&mut f, false, 800.0, 300.0, SR);
            assert_eq!(f, x);
        }
    }

    #[test]
    fn tape_stop_slows_the_pitch_then_goes_silent() {
        let mut t = TapeStop::new(SR);
        let out = run_tape_stop(&mut t, 1000.0, 1.0, true, 48_000, 500.0, 300.0, 0);
        let early = rising_zero_crossings(&out[..2_400]);
        let mid = rising_zero_crossings(&out[12_000..14_400]);
        // Halfway through a linear stop the speed is about 0.5, so the pitch is about half
        assert!(mid * 10 < early * 7, "early {early}, mid {mid}");
        assert!(out[26_000..].iter().all(|y| y.abs() < 1e-6));
    }

    #[test]
    fn tape_stop_spins_back_up_to_the_live_signal() {
        let mut t = TapeStop::new(SR);
        // Hold on silence, then release into a signal: if the spin-up started from where the
        // stop left off it would replay the silence, not the signal that arrived since
        run_tape_stop(&mut t, 1000.0, 0.0, true, 96_000, 500.0, 300.0, 0);
        let released = run_tape_stop(&mut t, 1000.0, 1.0, false, 48_000, 500.0, 300.0, 96_000);
        let early_peak = released[..14_400]
            .iter()
            .fold(0.0f32, |m, y| m.max(y.abs()));
        assert!(early_peak > 0.3, "early peak {early_peak}");
        // And it is still spinning up, so quieter than the live signal at first
        assert!(released[..1_200].iter().all(|y| y.abs() < 0.2));
        let live: Vec<f32> = (0..2_400)
            .map(|i| (2.0 * PI * 1000.0 * (96_000 + 45_600 + i) as f32 / SR).sin())
            .collect();
        assert_eq!(&released[45_600..], &live[..]);
    }

    #[test]
    fn tape_stop_can_be_released_mid_stop_and_stays_bounded() {
        let mut t = TapeStop::new(SR);
        let mut all = vec![];
        let mut offset = 0;
        for (engaged, frames) in [
            (true, 6_000),
            (false, 3_000),
            (true, 20_000),
            (false, 60_000),
        ] {
            all.extend(run_tape_stop(
                &mut t, 700.0, 1.0, engaged, frames, 800.0, 300.0, offset,
            ));
            offset += frames;
        }
        assert!(all.iter().all(|y| y.is_finite() && y.abs() < 1.2));
        // Spun up and crossfaded back: the tail is the live signal again
        let tail = all.len() - 2_400;
        let live: Vec<f32> = (0..2_400)
            .map(|i| (2.0 * PI * 700.0 * (tail + i) as f32 / SR).sin())
            .collect();
        assert_eq!(&all[tail..], &live[..]);
    }

    /// Steady-state gain of a sine through the EQ, in dB.
    fn shelf_gain_db(hz: f32, low_db: f32, high_db: f32) -> f32 {
        let mut eq = ShelfEq::new(SR);
        let w = 2.0 * PI * hz / SR;
        let mut peak = 0.0f32;
        for i in 0..48_000 {
            let mut f = [(w * i as f32).sin() * 0.25; 2];
            eq.process(&mut f, low_db, 120.0, high_db, 8000.0);
            if i > 24_000 {
                peak = peak.max(f[0].abs());
            }
        }
        20.0 * (peak / 0.25).log10()
    }

    #[test]
    fn shelf_eq_is_bit_exact_when_flat() {
        let mut eq = ShelfEq::new(SR);
        for i in 0..4_800 {
            let x = [(i as f32 * 0.05).sin(), (i as f32 * 0.031).cos()];
            let mut f = x;
            eq.process(&mut f, 0.0, 120.0, 0.0, 8000.0);
            assert_eq!(f, x);
        }
    }

    #[test]
    fn shelf_eq_moves_only_its_own_end_of_the_spectrum() {
        let low_boost = shelf_gain_db(30.0, 12.0, 0.0);
        assert!((low_boost - 12.0).abs() < 0.5, "{low_boost}");
        assert!(shelf_gain_db(1000.0, 12.0, 0.0).abs() < 1.0);
        let high_cut = shelf_gain_db(18_000.0, 0.0, -12.0);
        assert!((high_cut + 12.0).abs() < 1.0, "{high_cut}");
        assert!(shelf_gain_db(500.0, 0.0, -12.0).abs() < 0.5);
    }

    #[test]
    fn reverser_silence_stays_silent_and_mix_zero_is_bit_exact() {
        let (mut silent, mut dry) = (Reverser::new(SR), Reverser::new(SR));
        for i in 0..4_800 {
            let mut f = [0.0; 2];
            silent.process(&mut f, 250.0, 1.0, SR);
            assert!(f.iter().all(|v| v.abs() < 1e-6));
            let x = [(i as f32 * 0.05).sin(); 2];
            let mut f = x;
            dry.process(&mut f, 250.0, 0.0, SR);
            assert_eq!(f, x);
        }
    }

    #[test]
    fn reverser_plays_events_in_reverse_order() {
        // A positive click, then a negative one 100 samples later. Within one chunk, played
        // forwards they'd come out in that order; reversed, the negative one leads by 100
        let mut r = Reverser::new(SR);
        let mut out = vec![];
        for i in 0..48_000 {
            let x = match i {
                10_000 => 1.0,
                10_100 => -1.0,
                _ => 0.0,
            };
            let mut f = [x; 2];
            r.process(&mut f, 100.0, 1.0, SR);
            out.push(f[0]);
        }
        // 0.3 skips the small opposite-sign ripples the interpolator leaves beside each click
        let pairs = |lead: f32| {
            (10_000..out.len() - 100)
                .filter(|&t| out[t] * lead > 0.3 && out[t + 100] * -lead > 0.3)
                .count()
        };
        assert!(pairs(-1.0) > 0, "no reversed pair");
        assert_eq!(pairs(1.0), 0, "forward pair found");
    }

    #[test]
    fn reverser_keeps_a_steady_tone_at_steady_level() {
        // The two windows always sum to 1, so a sine never dips at chunk boundaries
        let mut r = Reverser::new(SR);
        let (mut lo, mut hi) = (f32::MAX, 0.0f32);
        let mut acc = 0.0f32;
        for i in 0..96_000 {
            let mut f = [(2.0 * PI * 1000.0 * i as f32 / SR).sin(); 2];
            r.process(&mut f, 100.0, 1.0, SR);
            acc += f[0] * f[0];
            if (i + 1) % 480 == 0 {
                if i > 9_600 {
                    let rms = (acc / 480.0).sqrt();
                    lo = lo.min(rms);
                    hi = hi.max(rms);
                }
                acc = 0.0;
            }
        }
        assert!(hi < 1.0 && lo > 0.3, "rms {lo}..{hi}");
    }

    #[test]
    fn bitcrusher_silence_stays_silent() {
        let mut b = Bitcrusher::new(SR);
        for _ in 0..2000 {
            let mut f = [0.0; 2];
            b.process(&mut f, 8.0, 4.0, 1.0);
            assert!(f.iter().all(|x| x.abs() < 1e-6));
        }
    }

    #[test]
    fn bitcrusher_8bit_has_at_most_256_levels() {
        let mut b = Bitcrusher::new(SR);
        let outs: Vec<f32> = (0..5000)
            .map(|i| {
                let mut f = [-1.0 + 2.0 * i as f32 / 4999.0; 2];
                b.process(&mut f, 8.0, 1.0, 1.0);
                f[0]
            })
            .collect();
        let distinct: HashSet<i64> = outs.iter().map(|y| (y * 1e6).round() as i64).collect();
        assert!(distinct.len() <= 256, "{}", distinct.len());
    }

    #[test]
    fn bitcrusher_is_symmetric_with_three_levels_at_2_bits() {
        let mut b = Bitcrusher::new(SR);
        let mut seen = HashSet::new();
        for i in 0..1000 {
            let x = -1.0 + 2.0 * i as f32 / 999.0;
            let mut f = [x, -x];
            b.process(&mut f, 2.0, 1.0, 1.0);
            assert_eq!(f[0], -f[1], "x = {x}");
            seen.insert((f[0] * 1e6).round() as i64);
        }
        assert_eq!(seen.len(), 3, "{seen:?}");
    }

    #[test]
    fn bitcrusher_downsample_changes_only_every_fourth_frame() {
        let mut b = Bitcrusher::new(SR);
        let outs: Vec<f32> = (0..400)
            .map(|i| {
                let mut f = [-1.0 + 2.0 * i as f32 / 399.0; 2];
                b.process(&mut f, 16.0, 4.0, 1.0);
                f[0]
            })
            .collect();
        for i in 1..outs.len() {
            if i % 4 != 0 {
                assert_eq!(outs[i], outs[i - 1], "frame {i}");
            }
        }
        assert!(outs.windows(2).any(|w| w[0] != w[1]));
    }

    #[test]
    fn widener_silence_stays_silent() {
        let mut w = Widener::new(SR);
        for _ in 0..2000 {
            let mut f = [0.0; 2];
            w.process(&mut f, 2.0);
            assert!(f.iter().all(|x| x.abs() < 1e-6));
        }
    }

    #[test]
    fn widener_width_0_is_mono_and_1_is_identity() {
        let mut w = Widener::new(SR);
        for x in [[0.9, -0.2], [0.1, 0.7], [-0.5, 0.25]] {
            let mut mono = x;
            w.process(&mut mono, 0.0);
            assert!((mono[0] - mono[1]).abs() < 1e-6);
            let mut same = x;
            w.process(&mut same, 1.0);
            assert!((same[0] - x[0]).abs() < 1e-6 && (same[1] - x[1]).abs() < 1e-6);
        }
    }
}
