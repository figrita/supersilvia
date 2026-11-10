// SPDX-License-Identifier: AGPL-3.0-or-later

//! `examples/solid_matrix`'s `--check`: three cases through the whole harness on the GPU, so the
//! example keeps fitting the renderer and the Solids nodes it enumerates. Structure only, never
//! a duration.

#[path = "../examples/solid_matrix.rs"]
#[allow(dead_code)]
mod solid_matrix;

/// **The matrix harness draws a ball, a listed repeat and a twist** and reads back their march
/// counts and references.
#[test]
fn the_solid_matrix_harness_runs_three_cases() {
    solid_matrix::check();
}
