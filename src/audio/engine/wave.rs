// SPDX-License-Identifier: AGPL-3.0-or-later

//! The functions a sound asks for at every sample, in plain arithmetic: quick, and the same to the
//! bit on every machine, which a system's own `sin` is not.

use std::f64::consts::{LN_2, TAU};

/// The sine of `turns` whole turns.
#[inline]
pub fn sin(turns: f64) -> f64 {
    // Into the half turn round zero, then folded into the quarter either side of it, where the
    // series is short.
    let x = turns - turns.round();
    let x = if x > 0.25 {
        0.5 - x
    } else if x < -0.25 {
        -0.5 - x
    } else {
        x
    };
    let a = x * TAU;
    let b = a * a;
    let series = [
        -1.0 / 6.0,
        1.0 / 120.0,
        -1.0 / 5040.0,
        1.0 / 362_880.0,
        -1.0 / 39_916_800.0,
        1.0 / 6_227_020_800.0,
    ];
    let tail = series.iter().rev().fold(0.0, |sum, c| sum * b + c);
    a + a * b * tail
}

#[inline]
pub fn cos(turns: f64) -> f64 {
    sin(turns + 0.25)
}

/// 2 to the `x`, `x` held to ±100.
#[inline]
pub fn exp2(x: f64) -> f64 {
    let x = if x.is_nan() {
        0.0
    } else {
        x.clamp(-100.0, 100.0)
    };
    let whole = x.round();
    let a = (x - whole) * LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    for n in 1..12 {
        term *= a / f64::from(n);
        sum += term;
    }
    sum * f64::from_bits(((1023 + whole as i64) as u64) << 52)
}

#[inline]
pub fn exp(x: f64) -> f64 {
    exp2(x / LN_2)
}

/// The power of 2 that `x` is, for an `x` over 0.
#[inline]
pub fn log2(x: f64) -> f64 {
    let bits = x.max(f64::MIN_POSITIVE).to_bits();
    // Its whole power, and what is left between √½ and √2, where the series is short.
    let whole = (bits >> 52) as i64 - 1023;
    let rest = f64::from_bits((bits & ((1 << 52) - 1)) | (1023 << 52));
    let (whole, rest) = if rest > std::f64::consts::SQRT_2 {
        (whole + 1, rest / 2.0)
    } else {
        (whole, rest)
    };
    let a = (rest - 1.0) / (rest + 1.0);
    let b = a * a;
    let sum = (0..11)
        .rev()
        .fold(0.0, |sum, n| sum * b + 1.0 / f64::from(2 * n + 1));
    whole as f64 + 2.0 * a * sum / LN_2
}

/// How much of the way a value goes in one sample that goes most of it, 1 − 1/e, in `seconds`.
#[inline]
pub fn toward(seconds: f64) -> f64 {
    1.0 - exp(-1.0 / (super::SECOND * seconds.max(1e-5)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_what_they_say() {
        for i in -4000..4000 {
            let x = f64::from(i) * 0.000_731;
            assert!((sin(x) - (x * TAU).sin()).abs() < 1e-9, "sin {x}");
            assert!((cos(x) - (x * TAU).cos()).abs() < 1e-9, "cos {x}");
            let x = x * 20.0;
            assert!((exp2(x) / x.exp2() - 1.0).abs() < 1e-12, "exp2 {x}");
        }
        for i in 1..4000 {
            let x = f64::from(i) * f64::from(i) * 0.001_7;
            assert!((log2(x) - x.log2()).abs() < 1e-12, "log2 {x}");
        }
        assert!((exp2(f64::NAN) - 1.0).abs() < 1e-12);
        assert!((toward(0.01) - 1.0 / 480.0).abs() < 1e-5);
    }
}
