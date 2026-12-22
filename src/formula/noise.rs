// SPDX-License-Identifier: AGPL-3.0-or-later

//! A formula's `noise` and `random` on the CPU: the Perlin node's noise and its lattice hash
//! (`nodes::noise::PERLIN3D_WGSL`, `LATTICE_HASH_WGSL`), line for line in Rust. The hash is
//! whole numbers, so the two sides pick the same gradients to the bit.

use crate::nodes::phasor::WHOLE_WRAP;

/// Chris Wellons' `lowbias32`.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn lattice(x: i32, y: i32, z: i32) -> u32 {
    let [x, y, z] = [x, y, z].map(i32::cast_unsigned);
    hash(x.wrapping_add(hash(y.wrapping_add(hash(z)))))
}

/// The gradient at a lattice point, dotted with how far the place is from it.
fn corner(at: [i32; 3], from: [f64; 3]) -> f64 {
    let index = f64::from(lattice(at[0], at[1], at[2]) % 289);
    let gx = index / 7.0;
    let mut gy = (gx.floor() / 7.0).fract() - 0.5;
    let mut gx = gx.fract();
    let gz = 0.5 - gx.abs() - gy.abs();
    if gz <= 0.0 {
        gx -= if gx >= 0.0 { 0.5 } else { -0.5 };
        gy -= if gy >= 0.0 { 0.5 } else { -0.5 };
    }
    let norm = 1.792_842_914_001_59 - 0.853_734_720_910_14 * (gx * gx + gy * gy + gz * gz);
    norm * (gx * from[0] + gy * from[1] + gz * from[2])
}

/// The Perlin node's noise at a place, 0 to 1.
pub fn noise(x: f64, y: f64, z: f64) -> f64 {
    let cell = [x, y, z].map(f64::floor);
    let f = [x - cell[0], y - cell[1], z - cell[2]];
    let wrap = |z: f64| z.rem_euclid(WHOLE_WRAP) as i32;
    let (ix, iy) = (cell[0] as i32, cell[1] as i32);
    let iz = [wrap(cell[2]), wrap(cell[2] + 1.0)];
    let fade = f.map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
    let mix = |a: f64, b: f64, t: f64| a * (1.0 - t) + b * t;
    let line = |dy: i32, dz: i32| {
        let n = |dx: i32| {
            corner(
                [ix.wrapping_add(dx), iy.wrapping_add(dy), iz[dz as usize]],
                [
                    f[0] - f64::from(dx),
                    f[1] - f64::from(dy),
                    f[2] - f64::from(dz),
                ],
            )
        };
        mix(n(0), n(1), fade[0])
    };
    let sheet = |dz: i32| mix(line(0, dz), line(1, dz), fade[1]);
    (2.2 * mix(sheet(0), sheet(1), fade[2]) * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// A number 0 to 1 that belongs to the whole numbers `a` and `b`.
pub fn random(a: f64, b: f64) -> f64 {
    let whole = |v: f64| (v + 1e-3).floor() as i32;
    f64::from(lattice(whole(a), whole(b), 1) >> 8) / 16_777_216.0
}
