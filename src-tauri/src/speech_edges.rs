//! Where there is speech in the normalized WAV (card 170).
//!
//! Whisper's phrase times can start well before the speech or after it has
//! begun, and its word times follow them. The sound itself says where voice is:
//! frames of 10 ms are loud or they are not. The map is only used to correct
//! the record's own times; result files never see it.

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// One frame of the map, in milliseconds.
pub(crate) const FRAME_MS: u64 = 10;
/// Samples a frame is measured over (25 ms at 16 kHz) and how far it advances.
const WINDOW: usize = 400;
const HOP: usize = 160;
/// Loud enough: this far above the quiet of the track...
const ABOVE_FLOOR_DB: f32 = 10.0;
/// ...and not this far under its loud parts.
const BELOW_PEAK_DB: f32 = 35.0;
/// A pause shorter than this inside speech is not a pause (stops, breaths).
const BRIDGE_MS: u64 = 120;
/// A sound shorter than this is a click, not speech.
const BLIP_MS: u64 = 60;

/// Which frames of a track hold speech.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpeechMap {
    speech: Vec<bool>,
}

impl SpeechMap {
    /// Reads the normalized WAV (16 kHz, mono, 16 bit) without holding it whole. `None` for any
    /// other file.
    pub(crate) fn from_wav(path: &Path) -> Option<SpeechMap> {
        let mut file = File::open(path).ok()?;
        let mut head = [0u8; 12];
        file.read_exact(&mut head).ok()?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return None;
        }
        let mut right_format = false;
        // Chunks until the sound: the header is longer than 44 bytes when ffmpeg adds a list.
        for _ in 0..32 {
            let mut chunk = [0u8; 8];
            file.read_exact(&mut chunk).ok()?;
            let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
            match &chunk[..4] {
                b"data" => return right_format.then(|| Self::from_reader(file)).flatten(),
                b"fmt " if (16..=1024).contains(&size) => {
                    let mut fmt = vec![0u8; size + size % 2];
                    file.read_exact(&mut fmt).ok()?;
                    let word = |at: usize| u16::from_le_bytes([fmt[at], fmt[at + 1]]);
                    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                    right_format = word(0) == 1 && word(2) == 1 && rate == 16_000 && word(14) == 16;
                }
                b"fmt " => return None,
                _ => {
                    let mut skipped = vec![0u8; (size + size % 2).min(1 << 20)];
                    file.read_exact(&mut skipped).ok()?;
                }
            }
        }
        None
    }

    pub(crate) fn from_reader(mut reader: impl Read) -> Option<SpeechMap> {
        let mut levels: Vec<f32> = Vec::new();
        let mut samples: Vec<f32> = Vec::new();
        let mut chunk = vec![0u8; 1 << 16];
        let mut odd: Option<u8> = None;
        loop {
            let n = reader.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            let mut bytes = &chunk[..n];
            if let Some(low) = odd.take() {
                samples.push(f32::from(i16::from_le_bytes([low, bytes[0]])));
                bytes = &bytes[1..];
            }
            let pairs = bytes.chunks_exact(2);
            odd = pairs.remainder().first().copied();
            samples.extend(pairs.map(|b| f32::from(i16::from_le_bytes([b[0], b[1]]))));
            let mut at = 0;
            while at + WINDOW <= samples.len() {
                levels.push(level_db(&samples[at..at + WINDOW]));
                at += HOP;
            }
            samples.drain(..at);
        }
        Some(Self::from_levels(&levels))
    }

    /// The map of frames given by their level in dB.
    pub(crate) fn from_levels(levels: &[f32]) -> SpeechMap {
        if levels.is_empty() {
            return SpeechMap { speech: Vec::new() };
        }
        let mut sorted = levels.to_vec();
        sorted.sort_by(f32::total_cmp);
        let at = |share: f32| sorted[((sorted.len() - 1) as f32 * share) as usize];
        let threshold = (at(0.10) + ABOVE_FLOOR_DB).max(at(0.98) - BELOW_PEAK_DB);
        let mut speech: Vec<bool> = levels.iter().map(|level| *level > threshold).collect();
        fill_runs(&mut speech, true, (BRIDGE_MS / FRAME_MS) as usize);
        fill_runs(&mut speech, false, (BLIP_MS / FRAME_MS) as usize);
        SpeechMap { speech }
    }

    /// A map from stretches of speech, for tests.
    #[cfg(test)]
    pub(crate) fn from_spans(spans: &[(u64, u64)], length_ms: u64) -> SpeechMap {
        let mut speech = vec![false; (length_ms / FRAME_MS) as usize];
        for &(from, to) in spans {
            for frame in (from / FRAME_MS)..(to / FRAME_MS).min(speech.len() as u64) {
                speech[frame as usize] = true;
            }
        }
        SpeechMap { speech }
    }

    fn frame(&self, ms: u64) -> usize {
        (ms / FRAME_MS) as usize
    }

    /// Where speech is first heard in `from..to`: the start of the frame, or `from` itself
    /// when voice is already there.
    pub(crate) fn first_in(&self, from: u64, to: u64) -> Option<u64> {
        let (a, b) = (self.frame(from), self.frame(to).min(self.speech.len()));
        let frame = (a..b).find(|f| self.speech[*f])?;
        Some((frame as u64 * FRAME_MS).max(from))
    }

    /// Where speech last stops in `from..to`: the end of that frame, or `to`.
    pub(crate) fn last_in(&self, from: u64, to: u64) -> Option<u64> {
        let (a, b) = (self.frame(from), self.frame(to).min(self.speech.len()));
        let frame = (a..b).rev().find(|f| self.speech[*f])?;
        Some(((frame as u64 + 1) * FRAME_MS).min(to))
    }

    /// Whether the frame at `ms` holds speech.
    #[cfg(test)]
    pub(crate) fn is_speech(&self, ms: u64) -> bool {
        self.speech.get(self.frame(ms)).copied().unwrap_or(false)
    }

    /// Where the stretch of speech holding `ms` began, looking back no further than `floor`.
    pub(crate) fn run_start(&self, ms: u64, floor: u64) -> u64 {
        let mut frame = self.frame(ms).min(self.speech.len());
        let floor = self.frame(floor);
        while frame > floor && self.speech.get(frame - 1).copied().unwrap_or(false) {
            frame -= 1;
        }
        (frame as u64 * FRAME_MS).max(floor as u64 * FRAME_MS)
    }

    /// Where the stretch of speech holding `ms` ends (`ms` itself when there is none there).
    pub(crate) fn run_end(&self, ms: u64) -> u64 {
        let mut frame = self.frame(ms);
        while self.speech.get(frame).copied().unwrap_or(false) {
            frame += 1;
        }
        (frame as u64 * FRAME_MS).max(ms)
    }

    /// Milliseconds of speech in `from..to`.
    pub(crate) fn speech_ms(&self, from: u64, to: u64) -> u64 {
        let (a, b) = (self.frame(from), self.frame(to).min(self.speech.len()));
        (a..b.max(a)).filter(|f| self.speech[*f]).count() as u64 * FRAME_MS
    }

    /// The time at which `ms_of_speech` of speech has gone by since `from`; `to` when there is
    /// less speech than that before it.
    pub(crate) fn after_speech(&self, from: u64, to: u64, ms_of_speech: u64) -> u64 {
        let (a, b) = (self.frame(from), self.frame(to).min(self.speech.len()));
        let mut left = ms_of_speech / FRAME_MS;
        for frame in a..b {
            if self.speech[frame] {
                if left == 0 {
                    return (frame as u64 * FRAME_MS).max(from);
                }
                left -= 1;
            }
        }
        to
    }
}

fn level_db(window: &[f32]) -> f32 {
    let mean_square = window.iter().map(|s| s * s).sum::<f32>() / window.len() as f32;
    10.0 * (mean_square + 1.0).log10()
}

/// Sets runs of `!value` no longer than `max` frames, with `value` around them (or the edge of
/// the track, for `true`), to `value`.
fn fill_runs(frames: &mut [bool], value: bool, max: usize) {
    let mut at = 0;
    while at < frames.len() {
        if frames[at] == value {
            at += 1;
            continue;
        }
        let end = (at..frames.len()).find(|f| frames[*f] == value).unwrap_or(frames.len());
        let enclosed = if value { at > 0 && end < frames.len() } else { true };
        if end - at <= max && enclosed {
            frames[at..end].fill(value);
        }
        at = end;
    }
}

#[cfg(test)]
#[path = "speech_edges_tests.rs"]
mod tests;
