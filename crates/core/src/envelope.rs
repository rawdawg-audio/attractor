//! The amplitude envelope and the control smoother (TDD §5).
//!
//! The envelope runs at the internal rate. With `N = max(1, round(ms · f_i
//! / 1000))` latched when a stage is entered (a running stage never changes
//! its duration) and `S` the *current* smoothed sustain level:
//!
//! | Stage | Sample `k` of the stage | Ends |
//! |---|---|---|
//! | Attack | `k / N_a`, `k = 0 … N_a−1` (starts at exactly 0) | after `N_a` samples |
//! | Decay | `1 + (S − 1)·k / N_d`, `k = 0 … N_d−1` (starts at exactly 1, heads for wherever `S` is now) | after `N_d` samples |
//! | Sustain | `S` | at release |
//! | Release | `A0·(1 − k / N_r)`, `k = 0 … N_r`; `A0` is the value the envelope had for that sample anyway | after the exact 0 at `k = N_r` |
//!
//! Every handoff is continuous. A release always ends, in `N_r + 1` samples.

/// Envelope stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// Internal samples of a stage that lasts `ms` milliseconds: `max(1, round(ms · rate / 1000))`.
#[inline]
pub fn stage_samples(ms: f64, internal_rate: f64) -> u32 {
    let n = (ms * internal_rate / 1000.0).round();
    if n >= 1.0 {
        n.min(u32::MAX as f64) as u32
    } else {
        1
    }
}

/// Differences below this are closed in one step, so smoothing ends at the
/// exact target instead of creeping towards it through subnormal numbers.
pub const SNAP: f64 = 1.0e-9;

/// One-pole coefficient for a time constant of `ms` milliseconds at
/// `internal_rate`: a control moves by `1 − exp(−1/(τ·f_i))` of the
/// remaining distance per internal sample.
#[inline]
pub fn smooth_coefficient(ms: f64, internal_rate: f64) -> f64 {
    1.0 - (-1.0 / (ms / 1000.0 * internal_rate)).exp()
}

/// One smoothing step of `value` towards `target` with coefficient `k`.
#[inline(always)]
pub fn smooth_step(value: f64, target: f64, k: f64) -> f64 {
    let d = target - value;
    if d.abs() <= SNAP {
        target
    } else {
        value + k * d
    }
}

/// One voice's ADSR.
#[derive(Clone, Copy, Debug)]
pub struct Adsr {
    stage: Stage,
    /// Sample index inside the stage.
    pos: u32,
    /// Stage length in samples.
    len: u32,
    /// Value the release started from.
    from: f64,
}

impl Default for Adsr {
    fn default() -> Self {
        Adsr { stage: Stage::Idle, pos: 0, len: 1, from: 0.0 }
    }
}

impl Adsr {
    #[inline]
    pub fn stage(&self) -> Stage {
        self.stage
    }

    #[inline]
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    /// Starts the attack from exactly 0.
    pub fn note_on(&mut self, attack_samples: u32) {
        *self = Adsr { stage: Stage::Attack, pos: 0, len: attack_samples.max(1), from: 0.0 };
    }

    /// The value the next [`next`](Self::next) call returns for sustain
    /// level `sustain`, without advancing.
    #[inline(always)]
    pub fn peek(&self, sustain: f64) -> f64 {
        match self.stage {
            Stage::Idle => 0.0,
            Stage::Attack => self.pos as f64 / self.len as f64,
            Stage::Decay => 1.0 + (sustain - 1.0) * (self.pos as f64 / self.len as f64),
            Stage::Sustain => sustain,
            Stage::Release => {
                if self.pos >= self.len {
                    0.0
                } else {
                    self.from * (1.0 - self.pos as f64 / self.len as f64)
                }
            }
        }
    }

    /// Starts the release from the current value. No-op when idle or
    /// already releasing. A release from exactly 0 ends at once.
    pub fn release(&mut self, release_samples: u32, sustain: f64) {
        if matches!(self.stage, Stage::Idle | Stage::Release) {
            return;
        }
        let from = self.peek(sustain);
        if from <= 0.0 {
            self.stage = Stage::Idle;
            return;
        }
        *self = Adsr { stage: Stage::Release, pos: 0, len: release_samples.max(1), from };
    }

    /// Stops at once (the caller handles the de-click).
    pub fn kill(&mut self) {
        self.stage = Stage::Idle;
    }

    /// The envelope value for the current sample; advances by one sample.
    /// `decay_samples` is read when the decay is entered.
    #[inline(always)]
    pub fn next(&mut self, sustain: f64, decay_samples: u32) -> f64 {
        let value = self.peek(sustain);
        match self.stage {
            Stage::Idle | Stage::Sustain => {}
            Stage::Attack => {
                self.pos += 1;
                if self.pos >= self.len {
                    self.stage = Stage::Decay;
                    self.pos = 0;
                    self.len = decay_samples.max(1);
                }
            }
            Stage::Decay => {
                self.pos += 1;
                if self.pos >= self.len {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Release => {
                if self.pos >= self.len {
                    self.stage = Stage::Idle;
                } else {
                    self.pos += 1;
                }
            }
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_lengths_round_and_never_reach_zero() {
        assert_eq!(stage_samples(20.0, 96_000.0), 1920);
        assert_eq!(stage_samples(2.0, 88_200.0), 176);
        assert_eq!(stage_samples(0.0, 96_000.0), 1);
        assert_eq!(stage_samples(1.0e-9, 96_000.0), 1);
        assert_eq!(stage_samples(20_000.0, 384_000.0), 7_680_000);
        assert_eq!(stage_samples(f64::NAN, 96_000.0), 1);
    }

    #[test]
    fn exact_endpoints_of_every_stage() {
        let mut e = Adsr::default();
        assert!(e.is_idle());
        assert_eq!(e.next(0.5, 4), 0.0);
        e.note_on(4);
        let got: Vec<f64> = (0..12).map(|_| e.next(0.5, 4)).collect();
        assert_eq!(got, vec![0.0, 0.25, 0.5, 0.75, 1.0, 0.875, 0.75, 0.625, 0.5, 0.5, 0.5, 0.5]);
        assert_eq!(e.stage(), Stage::Sustain);
        e.release(4, 0.5);
        assert_eq!(e.stage(), Stage::Release);
        let got: Vec<f64> = (0..6).map(|_| e.next(0.5, 4)).collect();
        assert_eq!(got, vec![0.5, 0.375, 0.25, 0.125, 0.0, 0.0]);
        assert!(e.is_idle(), "the exact zero is the release's last sample");
    }

    #[test]
    fn sustain_moves_the_decay_target_and_the_sustain_level_continuously() {
        let mut e = Adsr::default();
        e.note_on(1);
        assert_eq!(e.next(0.5, 4), 0.0);
        assert_eq!(e.stage(), Stage::Decay);
        assert_eq!(e.next(0.5, 4), 1.0);
        // Half way through the decay the target moves: the value heads for the new level by the elapsed fraction.
        assert_eq!(e.next(0.5, 99), 0.875, "a decay that is running keeps its length");
        assert_eq!(e.next(0.0, 99), 0.5);
        assert_eq!(e.next(0.0, 99), 0.25);
        assert_eq!(e.stage(), Stage::Sustain);
        assert_eq!(e.next(0.0, 99), 0.0);
        assert_eq!(e.next(0.3, 99), 0.3, "sustain follows the level");
        assert!(!e.is_idle(), "a sustain at zero is still a held note");
    }

    #[test]
    fn release_starts_from_the_current_value_in_any_stage_and_always_ends() {
        // During the attack.
        let mut e = Adsr::default();
        e.note_on(8);
        for _ in 0..4 {
            e.next(0.5, 4);
        }
        e.release(4, 0.5);
        let got: Vec<f64> = (0..6).map(|_| e.next(0.5, 4)).collect();
        assert_eq!(got, vec![0.5, 0.375, 0.25, 0.125, 0.0, 0.0]);
        assert!(e.is_idle());
        // A release from exactly zero (first attack sample, or sustain 0) ends at once.
        let mut e = Adsr::default();
        e.note_on(8);
        e.release(1000, 0.5);
        assert!(e.is_idle());
        // Releasing twice does not restart the fade; releasing nothing does nothing.
        let mut e = Adsr::default();
        e.note_on(1);
        e.next(1.0, 1);
        e.next(1.0, 1);
        e.release(4, 1.0);
        e.next(1.0, 1);
        e.release(400, 1.0);
        let got: Vec<f64> = (0..4).map(|_| e.next(1.0, 1)).collect();
        assert_eq!(got, vec![0.75, 0.5, 0.25, 0.0]);
        // The longest release ends after exactly N + 1 samples.
        let n = stage_samples(20_000.0, 64_000.0);
        let mut e = Adsr::default();
        e.note_on(1);
        e.next(1.0, 1);
        e.next(1.0, 1);
        e.release(n, 1.0);
        let mut count = 0u32;
        while !e.is_idle() {
            e.next(1.0, 1);
            count += 1;
        }
        assert_eq!(count, n + 1);
    }

    #[test]
    fn smoother_reaches_the_exact_target() {
        let k = smooth_coefficient(20.0, 96_000.0);
        assert!((k - (1.0 - (-1.0f64 / 1920.0).exp())).abs() < 1e-18);
        let mut v = 0.0;
        // One time constant covers 1 − 1/e of the distance.
        for _ in 0..1920 {
            v = smooth_step(v, 1.0, k);
        }
        assert!((v - (1.0 - (-1.0f64).exp())).abs() < 1e-9, "{v}");
        for _ in 0..200_000 {
            v = smooth_step(v, 1.0, k);
        }
        assert_eq!(v, 1.0);
        assert_eq!(smooth_step(0.5, 0.5 + 0.5e-9, k), 0.5 + 0.5e-9);
    }
}
