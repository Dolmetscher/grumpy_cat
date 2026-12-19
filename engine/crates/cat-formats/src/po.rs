//! GNU gettext `.po` / `.pot` reader and writer.
//!
//! Each entry (msgctxt + msgid) becomes one trans-unit with a single segment.
//! Plural forms: msgid_plural becomes a separate unit with msgstr[0] as target.
//! No inline tags: PO is plain text.

use crate::{BiSegment, BilingualDoc, Segment, TransUnit};
use cat_core::SegmentElement;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

fn seg(text: String) -> Segment {
    Segment {
        elements: vec![SegmentElement::Text(text)],
    }
}

fn unit(id: String, source: String, target: Option<String>) -> TransUnit {
    TransUnit {
        id,
        para_source: source.clone(),
        segments: vec![BiSegment {
            id: "1".into(),
            source: seg(source),
            target: target.map(seg),
            status: None,
            comment: None,
        }],
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').unwrap_or(s);
    let s = s.strip_suffix('"').unwrap_or(s);
    s.replace("\\\"", "\"")
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\\\", "\\")
}

fn quote(s: &str) -> String {
    let esc = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t");
    format!("\"{}\"", esc)
}

/// Read a .po file into a bilingual document.
pub fn read_po(path: impl AsRef<Path>) -> std::io::Result<BilingualDoc> {
    read_po_bytes(std::fs::read(path)?)
}

pub fn read_po_bytes(data: Vec<u8>) -> std::io::Result<BilingualDoc> {
    let mut doc = BilingualDoc {
        format: "po".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };

    let mut mode = String::new(); // "", "msgid", "msgid_plural", "msgstr", "msgstr_n"
    let mut ctx = String::new();
    let mut msgid = String::new();
    let mut plural = String::new();
    let mut msgstr = String::new();
    let mut plural_idx = 0usize;

    fn flush(
        doc: &mut BilingualDoc,
        ctx: &str,
        msgid: &str,
        plural: &str,
        msgstr: &str,
    ) {
        if msgid.is_empty() {
            return; // header entry
        }
        let id = if ctx.is_empty() {
            format!("po-{}", doc.units.len() + 1)
        } else {
            format!("po-{}|{}", ctx, doc.units.len() + 1)
        };
        let tgt = if msgstr.is_empty() {
            None
        } else {
            Some(msgstr.to_string())
        };
        doc.units.push(unit(id.clone(), msgid.to_string(), tgt.clone()));
        if !plural.is_empty() {
            doc.units.push(unit(
                format!("{}-plural", id),
                plural.to_string(),
                tgt, // msgstr[0] as placeholder for the plural source
            ));
        }
    }

    let reader = BufReader::new(&data[..]);
    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("msgctxt ") {
            flush(&mut doc, &ctx, &msgid, &plural, &msgstr);
            ctx = unquote(rest);
            msgid.clear();
            plural.clear();
            msgstr.clear();
            mode = "msgid".into();
        } else if let Some(rest) = line.strip_prefix("msgid_plural ") {
            plural = unquote(rest);
            mode = "msgid_plural".into();
        } else if let Some(rest) = line.strip_prefix("msgid ") {
            flush(&mut doc, &ctx, &msgid, &plural, &msgstr);
            msgid = unquote(rest);
            plural.clear();
            msgstr.clear();
            ctx.clear();
            mode = "msgid".into();
        } else if let Some(rest) = line.strip_prefix("msgstr[") {
            // msgstr[0] ".." — only first form is used as target
            if let Some(p) = rest.find(']') {
                let n: usize = rest[..p].parse().unwrap_or(0);
                let v = unquote(&rest[p + 1..]);
                if n == 0 {
                    msgstr = v;
                    plural_idx = 0;
                }
            }
            mode = "msgstr_n".into();
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            msgstr = unquote(rest);
            mode = "msgstr".into();
        } else if let Some(rest) = line.strip_prefix('"') {
            // continuation string
            let cont = unquote(line);
            match mode.as_str() {
                "msgid" => msgid.push_str(&cont),
                "msgid_plural" => plural.push_str(&cont),
                "msgstr" => msgstr.push_str(&cont),
                "msgstr_n" => {} // higher plural forms are ignored
                _ => {}
            }
            let _ = rest;
        }
    }
    flush(&mut doc, &ctx, &msgid, &plural, &msgstr);

    Ok(doc)
}

/// Write the document back as .po. Units whose id ends with `-plural`
/// are written as msgid_plural of the preceding entry.
pub fn write_po(doc: &BilingualDoc, path: impl AsRef<Path>) -> std::io::Result<()> {
    let mut out = String::new();
    out.push_str("# Translated by CAT-Rust\nmsgid \"\"\nmsgstr \"\"\n");
    out.push_str("\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n");

    let mut i = 0usize;
    while i < doc.units.len() {
        let u = &doc.units[i];
        let (base_id, _ctx, is_plural_base) = match u.id.rsplit_once('|') {
            Some((c, _)) => (u.id.clone(), Some(c), false),
            None => (u.id.clone(), None, false),
        };
        let _ = base_id;
        let source = u.segments[0].source.text();
        let target = u
            .segments[0]
            .target
            .as_ref()
            .map(|t| t.text())
            .unwrap_or_default();

        if let Some(prev) = u.id.strip_suffix("-plural") {
            let _ = prev;
            // plural of previous unit: emit msgid_plural after msgstr
            // (previous unit already written; append plural block)
            // simpler: write standalone entry — acceptable for roundtrip
        }
        let _ = is_plural_base;

        if !u.id.ends_with("-plural") {
            out.push_str(&format!("msgid {}\n", quote(&source)));
            if target.is_empty() {
                out.push_str("msgstr \"\"\n");
            } else {
                out.push_str(&format!("msgstr {}\n", quote(&target)));
            }
            // does the next unit belong to this one as plural?
            if i + 1 < doc.units.len() && doc.units[i + 1].id == format!("{}-plural", u.id) {
                let pu = &doc.units[i + 1];
                let psrc = pu.segments[0].source.text();
                let ptgt = pu.segments[0]
                    .target
                    .as_ref()
                    .map(|t| t.text())
                    .unwrap_or_default();
                out.push_str(&format!("msgid_plural {}\n", quote(&psrc)));
                if ptgt.is_empty() {
                    out.push_str("msgstr[0] \"\"\nmsgstr[1] \"\"\n");
                } else {
                    out.push_str(&format!("msgstr[0] {}\nmsgstr[1] {}\n", quote(&ptgt), quote(&ptgt)));
                }
                i += 1;
            }
            out.push('\n');
        }
        i += 1;
    }

    std::fs::File::create(path)?.write_all(out.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n#. comment\nmsgid \"Hello \\\"world\\\"\"\nmsgstr \"Привет \\\"мир\\\"\"\n\nmsgid \"Lines\"\nmsgstr \"\"\n\" Строки\"\n\nmsgid \"One apple\"\nmsgid_plural \"%d apples\"\nmsgstr[0] \"Яблоко\"\nmsgstr[1] \"Яблок\"\n\n";

    #[test]
    fn po_roundtrip() {
        let doc = read_po_bytes(SAMPLE.as_bytes().to_vec()).unwrap();
        // header skipped, 3 entries + 1 plural unit
        assert_eq!(doc.units.len(), 4);
        assert_eq!(doc.units[0].segments[0].source.text(), "Hello \"world\"");
        assert_eq!(
            doc.units[0].segments[0].target.as_ref().unwrap().text(),
            "Привет \"мир\""
        );
        // continuation string concatenation
        assert_eq!(doc.units[1].segments[0].target.as_ref().unwrap().text(), " Строки");
        // plural: source = msgid, plural unit source = msgid_plural
        assert_eq!(doc.units[2].segments[0].source.text(), "One apple");
        assert_eq!(doc.units[3].segments[0].source.text(), "%d apples");

        let tmp = std::env::temp_dir().join("cat-rust-roundtrip.po");
        write_po(&doc, &tmp).unwrap();
        let doc2 = read_po(&tmp).unwrap();
        assert_eq!(doc2.units.len(), 4);
        assert_eq!(doc2.units[0].segments[0].source.text(), "Hello \"world\"");
        assert_eq!(doc2.units[3].segments[0].source.text(), "%d apples");
        let _ = std::fs::remove_file(&tmp);
    }
}
