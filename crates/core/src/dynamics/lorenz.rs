//! Lorenz (1963): `x' = σ(y − x)`, `y' = x(ρ − z) − y`, `z' = xy − βz`,
//! with `σ = 10`, `β = 8/3` fixed and `ρ` the control coefficient.

use super::{Field, State};

pub const SIGMA: f64 = 10.0;
pub const BETA: f64 = 8.0 / 3.0;
/// The classical value of `ρ`.
pub const RHO_CANONICAL: f64 = 28.0;

pub struct Lorenz;

impl Field for Lorenz {
    #[inline(always)]
    fn eval(s: &State, rho: f64) -> State {
        let [x, y, z] = *s;
        [SIGMA * (y - x), x * (rho - z) - y, x * y - BETA * z]
    }
}
