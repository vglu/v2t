use super::*;

/// 16 kHz mono 16 bit: `loud` samples of a tone, `quiet` of faint noise, one after the other.
fn pcm(parts: &[(bool, u64)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut n = 0u32;
    for &(loud, ms) in parts {
        for i in 0..(ms * 16) {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((n >> 16) % 21) as i32 - 10;
            let tone = if loud { (8_000.0 * (i as f32 * 0.3).sin()) as i32 } else { 0 };
            out.extend(((tone + noise) as i16).to_le_bytes());
        }
    }
    out
}

#[test]
fn speech_is_found_in_a_wav_between_silences() {
    let bytes = pcm(&[(false, 3_000), (true, 2_000), (false, 1_000)]);
    let map = SpeechMap::from_reader(&bytes[..]).unwrap();
    let first = map.first_in(0, 6_000).unwrap();
    assert!((2_950..=3_050).contains(&first), "{first}");
    let last = map.last_in(0, 6_000).unwrap();
    assert!((4_950..=5_100).contains(&last), "{last}");
    assert_eq!(map.first_in(0, 2_800), None);
    assert_eq!(map.last_in(5_200, 6_000), None);
}

#[test]
fn a_chunk_boundary_in_the_middle_of_a_sample_changes_nothing() {
    struct Odd<'a>(&'a [u8]);
    impl Read for Odd<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.len().min(out.len()).min(4_097);
            out[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }
    let bytes = pcm(&[(false, 1_000), (true, 1_000), (false, 1_000)]);
    assert_eq!(SpeechMap::from_reader(Odd(&bytes)), SpeechMap::from_reader(&bytes[..]));
}

#[test]
fn a_short_pause_inside_speech_is_bridged_and_a_click_is_not_speech() {
    let mut levels = vec![20.0f32; 300];
    levels[100..140].fill(70.0);
    levels[145..200].fill(70.0); // 50 ms pause
    levels[250..253].fill(70.0); // a 30 ms click
    let map = SpeechMap::from_levels(&levels);
    assert_eq!(map.speech_ms(1_000, 2_000), 1_000);
    assert_eq!(map.speech_ms(2_400, 2_600), 0);
}

#[test]
fn a_track_of_nothing_has_no_speech() {
    assert_eq!(SpeechMap::from_levels(&[]).first_in(0, 1_000), None);
    assert_eq!(SpeechMap::from_levels(&[20.0; 100]).first_in(0, 1_000), None);
}

#[test]
fn a_run_is_followed_back_to_where_it_began() {
    let map = SpeechMap::from_spans(&[(1_000, 3_000)], 5_000);
    assert_eq!(map.run_start(2_000, 0), 1_000);
    assert_eq!(map.run_start(2_000, 1_500), 1_500);
    assert!(map.is_speech(1_000) && !map.is_speech(3_000));
}

#[test]
fn time_is_counted_in_speech_only() {
    let map = SpeechMap::from_spans(&[(1_000, 2_000), (4_000, 5_000)], 6_000);
    assert_eq!(map.after_speech(0, 6_000, 0), 1_000);
    assert_eq!(map.after_speech(0, 6_000, 1_500), 4_500);
    assert_eq!(map.after_speech(0, 6_000, 9_000), 6_000);
}

/// A WAV the way ffmpeg writes it: a `LIST` chunk between `fmt ` and `data`.
fn wav(rate: u32, channels: u16, body: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0]);
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2 * u32::from(channels)).to_le_bytes());
    out.extend([2 * channels as u8, 0, 16, 0]);
    out.extend(b"LIST");
    out.extend(5u32.to_le_bytes());
    out.extend(b"abcde\0");
    out.extend(b"data");
    out.extend(u32::MAX.to_le_bytes());
    out.extend(body);
    out
}

#[test]
fn only_the_normalized_wav_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let body = pcm(&[(false, 1_000), (true, 1_000), (false, 500)]);
    let write = |name: &str, bytes: Vec<u8>| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let map = SpeechMap::from_wav(&write("a.wav", wav(16_000, 1, &body))).unwrap();
    assert!((950..=1_050).contains(&map.first_in(0, 2_500).unwrap()));
    assert_eq!(SpeechMap::from_wav(&write("b.wav", wav(44_100, 1, &body))), None);
    assert_eq!(SpeechMap::from_wav(&write("c.wav", wav(16_000, 2, &body))), None);
    let mut huge = wav(16_000, 1, &body);
    huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(SpeechMap::from_wav(&write("e.wav", huge)), None);
    assert_eq!(SpeechMap::from_wav(&write("d.m4a", b"not a wav at all".to_vec())), None);
}
