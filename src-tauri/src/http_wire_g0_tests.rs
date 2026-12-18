//! Card 15, step G0: golden snapshots of what the HTTP engine sends to the
//! provider and writes to disk, taken before the decode plan exists.
//!
//! G0-H: the multipart fields of the request and the compatibility error text
//! (values are the raw settings: the request must not change).
//! G0-F: the bytes of the HTTP checkpoints (`.json` with WebVTT, `.txt`
//! without), the texts of their errors, and resume from a plain `.txt` set.

use super::*;
use crate::decode_plan::HttpLaunch;
use crate::timed_transcript::{read_timed_checkpoint, write_timed_checkpoint};

const WAV_HEADER_BYTES: u64 = 64;
/// 16 kHz mono s16le: bytes per millisecond of audio.
const PCM_BYTES_PER_MS: u64 = 32;

fn wav_of(dir: &Path, media_ms: u64) -> PathBuf {
    let wav = dir.join("input.wav");
    fs::File::create(&wav)
        .unwrap()
        .set_len(WAV_HEADER_BYTES + media_ms * PCM_BYTES_PER_MS)
        .unwrap();
    wav
}

fn check(name: &str, actual: String, expected: &str) {
    let expected = expected.strip_prefix('\n').unwrap_or(expected);
    if actual != expected {
        panic!("G0 snapshot {name} changed.\n<<<<<<< actual\n{actual}>>>>>>> end");
    }
}

/// Answers one request with `body` (HTTP 200); the task returns the request as read.
async fn serve_capture(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 65_536];
        while !request.ends_with(b"--\r\n") {
            let n = socket.read(&mut buffer).await.unwrap();
            assert!(n > 0, "request ended early");
            request.extend_from_slice(&buffer[..n]);
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
        String::from_utf8_lossy(&request).into_owned()
    });
    (base, server)
}

/// The request line and every form field except the audio file, one per line.
fn fields_of(request: &str, base: &str) -> String {
    let mut out = String::new();
    out.push_str(request.lines().next().unwrap_or_default());
    out.push('\n');
    for part in request.split("Content-Disposition: form-data; name=\"").skip(1) {
        let (name, rest) = part.split_once('"').unwrap();
        if rest.starts_with("; filename") {
            out.push_str(&format!("{name}=<file>\n"));
            continue;
        }
        let value = rest
            .split_once("\r\n\r\n")
            .and_then(|(_, tail)| tail.split_once("\r\n--"))
            .map(|(value, _)| value)
            .unwrap();
        // Quoted, so spaces at the ends of a value are visible.
        out.push_str(&format!("{name}={value:?}\n"));
    }
    out.replace(base, "BASE")
}

#[tokio::test]
async fn g0_h_request_fields_and_compatibility_error() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 1_000);

    // WebVTT, a model with spaces, a language with spaces, a URL with a space
    // and trailing slashes. The reply has no segments: a compatibility error.
    let (base, server) = serve_capture(r#"{"text":"hello"}"#).await;
    let error = transcribe_wav_file(
        &wav,
        &format!("{base}/v1 //"),
        " whisper 1 ",
        "test-key",
        Some(" de "),
        true,
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    let request = server.await.unwrap();
    let mut actual = fields_of(&request, &base);
    actual.push_str(&format!("error: {}\n", error.replace(&base, "BASE")));

    // Plain text, a blank language: no `language` and no `response_format` field.
    let (base, server) = serve_capture(r#"{"text":"hello"}"#).await;
    let transcript = transcribe_wav_file(
        &wav,
        &base,
        "whisper-1",
        "test-key",
        Some("   "),
        false,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let request = server.await.unwrap();
    actual.push_str(&fields_of(&request, &base));
    actual.push_str(&format!("text: {}\n", transcript.text));
    check(
        "G0-H",
        actual,
        r##"
POST /v1%20/audio/transcriptions HTTP/1.1
file=<file>
model=" whisper 1 "
response_format="verbose_json"
timestamp_granularities[]="segment"
timestamp_granularities[]="word"
language="de"
error: HTTP API WebVTT export failed: provider at BASE/v1  (model  whisper 1 ) did not return segment timestamps (response had neither usable words nor segments). Disable "Export WebVTT" or use a timestamp-capable endpoint / Local Whisper / Browser mode.
POST /audio/transcriptions HTTP/1.1
file=<file>
model="whisper-1"
text: hello
"##,
    );
}

#[test]
fn g0_f_http_checkpoint_bytes_and_error_texts() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = TimedTranscript::from_segments(vec![TimedSegment {
        start_ms: 1_000,
        end_ms: 3_500,
        text: "hello there".to_string(),
        speaker: None,
    }]);
    let path = dir.path().join("chunk-1.json");
    write_timed_checkpoint(&path, &transcript, 255_000).unwrap();
    let mut actual = fs::read_to_string(&path).unwrap();
    actual.push('\n');
    let fallback = dir.path().join("chunk-2.json");
    write_timed_checkpoint(&fallback, &TimedTranscript::plain_text_only("just text"), 0).unwrap();
    actual.push_str(&fs::read_to_string(&fallback).unwrap());
    actual.push('\n');
    let (offset, read_back) = read_timed_checkpoint(&path).unwrap().unwrap();
    assert_eq!(offset, 255_000);
    assert_eq!(read_back, transcript);

    // Errors of the timed checkpoint: invalid cues, a folder in place of the file.
    let invalid = TimedTranscript::from_segments(vec![TimedSegment {
        start_ms: 5_000,
        end_ms: 4_000,
        text: "backwards".to_string(),
        speaker: None,
    }]);
    let invalid_error = write_timed_checkpoint(&dir.path().join("x.json"), &invalid, 0).unwrap_err();
    actual.push_str(&format!("invalid cues: {invalid_error}\n"));
    let folder = dir.path().join("chunk-3.json");
    fs::create_dir(&folder).unwrap();
    let read_error = read_timed_checkpoint(&folder).unwrap_err();
    assert!(
        read_error.starts_with(&format!("Failed to read timed checkpoint {}: ", folder.display())),
        "{read_error}"
    );
    let write_error =
        write_timed_checkpoint(&folder, &transcript, 0).unwrap_err();
    assert!(
        write_error.starts_with(&format!("Failed to write timed checkpoint {}: ", folder.display())),
        "{write_error}"
    );
    // The plain checkpoint: a folder in place of the file is an error, blank text is a miss.
    let plain_folder = dir.path().join("chunk-4.txt");
    fs::create_dir(&plain_folder).unwrap();
    let plain_error = read_plain_checkpoint(&plain_folder).unwrap_err();
    assert!(plain_error.starts_with("read checkpoint: "), "{plain_error}");
    let blank = dir.path().join("chunk-5.txt");
    fs::write(&blank, "  \n").unwrap();
    assert!(read_plain_checkpoint(&blank).unwrap().is_none());
    // A legacy text file in the timed slot is a miss.
    let legacy = dir.path().join("chunk-6.json");
    fs::write(&legacy, "plain old text").unwrap();
    assert!(read_timed_checkpoint(&legacy).unwrap().is_none());
    check(
        "G0-F http",
        actual,
        r##"
{"text":"hello there","segments":[{"startMs":1000,"endMs":3500,"text":"hello there"}],"chunk_start_ms":255000}
{"text":"just text","segments":[],"chunk_start_ms":0,"plain_fallback":true}
invalid cues: Invalid timed segment 0: end_ms must be greater than start_ms
"##,
    );
}

/// A plain-text (no WebVTT) set of three `.txt` checkpoints is joined as is.
#[tokio::test]
async fn g0_f_http_plain_resume_joins_the_txt_checkpoints() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 800_000);
    let checkpoints = dir.path().join("checkpoints");
    fs::create_dir_all(&checkpoints).unwrap();
    for (i, text) in ["first part", "second part", "third part"].iter().enumerate() {
        fs::write(checkpoints.join(format!("chunk-{i}.txt")), text).unwrap();
    }
    let outcome = transcribe_wav_maybe_split(
        &wav,
        &dir.path().join("no-ffmpeg.exe"),
        dir.path(),
        &checkpoints,
        &HttpLaunch {
            times_refused: Default::default(),
            shadow_timings: false,
            base_url: "http://127.0.0.1:9/v1".to_string(),
            model: "whisper-1".to_string(),
            language: None,
            export_webvtt: false,
        },
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.transcript.text, "first part\n\nsecond part\n\nthird part");
    assert_eq!(outcome.chunk_checkpoint_dir.as_deref(), Some(checkpoints.as_path()));
    assert!(outcome.transcript.segments.is_empty());
    assert!(outcome.asr_decode_runs.is_empty());
}
