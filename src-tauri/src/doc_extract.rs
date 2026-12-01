//! Offline text extraction from PDF and DOCX files.

use std::io::Read;
use std::path::Path;

/// Extract text from a PDF. Returns `None` if no text layer found (< 100 chars total = treat as scan).
pub fn extract_pdf_text(path: &Path) -> Result<Option<String>, String> {
    let doc = lopdf::Document::load(path).map_err(|e| format!("Failed to load PDF: {e}"))?;
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();

    if pages.is_empty() {
        return Err("PDF has no pages".to_string());
    }
    let mut all_text = String::new();
    let mut missing_pages = Vec::new();
    for page_num in &pages {
        let text = doc
            .extract_text(&[*page_num])
            .map_err(|e| format!("Failed to extract text from PDF page {page_num}: {e}"))?;
        if text.trim().is_empty() {
            missing_pages.push(*page_num);
        } else {
            if !all_text.is_empty() {
                all_text.push('\n');
            }
            all_text.push_str(&text);
        }
    }

    if !all_text.is_empty() && !missing_pages.is_empty() {
        return Err(format!(
            "PDF pages without text: {missing_pages:?}; OCR is needed for those pages"
        ));
    }
    if all_text.trim().chars().count() < 100 {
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

    let doc = roxmltree::Document::parse(&xml_content)
        .map_err(|e| format!("Invalid word/document.xml: {e}"))?;
    const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const STRICT_WORD_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let mut paragraphs = Vec::new();
    for paragraph in doc.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().name() == "p"
            && matches!(n.tag_name().namespace(), Some(WORD_NS | STRICT_WORD_NS))
    }) {
        let mut text = String::new();
        let namespace = paragraph.tag_name().namespace().unwrap();
        for node in paragraph.descendants().filter(|n| n.is_element()) {
            if node.tag_name().namespace() != Some(namespace)
                || node
                    .ancestors()
                    .skip(1)
                    .find(|n| n.has_tag_name(paragraph.tag_name()))
                    != Some(paragraph)
                || !node.ancestors().any(|n| n.has_tag_name((namespace, "r")))
            {
                continue;
            }
            match node.tag_name().name() {
                "t" => {
                    for child in node.children().filter(|n| n.is_text()) {
                        text.push_str(child.text().unwrap_or(""));
                    }
                }
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                _ => {}
            }
        }
        paragraphs.push(text);
    }
    let result = paragraphs.join("\n");
    if result.trim().is_empty() {
        return Err("DOCX contains no extractable text".to_string());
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
        let (_dir, path) = docx(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t xml:space="preserve">Привет &amp; мир</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>В таблице</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>До</w:t><w:tab/><w:t>После &#x41;</w:t></w:r></w:p></w:body></w:document>"#);
        assert_eq!(extract_docx_text(&path).unwrap(), "Привет & мир\nВ таблице\nДо\tПосле A");
    }

    #[test]
    fn docx_rejects_malformed_xml() {
        let (_dir, path) = docx("<w:document><w:p><w:t>text");
        assert!(extract_docx_text(&path).is_err());
    }

    #[test]
    fn docx_handles_short_unicode_text_and_alternative_namespace_prefix() {
        let (_dir, path) = docx(r#"<x:document xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:body><x:p><x:r><x:t xml:space="preserve">аб</x:t></x:r></x:p></x:body></x:document>"#);
        assert_eq!(extract_docx_text(&path).unwrap(), "аб");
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
                    Operation::new("Tj", vec![Object::String(text.chars().map(|c| c as u8).collect(), lopdf::StringFormat::Literal)]),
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

    #[test]
    fn pdf_threshold_counts_characters_not_utf8_bytes() {
        let short = "é".repeat(60);
        let (_dir, path) = pdf(&[Some(&short)]);
        let extracted = lopdf::Document::load(&path).unwrap().extract_text(&[1]).unwrap();
        assert!(extracted.trim().len() >= 100);
        assert!(extracted.trim().chars().count() < 100);
        assert_eq!(extract_pdf_text(&path).unwrap(), None);
    }
}
