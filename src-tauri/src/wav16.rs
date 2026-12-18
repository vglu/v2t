//! Card 158: the smallest reader and writer of the WAV that our own ffmpeg step makes
//! (16 kHz, mono, 16-bit PCM). Anything else is refused, not guessed at.

use std::path::Path;

const RATE: u32 = 16_000;

pub(crate) fn read(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("sound: {e}"))?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("sound: not a WAV file".into());
    }
    let mut at = 12;
    let mut format_ok = false;
    while at + 8 <= bytes.len() {
        let name = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        if name == b"fmt " {
            let f = bytes.get(body..body + 16).ok_or("sound: short format")?;
            let (tag, channels) = (u16::from_le_bytes([f[0], f[1]]), u16::from_le_bytes([f[2], f[3]]));
            let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            format_ok = tag == 1 && channels == 1 && rate == RATE && bits == 16;
            if !format_ok {
                return Err("sound: expected 16 kHz mono 16-bit PCM".into());
            }
        } else if name == b"data" {
            if !format_ok {
                return Err("sound: data before format".into());
            }
            // A stream that ffmpeg could not size says so with a huge length: take what is there.
            let end = body.saturating_add(size).min(bytes.len());
            return Ok(bytes[body..end].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect());
        }
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    Err("sound: no data".into())
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn write(path: &Path, samples: &[i16]) -> Result<(), String> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).map_err(|e| format!("sound: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let samples: Vec<i16> = (-5..500).map(|i| i * 30).collect();
        write(&path, &samples).unwrap();
        assert_eq!(read(&path).unwrap(), samples);
    }

    #[test]
    fn another_format_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, b"not a sound at all").unwrap();
        assert!(read(&path).is_err());
    }
}
