//! Card 15: the chunk layout, the ffmpeg cut and (from step C2a) the chunk loop.

use super::*;

fn spec_line(spec: &ChunkSpec) -> String {
    format!(
        "{} {:.3} {} {}",
        spec.index, spec.start_secs, spec.start_ms, spec.duration_ms
    )
}

fn layout_lines(layout: &ChunkLayout) -> Vec<String> {
    layout.chunks.iter().map(spec_line).collect()
}

/// Bytes of `secs` seconds of 16 kHz mono s16le audio.
fn pcm(secs: u64) -> u64 {
    secs * PCM_BYTES_PER_SEC
}

/// WebVTT: a step of 255 s (300 s window, 45 s overlap).
#[test]
fn a_webvtt_track_is_cut_with_an_overlap() {
    let layout = chunk_layout(pcm(1000), true);
    assert!(layout.split);
    assert_eq!(layout.max_chunks, 8);
    assert_eq!(
        layout_lines(&layout),
        [
            "0 0.000 0 300000",
            "1 255.000 255000 300000",
            "2 510.000 510000 300000",
            "3 765.000 765000 235000",
        ]
    );
}

/// Plain text: a step of 300 s, no overlap.
#[test]
fn a_plain_track_is_cut_without_an_overlap() {
    let layout = chunk_layout(pcm(1000), false);
    assert!(layout.split);
    assert_eq!(layout.max_chunks, 8);
    assert_eq!(
        layout_lines(&layout),
        [
            "0 0.000 0 300000",
            "1 300.000 300000 300000",
            "2 600.000 600000 300000",
            "3 900.000 900000 100000",
        ]
    );
}

/// The split is decided by the same bounds as before: `CHUNK_SECS + 0.5` for
/// WebVTT, `MAX_UPLOAD_BYTES` for any text.
#[test]
fn the_bounds_of_the_split_are_the_old_ones() {
    // 300.5 s of audio is not longer than a window and a half second.
    let edge = (300.5 * PCM_BYTES_PER_SEC as f64) as u64;
    assert!(!chunk_layout(edge, true).split);
    assert!(chunk_layout(edge + 1, true).split);
    // Without WebVTT only the upload cap splits.
    assert!(!chunk_layout(edge + 1, false).split);
    assert!(!chunk_layout(MAX_UPLOAD_BYTES, false).split);
    assert!(chunk_layout(MAX_UPLOAD_BYTES + 1, false).split);
    // An empty track is one second long and is not cut.
    let empty = chunk_layout(0, true);
    assert!(!empty.split);
    assert!(empty.chunks.is_empty());
}

/// The last chunk ends with the track; a track that ends just after a start
/// does not get an extra, empty chunk.
#[test]
fn a_chunk_is_never_empty() {
    // 510.04 s: the third start (510 s) is within 0.05 s of the end.
    let payload = (510.04 * PCM_BYTES_PER_SEC as f64) as u64;
    let layout = chunk_layout(payload, true);
    assert_eq!(layout.chunks.len(), 2);
    let payload = (510.2 * PCM_BYTES_PER_SEC as f64) as u64;
    let layout = chunk_layout(payload, true);
    assert_eq!(layout.chunks.len(), 3);
    assert!(layout.chunks.iter().all(|c| c.duration_ms > 0));
}

#[test]
fn the_ffmpeg_cut_arguments_are_the_old_ones() {
    let spec = ChunkSpec {
        index: 1,
        start_secs: 255.0,
        start_ms: 255_000,
        duration_ms: 300_000,
    };
    assert_eq!(
        ffmpeg_cut_args(Path::new("in.wav"), &spec, Path::new("chunk.wav")),
        [
            "-y", "-ss", "255.000", "-i", "in.wav", "-t", "300.0", "-ar", "16000", "-ac", "1",
            "-c:a", "pcm_s16le", "-f", "wav", "chunk.wav"
        ]
    );
}

/// C2b: one cleanup for both engines. It takes every chunk checkpoint of either
/// format and the single-pass one, leaves foreign files alone and removes the
/// folder only when it is empty afterwards.
#[test]
fn one_cleanup_removes_the_checkpoints_of_both_engines() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["chunk-0.txt", "chunk-1.json", "chunk-single.json"] {
        std::fs::write(dir.path().join(name), "x").unwrap();
    }
    cleanup_chunk_checkpoints(dir.path());
    assert!(!dir.path().exists());

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("chunk-0.json"), "x").unwrap();
    std::fs::write(dir.path().join("notes.md"), "keep").unwrap();
    cleanup_chunk_checkpoints(dir.path());
    assert!(!dir.path().join("chunk-0.json").exists());
    assert!(dir.path().join("notes.md").exists());
}
