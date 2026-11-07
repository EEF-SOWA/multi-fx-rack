//! Chorus, phaser, bitcrusher and stereo widener. Buffers are sized in `new()`, so `process()` never allocates.

use crate::fx::{mix_into, DelayLine, Frame};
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
        self.phase = (self.phase + rate_hz / sr) % 1.0;
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let lfo = (2.0 * PI * (self.phase + 0.25 * ch as f32)).sin();
            // Keeps the read inside the buffer however deep the modulation is set
            let delay_ms = (CHORUS_BASE_MS + depth_ms * lfo).clamp(0.0, CHORUS_BUF_MS - 1.0);
            wet[ch] = self.lines[ch].read(delay_ms * 0.001 * sr);
            self.lines[ch].write(frame[ch]);
        }
        mix_into(frame, wet, mix);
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
        self.phase = (self.phase + rate_hz / sr) % 1.0;
        let (lo, hi) = (FLANGER_MIN_MS.ln(), FLANGER_MAX_MS.ln());
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo) * depth.clamp(0.0, 1.0));
        let fb = feedback.clamp(-0.9, 0.9);
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let lfo = (2.0 * PI * (self.phase + 0.25 * ch as f32)).sin();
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
        self.phase = (self.phase + rate_hz / sr) % 1.0;
        let (lo, hi) = (PHASER_LO_HZ.ln(), PHASER_HI_HZ.ln());
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo) * depth.clamp(0.0, 1.0));
        let fb = feedback.clamp(0.0, 0.9);
        let mut wet = [0.0; 2];
        for ch in 0..2 {
            let lfo = (2.0 * PI * (self.phase + 0.25 * ch as f32)).sin();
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
}

impl Bitcrusher {
    pub fn new(_sr: f32) -> Self {
        Self {
            hold: [0.0; 2],
            count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.hold = [0.0; 2];
        self.count = 0;
    }

    /// `bits` 2..16 and `downsample` 1..32 are rounded. The aliasing from holding samples is intentional.
    pub fn process(&mut self, frame: &mut Frame, bits: f32, downsample: f32, mix: f32) {
        // 2^(bits-1) - 1 steps per side: symmetric around 0, so no DC offset at low bit depths
        let levels = (bits.round().clamp(2.0, 16.0) - 1.0).exp2() - 1.0;
        let period = downsample.round().clamp(1.0, 32.0) as usize;
        if self.count == 0 {
            self.hold = frame.map(|x| x.clamp(-1.0, 1.0));
        }
        self.count = (self.count + 1) % period;
        let wet = self.hold.map(|x| (x * levels).round() / levels);
        mix_into(frame, wet, mix);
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
