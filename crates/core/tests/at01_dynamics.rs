//! AT-01 — the dynamics engine against an independent oracle.
//!
//! Fixture values come from `scripts/at01_reference.py` (60-digit decimal
//! arithmetic, its own sine) or are worked out by hand in the comments. The
//! reference flow is the oracle in `common` (a different Runge–Kutta
//! tableau, Richardson-extrapolated). Chaotic systems are only compared
//! over short horizons; long runs are checked for invariants.

// Reference values are kept as the 17 significant digits the reference script prints.
#![allow(clippy::excessive_precision)]

mod common;

use at_core::dynamics::lorenz::Lorenz;
use at_core::dynamics::rossler::Rossler;
use at_core::dynamics::thomas::Thomas;
use at_core::dynamics::{Field, Model, State};
use at_core::integrator::{admitted, advance, euler_step, integrate, rk4_step, StepPlan, FAULT_ENVELOPE};
use at_core::seed::{WarmTables, WARM_SPACING_STEPS, WARM_STATES, WARM_STEP};
use common::{normalized_error, reference_flow, CANONICAL, H_MAX, STARTS};

fn close(got: &State, want: &State, tolerance: f64, what: &str) {
    for i in 0..3 {
        let scale = want[i].abs().max(1.0);
        assert!((got[i] - want[i]).abs() <= tolerance * scale, "{what}: component {i}: {} vs {}", got[i], want[i]);
    }
}

/// One production step of each model.
fn step(model: Model, s: &State, c: f64, h: f64) -> State {
    match model {
        Model::Lorenz => rk4_step::<Lorenz>(s, c, h),
        Model::Rossler => rk4_step::<Rossler>(s, c, h),
        Model::Thomas => rk4_step::<Thomas>(s, c, h),
    }
    .expect("an admitted step")
}

/// Advances `duration` with production ticks of `per_tick` model time each
/// (the engine's own step planning), as a voice would.
fn production_flow(model: Model, s: &State, c: f64, duration: f64, per_tick: f64) -> State {
    let ticks = (duration / per_tick).round() as usize;
    let mut s = *s;
    for _ in 0..ticks {
        s = advance(model, &s, c, &StepPlan::new(model, per_tick)).expect("no fault");
    }
    s
}

#[test]
fn derivatives_match_hand_calculated_fixtures() {
    // Lorenz at (1, 1, 1), ρ = 28: x' = 10·(1 − 1) = 0; y' = 1·(28 − 1) − 1 = 26; z' = 1·1 − 8/3 = −5/3.
    close(&Lorenz::eval(&[1.0, 1.0, 1.0], 28.0), &[0.0, 26.0, -5.0 / 3.0], 1e-15, "lorenz (1,1,1)");
    // Lorenz at (−8.5, −3.25, 31.75), ρ = 35: x' = 10·5.25 = 52.5; y' = −8.5·3.25 + 3.25 = −24.375;
    // z' = 27.625 − 8/3·31.75 = −57.041666…
    close(&Lorenz::eval(&[-8.5, -3.25, 31.75], 35.0), &[52.5, -24.375, -57.041_666_666_666_664], 1e-15, "lorenz second point");
    // Rössler at (1, 0, 0), c = 5.7: x' = 0; y' = 1; z' = 0.2 + 0 = 0.2.
    close(&Rossler::eval(&[1.0, 0.0, 0.0], 5.7), &[0.0, 1.0, 0.2], 1e-15, "rossler (1,0,0)");
    // Rössler at (−4.5, 6.25, 0.125), c = 3.5: x' = −6.375; y' = −4.5 + 1.25 = −3.25; z' = 0.2 + 0.125·(−8) = −0.8.
    close(&Rossler::eval(&[-4.5, 6.25, 0.125], 3.5), &[-6.375, -3.25, -0.8], 1e-15, "rossler second point");
    // Thomas at (1, 0, 0), b = 0.208186: x' = sin 0 − b = −0.208186; y' = 0; z' = sin 1 = 0.8414709848078965.
    close(&Thomas::eval(&[1.0, 0.0, 0.0], 0.208186), &[-0.208186, 0.0, 0.841_470_984_807_896_5], 1e-15, "thomas (1,0,0)");
    // Thomas at (2.5, −1.75, 0.375), b = 0.25 (decimal reference).
    close(
        &Thomas::eval(&[2.5, -1.75, 0.375], 0.25),
        &[-1.608_985_946_873_936_9, 0.803_772_529_086_047_6, 0.504_722_144_103_956_5],
        1e-15,
        "thomas second point",
    );
    // The dispatching form is the same function.
    for (m, s, c) in [(Model::Lorenz, [1.0, 2.0, 3.0], 30.0), (Model::Rossler, [1.0, 2.0, 3.0], 4.0), (Model::Thomas, [1.0, 2.0, 3.0], 0.2)]
    {
        assert_eq!(m.derivative(&s, c), common::field(m.index(), &s, c), "{m:?} against the oracle's field");
    }
}

#[test]
fn every_term_of_every_field_matters() {
    // Each coordinate of each derivative responds to exactly the variables the equations name.
    let h = 1.0e-6;
    let depends = |m: Model, c: f64| -> [[bool; 3]; 3] {
        let s = [0.7, -1.3, 2.1];
        let base = m.derivative(&s, c);
        std::array::from_fn(|out| {
            std::array::from_fn(|var| {
                let mut t = s;
                t[var] += h;
                (m.derivative(&t, c)[out] - base[out]).abs() > 1e-12
            })
        })
    };
    assert_eq!(depends(Model::Lorenz, 28.0), [[true, true, false], [true, true, true], [true, true, true]]);
    assert_eq!(depends(Model::Rossler, 5.7), [[false, true, true], [true, true, false], [true, false, true]]);
    assert_eq!(depends(Model::Thomas, 0.2), [[true, true, false], [false, true, true], [true, false, true]]);
    // And each field responds to its coefficient.
    for m in Model::ALL {
        let s = [0.7, -1.3, 2.1];
        assert_ne!(m.derivative(&s, m.coefficient(0.2)), m.derivative(&s, m.coefficient(0.8)), "{m:?}");
    }
}

#[test]
fn rk4_steps_match_the_decimal_reference() {
    // (model, state, coefficient, one step at h_max, ten steps at h_max) from scripts/at01_reference.py.
    let fixtures: [(Model, State, f64, State, State); 6] = [
        (
            Model::Lorenz,
            [1.0, 1.0, 1.0],
            28.0,
            [1.012_567_191_073_611_2, 1.259_917_798_945_274_3, 0.984_890_971_791_605_3],
            [2.133_106_543_293_639, 4.471_410_647_871_953, 1.113_898_918_468_721_4],
        ),
        (
            Model::Lorenz,
            [-8.5, -3.25, 31.75],
            35.0,
            [-8.012_638_870_000_869, -3.507_399_906_866_067_5, 31.189_313_016_615_703],
            [-6.352_830_735_421_15, -6.675_504_050_337_818, 27.241_950_143_601_29],
        ),
        (
            Model::Rossler,
            [1.0, 0.0, 0.0],
            5.7,
            [0.999_626_874_101_949, 0.025_059_487_434_895_833, 0.004_717_406_458_517_603],
            [0.964_037_525_235_877, 0.253_292_010_557_704_84, 0.029_353_594_753_583_196],
        ),
        (
            Model::Rossler,
            [-4.5, 6.25, 0.125],
            3.5,
            [-4.658_105_143_680_94, 6.166_561_606_235_758, 0.106_664_909_008_224_4],
            [-5.959_539_649_898_528, 5.225_385_575_672_817, 0.033_743_266_563_108_207],
        ),
        (
            Model::Thomas,
            [1.0, 0.0, 0.0],
            0.208186,
            [0.991_716_044_259_715_5, 0.000_668_192_659_298_061_5, 0.033_429_256_767_234_58],
            [0.928_374_059_326_043_9, 0.062_041_192_819_750_7, 0.314_576_675_969_607_37],
        ),
        (
            Model::Thomas,
            [2.5, -1.75, 0.375],
            0.25,
            [2.435_853_373_105_647_5, -1.717_624_617_469_664_3, 0.396_097_065_801_014_3],
            [1.883_385_335_330_969_3, -1.400_421_792_695_453_6, 0.646_252_303_707_003_7],
        ),
    ];
    for (m, s, c, one, ten) in fixtures {
        let h = m.h_max();
        assert_eq!(h, H_MAX[m.index()], "{m:?}: h_max");
        let got = step(m, &s, c, h);
        close(&got, &one, 2e-15, &format!("{m:?} one step"));
        // The engine's tick with exactly h_max requested is that one step.
        assert_eq!(advance(m, &s, c, &StepPlan::new(m, h)).unwrap(), got);
        let mut t = s;
        for _ in 0..10 {
            t = step(m, &t, c, h);
        }
        close(&t, &ten, 2e-14, &format!("{m:?} ten steps"));
        // A capped tick is four steps of h_max.
        let four = advance(m, &s, c, &StepPlan::new(m, 100.0)).unwrap();
        let mut t = s;
        for _ in 0..4 {
            t = step(m, &t, c, h);
        }
        assert_eq!(four, t);
        // The independent transcription of the same formula agrees to rounding.
        close(&got, &common::rk4_classic(m.index(), &s, c, h), 4e-16, &format!("{m:?} against the oracle's RK4"));
    }
}

#[test]
fn the_oracle_itself_reproduces_the_decimal_reference_flow() {
    // t = 1 from the fixed starts, RK4 at h = 5e-4 in 40-digit decimals (scripts/at01_reference.py).
    let want: [State; 3] = [
        [-9.378_570_010_908_616, -8.357_033_788_671_53, 29.362_325_337_050_07],
        [0.479_960_370_556_569_15, 0.917_779_220_012_615, 0.039_209_576_212_390_906],
        [0.924_216_028_365_749, 0.336_907_783_106_190_07, 0.723_850_915_012_794_7],
    ];
    for m in 0..3 {
        let got = reference_flow(m, &STARTS[m], CANONICAL[m], 1.0);
        // The decimal run is itself fourth order at h = 5e-4: its own error is about 1e-11.
        assert!(normalized_error(&got, &want[m]) < 5e-10, "model {m}: {got:?}");
    }
}

/// The measured numerical envelope: over one model-time unit from every
/// warm state, at every tick size the engine can choose, the production
/// integrator stays within 1e-3 (normalized) of the reference flow.
#[test]
fn short_horizon_error_against_the_reference_is_inside_the_envelope() {
    let warm = WarmTables::generate().unwrap();
    println!("AT-01 normalized error after 1 model-time unit, max over 64 warm states");
    println!("{:<8} {:>10} {:>14} {:>14} {:>14}", "model", "coeff", "tick=h_max", "tick=2.5h_max", "tick=4h_max");
    for m in Model::ALL {
        for u in [0.0, 0.25, m.canonical_u(), 0.75, 1.0] {
            let c = m.coefficient(u);
            let mut worst = [0.0f64; 3];
            for s in warm.table(m).iter() {
                let reference = reference_flow(m.index(), s, c, 1.0);
                for (k, ticks_of) in [1.0, 2.5, 4.0].iter().enumerate() {
                    // A tick size that divides the horizon, at most `ticks_of · h_max`.
                    let ticks = (1.0 / (ticks_of * m.h_max())).ceil();
                    let got = production_flow(m, s, c, 1.0, 1.0 / ticks);
                    worst[k] = worst[k].max(normalized_error(&got, &reference));
                }
            }
            println!("{:<8} {:>10.6} {:>14.3e} {:>14.3e} {:>14.3e}", m.name(), c, worst[0], worst[1], worst[2]);
            for w in worst {
                assert!(w <= 1.0e-3, "{m:?} at coefficient {c}: normalized error {w:e}");
            }
        }
    }
}

#[test]
fn halving_the_step_divides_the_error_by_sixteen_and_euler_does_not() {
    let warm = WarmTables::generate().unwrap();
    for m in Model::ALL {
        let c = m.canonical_coefficient();
        let s = warm.state(m, 5);
        let horizon = 0.5;
        let reference = reference_flow(m.index(), &s, c, horizon);
        let error = |h: f64, euler: bool| -> f64 {
            let steps = (horizon / h).round() as usize;
            let mut t = s;
            for _ in 0..steps {
                t = if euler {
                    match m {
                        Model::Lorenz => euler_step::<Lorenz>(&t, c, h),
                        Model::Rossler => euler_step::<Rossler>(&t, c, h),
                        Model::Thomas => euler_step::<Thomas>(&t, c, h),
                    }
                    .unwrap()
                } else {
                    step(m, &t, c, h)
                };
            }
            normalized_error(&t, &reference)
        };
        // h_max is a binary fraction of the horizon for every model after scaling: use horizon/2^k.
        let hs: Vec<f64> = (0..5).map(|k| horizon / (16 << k) as f64).collect();
        let rk: Vec<f64> = hs.iter().map(|h| error(*h, false)).collect();
        let eu: Vec<f64> = hs.iter().map(|h| error(*h, true)).collect();
        let show = |v: &[f64]| v.iter().map(|e| format!("{e:.3e}")).collect::<Vec<_>>().join(" ");
        println!("{:<8} RK4 errors   {}\n         Euler errors {}", m.name(), show(&rk), show(&eu));
        for k in 0..hs.len() - 1 {
            if rk[k + 1] > 1e-12 {
                let ratio = rk[k] / rk[k + 1];
                assert!((10.0..=26.0).contains(&ratio), "{m:?}: RK4 ratio {ratio} at h = {}", hs[k]);
            }
            let ratio = eu[k] / eu[k + 1];
            assert!((1.5..=3.0).contains(&ratio), "{m:?}: Euler ratio {ratio} at h = {}", hs[k]);
        }
        assert!(rk[0] < eu[4], "{m:?}: RK4 at the coarsest step beats Euler at the finest");
        // Down to rounding: at the finest steps the error is at the level of the reference itself.
        assert!(error(horizon / 4096.0, false) < 1e-10, "{m:?}");
    }
}

#[test]
fn warm_tables_agree_with_the_reference_flow_between_entries() {
    let warm = WarmTables::generate().unwrap();
    let spacing = WARM_SPACING_STEPS as f64 * WARM_STEP;
    assert_eq!(spacing, 2.0);
    for m in Model::ALL {
        let table = warm.table(m);
        let c = CANONICAL[m.index()];
        assert_eq!(c, m.canonical_coefficient());
        let mut worst = 0.0f64;
        for k in 0..WARM_STATES - 1 {
            // Two model-time units from one entry lands on the next.
            let next = reference_flow(m.index(), &table[k], c, spacing);
            worst = worst.max(normalized_error(&table[k + 1], &next));
        }
        println!("{:<8} warm table: largest step-to-step error against the reference flow {worst:.3e}", m.name());
        // The table is RK4 at h = 0.005: over two units its own error is a few 1e-6 for Lorenz.
        assert!(worst < 2.0e-5, "{m:?}: {worst:e}");
        assert_eq!(m.warm_start(), STARTS[m.index()]);
    }
    // The first entries of the two weakly chaotic systems are reachable from
    // the fixed starts by the reference flow itself (100 units; Lorenz
    // amplifies rounding by e^90 over that time and cannot be compared pointwise).
    for m in [Model::Rossler, Model::Thomas] {
        let first = reference_flow(m.index(), &STARTS[m.index()], CANONICAL[m.index()], 100.0);
        let e = normalized_error(&warm.table(m)[0], &first);
        println!("{:<8} warm table: first entry against 100 units of reference flow {e:.3e}", m.name());
        assert!(e < 1.0e-4, "{m:?}: {e:e}");
    }
}

/// Long canonical runs keep the known shape of each attractor.
#[test]
fn canonical_trajectories_have_the_known_geometry() {
    let warm = WarmTables::generate().unwrap();
    // Lorenz, ρ = 28: the butterfly. |x| < 20, |y| < 28, 0 < z < 50; both lobes visited many times;
    // mean z about 23.5 (the lobe centres sit at z = ρ − 1 = 27).
    let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (mut flips, mut last_sign, mut sum_z, mut n) = (0u32, 0.0f64, 0.0, 0u32);
    integrate(Model::Lorenz, &warm.state(Model::Lorenz, 0), 28.0, 400.0, 0.005, |_, s| {
        for i in 0..3 {
            min[i] = min[i].min(s[i]);
            max[i] = max[i].max(s[i]);
        }
        if s[0].signum() != last_sign && s[0].abs() > 1.0 {
            flips += u32::from(last_sign != 0.0);
            last_sign = s[0].signum();
        }
        sum_z += s[2];
        n += 1;
    })
    .unwrap();
    assert!(min[0] > -20.5 && max[0] < 20.5 && min[0] < -15.0 && max[0] > 15.0, "x range {min:?} {max:?}");
    assert!(min[1] > -28.5 && max[1] < 28.5, "y range");
    assert!(min[2] > 0.5 && max[2] < 50.0 && max[2] > 40.0, "z range {} {}", min[2], max[2]);
    assert!(flips > 100, "lobe switches in 400 units: {flips}");
    assert!((sum_z / n as f64 - 23.55).abs() < 0.5, "mean z {}", sum_z / n as f64);

    // Rössler, c = 5.7: a spiral in the x–y plane with occasional excursions in z.
    let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (mut flat, mut n) = (0u32, 0u32);
    integrate(Model::Rossler, &warm.state(Model::Rossler, 0), 5.7, 2000.0, 0.005, |_, s| {
        for i in 0..3 {
            min[i] = min[i].min(s[i]);
            max[i] = max[i].max(s[i]);
        }
        flat += u32::from(s[2] < 1.0);
        n += 1;
    })
    .unwrap();
    assert!(min[0] > -10.0 && min[0] < -8.0 && max[0] > 10.5 && max[0] < 12.5, "x range {} {}", min[0], max[0]);
    assert!(min[1] > -11.5 && min[1] < -9.5 && max[1] > 7.0 && max[1] < 8.6, "y range {} {}", min[1], max[1]);
    assert!(min[2] > 0.0 && max[2] > 18.0 && max[2] < 24.0, "z range {} {}", min[2], max[2]);
    assert!(flat as f64 / n as f64 > 0.75, "z stays near the plane most of the time: {}", flat as f64 / n as f64);

    // Thomas, b = 0.208186: bounded by 1/b in every coordinate, symmetric statistics.
    let bound = 1.0 / 0.208186;
    let mut mean = [0.0f64; 3];
    let (mut max_abs, mut n) = (0.0f64, 0u32);
    integrate(Model::Thomas, &warm.state(Model::Thomas, 0), 0.208186, 20_000.0, 0.02, |_, s| {
        for i in 0..3 {
            mean[i] += s[i];
            max_abs = max_abs.max(s[i].abs());
        }
        n += 1;
    })
    .unwrap();
    assert!(max_abs < bound && max_abs > 3.0, "largest coordinate {max_abs}, bound {bound}");
    let mean = mean.map(|v| v / n as f64);
    let spread = mean.iter().fold(0.0f64, |a, b| a.max(*b)) - mean.iter().fold(f64::INFINITY, |a, b| a.min(*b));
    assert!(spread < 0.6, "the three coordinates share their statistics: means {mean:?}");
}

#[test]
fn thomas_is_cyclically_symmetric_exactly() {
    // If (x, y, z)(t) is a solution, so is (y, z, x)(t): the field commutes with the rotation.
    let rotate = |s: &State| [s[1], s[2], s[0]];
    let mut a = [0.9, -2.1, 3.3];
    let mut b = rotate(&a);
    for _ in 0..5000 {
        assert_eq!(Thomas::eval(&b, 0.2), rotate(&Thomas::eval(&a, 0.2)));
        a = step(Model::Thomas, &a, 0.2, 0.04);
        b = step(Model::Thomas, &b, 0.2, 0.04);
        assert_eq!(b, rotate(&a), "the integrator treats the three coordinates alike");
    }
    // The other two systems have no such symmetry.
    let s = [0.9, -2.1, 3.3];
    assert_ne!(Lorenz::eval(&rotate(&s), 28.0), rotate(&Lorenz::eval(&s, 28.0)));
    assert_ne!(Rossler::eval(&rotate(&s), 5.7), rotate(&Rossler::eval(&s, 5.7)));
    // Lorenz has its own: (x, y, z) → (−x, −y, z).
    let mirror = |s: &State| [-s[0], -s[1], s[2]];
    assert_eq!(Lorenz::eval(&mirror(&s), 28.0), mirror(&Lorenz::eval(&s, 28.0)));
}

#[test]
fn fixed_points_are_fixed_and_a_stable_one_is_not_a_fault() {
    // Lorenz: the origin, and C± = (±√(β(ρ−1)), ±√(β(ρ−1)), ρ−1).
    for rho in [20.0, 28.0, 40.0] {
        let r = ((8.0 / 3.0) * (rho - 1.0f64)).sqrt();
        for p in [[0.0, 0.0, 0.0], [r, r, rho - 1.0], [-r, -r, rho - 1.0]] {
            let d = Lorenz::eval(&p, rho);
            assert!(d.iter().all(|v| v.abs() < 1e-12), "lorenz ρ={rho} {p:?}: {d:?}");
        }
    }
    // Rössler: x = (c ± √(c² − 4ab))/2, y = −x/a, z = x/a.
    for c in [2.5, 5.7, 6.0] {
        for sign in [-1.0, 1.0] {
            let x = (c + sign * (c * c - 4.0 * 0.2 * 0.2f64).sqrt()) / 2.0;
            let d = Rossler::eval(&[x, -x / 0.2, x / 0.2], c);
            assert!(d.iter().all(|v| v.abs() < 1e-11), "rossler c={c}: {d:?}");
        }
    }
    // Thomas: the origin, and the diagonal points with sin x = b·x (found by bisection).
    for b in [0.18, 0.208186, 0.30] {
        assert_eq!(Thomas::eval(&[0.0; 3], b), [0.0; 3]);
        let (mut lo, mut hi) = (1.0f64, 3.1);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if mid.sin() - b * mid > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let d = Thomas::eval(&[lo; 3], b);
        assert!(d.iter().all(|v| v.abs() < 1e-12), "thomas b={b}: {d:?}");
    }
    // Starting exactly on a fixed point, the production integrator stays there: no drift, no fault.
    let plan = StepPlan::new(Model::Lorenz, 0.01);
    let mut s = [0.0, 0.0, 0.0];
    for _ in 0..10_000 {
        s = advance(Model::Lorenz, &s, 28.0, &plan).unwrap();
    }
    assert_eq!(s, [0.0, 0.0, 0.0]);
    // Lorenz at ρ = 20 (Dynamics 0): C± are stable. A trajectory started near one spirals
    // into it and rests there; resting is an admitted state, not a fault.
    let r = ((8.0 / 3.0) * 19.0f64).sqrt();
    let mut s = [r + 0.5, r - 0.5, 19.5];
    for _ in 0..200_000 {
        s = advance(Model::Lorenz, &s, 20.0, &plan).expect("an equilibrium is not a fault");
    }
    assert!(common::norm(&[s[0] - r, s[1] - r, s[2] - 19.0]) < 1e-9, "settled on C+: {s:?}");
}

#[test]
fn nearby_starts_separate_in_the_chaotic_settings() {
    // Finite-time evidence of sensitive dependence (not a proof of chaos): two starts 1e-9 apart.
    let warm = WarmTables::generate().unwrap();
    for (m, horizon, at_least) in [(Model::Lorenz, 40.0, 1.0), (Model::Rossler, 600.0, 0.1), (Model::Thomas, 1500.0, 0.1)] {
        let c = m.canonical_coefficient();
        let a0 = warm.state(m, 0);
        let b0 = [a0[0] + 1.0e-9, a0[1], a0[2]];
        let a = integrate(m, &a0, c, horizon, m.h_max() / 2.0, |_, _| {}).unwrap();
        let b = integrate(m, &b0, c, horizon, m.h_max() / 2.0, |_, _| {}).unwrap();
        let apart = common::norm(&[a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
        println!("{:<8} separation of two starts 1e-9 apart after {horizon} units: {apart:.3e}", m.name());
        assert!(apart > at_least, "{m:?}: {apart:e}");
    }
    // In a periodic setting they do not: Rössler at c = 2.5 is a limit cycle.
    let a0 = [1.0, 1.0, 0.1];
    let settle = integrate(Model::Rossler, &a0, 2.5, 500.0, 0.0125, |_, _| {}).unwrap();
    let b0 = [settle[0] + 1.0e-9, settle[1], settle[2]];
    let a = integrate(Model::Rossler, &settle, 2.5, 600.0, 0.0125, |_, _| {}).unwrap();
    let b = integrate(Model::Rossler, &b0, 2.5, 600.0, 0.0125, |_, _| {}).unwrap();
    assert!(common::norm(&[a[0] - b[0], a[1] - b[1], a[2] - b[2]]) < 1.0e-6);
}

/// Every admitted coefficient, every warm state, the largest step: no fault
/// and a comfortably bounded state.
#[test]
fn the_admitted_range_never_faults_from_any_warm_state() {
    let warm = WarmTables::generate().unwrap();
    let bounds = [70.0, 60.0, 8.0];
    for m in Model::ALL {
        let mut largest = 0.0f64;
        for k in 0..=20 {
            let c = m.coefficient(k as f64 / 20.0);
            // The capped tick: four steps of h_max, the coarsest integration the engine performs.
            let plan = StepPlan::new(m, f64::INFINITY);
            assert_eq!((plan.steps, plan.capped), (4, true));
            for s0 in warm.table(m).iter() {
                let mut s = *s0;
                for _ in 0..(300.0 / plan.advance) as usize {
                    s = advance(m, &s, c, &plan).unwrap_or_else(|_| panic!("{m:?} faulted at coefficient {c} from {s0:?}"));
                    largest = largest.max(s[0].abs()).max(s[1].abs()).max(s[2].abs());
                }
                assert!(admitted(&s));
            }
        }
        println!("{:<8} largest coordinate over the admitted grid: {largest:.3} (fault envelope {FAULT_ENVELOPE})", m.name());
        assert!(largest < bounds[m.index()], "{m:?}: {largest}");
    }
}
