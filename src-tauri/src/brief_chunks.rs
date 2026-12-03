//! A long transcript goes to the model in parts: cut between replicas, each
//! part read on its own, the answers put together. A part that could not be
//! processed fails the whole document.

use std::collections::HashSet;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::brief_provider::{
    BriefAnchor, BriefDoc, BriefFrame, BriefProvider, FrameGateDecision,
};
use crate::pipeline::JOB_CANCELLED_MSG;

/// Pieces that must stay together: a cue with its time in WebVTT, a line
/// otherwise. Joined they give `text`.
fn units(text: &str) -> Vec<&str> {
    if !text.contains(" --> ") {
        return text.split_inclusive('\n').collect();
    }
    let mut units = Vec::new();
    let mut start = 0;
    let mut end = 0;
    let mut after_blank = false;
    for line in text.split_inclusive('\n') {
        let blank = line.trim().is_empty();
        if after_blank && !blank {
            units.push(&text[start..end]);
            start = end;
        }
        after_blank = blank;
        end += line.len();
    }
    units.push(&text[start..]);
    units
}

/// Cut a unit longer than `limit` characters after spaces, or anywhere when it
/// has none.
fn cut_long(mut unit: &str, limit: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    while let Some((end, _)) = unit.char_indices().nth(limit) {
        let head = &unit[..end];
        let cut = head
            .rfind(char::is_whitespace)
            .map(|i| i + head[i..].chars().next().map_or(1, char::len_utf8))
            .unwrap_or(end);
        pieces.push(&unit[..cut]);
        unit = &unit[cut..];
    }
    pieces.push(unit);
    pieces
}

/// Parts of at most `limit` characters that joined give `text`.
pub(crate) fn split_transcript(text: &str, limit: usize) -> Vec<&str> {
    let limit = limit.max(1);
    if text.chars().nth(limit).is_none() {
        return vec![text];
    }
    let mut parts = Vec::new();
    let (mut start, mut end, mut size) = (0, 0, 0);
    for unit in units(text).into_iter().flat_map(|u| cut_long(u, limit)) {
        let chars = unit.chars().count();
        if size + chars > limit && end > start {
            parts.push(&text[start..end]);
            start = end;
            size = 0;
        }
        end += unit.len();
        size += chars;
    }
    parts.push(&text[start..]);
    parts
}

/// Time of the first cue of a part, in seconds.
fn first_cue(part: &str) -> Option<f64> {
    part.lines()
        .filter_map(|line| line.split_once("-->"))
        .find_map(|(start, _)| crate::brief_provider::parse_timestamp(start.trim()))
}

/// The screenshots of each part: by their time, or evenly when the transcript
/// carries none.
fn frames_by_part(parts: &[&str], frames: &[BriefFrame]) -> Vec<Vec<BriefFrame>> {
    let starts: Vec<Option<f64>> = parts.iter().map(|p| first_cue(p)).collect();
    let timed = starts.iter().any(Option::is_some);
    let mut out = vec![Vec::new(); parts.len()];
    for (i, frame) in frames.iter().enumerate() {
        let part = if timed {
            starts
                .iter()
                .rposition(|s| s.is_some_and(|s| s <= frame.seconds))
                .unwrap_or(0)
        } else {
            i * parts.len() / frames.len()
        };
        out[part].push(frame.clone());
    }
    out
}

/// Append what is not there yet; `key` says when two entries are the same.
fn add_new<T>(all: &mut Vec<T>, more: Vec<T>, key: impl Fn(&T) -> String) {
    let mut seen: HashSet<String> = all.iter().map(&key).collect();
    for item in more {
        if seen.insert(key(&item)) {
            all.push(item);
        }
    }
}

/// Everything the parts found, in their order. Title, summary and purpose are
/// folded separately.
fn merge(parts: Vec<BriefDoc>) -> BriefDoc {
    let mut all = BriefDoc::default();
    for part in parts {
        if all.date.is_empty() {
            all.date = part.date;
        }
        all.doc_mode = part.doc_mode;
        all.source = part.source;
        all.without_frames |= part.without_frames;
        let text = |s: &String| s.trim().to_lowercase();
        add_new(&mut all.attendees, part.attendees, text);
        add_new(&mut all.scope_in, part.scope_in, text);
        add_new(&mut all.scope_out, part.scope_out, text);
        add_new(&mut all.acceptance_criteria, part.acceptance_criteria, text);
        add_new(&mut all.release_notes, part.release_notes, text);
        add_new(&mut all.glossary, part.glossary, |g| text(&g.term));
        add_new(&mut all.formulas, part.formulas, |f| {
            format!("{}\n{}", text(&f.name), text(&f.formula))
        });
        add_new(&mut all.work_items, part.work_items, |w| text(&w.id));
        add_new(&mut all.risks, part.risks, |r| text(&r.text));
        add_new(&mut all.edge_cases, part.edge_cases, |e| text(&e.case));
        // Marks differ between parts, so these are repeated only word for word.
        all.decisions.extend(part.decisions);
        all.action_items.extend(part.action_items);
        all.open_questions.extend(part.open_questions);
        all.business_rules.extend(part.business_rules);
        all.worked_examples.extend(part.worked_examples);
        all.screenshot_annotations
            .extend(part.screenshot_annotations);
    }
    // Every part numbered its rules from one.
    for (i, rule) in all.business_rules.iter_mut().enumerate() {
        rule.id = format!("BR-{:02}", i + 1);
    }
    all
}

/// A provider that hands the wrapped one a long transcript part by part.
pub(crate) struct InParts<'a> {
    pub provider: &'a dyn BriefProvider,
    /// Longest part, in characters.
    pub limit: usize,
    /// Where "Part N of M" goes.
    pub progress: &'a (dyn Fn(String) + Send + Sync),
}

impl InParts<'_> {
    /// Put the texts of the parts into one: group by group while they do not
    /// fit in one request, then the groups again.
    async fn fold(
        &self,
        mut texts: Vec<String>,
        cancel: &CancellationToken,
    ) -> Result<(String, String), String> {
        let mut title = String::new();
        while texts.len() > 1 {
            let mut groups: Vec<Vec<String>> = Vec::new();
            let mut size = 0;
            for text in texts {
                let chars = text.chars().count();
                // At least two to a group, so that every level gets shorter.
                match groups.last_mut() {
                    Some(group) if group.len() < 2 || size + chars <= self.limit => {
                        size += chars;
                        group.push(text);
                    }
                    _ => {
                        size = chars;
                        groups.push(vec![text]);
                    }
                }
            }
            texts = Vec::new();
            for group in groups {
                if cancel.is_cancelled() {
                    return Err(JOB_CANCELLED_MSG.to_string());
                }
                if group.len() == 1 {
                    texts.extend(group);
                    continue;
                }
                (self.progress)(format!("Combining {} part summaries…", group.len()));
                let folded = self
                    .provider
                    .fold_summaries(&group.join("\n\n"), cancel)
                    .await
                    .map_err(|e| match e.as_str() {
                        JOB_CANCELLED_MSG => e,
                        _ => format!("Combining the parts failed: {e}"),
                    })?;
                title = folded.title;
                texts.push(folded.summary);
            }
        }
        Ok((title, texts.pop().unwrap_or_default()))
    }
}

#[async_trait]
impl BriefProvider for InParts<'_> {
    async fn detect_moments(
        &self,
        transcript: &str,
        min_anchors: usize,
        max_anchors: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<BriefAnchor>, String> {
        let parts = split_transcript(transcript, self.limit);
        if parts.len() == 1 {
            return self
                .provider
                .detect_moments(transcript, min_anchors, max_anchors, cancel)
                .await;
        }
        let total = parts.len();
        let most = max_anchors.div_ceil(total).max(1);
        let least = (min_anchors / total).min(most);
        let mut found = Vec::new();
        let mut failure = None;
        for (i, part) in parts.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            (self.progress)(format!("Choosing moments: part {} of {total}…", i + 1));
            match self
                .provider
                .detect_moments(part, least, most, cancel)
                .await
            {
                Ok(anchors) => found.extend(anchors),
                Err(e) if e == JOB_CANCELLED_MSG => return Err(e),
                // A part with nothing to show is not an error of the others.
                Err(e) => failure = Some(e),
            }
        }
        match failure {
            Some(e) if found.is_empty() => Err(e),
            _ => {
                // The most important ones, then back in the order of the call.
                found.sort_by(|a, b| b.importance.cmp(&a.importance));
                found.truncate(max_anchors);
                found.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
                Ok(found)
            }
        }
    }

    async fn generate_doc(
        &self,
        transcript: &str,
        frames: &[BriefFrame],
        source_name: &str,
        cancel: &CancellationToken,
    ) -> Result<BriefDoc, String> {
        let parts = split_transcript(transcript, self.limit);
        if parts.len() == 1 {
            return self
                .provider
                .generate_doc(transcript, frames, source_name, cancel)
                .await;
        }
        let total = parts.len();
        let mut docs = Vec::with_capacity(total);
        for (i, (part, frames)) in parts
            .iter()
            .zip(frames_by_part(&parts, frames))
            .enumerate()
        {
            if cancel.is_cancelled() {
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            let number = i + 1;
            (self.progress)(format!("Part {number} of {total}…"));
            let sent = format!(
                "[This is part {number} of {total} of one recording; the timestamps count from \
                 the start of the whole recording.]\n\n{part}"
            );
            let doc = self
                .provider
                .generate_doc(&sent, &frames, source_name, cancel)
                .await
                .map_err(|e| match e.as_str() {
                    JOB_CANCELLED_MSG => e,
                    _ => format!("part {number} of {total} was not processed: {e}"),
                })?;
            docs.push(doc);
        }

        let texts = |pick: fn(&BriefDoc) -> &String| -> Vec<String> {
            docs.iter()
                .map(pick)
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .collect()
        };
        let summaries = texts(|d| &d.summary);
        let purposes = texts(|d| &d.purpose);
        let first_title = texts(|d| &d.title).into_iter().next().unwrap_or_default();
        let (title, summary) = self.fold(summaries, cancel).await?;
        let (purpose_title, purpose) = self.fold(purposes, cancel).await?;

        let mut all = merge(docs);
        all.title = [title, purpose_title, first_title]
            .into_iter()
            .find(|t| !t.trim().is_empty())
            .unwrap_or_default();
        all.summary = summary;
        all.purpose = purpose;
        Ok(all)
    }

    async fn gate_frames(
        &self,
        frames: &[BriefFrame],
        cancel: &CancellationToken,
    ) -> Result<Vec<FrameGateDecision>, String> {
        self.provider.gate_frames(frames, cancel).await
    }
}
