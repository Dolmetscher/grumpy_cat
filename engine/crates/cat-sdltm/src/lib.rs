//! Reader for native SDL Trados `.sdltm` translation memories.
//!
//! `.sdltm` is a plain SQLite database (confirmed: Studio ships System.Data.SQLite.dll).
//! Schema mapped from a real TM — see analysis/ANALYSIS.md:
//!   translation_memories  — TM metadata (name, languages, tucount)
//!   translation_units     — source/target segments as XML `<Segment><Elements>…`,
//!                           source_hash, dates/users, usage_counter
//!   fuzzy_data            — fi1/fi2/fi4/fi8 vocab-id buckets (their fuzzy index)
//!   vocab_src/vocab_trg   — tokenized vocabulary (populated after index recompute)
//!
//! Segments are stored as XML like:
//!   <Segment xmlns=…><Elements><Text><Value>INVOICE#…</Value></Text></Elements></Segment>
//! We do not depend on that XML namespace; we parse Elements minimally.

use anyhow::Result;
use cat_core::{LanguageCode, Segment, TranslationUnit};
use rusqlite::Connection;
use std::path::Path;

/// Metadata of a `.sdltm` file.
#[derive(Debug, Clone)]
pub struct SdlTmInfo {
    pub name: String,
    pub source_language: LanguageCode,
    pub target_language: LanguageCode,
    pub tu_count: i64,
}

pub struct SdlTmReader {
    conn: Connection,
}

impl SdlTmReader {
    /// Open in read-only mode — we never write into a client's TM.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        Ok(Self { conn })
    }

    pub fn info(&self) -> Result<SdlTmInfo> {
        let (name, src, trg, tucount) = self.conn.query_row(
            "SELECT name, source_language, target_language, tucount FROM translation_memories LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )?;
        Ok(SdlTmInfo {
            name,
            source_language: LanguageCode::new(src),
            target_language: LanguageCode::new(trg),
            tu_count: tucount,
        })
    }

    /// Read every translation unit as our neutral model.
    pub fn read_tus(&self) -> Result<Vec<TranslationUnit>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_segment, target_segment, creation_user, usage_counter
             FROM translation_units ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;

        let mut out = Vec::new();
        for row in rows {
            let (src_xml, tgt_xml, user, usage) = row?;
            let source = parse_segment_xml(&src_xml);
            let target = tgt_xml
                .as_deref()
                .map(parse_segment_xml)
                .unwrap_or_else(Segment::empty);
            out.push(TranslationUnit {
                source,
                target,
                creation_user: user,
                creation_date: None,
                change_user: String::new(),
                usage_counter: usage.clamp(0, u32::MAX as i64) as u32,
                status: None,
            });
        }
        Ok(out)
    }
}

/// Minimal parser for the `<Segment><Elements>` XML that .sdltm stores.
/// Handles <Text><Value>…</Value></Text>, <TagPair>, <Tag>, <Placeholder>.
/// Falls back to raw-text extraction when the shape is unexpected.
pub fn parse_segment_xml(xml: &str) -> Segment {
    // quick path: extract all <Value>…</Value> text in order, but keep tags in position.
    // For the demo we extract text runs; tag structure parsing comes with cat-formats.
    let mut elements = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;

    while let Some(p) = find_sub(bytes, i, b"<") {
        if xml[p..].starts_with("<Value>") || xml[p..].starts_with("<Value ") {
            let start = xml[p..].find('>').unwrap() + p + 1;
            let end = match xml[start..].find("</Value>") {
                Some(rel) => start + rel,
                None => break,
            };
            let text = unescape_xml(&xml[start..end]);
            if !text.is_empty() {
                elements.push(cat_core::SegmentElement::Text(text));
            }
            i = end + "</Value>".len();
        } else {
            // some other element (<Text>, <Tag>, <TagPair>, …) — skip it
            let end = match xml[p..].find('>') {
                Some(rel) => p + rel + 1,
                None => break,
            };
            i = end;
        }
    }

    if elements.is_empty() && !xml.trim().is_empty() {
        // unexpected shape — raw extraction fallback
        elements.push(cat_core::SegmentElement::Text(strip_all_tags(xml)));
    }
    Segment { elements }
}

fn find_sub(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn strip_all_tags(s: &str) -> String {
    let mut out = String::new();
    let mut depth: i32 = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    unescape_xml(&out)
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple_segment() {
        let xml = r#"<Segment xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><Elements><Text><Value>INVOICE#BOMIG2024/57</Value></Text></Elements></Segment>"#;
        let seg = parse_segment_xml(xml);
        assert_eq!(seg.text(), "INVOICE#BOMIG2024/57");
    }

    #[test]
    fn parse_segment_with_entities() {
        let xml = "<Segment><Elements><Text><Value>A &amp; B</Value></Text></Elements></Segment>";
        assert_eq!(parse_segment_xml(xml).text(), "A & B");
    }

    #[test]
    fn import_real_tm() {
        // Uses the sample copy on D: if present; skip otherwise.
        let p = r"D:\cat-rust\analysis\samples\en-ru_common.sdltm";
        if !Path::new(p).exists() {
            return;
        }
        let r = SdlTmReader::open(p).unwrap();
        let info = r.info().unwrap();
        assert_eq!(info.name, "en-ru_common");
        assert_eq!(info.source_language.0, "en-US");
        let tus = r.read_tus().unwrap();
        assert_eq!(tus.len() as i64, info.tu_count);
    }
}
