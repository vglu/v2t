//! The record of a text made before 3.0 (card 148, design §6): made when a
//! finished row is first opened, from the `.txt` the row names and, when it has
//! one, its own `.vtt`. The result files are only read.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::api_folders::{is_inside, is_network, plain_path};
use crate::record_store::{
    self, MadeBy, NewRecord, RecordStore, Records, SourceKindOfRecord, StoreError, VoicesFrom,
};
use crate::record_text::{locate, text_file};
use crate::subs::clean_inline_tags;
use crate::timed_transcript::{extract_voice_speaker, parse_timestamp};
use crate::transcript_cleanup::{RecordCue, RecordCues};

/// A text saved this much later than its `.vtt` was corrected by hand.
const EDITED_AFTER: Duration = Duration::from_secs(2);

/// The records whose source was probed again in this run of the app.
static PROBED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// A probe reads only the headers of a local file.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// What the window asks (`open_record_for_item`) and what the app knows of it.
pub(crate) struct Ask {
    pub item_id: String,
    pub track: u32,
    /// The `.txt` the row shows.
    pub path: Option<String>,
    /// The saved results folder.
    pub results: Option<String>,
    /// The stored queue row of `item_id`.
    pub row: Option<Value>,
}

/// Which record a finished row shows. A text that has none yet gets one here.
pub(crate) async fn record_for_item(
    records: Arc<Records>,
    ask: Ask,
    ffprobe: Option<PathBuf>,
) -> Result<Option<String>, String> {
    let looked = blocking(records.clone(), move |store| look(store, &ask)).await?;
    let (record, txt_sha256) = match looked {
        Looked::Show(id) => {
            if let (Some(id), Some(ffprobe)) = (&id, ffprobe.as_deref()) {
                probe_again(records, id, ffprobe).await;
            }
            return Ok(id);
        }
        Looked::Import(mut record, txt_sha256, source) => {
            // Outside the store: a probe takes time.
            if let (Some(source), Some(ffprobe)) = (source, ffprobe.as_deref()) {
                if let Some(duration_ms) = probe_media(ffprobe, &source).await {
                    record.media_path = Some(source);
                    record.duration_ms = duration_ms;
                }
            }
            (record, txt_sha256)
        }
    };
    blocking(records, move |store| {
        store.import_legacy(*record, txt_sha256).map(Some)
    })
    .await
}

/// Probes the source of an imported record that has no media yet, so that one
/// made without ffprobe can still be played. A failure leaves it as it is.
async fn probe_again(records: Arc<Records>, id: &str, ffprobe: &Path) {
    // One try for a record in a run of the app: a second opening while the first
    // probe runs, or after it found no sound, does not start another (card 151).
    if !PROBED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.to_string())
    {
        return;
    }
    let asked = id.to_string();
    let source = blocking(records.clone(), move |store| store.unprobed_source(&asked)).await;
    let Some(source) = source.ok().flatten().as_deref().and_then(media_source) else {
        return;
    };
    let Some(duration_ms) = probe_media(ffprobe, &source).await else {
        return;
    };
    let id = id.to_string();
    let _ = blocking(records, move |store| store.set_media(&id, &source, duration_ms)).await;
}

async fn blocking<T: Send + 'static>(
    records: Arc<Records>,
    work: impl FnOnce(&RecordStore) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        work(store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("records task: {e}"))?
}

enum Looked {
    Show(Option<String>),
    /// A record to make, the hash of the bytes it was read from and the local
    /// source to probe for the player.
    Import(Box<NewRecord>, String, Option<PathBuf>),
}

fn look(store: &RecordStore, ask: &Ask) -> Result<Looked, StoreError> {
    let row = ask.row.as_ref();
    let text_of = |key: &str| row.and_then(|row| row[key].as_str());
    let stored = text_of("transcriptPath");
    let show = || {
        record_store::record_to_show(
            store,
            &ask.item_id,
            ask.track,
            ask.path.as_deref(),
            ask.results.as_deref(),
            stored,
        )
    };
    let found = show()?;
    if found.is_some() {
        return Ok(Looked::Show(found));
    }
    let none = Ok(Looked::Show(None));
    let results = ask.results.as_deref();
    let Some(Ok(txt)) = ask.path.as_deref().map(|p| text_file(p, results, stored)) else {
        return none;
    };
    // Only the file the stored row names: what else the row knows about its
    // source belongs to that text.
    if !stored.is_some_and(|s| is_text_of_row(&txt, s, ask.path.as_deref(), results)) {
        return none;
    }
    // A record holds the path: the file was changed since, so it stays the
    // file's text, or the record was made just now by a second call. Look again.
    if store.holds_text(&txt)? {
        return Ok(Looked::Show(show()?));
    }
    // Unreadable (too large, not UTF-8): the screen says why, as before.
    let Ok(bytes) = crate::brief_input::read_bytes(&txt) else {
        return none;
    };
    let txt_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let Ok(text) = crate::brief_input::text_of(bytes) else {
        return none;
    };
    if text.trim().is_empty() {
        return none;
    }

    let source = text_of("source").unwrap_or_default();
    let link = text_of("kind") == Some("url") || crate::pipeline::is_http_url(source);
    let label = text_of("displayLabel").unwrap_or_default();
    // A list is named for all its videos, a bare link says nothing: the file's
    // name is what the user sees in the folder.
    let list = row.is_some_and(|row| row["subtasks"].as_array().is_some_and(|a| !a.is_empty()));
    let title = if label.trim().is_empty() || list || crate::pipeline::is_http_url(label) {
        txt.file_stem().map(|s| s.to_string_lossy().into_owned())
    } else {
        None
    }
    .unwrap_or_else(|| label.to_string());

    let timed = timed_pair(&txt, &text, results);
    let (cues, provenance_json) = match timed {
        Some(cues) => (RecordCues { cues }, None),
        None => {
            let (cues, paragraph_break) = untimed(&text);
            let provenance = json!({ "paragraphBreak": paragraph_break });
            (cues, Some(provenance.to_string()))
        }
    };
    let record = NewRecord {
        queue_item_id: ask.item_id.clone(),
        track: ask.track,
        title,
        source_kind: if link {
            SourceKindOfRecord::Link
        } else {
            SourceKindOfRecord::Local
        },
        source: source.to_string(),
        media_path: None,
        kept_video: None,
        txt,
        language: text_of("language")
            .or_else(|| text_of("detectedLanguage"))
            .map(str::to_string),
        made_by: MadeBy::Imported,
        voices_from: VoicesFrom::Source,
        duration_ms: None,
        engine: None,
        model: None,
        provenance_json,
        cues,
        words: Vec::new(),
        collapsed: Vec::new(),
        sound: None,
    };
    let local = (!link).then(|| media_source(source)).flatten();
    Ok(Looked::Import(Box::new(record), txt_sha256, local))
}

/// Whether `txt`, a path without links, is the file the row names. A row may spell the
/// results folder through a link to it (card 224): then the window asks by the same
/// spelling, and what that leads to lies in the results folder. The disk is not asked.
fn is_text_of_row(txt: &Path, stored: &str, asked: Option<&str>, results: Option<&str>) -> bool {
    let same = |a: &Path, b: &Path| is_inside(a, b) && is_inside(b, a);
    let Ok(stored) = plain_path(stored) else {
        return false;
    };
    if same(txt, &stored) {
        return true;
    }
    let Some(asked) = asked else { return false };
    // A short (8.3) name of a file may have come to name another one.
    let same_name = match (txt.file_name(), stored.file_name()) {
        (Some(a), Some(b)) => same(Path::new(a), Path::new(b)),
        _ => false,
    };
    same_name
        && plain_path(asked).is_ok_and(|asked| same(&asked, &stored))
        && text_file(asked, results, None).is_ok_and(|inside| same(&inside, txt))
}

/// The paragraphs of a text as they are, and the blank line they are apart by:
/// joined by it again they are the file, byte for byte.
fn untimed(text: &str) -> (RecordCues, &'static str) {
    let paragraph_break = if text.contains("\r\n\r\n") {
        "\r\n\r\n"
    } else {
        "\n\n"
    };
    let mut paragraphs: Vec<String> = Vec::new();
    // Blank lines before the first paragraph stay with it.
    let mut before = String::new();
    for piece in text.split(paragraph_break) {
        match paragraphs.last_mut() {
            _ if !piece.trim().is_empty() => {
                paragraphs.push(std::mem::take(&mut before) + piece);
            }
            Some(last) => {
                last.push_str(paragraph_break);
                last.push_str(piece);
            }
            None => {
                before.push_str(piece);
                before.push_str(paragraph_break);
            }
        }
    }
    let cues = paragraphs
        .into_iter()
        .map(|text| RecordCue::Untimed { text })
        .collect();
    (RecordCues { cues }, paragraph_break)
}

/// The cues of the WebVTT that lies beside the text and says what it says.
fn timed_pair(txt: &Path, text: &str, results: Option<&str>) -> Option<Vec<RecordCue>> {
    let pair = txt.with_extension("vtt");
    // Read under the same rules as the text: no link leading elsewhere.
    let real = locate(pair.to_str()?, results, &|_| true, &|real| {
        is_inside(real, &pair) && is_inside(&pair, real)
    })
    .ok()?;
    // Corrections made in the text are not in the `.vtt`: the text then stands
    // alone, though the two still share their words.
    let saved = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    if let (Some(text_saved), Some(vtt_saved)) = (saved(txt), saved(&real)) {
        let later = text_saved.duration_since(vtt_saved);
        if later.is_ok_and(|later| later > EDITED_AFTER) {
            return None;
        }
    }
    let vtt = crate::brief_input::read(&real).ok()?;
    if !crate::brief_input::is_pair_of(&vtt, text) {
        return None;
    }
    vtt_cues(&vtt).filter(|cues| !cues.is_empty())
}

/// The spoken cues of a WebVTT text; `None` when a time cannot be read, for then
/// the file is not to be trusted for times at all.
fn vtt_cues(vtt: &str) -> Option<Vec<RecordCue>> {
    let time = |value: &str| {
        // Hours may be left out.
        match value.matches(':').count() {
            1 => parse_timestamp(&format!("00:{value}")).ok(),
            _ => parse_timestamp(value).ok(),
        }
    };
    let unescape = |text: &str| {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    };
    let is_timing = |line: &str| {
        line.split_once("-->")
            .is_some_and(|(from, _)| time(from.trim()).is_some())
    };
    let mut cues = Vec::new();
    let mut lines = vtt.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else {
            continue;
        };
        let start_ms = time(from.trim())?;
        let end_ms = time(to.split_whitespace().next()?)?.max(start_ms);
        // A cue ends at a blank line, or at the next timing line without one.
        let mut payload: Vec<&str> = Vec::new();
        while let Some(next) = lines.next_if(|next| !next.trim().is_empty() && !is_timing(next)) {
            payload.push(next);
        }
        let (speaker, body) = extract_voice_speaker(&payload.join(" "));
        let text = unescape(&clean_inline_tags(&body)).trim().to_string();
        if !text.is_empty() {
            cues.push(RecordCue::Speech {
                start_ms,
                end_ms,
                text,
                speaker: speaker.map(|name| unescape(&name)),
            });
        }
    }
    Some(cues)
}

/// The local source worth a look: a media file, named as one. A network path is
/// not touched: looking at it would make this computer sign in to the server.
fn media_source(source: &str) -> Option<PathBuf> {
    let path = plain_path(source).ok()?;
    let may_be = path.is_absolute()
        && !is_network(&path)
        && crate::scan::is_media_file(&path)
        && path.is_file();
    may_be.then_some(path)
}

/// The length of a file ffprobe finds sound in; `None` when it finds none.
async fn probe_media(ffprobe: &Path, source: &Path) -> Option<Option<u64>> {
    let args: Vec<String> = [
        "-v",
        "error",
        // A playlist named like a media file must not send anything anywhere.
        "-protocol_whitelist",
        "file",
        "-show_entries",
        "stream=codec_type:format=duration",
        "-of",
        "json",
    ]
    .into_iter()
    .map(str::to_string)
    .chain([source.to_string_lossy().into_owned()])
    .collect();
    let never = CancellationToken::new();
    let out = crate::pipeline::run_cmd(ffprobe, &args, PROBE_TIMEOUT, &never)
        .await
        .ok()
        .filter(|out| out.status.success())?;
    let facts: Value = serde_json::from_slice(&out.stdout).ok()?;
    let sound = facts["streams"]
        .as_array()?
        .iter()
        .any(|stream| stream["codec_type"] == "audio");
    let seconds = facts["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok());
    sound.then(|| seconds.map(|s| (s * 1_000.0).round() as u64))
}

#[cfg(test)]
#[path = "record_import_tests.rs"]
mod tests;
