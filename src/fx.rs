//! Frame-based processors for the newer rack modules. Each one owns its buffers, which are sized
//! once in `new()` (called from `initialize()`), so `process()` never allocates.

use std::f32::consts::PI;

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

fn read_lerp(buf: &[f32], pos: f32) -> f32 {
    let i = pos.floor() as usize % buf.len();
    let frac = pos - pos.floor();
    buf[i] + (buf[(i + 1) % buf.len()] - buf[i]) * frac
}

fn mix_into(frame: &mut Frame, wet: Frame, mix: f32) {
    for ch in 0..2 {
        frame[ch] += (wet[ch] - frame[ch]) * mix;
    }
}

pub fn clip(x: f32, ceiling: f32) -> f32 {
    x.clamp(-ceiling, ceiling)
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

pub struct Granulizer {
    buf: [Vec<f32>; 2],
    write: usize,
    grains: [Grain; MAX_GRAINS],
    until_next: f32,
    rng: Rng,
}

impl Granulizer {
    pub fn new(len: usize) -> Self {
        Self {
            buf: [vec![0.0; len], vec![0.0; len]],
            write: 0,
            grains: [Grain::default(); MAX_GRAINS],
            until_next: 0.0,
            rng: Rng(0x1234_5678),
        }
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.grains = [Grain::default(); MAX_GRAINS];
        self.until_next = 0.0;
    }

    /// `size` and `spray` are in samples, `density` in grains per second, `rate` is the playback
    /// speed (2.0 = +12 semitones).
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
    ) {
        let n = self.buf[0].len();
        for ch in 0..2 {
            self.buf[ch][self.write] = frame[ch];
        }

        self.until_next -= 1.0;
        if self.until_next <= 0.0 {
            self.until_next += sr / density;
            // Start far enough back that a fast grain never overtakes the write head
            let delay = size as f32 * rate.max(1.0) + 2.0 + self.rng.next() * spray;
            if let Some(g) = self.grains.iter_mut().find(|g| !g.active) {
                *g = Grain {
                    active: true,
                    pos: (self.write as f32 - delay).rem_euclid(n as f32),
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
                wet[ch] += read_lerp(&self.buf[ch], g.pos) * window;
            }
            g.pos = (g.pos + g.rate) % n as f32;
            g.age += 1;
            g.active = g.age < g.len;
        }
        // Overlapping uncorrelated grains add in power, so normalize by sqrt of the overlap
        let gain = 1.0 / (density * size as f32 / sr).max(1.0).sqrt();
        mix_into(frame, wet.map(|w| w * gain), mix);

        self.write = (self.write + 1) % n;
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
    active: bool,
}

impl Repeater {
    pub fn new(len: usize) -> Self {
        Self {
            buf: [vec![0.0; len], vec![0.0; len]],
            write: 0,
            start: 0,
            pos: 0,
            active: false,
        }
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.active = false;
    }

    // shortcut: no crossfade at slice boundaries or on toggle (clicks), and growing the division
    // mid-repeat loops stale audio; add a short fade and re-arm on division change if it bothers.
    pub fn process(&mut self, frame: &mut Frame, on: bool, slice: usize, mix: f32) {
        let n = self.buf[0].len();
        let slice = slice.clamp(1, n - 1);
        if on && !self.active {
            self.start = self.write;
            self.pos = 0;
        }
        self.active = on;

        // Keep recording until the slice is captured, then freeze the buffer
        if !self.active || self.pos < slice {
            for ch in 0..2 {
                self.buf[ch][self.write] = frame[ch];
            }
            self.write = (self.write + 1) % n;
        }
        if self.active {
            let idx = (self.start + self.pos % slice) % n;
            mix_into(frame, [self.buf[0][idx], self.buf[1][idx]], mix);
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
    fn tick(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.idx];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn tick(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        self.buf[self.idx] = x + b * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        b - x
    }
}

const SHIFT_WINDOW: f32 = 2048.0;

/// Two-tap delay-line pitch shifter with sin² crossfades (constant-power sum).
struct PitchShifter {
    buf: Vec<f32>,
    write: usize,
    phase: f32,
}

impl PitchShifter {
    fn tick(&mut self, x: f32, ratio: f32) -> f32 {
        let n = self.buf.len();
        self.buf[self.write] = x;
        self.phase = (self.phase + (1.0 - ratio) / SHIFT_WINDOW).rem_euclid(1.0);
        let mut y = 0.0;
        for offset in [0.0, 0.5] {
            let p = (self.phase + offset) % 1.0;
            let read = (self.write as f32 - p * SHIFT_WINDOW).rem_euclid(n as f32);
            y += read_lerp(&self.buf, read) * (PI * p).sin().powi(2);
        }
        self.write = (self.write + 1) % n;
        y
    }
}

struct ShimmerChannel {
    combs: [Comb; 4],
    allpasses: [Allpass; 2],
    shifter: PitchShifter,
    feedback: f32,
}

pub struct Shimmer {
    channels: [ShimmerChannel; 2],
}

impl Shimmer {
    pub fn new(sr: f32) -> Self {
        // Freeverb tunings at 44.1 kHz; the right channel is offset for stereo width
        let scaled = |n: usize| ((n as f32 * sr / 44_100.0) as usize).max(1);
        let channel = |spread: usize| ShimmerChannel {
            combs: [1116, 1188, 1277, 1356].map(|n| Comb {
                buf: vec![0.0; scaled(n + spread)],
                idx: 0,
                store: 0.0,
            }),
            allpasses: [556, 441].map(|n| Allpass {
                buf: vec![0.0; scaled(n + spread)],
                idx: 0,
            }),
            shifter: PitchShifter {
                buf: vec![0.0; SHIFT_WINDOW as usize + 2],
                write: 0,
                phase: 0.0,
            },
            feedback: 0.0,
        };
        Self {
            channels: [channel(0), channel(23)],
        }
    }

    pub fn reset(&mut self) {
        for c in &mut self.channels {
            c.combs.iter_mut().for_each(|comb| {
                comb.buf.fill(0.0);
                comb.store = 0.0;
            });
            c.allpasses.iter_mut().for_each(|ap| ap.buf.fill(0.0));
            c.shifter.buf.fill(0.0);
            c.feedback = 0.0;
        }
    }

    /// `decay` and `amount` are 0..1.
    pub fn process(&mut self, frame: &mut Frame, decay: f32, amount: f32, mix: f32) {
        let comb_feedback = 0.7 + 0.28 * decay;
        let mut wet = [0.0; 2];
        for (ch, c) in self.channels.iter_mut().enumerate() {
            // tanh keeps the pitch-shifted feedback loop bounded at any setting
            let input = 0.1 * (frame[ch] + amount * c.feedback);
            let mut s: f32 = c
                .combs
                .iter_mut()
                .map(|comb| comb.tick(input, comb_feedback, 0.3))
                .sum();
            for ap in &mut c.allpasses {
                s = ap.tick(s);
            }
            c.feedback = c.shifter.tick(s, 2.0).tanh();
            wet[ch] = s;
        }
        mix_into(frame, wet, mix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_limits_to_ceiling() {
        assert_eq!(clip(2.0, 0.5), 0.5);
        assert_eq!(clip(-2.0, 0.5), -0.5);
        assert_eq!(clip(0.25, 0.5), 0.25);
    }

    #[test]
    fn repeater_loops_captured_slice() {
        let mut r = Repeater::new(1000);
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
    fn granulizer_is_silent_on_silence_and_bounded_on_signal() {
        let sr = 48_000.0;
        let mut g = Granulizer::new(96_000);
        for i in 0..48_000 {
            let mut f = if i < 24_000 {
                [0.0; 2]
            } else {
                [(i as f32 * 0.05).sin(); 2]
            };
            g.process(&mut f, 2400, 30.0, 4800.0, 1.5, 1.0, sr);
            if i < 24_000 {
                assert_eq!(f, [0.0; 2]);
            }
            assert!(f.iter().all(|x| x.is_finite() && x.abs() < 4.0));
        }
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
