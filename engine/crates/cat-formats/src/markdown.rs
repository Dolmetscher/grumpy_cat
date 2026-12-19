//! Markdown reader/writer: one trans-unit per paragraph.
//!
//! Structure-preserving: headings keep their `#` prefix, list markers are
//! kept, code blocks pass through as non-translatable units (id marker
//! `code`), tables and horizontal rules likewise. Inline tags are not
//! extracted (plain text paragraphs).

use crate::{BiSegment, BilingualDoc, Segment, TransUnit};
use cat_core::SegmentElement;
use std::io::Write;
use std::path::Path;

fn seg(text: String) -> Segment {
    Segment {
        elements: vec![SegmentElement::Text(text)],
    }
}

/// Split markdown into blocks; each block is (kind, text) where kind is
/// "code" or "para".
fn split_blocks(src: &str) -> Vec<(String, String)> {
    let mut blocks: Vec<(String, String)> = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    fn flush(blocks: &mut Vec<(String, String)>, cur: &mut String) {
        if !cur.trim().is_empty() {
            blocks.push(("para".into(), cur.trim_end().to_string()));
        }
        cur.clear();
    }
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            if !in_code {
                flush(&mut blocks, &mut cur);
            }
            in_code = !in_code;
            cur.push_str(line);
            cur.push('\n');
            if !in_code {
                // code block just closed: emit it verbatim
                blocks.push(("code".into(), cur.trim_end().to_string()));
                cur.clear();
            }
            continue;
        }
        if in_code {
            cur.push_str(line);
            cur.push('\n');
            continue;
        }
        if t.is_empty() {
            flush(&mut blocks, &mut cur);
            continue;
        }
        // single-line block types become their own unit
        let starts_new =
            t.starts_with('#') || t.starts_with('>') || t.starts_with("- ") || t.starts_with("* ");
        if starts_new && !cur.is_empty() {
            flush(&mut blocks, &mut cur);
        }
        cur.push_str(line);
        cur.push('\n');
    }
    flush(&mut blocks, &mut cur);
    blocks
}

/// Extract the translatable text from a paragraph block, remembering its
/// structural prefix (heading hashes, list marker, blockquote).
fn split_prefix(block: &str) -> (String, String) {
    let mut prefix = String::new();
    let mut rest = block.trim_start();
    loop {
        let mut chars = rest.chars();
        match chars.next() {
            Some(c @ ('#' | '>')) => {
                prefix.push(c);
                rest = chars.as_str();
            }
            _ => break,
        }
    }
    rest = rest.trim_start();
    // list marker "- " / "* " / "+ " / "12. " / "12) "
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = rest.strip_prefix(m) {
            prefix.push_str(m.trim_end());
            return (prefix, r.to_string());
        }
    }
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let after = &rest[digits.len()..];
        for m in [". ", ") "] {
            if let Some(r) = after.strip_prefix(m) {
                prefix.push_str(&digits);
                prefix.push_str(m.trim_end());
                return (prefix, r.to_string());
            }
        }
    }
    (prefix, rest.to_string())
}

pub fn read_markdown(path: impl AsRef<Path>) -> std::io::Result<BilingualDoc> {
    read_markdown_bytes(std::fs::read_to_string(path)?)
}

pub fn read_markdown_bytes(src: String) -> std::io::Result<BilingualDoc> {
    let mut doc = BilingualDoc {
        format: "markdown".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };
    for (kind, text) in split_blocks(&src) {
        if kind == "code" {
            doc.units.push(TransUnit {
                id: format!("md-{}|code", doc.units.len() + 1),
                para_source: text.clone(),
                segments: vec![BiSegment {
                    id: "1".into(),
                    source: seg(text),
                    target: None,
                    status: None,
                    comment: None,
                }],
            });
            continue;
        }
        let (marker, body) = split_prefix(&text);
        let id = if marker.is_empty() {
            format!("md-{}", doc.units.len() + 1)
        } else {
            format!("md-{}|{}", doc.units.len() + 1, marker)
        };
        doc.units.push(TransUnit {
            id,
            para_source: body.clone(),
            segments: vec![BiSegment {
                id: "1".into(),
                source: seg(body),
                target: None,
                status: None,
                comment: None,
            }],
        });
    }
    Ok(doc)
}

pub fn write_markdown(doc: &BilingualDoc, path: impl AsRef<Path>) -> std::io::Result<()> {
    let mut out = String::new();
    for u in &doc.units {
        let (base, marker) = match u.id.split_once('|') {
            Some((b, m)) => (b, m),
            None => (u.id.as_str(), ""),
        };
        let _ = base;
        let seg = &u.segments[0];
        let text = seg
            .target
            .as_ref()
            .map(|t| t.text())
            .unwrap_or_else(|| seg.source.text());
        match marker {
            "code" => {
                // verbatim passthrough (target edits on code are ignored)
                out.push_str(&seg.source.text());
                out.push_str("\n\n");
            }
            "" => {
                out.push_str(&text);
                out.push_str("\n\n");
            }
            _ => {
                out.push_str(&format!("{} {}\n\n", marker, text));
            }
        }
    }
    std::fs::File::create(path)?.write_all(out.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md_roundtrip() {
        let src = "# Title\n\nIntro paragraph here.\n\n- First item\n- Second item\n\n```\ncode block\nshould not appear\n```\n\nClosing paragraph.\n";
        let mut doc = read_markdown_bytes(src.to_string()).unwrap();
        // title, intro, 2 items, code, closing = 6 units
        assert_eq!(doc.units.len(), 6);
        assert_eq!(doc.units[0].id, "md-1|#");
        assert_eq!(doc.units[0].segments[0].source.text(), "Title");
        assert_eq!(doc.units[2].id, "md-3|-");
        assert_eq!(doc.units[2].segments[0].source.text(), "First item");
        assert_eq!(doc.units[4].id, "md-5|code");
        assert!(doc.units[4].segments[0].source.text().contains("code block"));

        // translate title, write, verify structure survives
        doc.units[0].segments[0].target = Some(seg("Заголовок".into()));
        let tmp = std::env::temp_dir().join("cat-rust-roundtrip.md");
        write_markdown(&doc, &tmp).unwrap();
        let out = std::fs::read_to_string(&tmp).unwrap();
        assert!(out.starts_with("# Заголовок\n"));
        assert!(out.contains("```\ncode block\nshould not appear\n```"));
        assert!(out.contains("- First item"));
        assert!(out.trim_end().ends_with("Closing paragraph."));

        // re-read the written file: same unit layout
        let doc2 = read_markdown(&tmp).unwrap();
        assert_eq!(doc2.units.len(), 6);
        assert_eq!(doc2.units[0].segments[0].source.text(), "Заголовок");
        let _ = std::fs::remove_file(&tmp);
    }
}
