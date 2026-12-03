//! Write FDD / Brief as Markdown (video-to-spec style) next to the PDF.

use std::path::{Path, PathBuf};

use crate::brief_pdf::normalize_timestamp_display;
use crate::brief_provider::{BriefDoc, BriefFrame};
use crate::settings::BriefDocMode;
use crate::settings_file;

/// Markdown and screenshots prepared on disk but not yet published.
/// Dropping it removes both and leaves the previous document untouched.
pub struct StagedMarkdown {
    path: PathBuf,
    file: settings_file::Staged,
    shots_dir: Option<tempfile::TempDir>,
}

impl StagedMarkdown {
    /// The copied screenshots; they stay at these paths after `commit`.
    pub fn screenshots(&self) -> Vec<PathBuf> {
        let Some(dir) = &self.shots_dir else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        files.sort();
        files
    }

    pub fn commit(self) -> Result<PathBuf, String> {
        self.file.commit().map_err(|e| format!("write markdown: {e}"))?;
        if let Some(dir) = self.shots_dir {
            let _ = dir.keep();
        }
        Ok(self.path)
    }
}

/// Prepare `{stem}.fdd.md` / `{stem}.brief.md` and copy frames into a new sibling directory.
///
/// Screenshot links are relative. Each export gets its own directory, including retries.
pub fn stage_design_markdown(
    doc: &BriefDoc,
    frames: &[BriefFrame],
    out_dir: &Path,
    stem: &str,
) -> Result<StagedMarkdown, String> {
    let suffix = doc.doc_mode.pdf_suffix();
    let md_path = out_dir.join(format!("{stem}.{suffix}.md"));
    let mut copied: Vec<(BriefFrame, String)> = Vec::new();
    let shots_dir = if frames.is_empty() {
        None
    } else {
        let prefix = format!("{}-{suffix}-screenshots-", sanitize_file_stem(stem));
        let dir = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(out_dir)
            .map_err(|e| format!("create screenshots dir: {e}"))?;
        let dir_name = dir
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Invalid screenshot directory name")?;
        for frame in frames.iter().filter(|frame| frame.path.is_file()) {
            let safe = sanitize_file_stem(&frame.label);
            let name = format!("{:02}_{safe}.png", frame.index + 1);
            std::fs::copy(&frame.path, dir.path().join(&name))
                .map_err(|e| format!("copy screenshot {}: {e}", frame.path.display()))?;
            copied.push((frame.clone(), format!("{dir_name}/{name}")));
        }
        Some(dir)
    };

    let mut body = match doc.doc_mode {
        BriefDocMode::Fdd => render_fdd_md(doc, &copied),
        BriefDocMode::Brief => render_brief_md(doc, &copied),
    };
    if doc.without_frames {
        // Under the title.
        let at = body.find("\n\n").map_or(body.len(), |i| i + 2);
        body.insert_str(
            at,
            "> Without frames: the model does not accept images, so this document is made from \
             the text only.\n\n",
        );
    }

    let file = settings_file::stage(&md_path, body.as_bytes())
        .map_err(|e| format!("write markdown: {e}"))?;
    Ok(StagedMarkdown {
        path: md_path,
        file,
        shots_dir: shots_dir.filter(|_| !copied.is_empty()),
    })
}

fn render_fdd_md(doc: &BriefDoc, frames: &[(BriefFrame, String)]) -> String {
    let mut o = String::new();
    let title = if doc.title.is_empty() {
        "Functional Specification"
    } else {
        doc.title.as_str()
    };
    o.push_str(&format!("# {}\n\n", md_line(title)));
    if !doc.date.is_empty() {
        o.push_str(&format!("**Date:** {}\n\n", md_line(&doc.date)));
    }
    if !doc.source.is_empty() {
        o.push_str(&format!("**Source:** `{}`\n\n", doc.source.replace('`', "'")));
    }
    if doc.has_transcript_gaps {
        o.push_str(
            "> Note: Transcript may contain ASR gaps. Verify decisions against the recording.\n\n",
        );
    }

    o.push_str("## 1. Purpose & Scope\n\n");
    let purpose = if !doc.purpose.is_empty() {
        doc.purpose.as_str()
    } else {
        doc.summary.as_str()
    };
    if purpose.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        o.push_str(&md_block(purpose));
        o.push_str("\n\n");
    }
    o.push_str("**In scope**\n\n");
    push_bullets(&mut o, &doc.scope_in);
    o.push_str("\n**Out of scope**\n\n");
    push_bullets(&mut o, &doc.scope_out);

    maybe_embed_near(&mut o, frames, 0);

    o.push_str("\n## 2. Glossary & Data Dictionary\n\n");
    if doc.glossary.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        o.push_str("| Term | Meaning | Source | Type/Format |\n| --- | --- | --- | --- |\n");
        for g in &doc.glossary {
            o.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                md_line(&g.term),
                md_line(&g.meaning),
                md_line(&g.source),
                md_line(&g.type_format)
            ));
        }
        o.push('\n');
    }

    o.push_str("## 3. Business Rules\n\n");
    if doc.business_rules.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        for br in &doc.business_rules {
            let ts = ts_line(&br.timestamp);
            o.push_str(&format!(
                "**{}**  \n{}{ts}\n\n",
                md_line(&br.id),
                md_line(&br.text)
            ));
            // Inline screenshots evidencing this rule
            for &ref_idx in &br.screenshot_refs {
                if let Some((frame, rel)) = frames.iter().find(|(f, _)| f.index == ref_idx) {
                    let alt = if frame.caption.is_empty() {
                        frame.label.replace('_', " ")
                    } else {
                        frame.caption.clone()
                    };
                    o.push_str(&format!("![{}]({rel})\n\n", md_line(&alt)));
                }
            }
        }
    }

    o.push_str("## 4. Calculations & Formulas\n\n");
    if doc.formulas.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        for f in &doc.formulas {
            let name = if f.name.is_empty() { "Formula" } else { f.name.as_str() };
            o.push_str(&format!("### {}\n\n", md_line(name)));
            if !f.formula.is_empty() {
                // A fence the formula cannot close.
                let mut fence = "```".to_string();
                while f.formula.contains(&fence) {
                    fence.push('`');
                }
                o.push_str(&format!("{fence}\n{}\n{fence}\n\n", f.formula));
            }
            if !f.inputs.is_empty() {
                o.push_str(&format!("**Inputs:** {}\n\n", md_line(&f.inputs)));
            }
            if !f.example.is_empty() {
                o.push_str(&format!("**Example:** {}\n\n", md_line(&f.example)));
            }
        }
    }

    o.push_str("## 5. Worked Examples\n\n");
    if doc.worked_examples.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        for ex in &doc.worked_examples {
            let ts = ts_line(&ex.timestamp);
            let title = if ex.title.is_empty() { "Example" } else { &ex.title };
            o.push_str(&format!("### {}{ts}\n\n", md_line(title)));
            for (i, step) in ex.steps.iter().enumerate() {
                o.push_str(&format!("{}. {}\n", i + 1, md_line(step)));
            }
            o.push('\n');
        }
    }

    o.push_str("## 6. Edge Cases & Validation\n\n");
    if doc.edge_cases.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        o.push_str("| Case | Expected behavior |\n| --- | --- |\n");
        for ec in &doc.edge_cases {
            o.push_str(&format!(
                "| {} | {} |\n",
                md_line(&ec.case),
                md_line(&ec.expected)
            ));
        }
        o.push('\n');
    }

    o.push_str("## 7. Open Questions\n\n");
    if doc.open_questions.is_empty() {
        o.push_str("_None stated._\n\n");
    } else {
        for (i, q) in doc.open_questions.iter().enumerate() {
            let ts = ts_line(&q.timestamp);
            o.push_str(&format!("{}. {}{ts}\n", i + 1, md_line(&q.text)));
        }
        o.push('\n');
    }

    if !doc.action_items.is_empty() {
        o.push_str("## Action Items\n\n");
        for a in &doc.action_items {
            let ts = ts_line(&a.timestamp);
            o.push_str(&format!(
                "- {}{ts}  \n  Who: {} | Deadline: {}\n",
                md_line(&a.what),
                md_line(&a.who),
                md_line(&a.deadline)
            ));
        }
        o.push('\n');
    }

    if !doc.release_notes.is_empty() {
        o.push_str("## Release & Process Notes\n\n");
        push_bullets(&mut o, &doc.release_notes);
    }

    if !doc.risks.is_empty() {
        o.push_str("## Risks\n\n");
        for r in &doc.risks {
            o.push_str(&format!(
                "- **[{}]** {}\n",
                md_line(&r.severity.to_uppercase()),
                md_line(&r.text)
            ));
        }
        o.push('\n');
    }

    if !frames.is_empty() {
        o.push_str("## Visual Appendix\n\n");
        for (frame, rel) in frames {
            o.push_str(&format!(
                "### [{}] {}\n\n",
                frame.timestamp_str(),
                md_line(&frame.label.replace('_', " "))
            ));
            o.push_str(&format!(
                "![{}]({})\n\n",
                md_line(&frame.caption),
                rel
            ));
            if !frame.caption.is_empty() {
                o.push_str(&md_block(&frame.caption));
                o.push_str("\n\n");
            }
        }
    }

    o
}

fn render_brief_md(doc: &BriefDoc, frames: &[(BriefFrame, String)]) -> String {
    let mut o = String::new();
    let title = if doc.title.is_empty() {
        "Meeting Brief"
    } else {
        doc.title.as_str()
    };
    o.push_str(&format!("# {}\n\n", md_line(title)));
    if !doc.summary.is_empty() {
        o.push_str("## Summary\n\n");
        o.push_str(&md_block(&doc.summary));
        o.push_str("\n\n");
    }
    if !doc.decisions.is_empty() {
        o.push_str("## Decisions\n\n");
        for d in &doc.decisions {
            o.push_str(&format!("- {}{}\n", md_line(&d.text), ts_line(&d.timestamp)));
        }
        o.push('\n');
    }
    if !doc.action_items.is_empty() {
        o.push_str("## Action Items\n\n");
        for a in &doc.action_items {
            o.push_str(&format!(
                "- {}{} — Who: {} | Deadline: {}\n",
                md_line(&a.what),
                ts_line(&a.timestamp),
                md_line(&a.who),
                md_line(&a.deadline)
            ));
        }
        o.push('\n');
    }
    if !frames.is_empty() {
        o.push_str("## Screenshots\n\n");
        for (frame, rel) in frames {
            o.push_str(&format!("![{}]({})\n\n", md_line(&frame.label), rel));
        }
    }
    o
}

fn maybe_embed_near(o: &mut String, frames: &[(BriefFrame, String)], index: usize) {
    if let Some((frame, rel)) = frames.get(index) {
        o.push_str(&format!(
            "\n![{}]({})\n\n[Video @ {}]\n\n",
            md_line(&if frame.caption.is_empty() {
                frame.label.replace('_', " ")
            } else {
                frame.caption.clone()
            }),
            rel,
            frame.timestamp_str()
        ));
    }
}

fn push_bullets(o: &mut String, items: &[String]) {
    if items.is_empty() {
        o.push_str("_None stated._\n");
        return;
    }
    for s in items {
        o.push_str(&format!("- {}\n", md_line(s)));
    }
}

fn ts_line(timestamp: &str) -> String {
    let n = normalize_timestamp_display(timestamp);
    if n.is_empty() {
        String::new()
    } else {
        format!("  \n[Video @ {}]", md_line(&n))
    }
}

/// Text of the model on one line, where it cannot become Markdown or HTML.
fn md_line(s: &str) -> String {
    let joined = s
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '~' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
    // What would start a heading, a quote or a list.
    if out.starts_with(['#', '>', '-', '+', '=']) {
        out.insert(0, '\\');
    } else {
        let digits = out.len() - out.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 && out[digits..].starts_with(['.', ')']) {
            out.insert(digits, '\\');
        }
    }
    out
}

/// [`md_line`] for every line of a longer text.
fn md_block(s: &str) -> String {
    s.lines().map(md_line).collect::<Vec<_>>().join("\n")
}

fn sanitize_file_stem(label: &str) -> String {
    let clean: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('_');
    if trimmed.is_empty() {
        "frame".into()
    } else {
        trimmed.chars().take(40).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief_pdf::normalize_timestamp_display;

    fn write_design_markdown(
        doc: &BriefDoc,
        frames: &[BriefFrame],
        out_dir: &Path,
        stem: &str,
    ) -> Result<PathBuf, String> {
        stage_design_markdown(doc, frames, out_dir, stem)?.commit()
    }

    #[test]
    fn card47_discarded_export_keeps_previous_files_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let frame = BriefFrame {
            index: 0,
            seconds: 0.0,
            label: "screen".into(),
            path: dir.path().join("input.png"),
            caption: String::new(),
        };
        std::fs::write(&frame.path, b"pixels").unwrap();
        let md = dir.path().join("recording.brief.md");
        std::fs::write(&md, b"previous markdown").unwrap();
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        let before = count();

        let staged = stage_design_markdown(
            &BriefDoc::default(),
            std::slice::from_ref(&frame),
            dir.path(),
            "recording",
        )
        .unwrap();
        assert_eq!(std::fs::read(&md).unwrap(), b"previous markdown");
        drop(staged);

        assert_eq!(std::fs::read(&md).unwrap(), b"previous markdown");
        assert_eq!(count(), before);
    }

    #[test]
    fn card47_documents_do_not_overwrite_screenshots() {
        let dir = tempfile::tempdir().unwrap();
        let doc = BriefDoc::default();
        let mut frame = BriefFrame {
            index: 0,
            seconds: 0.0,
            label: "screen".into(),
            path: dir.path().join("input.png"),
            caption: String::new(),
        };
        let existing = dir.path().join("screenshots").join("01_screen.png");
        std::fs::create_dir(existing.parent().unwrap()).unwrap();
        std::fs::write(&existing, b"user file").unwrap();

        let mut links = Vec::new();
        for (stem, pixels) in [("First recording", b"first"), ("Second recording", b"other")] {
            std::fs::write(&frame.path, pixels).unwrap();
            let md = write_design_markdown(&doc, std::slice::from_ref(&frame), dir.path(), stem)
                .unwrap();
            let text = std::fs::read_to_string(md).unwrap();
            let link = text.split_once("](").unwrap().1.split_once(')').unwrap().0;
            links.push(dir.path().join(link));
        }
        assert_eq!(std::fs::read(&links[0]).unwrap(), b"first");
        assert_eq!(std::fs::read(&links[1]).unwrap(), b"other");
        assert_eq!(std::fs::read(&existing).unwrap(), b"user file");

        frame.path = dir.path().join("replacement.png");
        std::fs::write(&frame.path, b"replacement").unwrap();
        write_design_markdown(&doc, &[frame], dir.path(), "First recording").unwrap();
        assert_eq!(std::fs::read(&links[0]).unwrap(), b"first");
        assert_eq!(std::fs::read(&links[1]).unwrap(), b"other");
    }

    #[test]
    fn display_pads_and_never_guesses() {
        // The repair needs the recording length and happens in the pipeline (card 48).
        assert_eq!(normalize_timestamp_display("08:55:00"), "08:55:00");
        assert_eq!(normalize_timestamp_display("03:15:00"), "03:15:00");
        assert_eq!(normalize_timestamp_display("NaN:00"), "NaN:00");
        assert_eq!(normalize_timestamp_display("00:08:55"), "00:08:55");
        assert_eq!(normalize_timestamp_display("01:30:00"), "01:30:00");
        assert_eq!(normalize_timestamp_display("9:36"), "00:09:36");
    }
}
