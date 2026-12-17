//! Export of a record's current text (card 149): TXT, SRT, VTT and JSON from the
//! record, never from the result files. The path comes from the system's save
//! window ([`SaveChooser`]), and no result file is written over.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api_folders::plain_path;
use crate::brief_input::TranscriptInput;
use crate::output_names::OutputLaw;
use crate::output_template::sanitize_filename_segment;
use crate::record_store::{plain_text, Phrase, RecordDoc, RecordStore};
use crate::settings_file::write_atomic;
use crate::timed_transcript::{format_srt, format_webvtt, TimedSegment};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Txt,
    Srt,
    Vtt,
    Json,
}

impl Format {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Format::Txt => "txt",
            Format::Srt => "srt",
            Format::Vtt => "vtt",
            Format::Json => "json",
        }
    }
}

pub(crate) struct Request<'a> {
    pub record_id: &'a str,
    pub format: Format,
    /// "Copy with times", which TXT follows too.
    pub stamps: bool,
    /// The window's words: `{n}` of an unnamed speaker, `{from}` and `{to}` of a
    /// span that was not transcribed.
    pub speaker_label: &'a str,
    pub lost_label: &'a str,
    /// The results folder, offered when the record names no text file.
    pub results: Option<&'a str>,
}

/// The system's "save as" window. `None`: it was closed.
pub(crate) trait SaveChooser {
    fn choose(
        &self,
        folder: Option<&Path>,
        name: &str,
        format: Format,
    ) -> Result<Option<PathBuf>, String>;
}

const NO_TIMINGS: &str = "record-no-timings: This record has no phrase times";
const NO_TEXT: &str = "record-empty-text: This record has no text left";
const WOULD_REPLACE: &str = "export-would-replace-result: This file holds a result of the app";

/// The contents of an export of the record's current text.
pub(crate) fn export_body(
    doc: &RecordDoc,
    format: Format,
    stamps: bool,
    speaker_label: &str,
    lost_label: &str,
) -> Result<String, String> {
    // Nothing said, nothing to save: an empty file must not be reported as saved.
    if format != Format::Json && said(doc).next().is_none() {
        return Err(NO_TEXT.to_string());
    }
    match format {
        Format::Txt => Ok(plain_text(doc, stamps, speaker_label, lost_label)),
        Format::Srt => format_srt(&cues(doc, speaker_label, format)?),
        Format::Vtt => format_webvtt(&cues(doc, speaker_label, format)?),
        Format::Json => json(doc),
    }
}

/// A phrase an edit left without text is left out, as "Copy text" does.
fn said(doc: &RecordDoc) -> impl Iterator<Item = &Phrase> {
    doc.phrases
        .iter()
        .filter(|phrase| phrase.lost.is_some() || !phrase.text.trim().is_empty())
}

/// Phrases as subtitle cues. A lost span is a cue with the marker of the `.vtt`
/// and no speaker.
fn cues(doc: &RecordDoc, speaker_label: &str, format: Format) -> Result<Vec<TimedSegment>, String> {
    if !doc.has_times {
        return Err(NO_TIMINGS.to_string());
    }
    said(doc)
        .map(|phrase| {
            let (Some(start_ms), Some(end_ms)) = (phrase.start_ms, phrase.end_ms) else {
                return Err(NO_TIMINGS.to_string());
            };
            let speaker = doc
                .speakers
                .iter()
                .find(|s| Some(s.id) == phrase.speaker_id && phrase.lost.is_none())
                .map(|s| match &s.name {
                    Some(name) => name.clone(),
                    None => speaker_label.replace("{n}", &s.ordinal.to_string()),
                });
            let mut text = phrase.text.clone();
            let speaker = match format {
                Format::Vtt => {
                    // Typed text must not stand for the record's speaker.
                    text = text.replace("<v ", "&lt;v ");
                    speaker.map(|name| voice_name(&name))
                }
                _ => speaker.map(|name| name.replace(['\r', '\n'], " ")),
            };
            Ok(TimedSegment {
                start_ms,
                // A cue must last: a phrase of no length gets one millisecond.
                end_ms: end_ms.max(start_ms + 1),
                text,
                speaker,
            })
        })
        .collect()
}

/// What a WebVTT voice name may hold; `format_webvtt` would show anything else
/// as a replacement character.
fn voice_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '\''))
        .collect();
    if kept.trim().is_empty() {
        name.to_string()
    } else {
        kept.trim().to_string()
    }
}

/// `v2t-transcript/1` (`docs/schemas/v2t-transcript-1.schema.json`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Transcript<'a> {
    schema: &'static str,
    title: &'a str,
    language: Option<&'a str>,
    duration_ms: Option<u64>,
    method: &'a str,
    speakers: Vec<Voice<'a>>,
    phrases: Vec<Said<'a>>,
}

#[derive(Serialize)]
struct Voice<'a> {
    id: i64,
    name: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Said<'a> {
    id: i64,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    speaker: Option<i64>,
    text: &'a str,
    kind: &'a str,
}

/// A title as it may leave the app: a disk path (`C:\`, `/`, `\\server`, `~/`,
/// `file:`) gives its last part only; a web address keeps its scheme, host and
/// path, but no user name, query or fragment.
fn safe_title(title: &str) -> String {
    let title = title.trim();
    let last = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let bytes = title.as_bytes();
    let drive = bytes.len() > 2 && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
    if drive || title.starts_with(['/', '\\']) || title.starts_with("~/") || title.starts_with("~\\") {
        return last(title);
    }
    let lower = title.to_ascii_lowercase();
    if lower.starts_with("file:") {
        return match reqwest::Url::parse(title) {
            Ok(url) => last(url.path()),
            Err(_) => last(title),
        };
    }
    if ["http://", "https://", "ftp://"].iter().any(|scheme| lower.starts_with(scheme)) {
        if let Ok(url) = reqwest::Url::parse(title) {
            let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
            return format!("{}://{}{port}{}", url.scheme(), url.host_str().unwrap_or_default(), url.path());
        }
    }
    title.to_string()
}

fn json(doc: &RecordDoc) -> Result<String, String> {
    let transcript = Transcript {
        schema: "v2t-transcript/1",
        title: &safe_title(&doc.title),
        language: doc.language.as_deref(),
        duration_ms: doc.duration_ms,
        method: &doc.made_by,
        speakers: doc
            .speakers
            .iter()
            .map(|s| Voice {
                id: s.id,
                name: s.name.as_deref(),
            })
            .collect(),
        phrases: said(doc)
            .map(|p| Said {
                id: p.id,
                start_ms: p.start_ms,
                end_ms: p.end_ms,
                speaker: p.speaker_id,
                text: &p.text,
                kind: &p.kind,
            })
            .collect(),
    };
    serde_json::to_string_pretty(&transcript).map_err(|e| format!("export-failed: {e}"))
}

/// The folder and the name without ending to propose: those of the record's text
/// file, else the results folder and the title.
fn proposed(txt: Option<&str>, title: &str, results: Option<&str>) -> (Option<PathBuf>, String) {
    // The stored path is case-folded: the disk knows how the name is written.
    let real = txt
        .and_then(|txt| fs::canonicalize(txt).ok())
        .and_then(|real| plain_path(real.to_str()?).ok());
    let folder = real
        .as_deref()
        .or(txt.map(Path::new))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| results.filter(|r| !r.trim().is_empty()).map(PathBuf::from))
        .filter(|folder| folder.is_dir());
    let stem = real
        .as_deref()
        .and_then(Path::file_stem)
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| sanitize_filename_segment(&safe_title(title)));
    (folder, stem)
}

/// `stem.ext`, or `stem (2).ext`, …: the first that no file has.
fn free_name(folder: Option<&Path>, stem: &str, extension: &str) -> String {
    let first = format!("{stem}.{extension}");
    let Some(folder) = folder else {
        return first;
    };
    std::iter::once(first)
        .chain((2..).map(|k| format!("{stem} ({k}).{extension}")))
        .find(|name| !folder.join(name).exists())
        .expect("an unbounded series of names")
}

/// Whether writing to `path` would take away a result: a file the owner registry
/// names (or the registry itself), a text of a record or its subtitles, or the
/// information or summary file of a result.
fn holds_a_result(store: &RecordStore, law: &OutputLaw, path: &Path) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name.ends_with(".info.json") || name.ends_with(".brief.json") || law.is_recorded(path) {
        return Ok(true);
    }
    let text_or_subtitles = [".txt", ".vtt", ".srt"].iter().any(|e| name.ends_with(e));
    Ok(text_or_subtitles
        && store
            .holds_text(&path.with_extension("txt"))
            .map_err(|e| format!("export-failed: {e}"))?)
}

/// `path` with its folder resolved, as the disk spells it.
fn resolved(path: &Path) -> PathBuf {
    match (fs::canonicalize(path), path.parent(), path.file_name()) {
        (Ok(real), _, _) => real,
        (Err(_), Some(parent), Some(name)) => fs::canonicalize(parent)
            .map(|parent| parent.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

/// Whether `path` lies in the folders the app keeps its data in.
fn in_app_folder(store: &RecordStore, path: &Path) -> bool {
    let path = resolved(path);
    store
        .own_folders()
        .iter()
        .any(|folder| path.starts_with(resolved(folder)))
}

/// Saves the record's current text where the person says. `None`: the window was
/// closed, and nothing was written.
pub(crate) fn export_record(
    store: &RecordStore,
    law: &OutputLaw,
    request: &Request<'_>,
    window: &dyn SaveChooser,
) -> Result<Option<PathBuf>, String> {
    let failed = |e: crate::record_store::StoreError| format!("export-failed: {e}");
    let doc = store.read(request.record_id).map_err(failed)?;
    // Before the window: a refusal asks for no name.
    let body = export_body(
        &doc,
        request.format,
        request.stamps,
        request.speaker_label,
        request.lost_label,
    )?;
    let txt = store.text_file_of(request.record_id).map_err(failed)?;
    let extension = request.format.extension();
    let (folder, stem) = proposed(txt.as_deref(), &doc.title, request.results);
    let name = free_name(folder.as_deref(), &stem, extension);
    let Some(mut path) = window.choose(folder.as_deref(), &name, request.format)? else {
        return Ok(None);
    };

    let has_ending = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if !has_ending {
        // The window asked about the name it showed, not about this one: a file
        // that is there stays.
        let typed = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| stem.clone());
        let beside = path.parent().map(Path::to_path_buf);
        path.set_file_name(free_name(beside.as_deref(), &typed, extension));
    }
    // A link is judged, and written, as the file it leads to.
    let target = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    // That file must be of this kind too, and none of the app's own (settings,
    // queue, records).
    let own = target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if !own
        || in_app_folder(store, &target)
        || holds_a_result(store, law, &path)?
        || holds_a_result(store, law, &target)?
    {
        return Err(WOULD_REPLACE.to_string());
    }
    write_atomic(&target, body.as_bytes()).map_err(|e| format!("export-failed: {e}"))?;
    Ok(Some(path))
}

/// What "Update the text file in the folder" did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Updated {
    /// The file now holds the record's current text.
    Written(PathBuf),
    /// The file was changed outside the app (ADR 0010): it is as it was, and this
    /// free name is offered for the current text.
    ChangedOutside { suggested: PathBuf },
}

const NO_TEXT_FILE: &str = "update-no-file: This record has no text file in the folder";

/// Writes the record's current text into the `.txt` it was published to, unless
/// that file was changed outside the app: then nothing is written over it. With
/// `save_as_new` (after the offer) the text goes to a free name beside it, and the
/// record keeps pointing at the old file.
pub(crate) fn update_text_file(
    store: &RecordStore,
    record_id: &str,
    stamps: bool,
    speaker_label: &str,
    lost_label: &str,
    save_as_new: bool,
) -> Result<Updated, String> {
    let failed = |e: crate::record_store::StoreError| format!("export-failed: {e}");
    let doc = store.read(record_id).map_err(failed)?;
    let (stored, published) = store.text_file_state(record_id).map_err(failed)?;
    let stored = stored.ok_or_else(|| NO_TEXT_FILE.to_string())?;
    // The stored path is case-folded: the disk knows how the name is written.
    let path = fs::canonicalize(&stored)
        .ok()
        .and_then(|real| plain_path(real.to_str()?).ok())
        .unwrap_or_else(|| PathBuf::from(&stored));
    // A text file must not be made empty by an edit that deleted every word.
    if said(&doc).next().is_none() {
        return Err(NO_TEXT.to_string());
    }
    let body = plain_text(&doc, stamps, speaker_label, lost_label);

    let now = path
        .is_file()
        .then(|| crate::timed_transcript::sha256_file_hex(&path))
        .transpose()?;
    // A file whose hash was never noted cannot be shown to be the app's own.
    let changed = match (&now, &published) {
        (Some(now), Some(published)) => now != published,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if changed {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = path.parent().filter(|f| f.is_dir());
        let suggested = folder
            .map(|f| f.join(free_name(Some(f), &stem, "txt")))
            .unwrap_or_else(|| PathBuf::from(free_name(None, &stem, "txt")));
        if !save_as_new {
            return Ok(Updated::ChangedOutside { suggested });
        }
        let temp = crate::output_names::temp_path_in(suggested.parent().unwrap_or(Path::new(".")), "txt");
        fs::write(&temp, body.as_bytes()).map_err(|e| format!("export-failed: {e}"))?;
        // A file that appeared under the name meanwhile is never replaced.
        return match crate::output_names::publish_file(
            &temp,
            &suggested,
            crate::output_names::WriteMode::NoClobber,
        ) {
            Ok(()) => Ok(Updated::Written(suggested)),
            Err(e) => {
                let _ = fs::remove_file(&temp);
                Err(format!("export-failed: {e:?}"))
            }
        };
    }
    write_atomic(&path, body.as_bytes()).map_err(|e| format!("export-failed: {e}"))?;
    if let Ok(hash) = crate::timed_transcript::sha256_file_hex(&path) {
        store.note_text_hash(record_id, &hash).map_err(failed)?;
    }
    Ok(Updated::Written(path))
}

/// What a summary reads when the record of `txt` was changed in the app: its
/// current text, with times when the record has them. `txt` may also be the
/// record's own `.vtt` or `.srt`. `None`: the files are read. A record whose
/// words were all removed gives an input without text, which no summary is
/// made of ([`TranscriptInput::has_text`]).
pub(crate) fn edited_input(store: &RecordStore, file: &Path) -> Option<TranscriptInput> {
    let timed = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vtt") || e.eq_ignore_ascii_case("srt"));
    let txt = if timed { file.with_extension("txt") } else { file.to_path_buf() };
    let doc = store.edited_doc_of(&txt).ok().flatten()?;
    if timed {
        // Only the subtitles that say what the record's text says.
        let subtitles = crate::brief_input::read_input(file).ok()?.vtt?;
        let published = crate::brief_input::read(&txt).ok()?;
        if !crate::brief_input::is_pair_of(&subtitles, &published) {
            return None;
        }
    }
    let spoken = doc
        .phrases
        .iter()
        .any(|p| p.lost.is_none() && !p.text.trim().is_empty());
    if !spoken {
        return Some(TranscriptInput {
            text: String::new(),
            vtt: None,
        });
    }
    let body = |format| {
        export_body(&doc, format, false, "Speaker {n}", "[Not transcribed: {from}-{to}]").ok()
    };
    match body(Format::Vtt) {
        Some(vtt) => Some(TranscriptInput {
            text: vtt.clone(),
            vtt: Some(vtt),
        }),
        None => Some(TranscriptInput {
            text: body(Format::Txt)?,
            vtt: None,
        }),
    }
}

#[cfg(test)]
#[path = "record_export_tests.rs"]
mod tests;
