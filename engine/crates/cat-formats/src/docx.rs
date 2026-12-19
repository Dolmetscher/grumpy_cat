//! Microsoft Word `.docx` reader/writer.
//!
//! Reading: paragraphs of `word/document.xml` (concatenated `w:t` runs)
//! become one trans-unit each. Empty paragraphs and paragraphs inside
//! tables' structural cells are included as ordinary paragraphs (tables
//! cells keep their text; nested formatting is flattened to plain text).
//!
//! Writing: a minimal but fully valid DOCX is produced — one paragraph per
//! unit, target text if translated, source otherwise. All original
//! formatting (styles, runs, tables) is lost; this is an export, not a
//! byte-level editor.

use crate::{BiSegment, BilingualDoc, Segment, TransUnit};
use cat_core::SegmentElement;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::{Read as _, Write as _};
use std::path::Path;

fn seg(text: String) -> Segment {
    Segment {
        elements: vec![SegmentElement::Text(text)],
    }
}

/// Read paragraphs from a .docx file.
pub fn read_docx(path: impl AsRef<Path>) -> std::io::Result<BilingualDoc> {
    read_docx_bytes(std::fs::read(path)?)
}

pub fn read_docx_bytes(data: Vec<u8>) -> std::io::Result<BilingualDoc> {
    let xml = extract_document_xml(&data)?;

    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);

    let mut doc = BilingualDoc {
        format: "docx".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };

    let mut cur_text = String::new();
    let mut in_para = false;
    let mut buf = Vec::new();
    loop {
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(e) => return Err(std::io::Error::other(e)),
        };
        match ev {
            Event::Start(e) => {
                if local_name(e.name().as_ref()) == "p" {
                    in_para = true;
                    cur_text.clear();
                }
            }
            Event::Empty(e) => {
                // self-closing <w:p/> — no End event will follow
                if local_name(e.name().as_ref()) == "p" {
                    in_para = false;
                    cur_text.clear();
                }
            }
            Event::Text(t) => {
                if in_para {
                    cur_text.push_str(&t.unescape().map_err(std::io::Error::other)?);
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().as_ref());
                if name == "p" {
                    let text = cur_text.trim();
                    if !text.is_empty() {
                        doc.units.push(TransUnit {
                            id: format!("docx-{}", doc.units.len() + 1),
                            para_source: text.to_string(),
                            segments: vec![BiSegment {
                                id: "1".into(),
                                source: seg(text.to_string()),
                                target: None,
                                status: None,
                                comment: None,
                            }],
                        });
                    }
                    in_para = false;
                    cur_text.clear();
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(doc)
}

fn local_name(qname: &[u8]) -> String {
    let s = std::str::from_utf8(qname).unwrap_or("");
    match s.split_once(':') {
        Some((_, local)) => local.to_string(),
        None => s.to_string(),
    }
}

fn extract_document_xml(data: &[u8]) -> std::io::Result<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data.to_vec()))
        .map_err(std::io::Error::other)?;
    let mut entry = archive
        .by_name("word/document.xml")
        .map_err(std::io::Error::other)?;
    let mut out = String::new();
    entry.read_to_string(&mut out)?;
    Ok(out)
}

/// Write a minimal valid .docx.
pub fn write_docx(doc: &BilingualDoc, path: impl AsRef<Path>) -> std::io::Result<()> {
    let mut body = String::new();
    for u in &doc.units {
        let s = &u.segments[0];
        let text = s
            .target
            .as_ref()
            .map(|t| t.text())
            .unwrap_or_else(|| s.source.text());
        // XML-escape
        let text = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        body.push_str(&format!(
            "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            text
        ));
    }

    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let file = std::fs::File::create(path)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(content_types.as_bytes())?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(rels.as_bytes())?;
    zip.start_file("word/document.xml", opts)?;
    zip.write_all(document_xml.as_bytes())?;
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a tiny docx in memory for the test.
    fn make_docx(paragraphs: &[&str]) -> Vec<u8> {
        let mut body = String::new();
        for p in paragraphs {
            body.push_str(&format!(
                "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                p.replace('&', "&amp;").replace('<', "&lt;")
            ));
        }
        let document_xml = format!(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}</w:body></w:document>"
        );
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("word/document.xml", opts).unwrap();
            std::io::Write::write_all(&mut zip, document_xml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn docx_roundtrip() {
        let data = make_docx(&[
            "Invoice & shipping terms",
            "",
            "Payment within 30 days.",
        ]);
        let mut doc = read_docx_bytes(data).unwrap();
        // empty paragraph dropped
        assert_eq!(doc.units.len(), 2);
        assert_eq!(doc.units[0].segments[0].source.text(), "Invoice & shipping terms");
        assert_eq!(doc.units[1].segments[0].source.text(), "Payment within 30 days.");

        doc.units[0].segments[0].target = Some(seg("Счет и условия поставки".into()));
        let tmp = std::env::temp_dir().join("cat-rust-roundtrip.docx");
        write_docx(&doc, &tmp).unwrap();
        let out = std::fs::read(&tmp).unwrap();
        let doc2 = read_docx_bytes(out).unwrap();
        assert_eq!(doc2.units.len(), 2);
        assert_eq!(doc2.units[0].segments[0].source.text(), "Счет и условия поставки");
        assert_eq!(doc2.units[1].segments[0].source.text(), "Payment within 30 days.");
        let _ = std::fs::remove_file(&tmp);
    }
}
