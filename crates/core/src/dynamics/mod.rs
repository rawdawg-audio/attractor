//! The three autonomous vector fields (TDD §3) and their fixed constants.
//!
//! Each model is a small implementation of [`Field`]; [`Model`] is the closed
//! set the instrument offers. There is no periodic wrap, no clipping inside a
//! field and no random forcing: what is integrated is exactly the system in
//! the table of TDD §3.

pub mod lorenz;
pub mod rossler;
pub mod thomas;

/// A point of the three-dimensional state space, `(x, y, z)`.
pub type State = [f64; 3];

/// A vector field `s' = F(s, c)` with one control coefficient.
pub trait Field {
    /// The derivative at `s` for coefficient `c`.
    fn eval(s: &State, c: f64) -> State;
}

/// The dynamical system a voice integrates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Model {
    Lorenz = 0,
    Rossler = 1,
    Thomas = 2,
}

/// Number of models.
pub const MODELS: usize = 3;

impl Model {
    pub const ALL: [Model; MODELS] = [Model::Lorenz, Model::Rossler, Model::Thomas];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The model for a validated plain parameter value (0, 1 or 2; rounded
    /// and clamped, so any finite input is a model).
    #[inline]
    pub fn from_plain(plain: f64) -> Model {
        if plain < 0.5 {
            Model::Lorenz
        } else if plain < 1.5 {
            Model::Rossler
        } else {
            Model::Thomas
        }
    }

    /// Name shown to users.
    pub const fn name(self) -> &'static str {
        match self {
            Model::Lorenz => "Lorenz",
            Model::Rossler => "Rössler",
            Model::Thomas => "Thomas",
        }
    }

    /// Symbol of the coefficient the Dynamics control moves.
    pub const fn coefficient_symbol(self) -> &'static str {
        match self {
            Model::Lorenz => "ρ",
            Model::Rossler => "c",
            Model::Thomas => "b",
        }
    }

    /// The coefficient for the Dynamics control `u` in `0..=1` (clamped):
    /// Lorenz `ρ = 20 + 20u`, Rössler `c = 2.5 + 3.5u`, Thomas `b = 0.30 - 0.12u`.
    #[inline]
    pub fn coefficient(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Model::Lorenz => 20.0 + 20.0 * u,
            Model::Rossler => 2.5 + 3.5 * u,
            Model::Thomas => 0.30 - 0.12 * u,
        }
    }

    /// The classical coefficient: `ρ = 28`, `c = 5.7`, `b = 0.208186`.
    pub const fn canonical_coefficient(self) -> f64 {
        match self {
            Model::Lorenz => lorenz::RHO_CANONICAL,
            Model::Rossler => rossler::C_CANONICAL,
            Model::Thomas => thomas::B_CANONICAL,
        }
    }

    /// The Dynamics value that maps to the canonical coefficient.
    pub fn canonical_u(self) -> f64 {
        match self {
            Model::Lorenz => 0.4,
            Model::Rossler => 3.2 / 3.5,
            Model::Thomas => (0.30 - 0.208186) / 0.12,
        }
    }

    /// Reference traversal scale `P` in model-time units per cycle of the
    /// note frequency (TDD §3.1). A nominal scale, not a measured period.
    pub const fn time_scale(self) -> f64 {
        match self {
            Model::Lorenz => 0.8,
            Model::Rossler => 6.0,
            Model::Thomas => 10.0,
        }
    }

    /// Largest RK4 step the engine takes for this model.
    pub const fn h_max(self) -> f64 {
        match self {
            Model::Lorenz => 0.01,
            Model::Rossler => 0.025,
            Model::Thomas => 0.04,
        }
    }

    /// Start of the warm-up run that fills the warm-state table (TDD §3.2).
    pub const fn warm_start(self) -> State {
        match self {
            Model::Lorenz => [1.0, 1.0, 1.0],
            Model::Rossler => [1.0, 0.0, 0.0],
            Model::Thomas => [1.0, 0.0, 0.0],
        }
    }

    /// The derivative at `s` for coefficient `c`. For inspection and tests;
    /// the integrator is specialized per model and does not dispatch here.
    pub fn derivative(self, s: &State, c: f64) -> State {
        match self {
            Model::Lorenz => lorenz::Lorenz::eval(s, c),
            Model::Rossler => rossler::Rossler::eval(s, c),
            Model::Thomas => thomas::Thomas::eval(s, c),
        }
    }
}

/// How a voice turns the trajectory into sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Mode {
    /// The projected coordinates are the signal.
    Orbit = 0,
    /// A MIDI-tuned sine carrier, phase-modulated and reshaped by the coordinates.
    Tuned = 1,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Orbit, Mode::Tuned];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The mode for a validated plain parameter value (0 or 1).
    #[inline]
    pub fn from_plain(plain: f64) -> Mode {
        if plain < 0.5 {
            Mode::Orbit
        } else {
            Mode::Tuned
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Mode::Orbit => "Orbit",
            Mode::Tuned => "Tuned",
        }
    }

    /// Flow speed relative to Orbit: Tuned runs the system at 1/16.
    #[inline]
    pub const fn speed_scale(self) -> f64 {
        match self {
            Mode::Orbit => 1.0,
            Mode::Tuned => 1.0 / 16.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coefficient_ranges_and_canonical_points() {
        assert_eq!(Model::Lorenz.coefficient(0.0), 20.0);
        assert_eq!(Model::Lorenz.coefficient(1.0), 40.0);
        assert_eq!(Model::Rossler.coefficient(0.0), 2.5);
        assert_eq!(Model::Rossler.coefficient(1.0), 6.0);
        assert_eq!(Model::Thomas.coefficient(0.0), 0.30);
        assert!((Model::Thomas.coefficient(1.0) - 0.18).abs() < 1e-15);
        for m in Model::ALL {
            let c = m.coefficient(m.canonical_u());
            assert!((c - m.canonical_coefficient()).abs() <= 1e-14, "{m:?}: {c}");
            // Out-of-range and non-finite controls cannot leave the range.
            assert_eq!(m.coefficient(-3.0), m.coefficient(0.0));
            assert_eq!(m.coefficient(7.0), m.coefficient(1.0));
        }
        assert_eq!(Model::Lorenz.coefficient(0.4), 28.0);
    }

    #[test]
    fn plain_values_select_models_and_modes() {
        for (i, m) in Model::ALL.iter().enumerate() {
            assert_eq!(Model::from_plain(i as f64), *m);
            assert_eq!(m.index(), i);
        }
        assert_eq!(Model::from_plain(-1.0), Model::Lorenz);
        assert_eq!(Model::from_plain(9.0), Model::Thomas);
        assert_eq!(Mode::from_plain(0.0), Mode::Orbit);
        assert_eq!(Mode::from_plain(1.0), Mode::Tuned);
        assert_eq!(Mode::Tuned.speed_scale(), 0.0625);
    }
}
