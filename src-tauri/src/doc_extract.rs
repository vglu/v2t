//! Offline text extraction from PDF and DOCX files.

use std::io::Read;
use std::path::Path;

/// Extract text from a PDF. Returns `None` if no text layer found (< 100 chars total = treat as scan).
pub fn extract_pdf_text(path: &Path) -> Result<Option<String>, String> {
    let doc = lopdf::Document::load(path).map_err(|e| format!("Failed to load PDF: {e}"))?;
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();

    let mut all_text = String::new();
    for page_num in &pages {
        match doc.extract_text(&[*page_num]) {
            Ok(text) => {
                if !text.is_empty() {
                    if !all_text.is_empty() {
                        all_text.push('\n');
                    }
                    all_text.push_str(&text);
                }
            }
            Err(_) => {
                // Page has no text layer — skip silently
            }
        }
    }

    if all_text.trim().len() < 100 {
        return Ok(None);
    }

    Ok(Some(all_text))
}

/// Extract text from a `.docx` file (ZIP + `word/document.xml` `<w:t>` nodes).
pub fn extract_docx_text(path: &Path) -> Result<String, String> {
    let file =
        std::fs::File::open(path).map_err(|e| format!("Failed to open docx: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Not a valid docx (ZIP): {e}"))?;

    let mut xml_content = String::new();
    {
        let mut entry = archive
            .by_name("word/document.xml")
            .map_err(|e| format!("word/document.xml not found in docx: {e}"))?;
        entry
            .read_to_string(&mut xml_content)
            .map_err(|e| format!("Failed to read word/document.xml: {e}"))?;
    }

    // Extract all <w:t> element content with a simple string scan (no XML crate).
    let mut text_parts: Vec<String> = Vec::new();
    let mut remaining = xml_content.as_str();

    while let Some(start_pos) = remaining.find("<w:t") {
        remaining = &remaining[start_pos..];
        // Find the end of the opening tag (could be <w:t> or <w:t xml:space="preserve">)
        let Some(tag_end) = remaining.find('>') else {
            break;
        };
        remaining = &remaining[tag_end + 1..];
        // Self-closing tag: <w:t/>
        if remaining.starts_with('/') || tag_end > 0 && remaining[..tag_end].ends_with('/') {
            continue;
        }
        let Some(close_pos) = remaining.find("</w:t>") else {
            break;
        };
        let content = &remaining[..close_pos];
        if !content.is_empty() {
            text_parts.push(content.to_string());
        }
        remaining = &remaining[close_pos + 6..];
    }

    let raw = text_parts.join("\n");

    // Strip consecutive blank lines
    let mut result = String::new();
    let mut prev_blank = false;
    for line in raw.lines() {
        let blank = line.trim().is_empty();
        if blank && prev_blank {
            continue;
        }
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str(line);
        prev_blank = blank;
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn docx(xml: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.docx");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap();
        (dir, path)
    }

    #[test]
    fn docx_preserves_unicode_and_decodes_text_without_tag_confusion() {
        let (_dir, path) = docx(r#"<w:document xmlns:w="urn:test"><w:body><w:p><w:r><w:t xml:space="preserve">Привет &amp; мир</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>В таблице</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>До</w:t><w:tab/><w:t>После &#x41;</w:t></w:r></w:p></w:body></w:document>"#);
        assert_eq!(extract_docx_text(&path).unwrap(), "Привет & мир\nВ таблице\nДо\tПосле A");
    }

    #[test]
    fn docx_rejects_malformed_xml() {
        let (_dir, path) = docx("<w:document><w:p><w:t>text");
        assert!(extract_docx_text(&path).is_err());
    }

    fn pdf(pages: &[Option<&str>]) -> (tempfile::TempDir, std::path::PathBuf) {
        use lopdf::{dictionary, content::{Content, Operation}, Document, Object, Stream};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.pdf");
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
        let mut kids = Vec::new();
        for page in pages {
            let operations = match page {
                Some(text) => vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 12.into()]),
                    Operation::new("Tj", vec![Object::string_literal(*text)]),
                    Operation::new("ET", vec![]),
                ],
                None => vec![],
            };
            let content = doc.add_object(Stream::new(dictionary! {}, Content { operations }.encode().unwrap()));
            let id = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 300.into(), 300.into()],
                "Resources" => resources, "Contents" => content,
            });
            kids.push(Object::Reference(id));
        }
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => pages.len() as i64 }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc.save(&path).unwrap();
        (dir, path)
    }

    #[test]
    fn pdf_with_text_and_scanned_page_must_not_silently_drop_page() {
        let long = "Text layer ".repeat(20);
        let (_dir, path) = pdf(&[Some(&long), None]);
        assert!(extract_pdf_text(&path).is_err(), "mixed PDF must report the missing page");
    }

    #[test]
    fn pdf_without_text_uses_ocr() {
        let (_dir, path) = pdf(&[None]);
        assert_eq!(extract_pdf_text(&path).unwrap(), None);
    }
}
