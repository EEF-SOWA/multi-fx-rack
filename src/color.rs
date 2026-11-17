//! Tone and dynamics modules: compressor, tube, dual triode, amp and tape, plus the oversampled
//! block that runs them. Everything here is constructed at the oversampled rate.

use crate::fx::{
    init_ln_cosh, mix_into, time_coef, Adaa, Biquad, BiquadKind, DcBlocker, Frame, OnePole,
    Oversampler, Ramp, MAX_OVERSAMPLING,
};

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

/// How long the detector holds each peak. A bare peak detector falls to zero at every zero
/// crossing, so the gain rides the waveform and distorts bass (0.75% THD at 50 Hz with the default
/// times). Holding for 12 ms bridges half a cycle down to about 42 Hz; it also delays the start of
/// the release by that long.
const DETECTOR_HOLD_MS: f32 = 12.0;

pub struct Compressor {
    gr_db: f32,
    env: f32,
    hold: usize,
    hold_left: usize,
}

impl Compressor {
    pub fn new(sr: f32) -> Self {
        Self {
            gr_db: 0.0,
            env: 0.0,
            hold: (DETECTOR_HOLD_MS * 0.001 * sr) as usize,
            hold_left: 0,
        }
    }

    pub fn reset(&mut self) {
        self.gr_db = 0.0;
        self.env = 0.0;
        self.hold_left = 0;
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
        if peak >= self.env {
            self.env = peak;
            self.hold_left = self.hold;
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
        } else {
            self.env = peak;
        }
        let target = gain_reduction_db(20.0 * (self.env + 1e-9).log10(), threshold, ratio);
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
fn triode(aa: &mut Adaa, x: f32, drive: f32, bias: f32, bias_tanh: f32) -> f32 {
    aa.tanh(x * drive + bias) - bias_tanh
}

pub struct Tube {
    aa: [Adaa; 2],
    dc: [DcBlocker; 2],
}

impl Tube {
    pub fn new(sr: f32) -> Self {
        Self {
            aa: [Adaa::default(); 2],
            dc: [DcBlocker::new(sr); 2],
        }
    }

    pub fn reset(&mut self) {
        self.aa = [Adaa::default(); 2];
        self.dc.iter_mut().for_each(DcBlocker::reset);
    }

    /// `drive` is linear gain, `bias` 0..0.6 adds asymmetry (even harmonics).
    #[cfg(test)]
    pub fn process(&mut self, frame: &mut Frame, drive: f32, bias: f32, mix: f32) {
        self.process_with_bias(frame, drive, bias, bias.tanh(), mix);
    }

    pub fn process_with_bias(
        &mut self,
        frame: &mut Frame,
        drive: f32,
        bias: f32,
        bias_tanh: f32,
        mix: f32,
    ) {
        for ch in 0..2 {
            // Divide by drive so turning it up adds color, not just level
            let wet = self.dc[ch].tick(triode(
                &mut self.aa[ch],
                frame[ch],
                drive,
                bias,
                bias_tanh,
            )) / drive.sqrt();
            frame[ch] += (wet - frame[ch]) * mix;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dual triode: two cascaded inverting stages (like a 12AX7's two halves) with an interstage
// lowpass, so the second stage clips a darker, already-shaped signal
// ---------------------------------------------------------------------------------------------

pub struct DualTriode {
    aa: [[Adaa; 2]; 2],
    interstage: [OnePole; 2],
    dc: [DcBlocker; 2],
}

impl DualTriode {
    pub fn new(sr: f32) -> Self {
        Self {
            aa: [[Adaa::default(); 2]; 2],
            interstage: [OnePole::default(); 2],
            dc: [DcBlocker::new(sr); 2],
        }
    }

    pub fn reset(&mut self) {
        self.aa = [[Adaa::default(); 2]; 2];
        self.interstage = [OnePole::default(); 2];
        self.dc.iter_mut().for_each(DcBlocker::reset);
    }

    /// `lp` is the interstage lowpass coefficient from `OnePole::coef`.
    #[cfg(test)]
    pub fn process(&mut self, frame: &mut Frame, drive: f32, bias: f32, lp: f32) {
        self.process_with_bias(frame, drive, bias, bias.tanh(), (bias * 0.6).tanh(), lp);
    }

    pub fn process_with_bias(
        &mut self,
        frame: &mut Frame,
        drive: f32,
        bias: f32,
        bias_tanh: f32,
        bias2_tanh: f32,
        lp: f32,
    ) {
        for ch in 0..2 {
            let a = -triode(&mut self.aa[ch][0], frame[ch], drive, bias, bias_tanh);
            let a = self.interstage[ch].lowpass(a, lp);
            // Second half runs at lower gain and bias, as in a typical preamp
            let b = -triode(
                &mut self.aa[ch][1],
                a,
                1.0 + drive * 0.5,
                bias * 0.6,
                bias2_tanh,
            );
            frame[ch] = self.dc[ch].tick(b) / drive.sqrt();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Amp: input high-pass -> preamp clip -> 3-band tone stack -> speaker-cab band-limit
// ---------------------------------------------------------------------------------------------

pub struct Amp {
    sr: f32,
    bias_tanh: f32,
    tone_used: bool,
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
    pub fn new(sr: f32) -> Self {
        let filter = |kind, freq, q| {
            let mut f = Biquad::default();
            f.set(kind, freq, q, sr);
            [f; 2]
        };
        Self {
            sr,
            bias_tanh: 0.2f32.tanh(),
            tone_used: false,
            input_hp: filter(BiquadKind::Highpass, 90.0, 0.707),
            aa: [Adaa::default(); 2],
            dc: [DcBlocker::new(sr); 2],
            bass: [Biquad::default(); 2],
            mid: [Biquad::default(); 2],
            treble: [Biquad::default(); 2],
            cab_lp: filter(BiquadKind::Lowpass, 5500.0, 0.8),
            cab_hp: filter(BiquadKind::Highpass, 70.0, 0.707),
        }
    }

    pub fn reset(&mut self) {
        self.aa = [Adaa::default(); 2];
        self.dc.iter_mut().for_each(DcBlocker::reset);
        for filters in [
            &mut self.input_hp,
            &mut self.bass,
            &mut self.mid,
            &mut self.treble,
            &mut self.cab_lp,
            &mut self.cab_hp,
        ] {
            filters.iter_mut().for_each(Biquad::reset);
        }
    }

    pub fn set_tone(&mut self, s: &AmpSettings) {
        self.tone_used |= s.bass_db != 0.0 || s.mid_db != 0.0 || s.treble_db != 0.0;
        for ch in 0..2 {
            self.bass[ch].set(BiquadKind::LowShelf(s.bass_db), 120.0, 0.707, self.sr);
            self.mid[ch].set(BiquadKind::Peak(s.mid_db), 700.0, 0.7, self.sr);
            self.treble[ch].set(BiquadKind::HighShelf(s.treble_db), 3200.0, 0.707, self.sr);
        }
    }

    pub fn process(&mut self, frame: &mut Frame, gain: f32, level: f32) {
        for ch in 0..2 {
            let x = self.input_hp[ch].tick(frame[ch]);
            let x = self.dc[ch].tick(triode(
                &mut self.aa[ch],
                x,
                gain,
                0.2,
                self.bias_tanh,
            ));
            let x = if self.tone_used {
                self.treble[ch].tick(self.mid[ch].tick(self.bass[ch].tick(x)))
            } else {
                x
            };
            // Divided by sqrt(gain) like the other stages, so Gain adds grit more than level:
            // without it, switching the amp on at its defaults was 7 dB louder
            frame[ch] = self.cab_hp[ch].tick(self.cab_lp[ch].tick(x)) * level / gain.sqrt();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tape: gentle compression -> head bump -> asymmetric saturation -> drive-dependent HF loss
// ---------------------------------------------------------------------------------------------

pub struct Tape {
    comp: Compressor,
    attack: f32,
    release: f32,
    bias_tanh: f32,
    head_bump: [Biquad; 2],
    aa: [Adaa; 2],
    dc: [DcBlocker; 2],
    hf_loss: [OnePole; 2],
}

impl Tape {
    pub fn new(sr: f32) -> Self {
        let mut bump = Biquad::default();
        bump.set(BiquadKind::Peak(2.5), 90.0, 0.8, sr);
        Self {
            comp: Compressor::new(sr),
            attack: time_coef(15.0, sr),
            release: time_coef(250.0, sr),
            bias_tanh: 0.08f32.tanh(),
            head_bump: [bump; 2],
            aa: [Adaa::default(); 2],
            dc: [DcBlocker::new(sr); 2],
            hf_loss: [OnePole::default(); 2],
        }
    }

    pub fn reset(&mut self) {
        self.comp.reset();
        self.head_bump.iter_mut().for_each(Biquad::reset);
        self.aa = [Adaa::default(); 2];
        self.dc.iter_mut().for_each(DcBlocker::reset);
        self.hf_loss = [OnePole::default(); 2];
    }

    /// `drive` linear gain; `squash` 0..1; `lp` is the HF loss coefficient from `OnePole::coef`.
    pub fn process(&mut self, frame: &mut Frame, drive: f32, squash: f32, lp: f32, mix: f32) {
        let dry = *frame;
        let mut x = *frame;
        // Tape compresses softly before it distorts; auto makeup restores about half the reduction
        let threshold = -24.0 * squash;
        let makeup = -threshold * (1.0 - 1.0 / 3.0) * 0.5;
        self.comp
            .process(&mut x, threshold, 3.0, self.attack, self.release, makeup);
        for ch in 0..2 {
            let y = self.head_bump[ch].tick(x[ch]);
            let y = self.dc[ch].tick(triode(
                &mut self.aa[ch],
                y,
                drive,
                0.08,
                self.bias_tanh,
            )) / drive.sqrt();
            x[ch] = self.hf_loss[ch].lowpass(y, lp);
        }
        for ch in 0..2 {
            frame[ch] = dry[ch] + (x[ch] - dry[ch]) * mix;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Color chain: Amp -> Tube -> Dual Triode -> Drive -> Comp -> Tape -> Clipper, oversampled as one
// block so there is a single filter pair and every dry/wet mix inside it stays time-aligned
// ---------------------------------------------------------------------------------------------

/// How often a moving tone knob updates the amp's filters; every 16 frames still zippers audibly.
const TONE_UPDATE_FRAMES: u32 = 8;

/// Clips 3 dB under the ceiling. The downsampler rings up to +3 dB over on dense material, and a
/// clamp at the ceiling alone would undo the oversampling's alias rejection by firing constantly.
const CLIP_MARGIN: f32 = 0.708;

/// One base-rate frame's worth of settings. Gains are linear unless the name says dB.
#[derive(Default, Clone, Copy)]
pub struct ColorFrame {
    pub amp_on: bool,
    pub amp_gain: f32,
    pub amp_level: f32,
    pub amp_bass_db: f32,
    pub amp_mid_db: f32,
    pub amp_treble_db: f32,
    pub tube_on: bool,
    pub tube_drive: f32,
    pub tube_bias: f32,
    pub tube_mix: f32,
    pub triode_on: bool,
    pub triode_drive: f32,
    pub triode_bias: f32,
    pub triode_tone_hz: f32,
    pub drive_on: bool,
    pub drive_gain: f32,
    pub comp_on: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    pub tape_on: bool,
    pub tape_drive: f32,
    pub tape_squash: f32,
    pub tape_age: f32,
    pub tape_mix: f32,
    pub clip_on: bool,
    pub clip_ceiling: f32,
}

/// Macro dry/wet per card color group, set on the OUTPUT card. 1 leaves every module as it is.
#[derive(Clone, Copy)]
pub struct GroupAmounts {
    pub tone: f32,
    pub sat: f32,
    pub dynamics: f32,
    pub time: f32,
}

#[cfg(test)]
impl GroupAmounts {
    pub const FULL: Self = Self {
        tone: 1.0,
        sat: 1.0,
        dynamics: 1.0,
        time: 1.0,
    };
}

/// Runs a module on the frame, crossfaded against the frame's dry value by its bypass fade.
fn with_fade(s: &mut Frame, on: f32, module: impl FnOnce(&mut Frame)) {
    if on > 0.0 {
        let dry = *s;
        module(s);
        let wet = *s;
        *s = dry;
        mix_into(s, wet, on);
    }
}

pub struct ColorChain {
    factor: usize,
    sub_sr: f32,
    os: [Oversampler; 2],
    block: Ramp,
    amp_ramp: Ramp,
    tube_ramp: Ramp,
    triode_ramp: Ramp,
    drive_ramp: Ramp,
    comp_ramp: Ramp,
    tape_ramp: Ramp,
    clip_ramp: Ramp,
    amp: Amp,
    tube: Tube,
    triode: DualTriode,
    drive_aa: [Adaa; 2],
    comp: Compressor,
    tape: Tape,
    clip_aa: [Adaa; 2],
    tone_wait: u32,
    tone: [f32; 3],
    triode_lp_hz: f32,
    triode_lp: f32,
    tape_age: f32,
    tape_lp: f32,
    comp_attack_ms: f32,
    comp_attack: f32,
    comp_release_ms: f32,
    comp_release: f32,
}

impl ColorChain {
    pub fn new(sr: f32, fade_ms: f32) -> Self {
        init_ln_cosh();
        let factor = Oversampler::factor_for(sr);
        let sub_sr = sr * factor as f32;
        let ramp = || Ramp::new(sr, fade_ms);
        Self {
            factor,
            sub_sr,
            os: [Oversampler::new(factor), Oversampler::new(factor)],
            block: ramp(),
            amp_ramp: ramp(),
            tube_ramp: ramp(),
            triode_ramp: ramp(),
            drive_ramp: ramp(),
            comp_ramp: ramp(),
            tape_ramp: ramp(),
            clip_ramp: ramp(),
            amp: Amp::new(sub_sr),
            tube: Tube::new(sub_sr),
            triode: DualTriode::new(sub_sr),
            drive_aa: [Adaa::default(); 2],
            comp: Compressor::new(sub_sr),
            tape: Tape::new(sub_sr),
            clip_aa: [Adaa::default(); 2],
            tone_wait: 0,
            // NaN never compares equal, so the first frame always sets the coefficients
            tone: [f32::NAN; 3],
            triode_lp_hz: f32::NAN,
            triode_lp: 0.0,
            tape_age: f32::NAN,
            tape_lp: 0.0,
            comp_attack_ms: f32::NAN,
            comp_attack: 0.0,
            comp_release_ms: f32::NAN,
            comp_release: 0.0,
        }
    }

    /// True when every module has faded out and the block is passing samples through untouched,
    /// so the caller may skip `process` until one is switched on again.
    pub fn is_idle(&self) -> bool {
        self.block.is_off()
    }

    pub fn reset(&mut self) {
        self.os.iter_mut().for_each(Oversampler::reset);
        self.amp.reset();
        self.tube.reset();
        self.triode.reset();
        self.drive_aa = [Adaa::default(); 2];
        self.comp.reset();
        self.tape.reset();
        self.clip_aa = [Adaa::default(); 2];
    }

    pub fn process(&mut self, x: &mut Frame, c: &ColorFrame, g: &GroupAmounts) {
        // Each module's effect is its bypass fade times its group's macro amount
        let amp_on = self.amp_ramp.next(c.amp_on) * g.tone;
        let tube_on = self.tube_ramp.next(c.tube_on) * g.sat;
        let triode_on = self.triode_ramp.next(c.triode_on) * g.sat;
        let drive_on = self.drive_ramp.next(c.drive_on) * g.sat;
        let comp_on = self.comp_ramp.next(c.comp_on) * g.dynamics;
        let tape_on = self.tape_ramp.next(c.tape_on) * g.sat;
        let clip_on = self.clip_ramp.next(c.clip_on) * g.sat;
        self.reset_finished_modules();

        // Off means untouched, not just unfiltered: with nothing on, the host's samples pass as is
        let any_on = amp_on + tube_on + triode_on + drive_on + comp_on + tape_on + clip_on > 0.0;
        let block_on = self.block.next(any_on);
        if self.block.ended() {
            self.os.iter_mut().for_each(Oversampler::reset);
        }
        if block_on == 0.0 {
            return;
        }

        if amp_on > 0.0 {
            let tone = [c.amp_bass_db, c.amp_mid_db, c.amp_treble_db];
            if self.tone_wait == 0 && tone != self.tone {
                self.amp.set_tone(&AmpSettings {
                    bass_db: tone[0],
                    mid_db: tone[1],
                    treble_db: tone[2],
                });
                self.tone = tone;
                self.tone_wait = TONE_UPDATE_FRAMES;
            }
            self.tone_wait = self.tone_wait.saturating_sub(1);
        }
        let (mut tube_bias_tanh, mut triode_bias_tanh, mut triode_bias2_tanh) = (0.0, 0.0, 0.0);
        if tube_on > 0.0 {
            tube_bias_tanh = c.tube_bias.tanh();
        }
        if triode_on > 0.0 {
            triode_bias_tanh = c.triode_bias.tanh();
            triode_bias2_tanh = (c.triode_bias * 0.6).tanh();
        }
        let (mut triode_lp, mut tape_lp) = (0.0, 0.0);
        if triode_on > 0.0 {
            if c.triode_tone_hz != self.triode_lp_hz {
                self.triode_lp_hz = c.triode_tone_hz;
                self.triode_lp = OnePole::coef(c.triode_tone_hz, self.sub_sr);
            }
            triode_lp = self.triode_lp;
        }
        if tape_on > 0.0 {
            if c.tape_age != self.tape_age {
                self.tape_age = c.tape_age;
                self.tape_lp =
                    OnePole::coef(18_000.0 - 12_000.0 * c.tape_age, self.sub_sr);
            }
            tape_lp = self.tape_lp;
        }
        let (mut comp_attack, mut comp_release) = (0.0, 0.0);
        if comp_on > 0.0 {
            if c.comp_attack_ms != self.comp_attack_ms {
                self.comp_attack_ms = c.comp_attack_ms;
                self.comp_attack = time_coef(c.comp_attack_ms, self.sub_sr);
            }
            if c.comp_release_ms != self.comp_release_ms {
                self.comp_release_ms = c.comp_release_ms;
                self.comp_release = time_coef(c.comp_release_ms, self.sub_sr);
            }
            comp_attack = self.comp_attack;
            comp_release = self.comp_release;
        }

        let up = [self.os[0].up(x[0]), self.os[1].up(x[1])];
        let mut out = [[0.0; MAX_OVERSAMPLING]; 2];
        for k in 0..self.factor {
            let mut s = [up[0][k], up[1][k]];
            with_fade(&mut s, amp_on, |s| {
                self.amp.process(s, c.amp_gain, c.amp_level)
            });
            with_fade(&mut s, tube_on, |s| {
                self.tube.process_with_bias(
                    s,
                    c.tube_drive,
                    c.tube_bias,
                    tube_bias_tanh,
                    c.tube_mix,
                )
            });
            with_fade(&mut s, triode_on, |s| {
                self.triode.process_with_bias(
                    s,
                    c.triode_drive,
                    c.triode_bias,
                    triode_bias_tanh,
                    triode_bias2_tanh,
                    triode_lp,
                )
            });
            with_fade(&mut s, drive_on, |s| {
                for ch in 0..2 {
                    s[ch] = self.drive_aa[ch].tanh(s[ch] * c.drive_gain);
                }
            });
            with_fade(&mut s, comp_on, |s| {
                self.comp.process(
                    s,
                    c.comp_threshold_db,
                    c.comp_ratio,
                    comp_attack,
                    comp_release,
                    c.comp_makeup_db,
                );
            });
            with_fade(&mut s, tape_on, |s| {
                self.tape
                    .process(s, c.tape_drive, c.tape_squash, tape_lp, c.tape_mix)
            });
            with_fade(&mut s, clip_on, |s| {
                for ch in 0..2 {
                    s[ch] = self.clip_aa[ch].hard_clip(s[ch], c.clip_ceiling * CLIP_MARGIN);
                }
            });
            out[0][k] = s[0];
            out[1][k] = s[1];
        }

        let mut wet = [self.os[0].down(out[0]), self.os[1].down(out[1])];
        if clip_on > 0.0 {
            for y in &mut wet {
                *y += (y.clamp(-c.clip_ceiling, c.clip_ceiling) - *y) * clip_on;
            }
        }
        mix_into(x, wet, block_on);
    }

    fn reset_finished_modules(&mut self) {
        if self.amp_ramp.ended() {
            self.amp.reset();
        }
        if self.tube_ramp.ended() {
            self.tube.reset();
        }
        if self.triode_ramp.ended() {
            self.triode.reset();
        }
        if self.drive_ramp.ended() {
            self.drive_aa = [Adaa::default(); 2];
        }
        if self.comp_ramp.ended() {
            self.comp.reset();
        }
        if self.tape_ramp.ended() {
            self.tape.reset();
        }
        if self.clip_ramp.ended() {
            self.clip_aa = [Adaa::default(); 2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const SR: f32 = 48_000.0;
    const N: usize = 1 << 15;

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
        let mut c = Compressor::new(SR);
        let mut gr = 0.0;
        for _ in 0..48_000 {
            let mut f = [1.0, 1.0];
            gr = c.process(
                &mut f,
                -20.0,
                4.0,
                time_coef(5.0, SR),
                time_coef(100.0, SR),
                0.0,
            );
        }
        assert!((gr + 15.0).abs() < 0.05, "gr = {gr}");
    }

    #[test]
    fn compressor_gain_does_not_ride_a_bass_waveform() {
        let mut c = Compressor::new(SR);
        let (attack, release) = (time_coef(1.0, SR), time_coef(50.0, SR));
        let w = 2.0 * PI * 100.0 / SR;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..96_000 {
            let mut f = [(w * i as f32).sin() * 0.5; 2];
            let gr = c.process(&mut f, -18.0, 4.0, attack, release, 0.0);
            if i > 48_000 {
                lo = lo.min(gr);
                hi = hi.max(gr);
            }
        }
        // Without the detector hold the reduction swung by about 1 dB inside every cycle
        assert!(hi - lo < 0.05, "gain reduction ripples {} dB", hi - lo);
    }

    #[test]
    fn color_stages_are_silent_on_silence_and_finite_when_driven() {
        let lp = OnePole::coef(4000.0, SR);
        let (mut tube, mut triode, mut amp, mut tape) = (
            Tube::new(SR),
            DualTriode::new(SR),
            Amp::new(SR),
            Tape::new(SR),
        );
        amp.set_tone(&AmpSettings {
            bass_db: 6.0,
            mid_db: -3.0,
            treble_db: 6.0,
        });
        for i in 0..20_000 {
            let s = if i < 10_000 {
                0.0
            } else {
                (i as f32 * 0.03).sin()
            };
            let mut frames = [[s; 2]; 4];
            tube.process(&mut frames[0], 20.0, 0.4, 1.0);
            triode.process(&mut frames[1], 20.0, 0.4, lp);
            amp.process(&mut frames[2], 50.0, 1.0);
            tape.process(&mut frames[3], 8.0, 1.0, lp, 1.0);
            for f in frames {
                if i < 10_000 {
                    assert!(f.iter().all(|x| x.abs() < 1e-6), "not silent at {i}: {f:?}");
                }
                assert!(f.iter().all(|x| x.is_finite() && x.abs() < 10.0));
            }
        }
    }

    fn fft(re: &mut [f64], im: &mut [f64]) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let ang = -2.0 * std::f64::consts::PI / len as f64;
            for i in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (s, c) = (ang * k as f64).sin_cos();
                    let (a, b) = (i + k, i + k + len / 2);
                    let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            len <<= 1;
        }
    }

    /// Energy outside the harmonics of a coherent sine, relative to its fundamental, in dBc.
    /// The bin is odd so aliases can't land on a harmonic.
    fn alias_dbc(bin: usize, amp: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        let w = 2.0 * std::f64::consts::PI * bin as f64 / N as f64;
        let s = |i: usize| (w * i as f64).sin() as f32 * amp;
        for i in 0..N {
            f(s(i));
        }
        let mut re: Vec<f64> = (0..N).map(|i| f(s(i)) as f64).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        let power = |i: usize| re[i] * re[i] + im[i] * im[i];
        let alias: f64 = (1..N / 2).filter(|i| i % bin != 0).map(power).sum();
        10.0 * (alias / power(bin)).log10() as f32
    }

    /// Steady-state gain of a sine in dB.
    fn sine_gain_db(hz: f32, sr: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        let w = 2.0 * PI * hz / sr;
        let settle = (sr * 0.2) as usize;
        for i in 0..settle {
            f((w * i as f32).sin() * 0.25);
        }
        let n = (sr * 0.2) as usize;
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for i in 0..n {
            let phase = w * (settle + i) as f32;
            let y = f(phase.sin() * 0.25);
            a += y * phase.sin();
            b += y * phase.cos();
        }
        20.0 * ((a * a + b * b).sqrt() * 2.0 / n as f32 / 0.25).log10()
    }

    fn drive_frame(gain: f32) -> ColorFrame {
        ColorFrame {
            drive_on: true,
            drive_gain: gain,
            ..Default::default()
        }
    }

    /// Runs one channel through the block.
    fn run_chain(chain: &mut ColorChain, c: &ColorFrame, x: f32) -> f32 {
        let mut f = [x; 2];
        chain.process(&mut f, c, &GroupAmounts::FULL);
        f[0]
    }

    #[test]
    fn oversampled_drive_keeps_highs_and_rejects_aliases() {
        for (sr, hz) in [(48_000.0, 20_000.0), (44_100.0, 18_000.0)] {
            let mut chain = ColorChain::new(sr, 10.0);
            let c = drive_frame(1.0);
            // Tiny level keeps tanh linear, so this measures only the filtering
            let g = sine_gain_db(hz, sr, |x| run_chain(&mut chain, &c, x * 0.01) * 100.0);
            assert!(g > -1.0, "{hz} Hz at {sr}: {g} dB");
        }
        // 5 kHz at +18 dB was -23 dBc with ADAA alone at the base rate
        let mut chain = ColorChain::new(SR, 10.0);
        let c = drive_frame(8.0);
        let alias = alias_dbc(3413, 0.5, |x| run_chain(&mut chain, &c, x));
        assert!(alias < -50.0, "alias = {alias} dBc");
    }

    #[test]
    fn clipper_holds_its_ceiling_after_the_downsampler() {
        let mut chain = ColorChain::new(SR, 10.0);
        let c = ColorFrame {
            clip_on: true,
            clip_ceiling: 0.1,
            ..Default::default()
        };
        let w = 2.0 * std::f64::consts::PI * 5000.0 / SR as f64;
        for i in 0..24_000 {
            let y = run_chain(&mut chain, &c, (w * i as f64).sin() as f32 * 0.5);
            // Before the bypass fade ends the dry signal is still mixed in
            if i > 1000 {
                assert!(y.abs() <= 0.1 + 1e-6, "y = {y} at {i}");
            }
        }
        // -19.5 dBc with base-rate ADAA, and -22.8 dBc with a clamp but no margin under the ceiling
        let mut chain = ColorChain::new(SR, 10.0);
        let alias = alias_dbc(3413, 0.5, |x| run_chain(&mut chain, &c, x));
        assert!(alias < -45.0, "alias = {alias} dBc");
    }

    #[test]
    fn a_zero_group_amount_takes_its_modules_out_entirely() {
        let mut chain = ColorChain::new(SR, 10.0);
        let c = drive_frame(8.0);
        let no_sat = GroupAmounts {
            sat: 0.0,
            ..GroupAmounts::FULL
        };
        for i in 0..4096 {
            let x = [(i as f32 * 0.1).sin(), (i as f32 * 0.07).cos()];
            let mut f = x;
            chain.process(&mut f, &c, &no_sat);
            assert_eq!(f, x);
        }
    }

    #[test]
    fn all_bypassed_is_bit_exact() {
        let mut chain = ColorChain::new(SR, 10.0);
        for i in 0..4096 {
            let x = [(i as f32 * 0.1).sin(), (i as f32 * 0.07).cos()];
            let mut f = x;
            chain.process(&mut f, &ColorFrame::default(), &GroupAmounts::FULL);
            assert_eq!(f, x);
        }
    }

    #[test]
    fn module_state_is_dropped_after_its_fade_out() {
        let mut chain = ColorChain::new(SR, 10.0);
        let on = ColorFrame {
            comp_on: true,
            comp_threshold_db: -30.0,
            comp_ratio: 10.0,
            comp_attack_ms: 1.0,
            comp_release_ms: 500.0,
            ..Default::default()
        };
        for _ in 0..4800 {
            run_chain(&mut chain, &on, 1.0);
        }
        // Bypass long enough for the fades to finish, then come back on a quiet signal
        let off = ColorFrame {
            comp_on: false,
            ..on
        };
        for _ in 0..4800 {
            run_chain(&mut chain, &off, 1.0);
        }
        for _ in 0..2400 {
            run_chain(&mut chain, &on, 0.01);
        }
        let y = run_chain(&mut chain, &on, 0.01);
        // A stale 500 ms release would still be holding over 20 dB of gain reduction here
        assert!((y - 0.01).abs() < 0.002, "y = {y}");
    }

    #[test]
    fn amp_tone_ramp_does_not_click() {
        let mut chain = ColorChain::new(SR, 10.0);
        let w = 2.0 * PI * 440.0 / SR;
        let mut c = ColorFrame {
            amp_on: true,
            amp_gain: 2.0,
            amp_level: 1.0,
            amp_bass_db: -12.0,
            amp_mid_db: -12.0,
            amp_treble_db: -12.0,
            ..Default::default()
        };
        let (mut prev, mut ramp, mut settled) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..24_000 {
            // The same 20 ms linear ramp the parameter smoother produces
            if i >= 12_000 {
                let t = ((i - 12_000) as f32 / 960.0).min(1.0);
                c.amp_bass_db = -12.0 + 24.0 * t;
                c.amp_mid_db = c.amp_bass_db;
                c.amp_treble_db = c.amp_bass_db;
            }
            let y = run_chain(&mut chain, &c, (w * i as f32).sin() * 0.05);
            let step = (y - prev).abs();
            prev = y;
            if (12_000..13_000).contains(&i) {
                ramp = ramp.max(step);
            }
            if i >= 16_000 {
                settled = settled.max(step);
            }
        }
        // The output ends up louder, so a smooth ramp never steps harder than the settled tone does
        assert!(ramp < settled * 1.1, "ramp {ramp}, settled {settled}");
    }
}
