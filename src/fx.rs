//! Frame-based processors for the newer rack modules. Each one owns its buffers, which are sized
//! once in `new()` (called from `initialize()`), so `process()` never allocates.

use std::f32::consts::PI;
use std::sync::OnceLock;

/// Stereo frame; mono hosts just leave channel 1 at zero.
pub type Frame = [f32; 2];

struct Rng(u32);

impl Rng {
    /// xorshift32, uniform in [0, 1)
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// 4-point Catmull-Rom read. Linear interpolation loses 6 dB at 16 kHz halfway between samples,
/// which a modulated delay turns into audible amplitude wobble.
pub fn read_hermite(buf: &[f32], pos: f32) -> f32 {
    let n = buf.len();
    debug_assert!(pos >= 0.0 && pos <= n as f32);
    // Adding the buffer length can round a tiny negative offset up to n itself.
    let pos = if pos >= n as f32 { pos - n as f32 } else { pos };
    let i = pos as usize;
    let i = if i >= n { i % n } else { i };
    let t = pos - i as f32;
    let im = if i == 0 { n - 1 } else { i - 1 };
    let i1 = if i + 1 == n { 0 } else { i + 1 };
    let i2 = if i1 + 1 == n { 0 } else { i1 + 1 };
    let (xm, x0) = (buf[im], buf[i]);
    let (x1, x2) = (buf[i1], buf[i2]);
    let c1 = 0.5 * (x1 - xm);
    let c2 = xm - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm) + 1.5 * (x0 - x1);
    x0 + t * (c1 + t * (c2 + t * c3))
}

pub fn mix_into(frame: &mut Frame, wet: Frame, mix: f32) {
    if mix <= 0.0 {
        return;
    }
    for ch in 0..2 {
        frame[ch] += (wet[ch] - frame[ch]) * mix;
    }
}

/// Dry/wet blend for a wet signal that is not in phase with the dry one (grains, a chorus voice).
/// A linear crossfade of two unrelated signals dips 3 dB at 50%; sin/cos gains keep the power.
pub fn mix_equal_power(frame: &mut Frame, wet: Frame, mix: f32) {
    if mix > 0.0 {
        let (wet_gain, dry_gain) = (0.5 * PI * mix).sin_cos();
        for ch in 0..2 {
            frame[ch] = frame[ch] * dry_gain + wet[ch] * wet_gain;
        }
    }
}

/// Linear 0..1 fade used for click-free module bypass.
pub struct Ramp {
    value: f32,
    step: f32,
    ended: bool,
}

impl Ramp {
    pub fn new(sr: f32, ms: f32) -> Self {
        Self {
            value: 0.0,
            step: 1.0 / (sr * ms / 1000.0).max(1.0),
            ended: false,
        }
    }

    pub fn next(&mut self, on: bool) -> f32 {
        let before = self.value;
        self.value = if on {
            (self.value + self.step).min(1.0)
        } else {
            (self.value - self.step).max(0.0)
        };
        self.ended = before > 0.0 && self.value == 0.0;
        self.value
    }

    /// True once fully faded out.
    pub fn is_off(&self) -> bool {
        self.value == 0.0
    }

    /// True only on the sample a fade-out reached zero. Bypassed modules are skipped, so this is
    /// when to drop their state; otherwise re-enabling replays whatever they held back then.
    pub fn ended(&self) -> bool {
        self.ended
    }
}

/// First-order antiderivative anti-aliasing (Parker et al., DAFx 2016) for memoryless shapers.
/// Costs half a sample of delay; runs in f64 because F(x1) - F(x0) cancels badly in f32.
const LN_COSH_STEP: f64 = 16.0 / 1024.0;
const LN_COSH_LEN: usize = 1025;
static LN_COSH_TABLE: OnceLock<[[f64; 6]; LN_COSH_LEN]> = OnceLock::new();

/// Builds the table on the init thread. The audio path only reads it.
pub fn init_ln_cosh() {
    let _ = ln_cosh_table();
}

fn ln_cosh_table() -> &'static [[f64; 6]; LN_COSH_LEN] {
    LN_COSH_TABLE.get_or_init(|| {
        let mut table = [[0.0; 6]; LN_COSH_LEN];
        for (i, v) in table.iter_mut().enumerate() {
            let a = i as f64 * LN_COSH_STEP;
            let tanh = a.tanh();
            let sech2 = 1.0 - tanh * tanh;
            *v = [
                a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2,
                tanh,
                0.5 * sech2,
                -sech2 * tanh / 3.0,
                sech2 * (2.0 * tanh * tanh - sech2) / 12.0,
                sech2 * tanh * (2.0 * sech2 - tanh * tanh) / 15.0,
            ];
        }
        table
    })
}

// shortcut: quintic lookup for ln(cosh), max error < 1e-6; replace with exact exp/ln1p if
// the error test or a null test fails.
#[inline]
fn ln_cosh(x: f64) -> f64 {
    let a = x.abs();
    let Some(table) = LN_COSH_TABLE.get() else {
        return a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2;
    };
    if a >= 16.0 {
        return a - std::f64::consts::LN_2;
    }
    let i = (a / LN_COSH_STEP) as usize;
    let t = a - i as f64 * LN_COSH_STEP;
    let c = &table[i];
    c[0] + t * (c[1] + t * (c[2] + t * (c[3] + t * (c[4] + t * c[5]))))
}

#[derive(Default, Clone, Copy)]
pub struct Adaa {
    /// None until the first sample, so a biased shaper doesn't start with a step from 0
    x1: Option<f64>,
    /// ln(cosh(x1)), kept so `tanh` evaluates its antiderivative once per sample instead of twice
    f1: f64,
}

impl Adaa {
    #[inline]
    pub fn tanh(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let f = ln_cosh(x);
        let x1 = self.x1.unwrap_or(x);
        let dx = x - x1;
        // Midpoint error is O(dx^2); at 1e-4 it stays below the table's accuracy.
        let y = if dx.abs() < 1e-4 {
            (0.5 * (x + x1)).tanh()
        } else {
            (f - self.f1) / dx
        };
        self.x1 = Some(x);
        self.f1 = f;
        y as f32
    }

    #[inline]
    pub fn hard_clip(&mut self, x: f32, ceiling: f32) -> f32 {
        let x = x as f64;
        let x1 = self.x1.unwrap_or(x);
        let dx = x - x1;
        let c = ceiling as f64;
        let f = |v: f64| {
            if v.abs() <= c {
                0.5 * v * v
            } else {
                c * v.abs() - 0.5 * c * c
            }
        };
        let y = if dx.abs() < 1e-6 {
            (0.5 * (x + x1)).clamp(-c, c)
        } else {
            (f(x) - f(x1)) / dx
        };
        self.x1 = Some(x);
        y as f32
    }
}

// ---------------------------------------------------------------------------------------------
// Granulizer: Hann-windowed grains read from the recent input at random offsets
// ---------------------------------------------------------------------------------------------

const MAX_GRAINS: usize = 24;

#[derive(Clone, Copy, Default)]
struct Grain {
    active: bool,
    pos: f32,
    rate: f32,
    age: usize,
    len: usize,
}

/// Grains faster than this read the lowpassed history. Slower ones only fold content above
/// 18 kHz, which isn't worth the darker sound of the filtered copy.
const GRAIN_FILTERED_RATE: f32 = 1.33;

pub struct Granulizer {
    buf: [Vec<f32>; 2],
    lp_buf: [Vec<f32>; 2],
    lp: [QuarterBandLowpass; 2],
    write: usize,
    grains: [Grain; MAX_GRAINS],
    until_next: f32,
    rng: Rng,
}

impl Granulizer {
    pub fn new(len: usize) -> Self {
        Self {
            buf: [vec![0.0; len], vec![0.0; len]],
            lp_buf: [vec![0.0; len], vec![0.0; len]],
            lp: [QuarterBandLowpass::default(); 2],
            write: 0,
            grains: [Grain::default(); MAX_GRAINS],
            until_next: 0.0,
            rng: Rng(0x1234_5678),
        }
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.lp_buf.iter_mut().for_each(|b| b.fill(0.0));
        self.lp = [QuarterBandLowpass::default(); 2];
        self.grains = [Grain::default(); MAX_GRAINS];
        self.until_next = 0.0;
    }

    /// `size` and `spray` are in samples, `density` in grains per second, `rate` is the playback
    /// speed (2.0 = +12 semitones). Always call it so the history stays fresh; `spawn` gates new
    /// grains while the module is bypassed.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        frame: &mut Frame,
        size: usize,
        density: f32,
        spray: f32,
        rate: f32,
        mix: f32,
        sr: f32,
        spawn: bool,
    ) {
        let n = self.buf[0].len();
        for ch in 0..2 {
            self.buf[ch][self.write] = frame[ch];
            self.lp_buf[ch][self.write] = self.lp[ch].tick(frame[ch]);
        }

        self.until_next -= 1.0;
        if spawn && self.until_next <= 0.0 {
            self.until_next = self.until_next.max(0.0) + sr / density;
            // Start far enough back that a fast grain never overtakes the write head
            let delay = size as f32 * rate.max(1.0) + 2.0 + self.rng.next() * spray;
            if let Some(g) = self.grains.iter_mut().find(|g| !g.active) {
                let mut pos = self.write as f32 - delay;
                if pos < 0.0 {
                    pos += n as f32;
                }
                *g = Grain {
                    active: true,
                    pos,
                    rate,
                    age: 0,
                    len: size,
                };
            }
        }

        let mut wet = [0.0; 2];
        for g in self.grains.iter_mut().filter(|g| g.active) {
            let window = 0.5 - 0.5 * (2.0 * PI * g.age as f32 / g.len as f32).cos();
            for ch in 0..2 {
                let buf = if g.rate > GRAIN_FILTERED_RATE {
                    &self.lp_buf[ch]
                } else {
                    &self.buf[ch]
                };
                wet[ch] += read_hermite(buf, g.pos) * window;
            }
            g.pos += g.rate;
            if g.pos >= n as f32 {
                g.pos -= n as f32;
            }
            g.age += 1;
            g.active = g.age < g.len;
        }
        // Overlapping uncorrelated grains add in power, so normalize by sqrt of the overlap. A Hann
        // window passes 0.375 of a grain's power, which left the wet signal 4 dB under the dry
        let gain = 1.0 / (0.375 * (density * size as f32 / sr).max(1.0)).sqrt();
        mix_equal_power(frame, wet.map(|w| w * gain), mix);

        self.write += 1;
        if self.write == n {
            self.write = 0;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Beat repeater: on enable, records one slice and loops it until disabled
// ---------------------------------------------------------------------------------------------

pub struct Repeater {
    buf: [Vec<f32>; 2],
    write: usize,
    start: usize,
    pos: usize,
    slice: usize,
    active: bool,
    fade: usize,
}

impl Repeater {
    /// `fade` is the loop-boundary crossfade length in samples.
    pub fn new(len: usize, fade: usize) -> Self {
        Self {
            buf: [vec![0.0; len], vec![0.0; len]],
            write: 0,
            start: 0,
            pos: 0,
            slice: 0,
            active: false,
            fade,
        }
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.active = false;
    }

    /// Records one slice plus a `fade`-long tail, then loops it. Each wrap crossfades the tail
    /// into the head with equal-power curves (the idea from nih-plug's Buffr Glitch), so loops never click.
    pub fn process(&mut self, frame: &mut Frame, on: bool, slice: usize, mix: f32) {
        let n = self.buf[0].len();
        let slice = slice.clamp(self.fade + 1, n - self.fade - 1);
        let fade = self.fade.min(slice / 2);
        // Re-capture when the slice length really changes (division switch), not on tempo jitter
        let resized = slice.abs_diff(self.slice) * 100 > self.slice;
        if on && (!self.active || resized) {
            self.start = self.write;
            self.pos = 0;
            self.slice = slice;
        }
        self.active = on;
        let slice = self.slice;

        if !self.active || self.pos < slice + fade {
            for ch in 0..2 {
                self.buf[ch][self.write] = frame[ch];
            }
            self.write += 1;
            if self.write == n {
                self.write = 0;
            }
        }
        if self.active {
            let at = |ch: usize, offset: usize| {
                let mut i = self.start + offset;
                if i >= n {
                    i -= n;
                }
                self.buf[ch][i]
            };
            let wet = if self.pos < slice {
                // First pass is the live signal being captured
                [at(0, self.pos), at(1, self.pos)]
            } else {
                let k = (self.pos - slice) % slice;
                if k < fade {
                    let t = (k as f32 + 0.5) / fade as f32;
                    // sin/cos keeps equal power with finite slope at the ends (sqrt curves step there)
                    let (g_in, g_out) = ((0.5 * PI * t).sin(), (0.5 * PI * t).cos());
                    [0, 1].map(|ch| at(ch, k) * g_in + at(ch, slice + k) * g_out)
                } else {
                    [at(0, k), at(1, k)]
                }
            };
            mix_into(frame, wet, mix);
            self.pos += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Shimmer: small Freeverb-style reverb with an octave-up pitch shifter in its feedback path
// ---------------------------------------------------------------------------------------------

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    store: f32,
}

impl Comb {
    #[inline]
    fn tick(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.idx];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx += 1;
        if self.idx == self.buf.len() {
            self.idx = 0;
        }
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        self.buf[self.idx] = x + b * 0.5;
        self.idx += 1;
        if self.idx == self.buf.len() {
            self.idx = 0;
        }
        b - x
    }
}

const SHIFT_WINDOW_SECONDS: f32 = 2048.0 / 48_000.0;

/// Two-tap delay-line pitch shifter with sin² crossfades (constant-power sum).
struct PitchShifter {
    buf: Vec<f32>,
    write: usize,
    phase: f32,
    window: f32,
}

impl PitchShifter {
    fn new(sr: f32) -> Self {
        let window = (sr * SHIFT_WINDOW_SECONDS).round();
        Self {
            buf: vec![0.0; window as usize + 4],
            write: 0,
            phase: 0.0,
            window,
        }
    }

    fn tick(&mut self, x: f32, ratio: f32) -> f32 {
        let n = self.buf.len();
        self.buf[self.write] = x;
        self.phase += (1.0 - ratio) / self.window;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        } else if self.phase < 0.0 {
            self.phase += 1.0;
        }
        let phase = self.phase;
        let (s, c) = (PI * phase).sin_cos();
        let other = if phase < 0.5 { phase + 0.5 } else { phase - 0.5 };
        let read0 = self.write as f32 - phase * self.window;
        let read1 = self.write as f32 - other * self.window;
        let read0 = if read0 < 0.0 { read0 + n as f32 } else { read0 };
        let read1 = if read1 < 0.0 { read1 + n as f32 } else { read1 };
        let y = read_hermite(&self.buf, read0) * (s * s)
            + read_hermite(&self.buf, read1) * (c * c);
        self.write += 1;
        if self.write == n {
            self.write = 0;
        }
        y
    }
}

/// Freeverb comb + allpass network for one channel.
pub struct ReverbCore {
    combs: [Comb; 8],
    allpasses: [Allpass; 4],
    damp: f32,
}

impl ReverbCore {
    /// Freeverb tunings at 44.1 kHz; `spread` offsets the right channel for stereo width. `damp` is
    /// the comb lowpass pole at 44.1 kHz, rescaled so the highs decay the same at any sample rate.
    pub fn new(sr: f32, spread: usize, damp: f32) -> Self {
        let scaled = |n: usize| ((n as f32 * sr / 44_100.0) as usize).max(1);
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617].map(|n| Comb {
                buf: vec![0.0; scaled(n + spread)],
                idx: 0,
                store: 0.0,
            }),
            allpasses: [556, 441, 341, 225].map(|n| Allpass {
                buf: vec![0.0; scaled(n + spread)],
                idx: 0,
            }),
            damp: damp.powf(44_100.0 / sr),
        }
    }

    pub fn reset(&mut self) {
        self.combs.iter_mut().for_each(|comb| {
            comb.buf.fill(0.0);
            comb.store = 0.0;
        });
        self.allpasses.iter_mut().for_each(|ap| ap.buf.fill(0.0));
    }

    /// `decay` 0..1 maps to comb feedback 0.7..0.98.
    pub fn comb_feedback(decay: f32) -> f32 {
        0.7 + 0.28 * decay
    }

    pub fn tick(&mut self, input: f32, decay: f32) -> f32 {
        let feedback = Self::comb_feedback(decay);
        let damp = self.damp;
        let mut s: f32 = self
            .combs
            .iter_mut()
            .map(|c| c.tick(input, feedback, damp))
            .sum();
        for ap in &mut self.allpasses {
            s = ap.tick(s);
        }
        s
    }
}

/// Gain of the pitch-shifted feedback at full Shimmer, before scaling by `1 - comb feedback`. The
/// tail stops decaying near 2.5 at every decay setting and sample rate; above that the loop grew
/// until tanh caught it and droned forever (+26 dBFS of wet at the old, unscaled gain).
const SHIMMER_FEEDBACK: f32 = 2.0;

struct ShimmerChannel {
    reverb: ReverbCore,
    lp: QuarterBandLowpass,
    shifter: PitchShifter,
    feedback: f32,
}

pub struct Shimmer {
    channels: [ShimmerChannel; 2],
}

impl Shimmer {
    pub fn new(sr: f32) -> Self {
        let channel = |spread: usize| ShimmerChannel {
            reverb: ReverbCore::new(sr, spread, 0.3),
            lp: QuarterBandLowpass::default(),
            shifter: PitchShifter::new(sr),
            feedback: 0.0,
        };
        Self {
            channels: [channel(0), channel(23)],
        }
    }

    pub fn reset(&mut self) {
        for c in &mut self.channels {
            c.reverb.reset();
            c.shifter.buf.fill(0.0);
            c.lp = QuarterBandLowpass::default();
            c.feedback = 0.0;
        }
    }

    /// `decay` and `amount` are 0..1.
    pub fn process(&mut self, frame: &mut Frame, decay: f32, amount: f32, mix: f32) {
        let mut wet = [0.0; 2];
        for (ch, c) in self.channels.iter_mut().enumerate() {
            // The reverb's gain grows as 1 / (1 - comb feedback), so the loop gain is scaled back
            // by that much to stay under one at every decay; tanh is only a safety net
            let regen = amount * SHIMMER_FEEDBACK * (1.0 - ReverbCore::comb_feedback(decay));
            let input = 0.05 * (frame[ch] + regen * c.feedback);
            let s = c.reverb.tick(input, decay);
            // The octave-up shifter reads at double speed, so it must not see the top octave
            c.feedback = c.shifter.tick(c.lp.tick(s), 2.0).tanh();
            wet[ch] = s;
        }
        mix_into(frame, wet, mix);
    }
}

// ---------------------------------------------------------------------------------------------
// Building blocks shared by the newer modules
// ---------------------------------------------------------------------------------------------

/// One-pole smoothing coefficient for a time constant.
pub fn time_coef(ms: f32, sr: f32) -> f32 {
    (-1.0 / (ms * 0.001 * sr).max(1.0)).exp()
}

/// One-pole lowpass; `coef` from `OnePole::coef(cutoff, sr)`.
#[derive(Default, Clone, Copy)]
pub struct OnePole {
    z: f32,
}

impl OnePole {
    pub fn coef(cutoff: f32, sr: f32) -> f32 {
        (-2.0 * PI * cutoff / sr).exp()
    }

    pub fn lowpass(&mut self, x: f32, coef: f32) -> f32 {
        self.z = x + (self.z - x) * coef;
        self.z
    }

    pub fn highpass(&mut self, x: f32, coef: f32) -> f32 {
        x - self.lowpass(x, coef)
    }
}

/// Removes the DC offset that asymmetric (biased) shapers produce. The corner is fixed in Hz: a
/// fixed pole radius would cut bass harder as the sample rate goes up.
#[derive(Clone, Copy)]
pub struct DcBlocker {
    x1: f32,
    y1: f32,
    r: f32,
}

impl DcBlocker {
    pub fn new(sr: f32) -> Self {
        Self {
            x1: 0.0,
            y1: 0.0,
            r: OnePole::coef(5.0, sr),
        }
    }

    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    pub fn tick(&mut self, x: f32) -> f32 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

// ---------------------------------------------------------------------------------------------
// Oversampler: cascaded polyphase allpass halfbands (design from Laurent de Soras' HIIR)
// ---------------------------------------------------------------------------------------------

/// -103 dB stopband, flat to 20 kHz at 44.1 kHz.
const HALFBAND_1: [f32; 8] = [
    0.037_869_254,
    0.141_089_6,
    0.284_378_73,
    0.440_125_98,
    0.588_448_6,
    0.720_505_7,
    0.836_949_4,
    0.945_188_9,
];
/// -95 dB stopband; the second stage only has to reject what the first one left far away.
const HALFBAND_2: [f32; 3] = [0.066_870_3, 0.275_620_3, 0.676_359_8];

#[derive(Clone, Copy)]
struct Halfband<const N: usize> {
    coefs: [f32; N],
    state: [[f32; 2]; N],
}

impl<const N: usize> Halfband<N> {
    fn new(coefs: [f32; N]) -> Self {
        Self {
            coefs,
            state: [[0.0; 2]; N],
        }
    }

    /// Runs the two allpass branches; coefficients alternate between them.
    fn branches(&mut self, mut a: f32, mut b: f32) -> (f32, f32) {
        for i in (0..N).step_by(2) {
            let [x1, y1] = self.state[i];
            let y = self.coefs[i] * (a - y1) + x1;
            self.state[i] = [a, y];
            a = y;
        }
        for i in (1..N).step_by(2) {
            let [x1, y1] = self.state[i];
            let y = self.coefs[i] * (b - y1) + x1;
            self.state[i] = [b, y];
            b = y;
        }
        (a, b)
    }

    fn up(&mut self, x: f32) -> [f32; 2] {
        let (a, b) = self.branches(x, x);
        [a, b]
    }

    fn down(&mut self, x0: f32, x1: f32) -> f32 {
        let (a, b) = self.branches(x1, x0);
        0.5 * (a + b)
    }
}

/// The oversampler's first halfband run at full rate as a plain lowpass: flat to 0.227 fs and
/// -103 dB from 0.273 fs. Reading a buffer at double speed folds everything above a quarter of the
/// sample rate back down, so pitch-up readers take their input through this.
#[derive(Clone, Copy, Default)]
pub struct QuarterBandLowpass {
    /// Per allpass section: x[n-1], x[n-2], y[n-1], y[n-2]
    state: [[f32; 4]; 8],
    prev: f32,
}

impl QuarterBandLowpass {
    pub fn tick(&mut self, x: f32) -> f32 {
        // Branch 0 sees x[n], branch 1 sees x[n-1]; each allpass runs in z^-2 at the full rate
        let (mut a, mut b) = (x, self.prev);
        self.prev = x;
        for i in (0..8).step_by(2) {
            let [x1, x2, y1, y2] = self.state[i];
            let y = HALFBAND_1[i] * (a - y2) + x2;
            self.state[i] = [a, x1, y, y1];
            a = y;
        }
        for i in (1..8).step_by(2) {
            let [x1, x2, y1, y2] = self.state[i];
            let y = HALFBAND_1[i] * (b - y2) + x2;
            self.state[i] = [b, x1, y, y1];
            b = y;
        }
        0.5 * (a + b)
    }
}

pub const MAX_OVERSAMPLING: usize = 4;

/// Minimum-phase, so it adds no fixed latency to report.
// shortcut: about 4 samples (0.09 ms) of unreported group delay at 44.1/48 kHz while a color module
// is on; report it and delay the bypass path if parallel-track alignment turns out to matter.
pub struct Oversampler {
    factor: usize,
    up1: Halfband<8>,
    up2: Halfband<3>,
    down1: Halfband<8>,
    down2: Halfband<3>,
}

impl Oversampler {
    /// Enough headroom above Nyquist for strong harmonics, without spending CPU at high rates.
    pub fn factor_for(sr: f32) -> usize {
        if sr < 60_000.0 {
            MAX_OVERSAMPLING
        } else if sr < 120_000.0 {
            2
        } else {
            1
        }
    }

    pub fn new(factor: usize) -> Self {
        Self {
            factor,
            up1: Halfband::new(HALFBAND_1),
            up2: Halfband::new(HALFBAND_2),
            down1: Halfband::new(HALFBAND_1),
            down2: Halfband::new(HALFBAND_2),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.factor);
    }

    pub fn up(&mut self, x: f32) -> [f32; MAX_OVERSAMPLING] {
        match self.factor {
            1 => [x, 0.0, 0.0, 0.0],
            2 => {
                let [a, b] = self.up1.up(x);
                [a, b, 0.0, 0.0]
            }
            _ => {
                let [a, b] = self.up1.up(x);
                let [c, d] = self.up2.up(a);
                let [e, f] = self.up2.up(b);
                [c, d, e, f]
            }
        }
    }

    pub fn down(&mut self, y: [f32; MAX_OVERSAMPLING]) -> f32 {
        match self.factor {
            1 => y[0],
            2 => self.down1.down(y[0], y[1]),
            _ => {
                let a = self.down2.down(y[0], y[1]);
                let b = self.down2.down(y[2], y[3]);
                self.down1.down(a, b)
            }
        }
    }
}

/// RBJ Audio EQ Cookbook biquad (transposed direct form II).
#[derive(Clone, Copy)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b: [1.0, 0.0, 0.0],
            a: [0.0, 0.0],
            z: [0.0; 2],
        }
    }
}

pub enum BiquadKind {
    Lowpass,
    Highpass,
    Peak(f32),
    LowShelf(f32),
    HighShelf(f32),
}

impl Biquad {
    /// Recomputes coefficients, keeping the filter state. Gains are in dB.
    pub fn set(&mut self, kind: BiquadKind, freq: f32, q: f32, sr: f32) {
        let w = 2.0 * PI * freq.min(sr * 0.49) / sr;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b, a) = match kind {
            BiquadKind::Lowpass => {
                let b1 = 1.0 - cos;
                (
                    [b1 / 2.0, b1, b1 / 2.0],
                    [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
                )
            }
            BiquadKind::Highpass => {
                let b1 = 1.0 + cos;
                (
                    [b1 / 2.0, -b1, b1 / 2.0],
                    [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
                )
            }
            BiquadKind::Peak(db) => {
                let g = 10f32.powf(db / 40.0);
                (
                    [1.0 + alpha * g, -2.0 * cos, 1.0 - alpha * g],
                    [1.0 + alpha / g, -2.0 * cos, 1.0 - alpha / g],
                )
            }
            BiquadKind::LowShelf(db) | BiquadKind::HighShelf(db) => {
                let g = 10f32.powf(db / 40.0);
                let k = 2.0 * g.sqrt() * alpha;
                // High shelf is the low shelf with cos negated and the result mirrored
                let low = matches!(kind, BiquadKind::LowShelf(_));
                let c = if low { cos } else { -cos };
                let (gp, gm) = (g + 1.0, g - 1.0);
                let b = [
                    g * (gp - gm * c + k),
                    2.0 * g * (gm - gp * c),
                    g * (gp - gm * c - k),
                ];
                let a = [gp + gm * c + k, -2.0 * (gm + gp * c), gp + gm * c - k];
                if low {
                    (b, a)
                } else {
                    ([b[0], -b[1], b[2]], [a[0], -a[1], a[2]])
                }
            }
        };
        self.b = b.map(|v| v / a[0]);
        self.a = [a[1] / a[0], a[2] / a[0]];
    }

    /// Clears the filter state, keeping the coefficients.
    pub fn reset(&mut self) {
        self.z = [0.0; 2];
    }

    pub fn tick(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Fractional-delay ring buffer for one channel.
pub struct DelayLine {
    buf: Vec<f32>,
    write: usize,
}

impl DelayLine {
    pub fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(4)],
            write: 0,
        }
    }

    pub fn reset(&mut self) {
        self.buf.fill(0.0);
    }

    /// Reads `delay` samples behind the next write position.
    #[inline]
    pub fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len() as f32;
        // The Hermite read touches two samples past the read point, so stay 2 behind the write head
        let mut pos = self.write as f32 - delay.clamp(2.0, n - 3.0);
        if pos < 0.0 {
            pos += n;
        }
        if pos >= n {
            pos -= n;
        }
        read_hermite(&self.buf, pos)
    }

    #[inline]
    pub fn write(&mut self, x: f32) {
        self.buf[self.write] = x;
        self.write += 1;
        if self.write == self.buf.len() {
            self.write = 0;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Doubler: two slowly detuned short delays, one per side, added to the dry signal
// ---------------------------------------------------------------------------------------------

pub struct Doubler {
    lines: [DelayLine; 2],
    phase: [f32; 2],
}

impl Doubler {
    pub fn new(sr: f32) -> Self {
        let len = (sr * 0.06) as usize;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            phase: [0.0, 0.25],
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
    }

    /// `time` and `depth` in ms, `width` 0 (mono) ..1 (hard left/right).
    pub fn process(
        &mut self,
        frame: &mut Frame,
        time: f32,
        depth: f32,
        width: f32,
        mix: f32,
        sr: f32,
    ) {
        let mono = 0.5 * (frame[0] + frame[1]);
        // Different LFO rates per voice so the two copies never move in lockstep
        let rates = [0.31, 0.43];
        let mut voices = [0.0; 2];
        for v in 0..2 {
            self.phase[v] += rates[v] / sr;
            if self.phase[v] >= 1.0 {
                self.phase[v] -= 1.0;
            }
            let ms = time * [1.0, 1.17][v] + depth * (2.0 * PI * self.phase[v]).sin();
            voices[v] = self.lines[v].read(ms * 0.001 * sr);
            self.lines[v].write(mono);
        }
        let (near, far) = (0.5 + 0.5 * width, 0.5 - 0.5 * width);
        let wet = [
            voices[0] * near + voices[1] * far,
            voices[1] * near + voices[0] * far,
        ];
        for ch in 0..2 {
            frame[ch] += wet[ch] * mix * 0.7;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Slap delay: one short, darkened echo with a little feedback
// ---------------------------------------------------------------------------------------------

pub struct Slap {
    lines: [DelayLine; 2],
    tone: [OnePole; 2],
    low_cut: [OnePole; 2],
    tone_hz: f32,
    tone_coef: f32,
    low_cut_coef: f32,
}

impl Slap {
    pub fn new(sr: f32) -> Self {
        let len = (sr * 0.25) as usize;
        Self {
            lines: [DelayLine::new(len), DelayLine::new(len)],
            tone: [OnePole::default(); 2],
            low_cut: [OnePole::default(); 2],
            tone_hz: f32::NAN,
            tone_coef: 0.0,
            low_cut_coef: OnePole::coef(150.0, sr),
        }
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.tone = [OnePole::default(); 2];
        self.low_cut = [OnePole::default(); 2];
    }

    /// `time` in ms, `tone` is the echo's lowpass cutoff in Hz.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        time: f32,
        feedback: f32,
        tone: f32,
        mix: f32,
        sr: f32,
    ) {
        if tone != self.tone_hz {
            self.tone_hz = tone;
            self.tone_coef = OnePole::coef(tone, sr);
        }
        let (lp, hp) = (self.tone_coef, self.low_cut_coef);
        for ch in 0..2 {
            let echo = self.lines[ch].read(time * 0.001 * sr);
            let echo = self.low_cut[ch].highpass(self.tone[ch].lowpass(echo, lp), hp);
            self.lines[ch].write(frame[ch] + echo * feedback);
            frame[ch] += echo * mix;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Gated reverb: big reverb chopped by a gate keyed from the dry input (the 80s drum sound)
// ---------------------------------------------------------------------------------------------

pub struct GatedReverb {
    reverb: [ReverbCore; 2],
    env: f32,
    hold_left: usize,
    gate: f32,
    env_fast: f32,
    env_slow: f32,
    gate_open: f32,
    gate_close: f32,
}

impl GatedReverb {
    pub fn new(sr: f32) -> Self {
        Self {
            reverb: [ReverbCore::new(sr, 0, 0.2), ReverbCore::new(sr, 23, 0.2)],
            env: 0.0,
            hold_left: 0,
            gate: 0.0,
            env_fast: time_coef(0.5, sr),
            env_slow: time_coef(40.0, sr),
            gate_open: time_coef(1.0, sr),
            gate_close: time_coef(12.0, sr),
        }
    }

    pub fn reset(&mut self) {
        self.reverb.iter_mut().for_each(ReverbCore::reset);
        self.env = 0.0;
        self.hold_left = 0;
        self.gate = 0.0;
    }

    /// `threshold` is linear gain, `hold` in samples.
    pub fn process(
        &mut self,
        frame: &mut Frame,
        size: f32,
        threshold: f32,
        hold: usize,
        mix: f32,
        _sr: f32,
    ) {
        let level = frame[0].abs().max(frame[1].abs());
        let env_coef = if level > self.env {
            self.env_fast
        } else {
            self.env_slow
        };
        self.env = level + (self.env - level) * env_coef;
        if self.env > threshold {
            self.hold_left = hold;
        } else {
            self.hold_left = self.hold_left.saturating_sub(1);
        }
        // Fast open, quick but click-free close: the abrupt cutoff is the effect
        let open = self.hold_left > 0;
        let gate_coef = if open {
            self.gate_open
        } else {
            self.gate_close
        };
        let target = if open { 1.0 } else { 0.0 };
        self.gate = target + (self.gate - target) * gate_coef;

        let mut wet = [0.0; 2];
        for ch in 0..2 {
            wet[ch] = self.reverb[ch].tick(frame[ch] * 0.03, size) * self.gate;
        }
        for ch in 0..2 {
            frame[ch] += wet[ch] * mix;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeater_loops_captured_slice() {
        let mut r = Repeater::new(1000, 0);
        let out: Vec<f32> = (0..30)
            .map(|i| {
                let mut f = [i as f32, 0.0];
                r.process(&mut f, true, 10, 1.0);
                f[0]
            })
            .collect();
        // First slice passes through live, then samples 0..10 repeat
        assert_eq!(&out[..10], &out[10..20]);
        assert_eq!(&out[10..20], &out[20..30]);
        assert_eq!(out[15], 5.0);
    }

    #[test]
    fn repeater_crossfade_keeps_loop_boundary_smooth() {
        // A 100-sample slice of a sine that does not complete a cycle: a hard loop would jump
        let mut r = Repeater::new(4000, 32);
        let input = |i: usize| (i as f32 * 0.013).sin();
        let mut prev = 0.0;
        let mut max_step = 0.0f32;
        for i in 0..1000 {
            let mut f = [input(i), 0.0];
            r.process(&mut f, true, 100, 1.0);
            if i > 0 {
                max_step = max_step.max((f[0] - prev).abs());
            }
            prev = f[0];
        }
        assert!(max_step < 0.1, "max step = {max_step}");
    }

    #[test]
    fn adaa_tanh_tracks_tanh_and_stays_bounded() {
        let mut aa = Adaa::default();
        for i in 1..2000 {
            let x = (i as f32 * 0.002).sin() * 3.0;
            let x_mid = ((i as f32 - 0.5) * 0.002).sin() * 3.0;
            let y = aa.tanh(x);
            assert!(y.abs() <= 1.0);
            // The first sample has no previous input, so it's plain tanh(x)
            let expected = if i == 1 { x.tanh() } else { x_mid.tanh() };
            assert!((y - expected).abs() < 1e-3, "i = {i}");
        }
        let mut aa = Adaa::default();
        assert!([5.0, -5.0, 0.2, 40.0]
            .iter()
            .all(|&x| aa.hard_clip(x, 0.5).abs() <= 0.5 + 1e-6));
    }

    #[test]
    fn ln_cosh_lookup_stays_within_one_micro_volt() {
        init_ln_cosh();
        let exact = |x: f64| {
            let a = x.abs();
            a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2
        };
        for i in -20_000..=20_000 {
            let x = i as f64 / 1000.0;
            let error = (ln_cosh(x) - exact(x)).abs();
            assert!(error < 1e-8, "x={x}: {error}");
        }
    }

    #[test]
    fn adaa_tanh_lookup_matches_the_exact_difference() {
        init_ln_cosh();
        let exact = |x: f64| {
            let a = x.abs();
            a + (-2.0 * a).exp().ln_1p() - std::f64::consts::LN_2
        };
        let mut max = 0.0f64;
        for i in 0..20_000 {
            let x = (i as f64 / 1000.0) as f32;
            let x = x as f64;
            for dx in [1e-4, 2e-4, 1e-3, 1e-2] {
                let x1 = ((x - dx) as f32) as f64;
                let dx = x - x1;
                let mut aa = Adaa {
                    x1: Some(x1),
                    f1: exact(x1),
                };
                let y = aa.tanh(x as f32) as f64;
                let expected = (exact(x) - exact(x1)) / dx;
                max = max.max((y - expected).abs());
            }
        }
        assert!(max < 1e-7, "max error {max}");
    }

    /// Steady-state gain of a sine in dB.
    fn sine_gain_db(hz: f32, sr: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        let w = 2.0 * PI * hz / sr;
        let settle = sr as usize;
        for i in 0..settle {
            f((w * i as f32).sin() * 0.25);
        }
        let n = sr as usize;
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for i in 0..n {
            let phase = w * (settle + i) as f32;
            let y = f(phase.sin() * 0.25);
            a += y * phase.sin();
            b += y * phase.cos();
        }
        20.0 * ((a * a + b * b).sqrt() * 2.0 / n as f32 / 0.25).log10()
    }

    #[test]
    fn dc_blocker_leaves_bass_alone_at_any_sample_rate() {
        for sr in [44_100.0, 96_000.0, 192_000.0] {
            let mut d = DcBlocker::new(sr);
            let g = sine_gain_db(40.0, sr, |x| d.tick(x));
            assert!(g > -0.1, "40 Hz at {sr}: {g} dB");
            let mut d = DcBlocker::new(sr);
            let settled = (0..(sr as usize)).map(|_| d.tick(0.5)).last().unwrap();
            assert!(settled.abs() < 1e-3, "DC at {sr}: {settled}");
        }
    }

    #[test]
    fn oversampler_is_flat_in_band_and_rejects_images() {
        for (factor, sr) in [(4, 44_100.0), (2, 96_000.0), (1, 192_000.0)] {
            let mut os = Oversampler::new(factor);
            let g = sine_gain_db(18_000.0, sr, |x| {
                let up = os.up(x);
                os.down(up)
            });
            assert!(g.abs() < 0.01, "factor {factor}: {g} dB");
        }
        // A tone above the base Nyquist must not fold back into the audio band
        let w = 2.0 * std::f64::consts::PI * 30_000.0 / 192_000.0;
        let mut os = Oversampler::new(4);
        let mut peak = 0.0f32;
        for i in 0..96_000 {
            let phase = |k: usize| (w * (4 * i + k) as f64).sin() as f32;
            let y = os.down([phase(0), phase(1), phase(2), phase(3)]);
            if i > 4_800 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 3e-5, "image peak {peak}");
    }

    #[test]
    fn hermite_read_is_exact_on_samples_and_keeps_more_highs_than_linear() {
        let buf: Vec<f32> = (0..64).map(|i| (i as f32 * 2.0 * PI / 3.0).sin()).collect();
        assert!((read_hermite(&buf, 10.0) - buf[10]).abs() < 1e-5);
        // 16 kHz at 48 kHz, halfway between samples, where the sine peaks at 0.866 of its amplitude.
        // Linear interpolation reaches 0.433 here, Catmull-Rom 0.595
        let mid: f32 = (20..50)
            .map(|i| read_hermite(&buf, i as f32 + 0.5).abs())
            .fold(0.0, f32::max);
        assert!(mid > 0.59, "{mid}");
    }

    #[test]
    fn hermite_wrap_matches_the_modulo_reference() {
        let n = 32;
        let buf: Vec<f32> = (0..n).map(|i| i as f32 * 0.25 - 2.0).collect();
        let reference = |pos: f32| {
            let i = pos.floor() as usize % n;
            let t = pos - pos.floor();
            let (xm, x0) = (buf[(i + n - 1) % n], buf[i]);
            let (x1, x2) = (buf[(i + 1) % n], buf[(i + 2) % n]);
            let c1 = 0.5 * (x1 - xm);
            let c2 = xm - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
            let c3 = 0.5 * (x2 - xm) + 1.5 * (x0 - x1);
            x0 + t * (c1 + t * (c2 + t * c3))
        };
        for k in 0..n * 10 {
            let pos = k as f32 * 0.1;
            assert!((read_hermite(&buf, pos) - reference(pos)).abs() < 1e-6, "{pos}");
        }
    }

    #[test]
    fn delay_line_read_matches_the_modulo_reference() {
        let mut line = DelayLine::new(576);
        for i in 0..2000 {
            line.write((i as f32 * 0.013).sin());
            for delay in [2.0, 10.0, 95.999, 96.0, 96.0001, 96.001, 200.0, 500.0] {
                let n = line.buf.len() as f32;
                let pos = (line.write as f32 - delay).rem_euclid(n);
                let expected = read_hermite(&line.buf, pos);
                let actual = line.read(delay);
                assert!((actual - expected).abs() < 1e-6, "{i} {delay}: {actual} {expected}");
            }
        }
    }

    #[test]
    fn ramp_reports_the_end_of_a_fade_out_once() {
        let mut r = Ramp::new(1000.0, 2.0);
        assert!(!r.ended());
        r.next(true);
        r.next(true);
        assert!(!r.ended());
        let ends: Vec<bool> = (0..4)
            .map(|_| {
                r.next(false);
                r.ended()
            })
            .collect();
        assert_eq!(ends, [false, true, false, false]);
    }

    #[test]
    fn reset_silences_every_module_that_holds_audio() {
        let sr = 48_000.0;
        let mut slap = Slap::new(sr);
        let mut gated = GatedReverb::new(sr);
        let mut shimmer = Shimmer::new(sr);
        let mut doubler = Doubler::new(sr);
        for i in 0..24_000 {
            let v = (i as f32 * 0.05).sin();
            slap.process(&mut [v; 2], 110.0, 0.5, 4000.0, 0.5, sr);
            gated.process(&mut [v; 2], 0.9, 0.03, 12_000, 0.5, sr);
            shimmer.process(&mut [v; 2], 0.7, 0.5, 0.5);
            doubler.process(&mut [v; 2], 18.0, 1.5, 1.0, 0.5, sr);
        }
        slap.reset();
        gated.reset();
        shimmer.reset();
        doubler.reset();
        for _ in 0..24_000 {
            let mut f = [[0.0; 2]; 4];
            slap.process(&mut f[0], 110.0, 0.5, 4000.0, 0.5, sr);
            gated.process(&mut f[1], 0.9, 0.03, 12_000, 0.5, sr);
            shimmer.process(&mut f[2], 0.7, 0.5, 0.5);
            doubler.process(&mut f[3], 18.0, 1.5, 1.0, 0.5, sr);
            assert!(f.iter().flatten().all(|x| *x == 0.0), "{f:?}");
        }
    }

    /// RT60 of a burst at `hz`, from the -5 to -25 dB slope of 50 ms energy windows.
    fn rt60_seconds(sr: f32, hz: f32, decay: f32, damp: f32) -> f32 {
        let mut r = ReverbCore::new(sr, 0, damp);
        let w = 2.0 * PI * hz / sr;
        let (burst, win) = ((sr * 0.1) as usize, (sr * 0.05) as usize);
        let mut env = vec![];
        let mut acc = 0.0f32;
        for i in 0..(sr * 3.0) as usize {
            let x = if i < burst {
                (w * i as f32).sin() * 0.05
            } else {
                0.0
            };
            let y = r.tick(x, decay);
            acc += y * y;
            if (i + 1) % win == 0 {
                env.push(10.0 * (acc / win as f32).max(1e-20).log10());
                acc = 0.0;
            }
        }
        let peak = env.iter().cloned().fold(f32::MIN, f32::max);
        let first_below = |db: f32| env.iter().position(|e| *e < peak - db).unwrap_or(env.len());
        (first_below(25.0) - first_below(5.0)) as f32 * 0.05 * 3.0
    }

    #[test]
    fn reverb_high_end_decays_the_same_at_any_sample_rate() {
        let (low, high) = (
            rt60_seconds(44_100.0, 8000.0, 0.9, 0.2),
            rt60_seconds(192_000.0, 8000.0, 0.9, 0.2),
        );
        assert!((high / low - 1.0).abs() < 0.25, "RT60 {low} vs {high}");
    }

    #[test]
    fn reverb_tail_is_dense() {
        let sr = 48_000.0;
        let mut r = ReverbCore::new(sr, 0, 0.2);
        let ir: Vec<f32> = (0..24_000)
            .map(|i| r.tick(if i == 0 { 1.0 } else { 0.0 }, 0.9))
            .collect();
        // Normalized echo density (Abel & Huang): 1.0 is Gaussian noise, the old 4+2 network hit 0.28
        let seg = &ir[4_800..4_800 + 960];
        let sd = (seg.iter().map(|x| x * x).sum::<f32>() / seg.len() as f32).sqrt();
        let outside = seg.iter().filter(|x| x.abs() > sd).count() as f32 / seg.len() as f32;
        assert!(outside / 0.3173 > 0.5, "density {}", outside / 0.3173);
    }

    #[test]
    fn quarter_band_lowpass_passes_the_band_and_stops_above_a_quarter_of_sr() {
        let sr = 48_000.0;
        for (hz, lo, hi) in [
            (1000.0, -0.01, 0.01),
            (10_000.0, -0.01, 0.01),
            (13_500.0, -200.0, -90.0),
        ] {
            let mut lp = QuarterBandLowpass::default();
            let g = sine_gain_db(hz, sr, |x| lp.tick(x));
            assert!((lo..hi).contains(&g), "{hz} Hz: {g} dB");
        }
    }

    #[test]
    fn pitched_up_grains_do_not_fold_highs_back_down() {
        // +12 st reads at double speed: a 15 kHz input would come out at 48 - 30 = 18 kHz
        let sr = 48_000.0;
        let peak = |hz: f32| {
            let mut g = Granulizer::new(96_000);
            let w = 2.0 * PI * hz / sr;
            let mut peak = 0.0f32;
            for i in 0..48_000 {
                let mut f = [(w * (i % 48_000) as f32).sin() * 0.5; 2];
                g.process(&mut f, 3840, 20.0, 0.0, 2.0, 1.0, sr, true);
                if i > 24_000 {
                    peak = peak.max(f[0].abs());
                }
            }
            peak
        };
        let (alias, wanted) = (peak(15_000.0), peak(4_000.0));
        assert!(wanted > 0.1, "wanted tone {wanted}");
        assert!(
            alias < 0.01 * wanted,
            "folded alias {alias} against {wanted}"
        );
    }

    #[test]
    fn ramp_reaches_target_in_fade_time() {
        let mut r = Ramp::new(1000.0, 10.0);
        let v: Vec<f32> = (0..10).map(|_| r.next(true)).collect();
        assert_eq!(v[9], 1.0);
        assert!(v[4] > 0.4 && v[4] < 0.6);
        assert_eq!((0..10).map(|_| r.next(false)).last(), Some(0.0));
    }

    #[test]
    fn biquad_shapes_have_expected_dc_and_nyquist_gain() {
        let sr = 48_000.0;
        // DC gain of a filter = settled response to a constant input
        let settle = |mut f: Biquad, x: f32| (0..20_000).map(|_| f.tick(x)).last().unwrap();
        let nyquist = |mut f: Biquad| {
            (0..20_000)
                .map(|i| f.tick(if i % 2 == 0 { 1.0 } else { -1.0 }))
                .skip(19_000)
                .fold(0.0f32, |m, y| m.max(y.abs()))
        };
        let make = |kind, freq| {
            let mut f = Biquad::default();
            f.set(kind, freq, 0.707, sr);
            f
        };
        assert!((settle(make(BiquadKind::Lowpass, 1000.0), 1.0) - 1.0).abs() < 1e-3);
        assert!(nyquist(make(BiquadKind::Lowpass, 1000.0)) < 1e-3);
        assert!(settle(make(BiquadKind::Highpass, 1000.0), 1.0).abs() < 1e-3);
        let low_shelf_dc = settle(make(BiquadKind::LowShelf(12.0), 200.0), 1.0);
        assert!(
            (low_shelf_dc - 10f32.powf(12.0 / 20.0)).abs() < 0.02,
            "{low_shelf_dc}"
        );
        let high_shelf_ny = nyquist(make(BiquadKind::HighShelf(-12.0), 3000.0));
        assert!(
            (high_shelf_ny - 10f32.powf(-12.0 / 20.0)).abs() < 0.02,
            "{high_shelf_ny}"
        );
        assert!((settle(make(BiquadKind::HighShelf(-12.0), 3000.0), 1.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn gated_reverb_closes_after_hold() {
        let sr = 48_000.0;
        let mut g = GatedReverb::new(sr);
        let hold = 4_800;
        let (mut held_peak, mut tail_peak) = (0.0f32, 0.0f32);
        for i in 0..48_000 {
            let mut f = [if i < 2_400 { 0.8 } else { 0.0 }; 2];
            g.process(&mut f, 1.0, 0.05, hold, 1.0, sr);
            // Input stops at 2400; the envelope needs ~110 ms to fall below threshold, then hold
            if (2_400..2_400 + hold).contains(&i) {
                held_peak = held_peak.max(f[0].abs());
            }
            if i > 24_000 {
                tail_peak = tail_peak.max(f[0].abs());
            }
        }
        assert!(
            held_peak > 0.05,
            "reverb should ring while the gate is held: {held_peak}"
        );
        assert!(tail_peak < 1e-3, "tail peak = {tail_peak}");
    }

    #[test]
    fn granulizer_is_silent_on_silence_and_bounded_on_signal() {
        let sr = 48_000.0;
        let mut g = Granulizer::new(96_000);
        for i in 0..48_000 {
            let mut f = if i < 24_000 {
                [0.0; 2]
            } else {
                [(i as f32 * 0.05).sin(); 2]
            };
            g.process(&mut f, 2400, 30.0, 4800.0, 1.5, 1.0, sr, true);
            if i < 24_000 {
                assert_eq!(f, [0.0; 2]);
            }
            assert!(f.iter().all(|x| x.is_finite() && x.abs() < 4.0));
        }
    }

    #[test]
    fn shimmer_tail_dies_away_at_full_shimmer() {
        for decay in [0.0, 0.7, 1.0] {
            let mut s = Shimmer::new(48_000.0);
            let mut rng = Rng(0x1234_5678);
            let (mut early, mut late) = (0.0f64, 0.0f64);
            for i in 0..48_000 * 12 {
                let mut f = if i < 48_000 {
                    [rng.next() - 0.5, rng.next() - 0.5]
                } else {
                    [0.0; 2]
                };
                s.process(&mut f, decay, 1.0, 1.0);
                let power = (f[0] * f[0] + f[1] * f[1]) as f64;
                match i / 48_000 {
                    3 => early += power,
                    11 => late += power,
                    _ => {}
                }
            }
            // The unscaled loop held or grew its level here instead of losing it
            let drop_db = 10.0 * (early / late.max(1e-30)).log10();
            assert!(
                drop_db > 6.0,
                "decay {decay}: tail fell only {drop_db} dB in 8 s"
            );
        }
    }

    #[test]
    fn granulizer_wet_is_about_as_loud_as_the_dry_signal() {
        let sr = 48_000.0;
        let mut g = Granulizer::new(96_000);
        let mut rng = Rng(0x1234_5678);
        let (mut dry, mut wet) = (0.0f64, 0.0f64);
        for i in 0..144_000 {
            let x = [rng.next() - 0.5, rng.next() - 0.5];
            let mut f = x;
            g.process(&mut f, 3840, 15.0, 4800.0, 1.0, 1.0, sr, true);
            if i > 48_000 {
                dry += (x[0] * x[0]) as f64;
                wet += (f[0] * f[0]) as f64;
            }
        }
        let db = 10.0 * (wet / dry).log10();
        assert!(db.abs() < 1.5, "wet is {db} dB against dry");
    }

    #[test]
    fn shimmer_stays_bounded_at_max_settings() {
        let mut s = Shimmer::new(48_000.0);
        let mut peak = 0.0f32;
        for i in 0..240_000 {
            let mut f = [if i < 48_000 { 1.0 } else { 0.0 }; 2];
            s.process(&mut f, 1.0, 1.0, 1.0);
            peak = peak.max(f[0].abs()).max(f[1].abs());
            assert!(f.iter().all(|x| x.is_finite()));
        }
        assert!(peak < 20.0, "peak = {peak}");
    }
}
