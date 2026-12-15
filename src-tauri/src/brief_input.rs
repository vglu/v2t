//! A finished transcript as the input of a summary (card 85): TXT, SRT or VTT,
//! ours or the user's. The file is only read.

use std::collections::HashSet;
use std::path::Path;

use crate::brief_provider::BriefDoc;

#[derive(Clone)]
pub(crate) struct TranscriptInput {
    /// Plain text; for SRT and VTT, the file itself in WebVTT form.
    pub text: String,
    /// The timed form, when there is one.
    pub vtt: Option<String>,
}

impl TranscriptInput {
    /// What goes to the model.
    pub fn for_model(&self) -> &str {
        self.vtt.as_deref().unwrap_or(&self.text)
    }

    /// Whether there is anything to summarize.
    pub fn has_text(&self) -> bool {
        match &self.vtt {
            Some(vtt) => has_cue_text(vtt),
            None => !self.text.trim().is_empty(),
        }
    }

    /// Whether the text says when anything was said.
    pub fn is_timed(&self) -> bool {
        self.vtt.is_some() || self.text.lines().any(starts_with_time)
    }
}

/// `00:12 …`, `1:02:03 …`, `[00:12] …`.
fn starts_with_time(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches(['[', '(']);
    let Some((first, rest)) = line.split_once(':') else {
        return false;
    };
    (1..=2).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_digit())
        && rest.len() >= 2
        && rest.bytes().take(2).all(|b| b.is_ascii_digit())
}

fn without_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// Far above any real transcript (tens of hours of speech); a larger file is
/// something else, and is not read into memory.
const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// The refusals begin with a code the window translates.
pub(crate) fn read(path: &Path) -> Result<String, String> {
    text_of(read_bytes(path)?)
}

/// The bytes of a file [`read`] takes, as they are on disk.
pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let unreadable = |e: std::io::Error| format!("Could not read transcript: {e}");
    if std::fs::metadata(path).map_err(unreadable)?.len() > MAX_BYTES {
        return Err(
            "transcript-too-large: The transcript file is over 5 MB; \
             a summary is made from smaller files"
                .to_string(),
        );
    }
    std::fs::read(path).map_err(unreadable)
}

/// The text of those bytes, without a byte order mark.
pub(crate) fn text_of(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes)
        .map(without_bom)
        .map_err(|_| "transcript-not-utf8: The transcript is not UTF-8 text".to_string())
}

/// The words of a text, lower case; numbers (times, counters) are left out.
fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().any(char::is_alphabetic))
        .map(str::to_lowercase)
        .collect()
}

/// Whether a WebVTT says what the text says: four words of five, both ways.
/// A file that only shares the name (other subtitles, another take) does not.
pub(crate) fn is_pair_of(vtt: &str, text: &str) -> bool {
    let mut in_cue = false;
    let mut said = String::new();
    for line in vtt.lines() {
        if line.contains("-->") {
            in_cue = true;
        } else if line.trim().is_empty() {
            in_cue = false;
        } else if in_cue {
            // Without `<v Name>` and other tags.
            let mut tag = false;
            said.extend(line.chars().filter(|&c| match c {
                '<' => {
                    tag = true;
                    false
                }
                '>' => {
                    tag = false;
                    false
                }
                _ => !tag,
            }));
            said.push('\n');
        }
    }
    let (said, written) = (words(&said), words(text));
    let shared = said.intersection(&written).count();
    shared > 0 && shared * 5 >= said.len() * 4 && shared * 5 >= written.len() * 4
}

/// SubRip → WebVTT: the counters go, the comma of a time becomes a point.
fn srt_to_vtt(srt: &str) -> String {
    let lines: Vec<&str> = srt.lines().collect();
    let mut out = String::from("WEBVTT\n\n");
    for (i, line) in lines.iter().enumerate() {
        let counter = !line.trim().is_empty()
            && line.trim().bytes().all(|b| b.is_ascii_digit())
            && lines.get(i + 1).is_some_and(|next| next.contains("-->"));
        if counter {
            continue;
        }
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Whether any cue of a WebVTT text says something.
fn has_cue_text(vtt: &str) -> bool {
    let mut in_cue = false;
    vtt.lines().any(|line| {
        if line.contains("-->") {
            in_cue = true;
            return false;
        }
        if line.trim().is_empty() {
            in_cue = false;
        }
        in_cue
    })
}

pub(crate) fn read_input(path: &Path) -> Result<TranscriptInput, String> {
    let kind = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let empty = || "The file has no text to summarize".to_string();
    match kind.as_str() {
        "txt" => {
            let text = read(path)?;
            if text.trim().is_empty() {
                return Err(empty());
            }
            // The timed pair of our own transcripts; a neighbour with other
            // words is left alone.
            let pair = path.with_extension("vtt");
            let vtt = pair
                .is_file()
                .then(|| read(&pair).ok())
                .flatten()
                .filter(|vtt| is_pair_of(vtt, &text));
            Ok(TranscriptInput { text, vtt })
        }
        "srt" | "vtt" => {
            let raw = read(path)?;
            let vtt = if kind == "srt" { srt_to_vtt(&raw) } else { raw };
            if !has_cue_text(&vtt) {
                return Err(empty());
            }
            Ok(TranscriptInput {
                text: vtt.clone(),
                vtt: Some(vtt),
            })
        }
        _ => Err("A summary is made from a TXT, SRT or VTT file".to_string()),
    }
}

/// A text without times has no moments to point at: whatever the model wrote
/// there is invented.
pub(crate) fn drop_marks(doc: &mut BriefDoc) {
    doc.decisions
        .iter_mut()
        .chain(doc.open_questions.iter_mut())
        .map(|item| &mut item.timestamp)
        .chain(doc.action_items.iter_mut().map(|item| &mut item.timestamp))
        .chain(doc.business_rules.iter_mut().map(|rule| &mut rule.timestamp))
        .chain(doc.worked_examples.iter_mut().map(|ex| &mut ex.timestamp))
        .for_each(String::clear);
}

/// `stem`, or `stem (2)`, …: the first under which neither document nor saved
/// result exists.
pub(crate) fn free_stem(dir: &Path, stem: &str, suffix: &str) -> String {
    let result = |name: &str| match suffix {
        "brief" => format!("{name}.brief.json"),
        _ => format!("{name}.{suffix}.brief.json"),
    };
    let taken = |name: &str| {
        ["pdf", "md"]
            .iter()
            .any(|ext| dir.join(format!("{name}.{suffix}.{ext}")).exists())
            || dir.join(result(name)).exists()
    };
    std::iter::once(stem.to_string())
        .chain((2..).map(|k| format!("{stem} ({k})")))
        .find(|name| !taken(name))
        .expect("an unbounded series of names")
}
