//! Rössler (1976): `x' = −y − z`, `y' = x + ay`, `z' = b + z(x − c)`,
//! with `a = b = 0.2` fixed and `c` the control coefficient.

use super::{Field, State};

pub const A: f64 = 0.2;
pub const B: f64 = 0.2;
/// The classical value of `c`.
pub const C_CANONICAL: f64 = 5.7;

pub struct Rossler;

impl Field for Rossler {
    #[inline(always)]
    fn eval(s: &State, c: f64) -> State {
        let [x, y, z] = *s;
        [-y - z, x + A * y, B + z * (x - c)]
    }
}
