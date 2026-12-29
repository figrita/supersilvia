// SPDX-License-Identifier: AGPL-3.0-or-later

//! WAV files, as plainly as they come: read to mono, and written at 16 bits.

use std::path::Path;

pub struct Wav {
    pub rate: u32,
    pub mono: Vec<f32>,
}

/// Reads whole numbers of 16, 24 or 32 bits, or 32-bit floats, in any number of channels.
pub fn read(path: &Path) -> Result<Wav, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&bytes).ok_or_else(|| {
        format!(
            "{}: not a WAV this reads (ffmpeg -i IN -c:a pcm_s16le OUT.wav makes one)",
            path.display()
        )
    })
}

fn parse(bytes: &[u8]) -> Option<Wav> {
    let mut rest = bytes.strip_prefix(b"RIFF")?.get(4..)?;
    rest = rest.strip_prefix(b"WAVE")?;
    let mut format = None;
    loop {
        let (name, after) = rest.split_first_chunk::<4>()?;
        let (len, after) = after.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        // A file that was streamed out says more than it holds.
        let body = &after[..len.min(after.len())];
        if name == b"fmt " {
            let short = |i: usize| Some(u16::from_le_bytes([*body.get(i)?, *body.get(i + 1)?]));
            let rate = u32::from_le_bytes(body.get(4..8)?.try_into().ok()?);
            // 0xfffe says that the format is further in.
            let kind = match short(0)? {
                0xfffe => short(24)?,
                kind => kind,
            };
            format = Some((kind, usize::from(short(2)?), rate, short(14)?));
        } else if name == b"data" {
            let (kind, channels, rate, bits) = format?;
            let one: fn(&[u8]) -> f32 = match (kind, bits) {
                (1, 16) => |b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
                (1, 24) => {
                    |b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) as f64 / 2f64.powi(31)) as f32
                }
                (1, 32) => |b| {
                    (f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) / 2f64.powi(31)) as f32
                },
                (3, 32) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                _ => return None,
            };
            let size = usize::from(bits) / 8;
            if channels == 0 {
                return None;
            }
            let mono = (body.chunks_exact(size * channels))
                .map(|frame| frame.chunks_exact(size).map(one).sum::<f32>() / channels as f32)
                .collect();
            return Some(Wav { rate, mono });
        }
        rest = after.get(len + len % 2..)?;
    }
}

pub fn write(path: &Path, rate: u32, mono: &[f32]) -> Result<(), String> {
    let len = 2 * mono.len() as u32;
    let mut bytes = Vec::with_capacity(44 + 2 * mono.len());
    bytes.extend(b"RIFF");
    bytes.extend((36 + len).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((2 * rate).to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(len.to_le_bytes());
    for sample in mono {
        bytes.extend(((sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV of this format around `data`, with a chunk of an odd length before it.
    fn wav(kind: u16, channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        let frame = channels * bits / 8;
        bytes.extend([kind.to_le_bytes(), channels.to_le_bytes()].concat());
        bytes.extend(
            [44_100_u32, 44_100 * u32::from(frame)]
                .map(u32::to_le_bytes)
                .concat(),
        );
        bytes.extend([frame, bits].map(u16::to_le_bytes).concat());
        bytes.extend(b"LIST\x03\0\0\0abc\0data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn every_kind_it_says_it_reads_is_read_to_mono() {
        let kinds: [(u16, u16, Vec<u8>); 4] = [
            (1, 16, [i16::MIN / 2, 0].map(i16::to_le_bytes).concat()),
            (1, 24, vec![0, 0, 0xc0, 0, 0, 0]),
            (1, 32, [i32::MIN / 2, 0].map(i32::to_le_bytes).concat()),
            (3, 32, [-0.5_f32, 0.0].map(f32::to_le_bytes).concat()),
        ];
        for (kind, bits, data) in kinds {
            let mono = parse(&wav(kind, 1, bits, &data)).unwrap();
            assert_eq!((mono.rate, mono.mono), (44_100, vec![-0.5, 0.0]), "{bits}");
            let stereo = parse(&wav(kind, 2, bits, &data)).unwrap();
            assert_eq!(stereo.mono, [-0.25], "{bits}");
        }
        assert!(parse(&wav(1, 1, 8, &[0])).is_none());
        assert!(parse(b"RIFF").is_none());
    }
}
