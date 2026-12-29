// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the network's weights, and aubio's test of it, out of the C headers aubio-ledfx keeps
//! them in, so that neither is in this repository.

#[cfg(test)]
use crate::net::Heard;
use crate::net::WEIGHTS;
use half::f16;
use std::path::Path;

/// The weights out of `beatnn_weights.h`, as `net::Net` reads them.
pub fn weights(header: &Path) -> Result<Vec<u8>, String> {
    let text = read(header)?;
    let mut names = vec!["mu".to_string(), "isd".to_string()];
    names.extend((0..7).flat_map(|i| [format!("conv{i}_w"), format!("conv{i}_b")]));
    names.extend(["gru_wih", "gru_whh", "gru_bih", "gru_bhh", "out_w", "out_b"].map(String::from));
    let mut all = Vec::with_capacity(WEIGHTS);
    for name in names {
        all.extend(array(&text, &format!("beatnn_{name}"))?);
    }
    if all.len() != WEIGHTS {
        return Err(format!("{}: {} weights", header.display(), all.len()));
    }
    Ok((all.into_iter())
        .flat_map(|w| f16::from_f32(w).to_le_bytes())
        .collect())
}

/// What the network should hear in 600 hops of aubio's test signal, out of `beatnn-fixture.h`.
#[cfg(test)]
pub fn fixture(header: &Path) -> Result<Vec<Heard>, String> {
    let all = array(&read(header)?, "fix_act")?;
    let (pairs, _) = all.as_chunks::<2>();
    Ok(pairs
        .iter()
        .map(|&[beat, downbeat]| Heard { beat, downbeat })
        .collect())
}

/// The aubio-ledfx checkout `AUBIO_LEDFX` names. `None` for none, with a line on the terminal
/// that a passing test's captured output would hide.
#[cfg(test)]
pub fn checkout() -> Option<std::path::PathBuf> {
    use std::io::Write as _;
    let root = std::env::var_os("AUBIO_LEDFX").map(std::path::PathBuf::from);
    if root.is_none() {
        let test = std::thread::current();
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED {}: set AUBIO_LEDFX to an aubio-ledfx checkout at 6b9c844",
            test.name().unwrap_or("a test")
        );
    }
    root
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The numbers of `name[…] = { … };`.
fn array(text: &str, name: &str) -> Result<Vec<f32>, String> {
    let missing = || format!("no {name} in the header");
    let (_, after) = text.split_once(&format!("{name}[")).ok_or_else(missing)?;
    let (_, body) = after.split_once('{').ok_or_else(missing)?;
    let (body, _) = body.split_once('}').ok_or_else(missing)?;
    (body.split(',').map(str::trim).filter(|n| !n.is_empty()))
        .map(|n| {
            n.trim_end_matches('f')
                .parse()
                .map_err(|e| format!("{name}: {n}: {e}"))
        })
        .collect()
}
