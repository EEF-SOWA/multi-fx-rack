//! Tone and dynamics modules: compressor, tube, dual triode, amp and tape.

use crate::fx::{time_coef, Adaa, Biquad, BiquadKind, DcBlocker, Frame, OnePole};

fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

// ---------------------------------------------------------------------------------------------
// Compressor: stereo-linked feed-forward peak compressor with a 6 dB soft knee
// ---------------------------------------------------------------------------------------------

const KNEE_DB: f32 = 6.0;

/// Static gain computer (Giannoulis, Massberg & Reiss, JAES 2012), returns reduction in dB (<= 0).
fn gain_reduction_db(level_db: f32, threshold: f32, ratio: f32) -> f32 {
    let over = level_db - threshold;
    let slope = 1.0 / ratio - 1.0;
    if 2.0 * over < -KNEE_DB {
        0.0
    } else if 2.0 * over.abs() <= KNEE_DB {
        slope * (over + KNEE_DB / 2.0).powi(2) / (2.0 * KNEE_DB)
    } else {
        slope * over
    }
}

#[derive(Default)]
pub struct Compressor {
    gr_db: f32,
}

impl Compressor {
    pub fn reset(&mut self) {
        self.gr_db = 0.0;
    }

    /// `attack`/`release` are coefficients from `time_coef`. Returns the applied reduction in dB.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        threshold: f32,
        ratio: f32,
        attack: f32,
        release: f32,
        makeup_db: f32,
    ) -> f32 {
        let peak = frame[0].abs().max(frame[1].abs());
        let target = gain_reduction_db(20.0 * (peak + 1e-9).log10(), threshold, ratio);
        // Smoothing in the dB domain keeps attack/release musical regardless of level
        let coef = if target < self.gr_db { attack } else { release };
        self.gr_db = target + (self.gr_db - target) * coef;
        let gain = db_to_gain(self.gr_db + makeup_db);
        frame.iter_mut().for_each(|x| *x *= gain);
        self.gr_db
    }
}

// ---------------------------------------------------------------------------------------------
// Tube: single biased triode-style stage, mostly 2nd-harmonic asymmetry
// ---------------------------------------------------------------------------------------------

/// Biased tanh, ADAA'd; subtracting tanh(bias) keeps silence at zero.
fn triode(aa: &mut Adaa, x: f32, drive: f32, bias: f32) -> f32 {
    aa.tanh(x * drive + bias) - bias.tanh()
}

#[derive(Default)]
pub struct Tube {
    aa: [Adaa; 2],
    dc: [DcBlocker; 2],
}

impl Tube {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `drive` is linear gain, `bias` 0..0.6 adds asymmetry (even harmonics).
    pub fn process(&mut self, frame: &mut Frame, drive: f32, bias: f32, mix: f32) {
        for ch in 0..2 {
            // Divide by drive so turning it up adds color, not just level
            let wet =
                self.dc[ch].tick(triode(&mut self.aa[ch], frame[ch], drive, bias)) / drive.sqrt();
            frame[ch] += (wet - frame[ch]) * mix;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dual triode: two cascaded inverting stages (like a 12AX7's two halves) with an interstage
// lowpass, so the second stage clips a darker, already-shaped signal
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct DualTriode {
    aa: [[Adaa; 2]; 2],
    interstage: [OnePole; 2],
    dc: [DcBlocker; 2],
}

impl DualTriode {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `tone` is the interstage lowpass cutoff in Hz.
    pub fn process(&mut self, frame: &mut Frame, drive: f32, bias: f32, tone: f32, sr: f32) {
        let lp = OnePole::coef(tone, sr);
        for ch in 0..2 {
            let a = -triode(&mut self.aa[ch][0], frame[ch], drive, bias);
            let a = self.interstage[ch].lowpass(a, lp);
            // Second half runs at lower gain and bias, as in a typical preamp
            let b = -triode(&mut self.aa[ch][1], a, 1.0 + drive * 0.5, bias * 0.6);
            frame[ch] = self.dc[ch].tick(b) / drive.sqrt();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Amp: input high-pass -> preamp clip -> 3-band tone stack -> speaker-cab band-limit
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct Amp {
    input_hp: [Biquad; 2],
    aa: [Adaa; 2],
    dc: [DcBlocker; 2],
    bass: [Biquad; 2],
    mid: [Biquad; 2],
    treble: [Biquad; 2],
    cab_lp: [Biquad; 2],
    cab_hp: [Biquad; 2],
}

pub struct AmpSettings {
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
}

impl Amp {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    // shortcut: tone coefficients are recomputed once per buffer from unsmoothed values, which can
    // zipper on fast tone automation; move to per-sample (or smoothed) updates if that matters.
    pub fn set_tone(&mut self, s: &AmpSettings, sr: f32) {
        for ch in 0..2 {
            self.input_hp[ch].set(BiquadKind::Highpass, 90.0, 0.707, sr);
            self.bass[ch].set(BiquadKind::LowShelf(s.bass_db), 120.0, 0.707, sr);
            self.mid[ch].set(BiquadKind::Peak(s.mid_db), 700.0, 0.7, sr);
            self.treble[ch].set(BiquadKind::HighShelf(s.treble_db), 3200.0, 0.707, sr);
            self.cab_lp[ch].set(BiquadKind::Lowpass, 5500.0, 0.8, sr);
            self.cab_hp[ch].set(BiquadKind::Highpass, 70.0, 0.707, sr);
        }
    }

    pub fn process(&mut self, frame: &mut Frame, gain: f32, level: f32) {
        for ch in 0..2 {
            let x = self.input_hp[ch].tick(frame[ch]);
            let x = self.dc[ch].tick(triode(&mut self.aa[ch], x, gain, 0.2));
            let x = self.treble[ch].tick(self.mid[ch].tick(self.bass[ch].tick(x)));
            frame[ch] = self.cab_hp[ch].tick(self.cab_lp[ch].tick(x)) * level;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tape: gentle compression -> head bump -> asymmetric saturation -> drive-dependent HF loss
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct Tape {
    comp: Compressor,
    head_bump: [Biquad; 2],
    aa: [Adaa; 2],
    dc: [DcBlocker; 2],
    hf_loss: [OnePole; 2],
}

impl Tape {
    pub fn reset(&mut self) {
        self.comp.reset();
        self.head_bump = [Biquad::default(); 2];
        self.aa = [Adaa::default(); 2];
        self.dc = [DcBlocker::default(); 2];
        self.hf_loss = [OnePole::default(); 2];
    }

    pub fn set_head_bump(&mut self, sr: f32) {
        self.head_bump
            .iter_mut()
            .for_each(|b| b.set(BiquadKind::Peak(2.5), 90.0, 0.8, sr));
    }

    /// `drive` linear gain; `squash` and `age` 0..1 (age = more HF loss, like worn tape).
    pub fn process(
        &mut self,
        frame: &mut Frame,
        drive: f32,
        squash: f32,
        age: f32,
        mix: f32,
        sr: f32,
    ) {
        let dry = *frame;
        let mut x = *frame;
        // Tape compresses softly before it distorts; auto makeup restores about half the reduction
        let threshold = -24.0 * squash;
        let makeup = -threshold * (1.0 - 1.0 / 3.0) * 0.5;
        self.comp.process(
            &mut x,
            threshold,
            3.0,
            time_coef(15.0, sr),
            time_coef(250.0, sr),
            makeup,
        );
        let lp = OnePole::coef(18_000.0 - 12_000.0 * age, sr);
        for ch in 0..2 {
            let y = self.head_bump[ch].tick(x[ch]);
            let y = self.dc[ch].tick(triode(&mut self.aa[ch], y, drive, 0.08)) / drive.sqrt();
            x[ch] = self.hf_loss[ch].lowpass(y, lp);
        }
        for ch in 0..2 {
            frame[ch] = dry[ch] + (x[ch] - dry[ch]) * mix;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_computer_matches_ratio_above_knee() {
        assert_eq!(gain_reduction_db(-40.0, -20.0, 4.0), 0.0);
        // 20 dB over at 4:1 -> 15 dB of reduction
        assert!((gain_reduction_db(0.0, -20.0, 4.0) + 15.0).abs() < 1e-4);
        // Knee is continuous at its edges
        let edge = -20.0 + KNEE_DB / 2.0;
        assert!(
            (gain_reduction_db(edge, -20.0, 4.0) - (1.0 / 4.0 - 1.0) * (KNEE_DB / 2.0)).abs()
                < 1e-4
        );
    }

    #[test]
    fn compressor_settles_to_static_curve() {
        let sr = 48_000.0;
        let mut c = Compressor::default();
        let mut gr = 0.0;
        for _ in 0..48_000 {
            let mut f = [1.0, 1.0];
            gr = c.process(
                &mut f,
                -20.0,
                4.0,
                time_coef(5.0, sr),
                time_coef(100.0, sr),
                0.0,
            );
        }
        assert!((gr + 15.0).abs() < 0.05, "gr = {gr}");
    }

    #[test]
    fn color_stages_are_silent_on_silence_and_finite_when_driven() {
        let sr = 48_000.0;
        let (mut tube, mut triode, mut amp, mut tape) = (
            Tube::default(),
            DualTriode::default(),
            Amp::default(),
            Tape::default(),
        );
        amp.set_tone(
            &AmpSettings {
                bass_db: 6.0,
                mid_db: -3.0,
                treble_db: 6.0,
            },
            sr,
        );
        tape.set_head_bump(sr);
        for i in 0..20_000 {
            let s = if i < 10_000 {
                0.0
            } else {
                (i as f32 * 0.03).sin()
            };
            let mut frames = [[s; 2]; 4];
            tube.process(&mut frames[0], 20.0, 0.4, 1.0);
            triode.process(&mut frames[1], 20.0, 0.4, 4000.0, sr);
            amp.process(&mut frames[2], 50.0, 1.0);
            tape.process(&mut frames[3], 8.0, 1.0, 1.0, 1.0, sr);
            for f in frames {
                if i < 10_000 {
                    assert!(f.iter().all(|x| x.abs() < 1e-6), "not silent at {i}: {f:?}");
                }
                assert!(f.iter().all(|x| x.is_finite() && x.abs() < 10.0));
            }
        }
    }
}
