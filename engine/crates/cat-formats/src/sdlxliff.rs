//! XLIFF 1.2 / SDLXLIFF (sdl.com/FileTypes/SdlXliff/1.0) reader/writer.
//!
//! Verified against real Studio project files (see analysis/ANALYSIS.md):
//! - segmentation: <seg-source><mrk mtype="seg" mid="N">…</mrk></seg-source>
//! - target:      <target><mrk mtype="seg" mid="N">…</mrk></target>
//! - status:      <sdl:seg-defs><sdl:seg id="N" conf="Translated"/>
//! - inline tags: <bpt>/<ept>/<ph> with escaped markup as content
//!
//! Limitations (v1): segmented XLIFF (mrk-based) only; the writer produces
//! structurally valid sdlxliff, not byte-identical Studio output.

use crate::{tag_name_from_content, BilingualDoc, BiSegment, TransUnit};
use anyhow::Result;
use cat_core::{InlineTag, Segment, SegmentElement};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Region {
    /// before / between files
    Outside,
    /// inside <header> (skipping internal-file previews)
    Header,
    /// inside <body> but outside trans-units
    Body,
    /// inside a trans-unit, between content elements
    InUnit,
    /// inside <source>…</source>
    Source,
    /// inside <seg-source> (mrk segmentation)
    SegSource,
    /// inside <target> (mrk segmentation)
    Target,
}

/// Read a .sdlxliff (or plain segmented XLIFF 1.2) file.
pub fn read_sdlxliff(path: impl AsRef<Path>) -> Result<BilingualDoc> {
    let xml = std::fs::read(path)?;
    read_sdlxliff_bytes(&xml)
}

pub fn read_sdlxliff_bytes(xml: &[u8]) -> Result<BilingualDoc> {
    // strip BOM
    let xml = if xml.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &xml[3..]
    } else {
        xml
    };
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut doc = BilingualDoc {
        format: "sdlxliff".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };
    let mut buf = Vec::new();

    let mut region = Region::Outside;
    let mut in_unit = false;
    let mut cur_unit = TransUnit {
        id: String::new(),
        para_source: String::new(),
        segments: Vec::new(),
    };
    let mut cur_seg: Option<BiSegment> = None;
    let mut collector: Vec<SegmentElement> = Vec::new();
    let mut bpt_stack: Vec<u32> = Vec::new();
    let mut tag_counter: u32 = 0;
    let mut pending_status: Vec<(String, String)> = Vec::new();
    let mut pending_comments: Vec<(String, String)> = Vec::new();
    let mut comment_seg_id: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Eof => break,
            Event::Start(e) => {
                let name = local_name(e.name().as_ref());
                match name.as_str() {
                    "file" => {
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            match k.as_str() {
                                "source-language" => doc.source_lang = v,
                                "target-language" => doc.target_lang = v,
                                "original" => doc.original = Some(v),
                                _ => {}
                            }
                        }
                        region = Region::Header;
                    }
                    "reference" => region = Region::Header, // keep skipping preview blobs
                    "body" => region = Region::Body,
                    "trans-unit" => {
                        in_unit = true;
                        region = Region::InUnit;
                        tag_counter = 0;
                        pending_status.clear();
                        let mut id = String::new();
                        for a in e.attributes().flatten() {
                            if local_name(a.key.as_ref()) == "id" {
                                id = String::from_utf8_lossy(&a.value).to_string();
                            }
                        }
                        cur_unit = TransUnit {
                            id,
                            para_source: String::new(),
                            segments: Vec::new(),
                        };
                    }
                    "source" if in_unit => {
                        region = Region::Source;
                        collector.clear();
                    }
                    "seg-source" if in_unit => region = Region::SegSource,
                    "target" if in_unit => region = Region::Target,
                    "mrk" if in_unit => {
                        let mut mid = String::new();
                        for a in e.attributes().flatten() {
                            if local_name(a.key.as_ref()) == "mid" {
                                mid = String::from_utf8_lossy(&a.value).to_string();
                            }
                        }
                        collector.clear();
                        cur_seg = Some(BiSegment {
                            id: mid,
                            source: Segment::empty(),
                            target: None,
                            status: None,
                            comment: None,
                        });
                    }
                    "seg" if in_unit => {
                        // sdl:seg-defs/sdl:seg id=N conf=…
                        let mut id = String::new();
                        let mut conf = String::new();
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            if k == "id" {
                                id = v;
                            } else if k == "conf" {
                                conf = v;
                            }
                        }
                        if !id.is_empty() {
                            pending_status.push((id.clone(), conf.clone()));
                            comment_seg_id = Some(id);
                        }
                    }
                    "comment" if comment_seg_id.is_some() => {
                        // translator comment inside sdl:seg — content read as Text
                    }
                    "bpt" => {
                        tag_counter += 1;
                        bpt_stack.push(tag_counter);
                        let text = read_tag_content(&mut reader, &mut buf, "bpt")?;
                        collector.push(SegmentElement::Tag(InlineTag::Opening {
                            id: tag_counter,
                            name: tag_name_from_content(&text),
                        }));
                        continue;
                    }
                    "ept" => {
                        let id = bpt_stack.pop().unwrap_or(tag_counter);
                        let text = read_tag_content(&mut reader, &mut buf, "ept")?;
                        collector.push(SegmentElement::Tag(InlineTag::Closing {
                            id,
                            name: tag_name_from_content(&text),
                        }));
                        continue;
                    }
                    "ph" => {
                        tag_counter += 1;
                        let text = read_tag_content(&mut reader, &mut buf, "ph")?;
                        collector.push(SegmentElement::Tag(InlineTag::Placeholder {
                            id: tag_counter,
                            name: tag_name_from_content(&text),
                        }));
                        continue;
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                let s = t.unescape()?.to_string();
                if let Some(sid) = &comment_seg_id {
                    if !s.trim().is_empty() {
                        pending_comments.push((sid.clone(), s.trim().to_string()));
                        continue;
                    }
                }
                if s.trim().is_empty() {
                    continue;
                }
                match region {
                    Region::Source => cur_unit.para_source.push_str(&s),
                    Region::SegSource | Region::Target => {
                        collector.push(SegmentElement::Text(s))
                    }
                    _ => {}
                }
            }
            Event::Empty(e) => {
                let name = local_name(e.name().as_ref());
                if name == "seg" && in_unit {
                    // self-closing <sdl:seg id="N" conf="…"/>
                    let mut id = String::new();
                    let mut conf = String::new();
                    for a in e.attributes().flatten() {
                        let k = local_name(a.key.as_ref());
                        let v = String::from_utf8_lossy(&a.value).to_string();
                        if k == "id" {
                            id = v;
                        } else if k == "conf" {
                            conf = v;
                        }
                    }
                    if !id.is_empty() {
                        pending_status.push((id, conf));
                    }
                } else if name == "ph"
                    && matches!(region, Region::SegSource | Region::Target)
                {
                    tag_counter += 1;
                    collector.push(SegmentElement::Tag(InlineTag::Placeholder {
                        id: tag_counter,
                        name: String::new(),
                    }));
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().as_ref());
                if name == "comment" {
                    // keep comment_seg_id until sdl:seg closes
                    continue;
                }
                if name == "seg" {
                    comment_seg_id = None;
                }
                match name.as_str() {
                    "mrk" => {
                        if let Some(seg) = cur_seg.take() {
                            let content = Segment {
                                elements: collector.clone(),
                            };
                            match region {
                                Region::SegSource => {
                                    cur_unit.segments.push(BiSegment {
                                        source: content,
                                        ..seg
                                    });
                                }
                                Region::Target => {
                                    // merge into the matching source segment
                                    let existing = cur_unit
                                        .segments
                                        .iter_mut()
                                        .find(|s| s.id == seg.id);
                                    match existing {
                                        Some(s) => s.target = Some(content),
                                        None => cur_unit.segments.push(BiSegment {
                                            id: seg.id,
                                            target: Some(content),
                                            ..seg
                                        }),
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "source" => region = Region::InUnit,
                    "seg-source" | "target" => region = Region::InUnit,
                    "trans-unit" => {
                        for seg in cur_unit.segments.iter_mut() {
                            if let Some((_, conf)) =
                                pending_status.iter().find(|(id, _)| *id == seg.id)
                            {
                                if !conf.is_empty() {
                                    seg.status = Some(conf.clone());
                                }
                            }
                            if let Some((_, cmt)) =
                                pending_comments.iter().find(|(id, _)| *id == seg.id)
                            {
                                seg.comment = Some(cmt.clone());
                            }
                        }
                        pending_comments.clear();
                        doc.units.push(cur_unit.clone());
                        in_unit = false;
                        region = Region::Body;
                    }
                    "file" => region = Region::Outside,
                    _ => {}
                }
            }
            _ => {}
        }
        buf.clear();
    }

    if doc.target_lang.is_empty() {
        doc.target_lang = doc.source_lang.clone();
    }
    Ok(doc)
}

/// Read until </name>, returning the decoded inner text.
pub(crate) fn read_tag_content(reader: &mut Reader<&[u8]>, buf: &mut Vec<u8>, name: &str) -> Result<String> {
    let mut out = String::new();
    loop {
        match reader.read_event_into(buf)? {
            Event::Text(t) => out.push_str(&t.unescape()?),
            Event::End(e) if local_name(e.name().as_ref()) == name => break,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

pub(crate) fn local_name(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    match s.split_once(':') {
        Some((_, l)) => l.to_string(),
        None => s.to_string(),
    }
}

// ---- writer ----

/// Write a BilingualDoc as a Studio-compatible .sdlxliff.
pub fn write_sdlxliff(doc: &BilingualDoc, path: impl AsRef<Path>) -> Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);

    out.write_all(b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"utf-8\"?>")?;
    out.write_all(
        b"<xliff xmlns:sdl=\"http://sdl.com/FileTypes/SdlXliff/1.0\" xmlns=\"urn:oasis:names:tc:xliff:document:1.2\" version=\"1.2\" sdl:version=\"1.0\">",
    )?;

    let orig = doc.original.as_deref().unwrap_or("unknown");
    write!(
        out,
        "<file original=\"{}\" datatype=\"x-sdlfilterframework2\" source-language=\"{}\" target-language=\"{}\">",
        escape_attr(orig),
        escape_attr(&doc.source_lang),
        escape_attr(&doc.target_lang)
    )?;
    out.write_all(b"<header></header><body>")?;

    for unit in &doc.units {
        write!(out, "<trans-unit id=\"{}\">", escape_attr(&unit.id))?;
        out.write_all(b"<source>")?;
        write_escaped(&mut out, &unit.para_source)?;
        out.write_all(b"</source>")?;

        out.write_all(b"<seg-source>")?;
        for seg in &unit.segments {
            write!(out, "<mrk mtype=\"seg\" mid=\"{}\">", escape_attr(&seg.id))?;
            write_elements(&mut out, &seg.source)?;
            out.write_all(b"</mrk>")?;
        }
        out.write_all(b"</seg-source>")?;

        out.write_all(b"<target>")?;
        for seg in &unit.segments {
            if let Some(t) = &seg.target {
                write!(out, "<mrk mtype=\"seg\" mid=\"{}\">", escape_attr(&seg.id))?;
                write_elements(&mut out, t)?;
                out.write_all(b"</mrk>")?;
            }
        }
        out.write_all(b"</target>")?;

        out.write_all(b"<sdl:seg-defs>")?;
        for seg in &unit.segments {
            let conf = match &seg.status {
                Some(s) => format!(" conf=\"{}\"", escape_attr(s)),
                None => String::new(),
            };
            match &seg.comment {
                Some(c) => {
                    write!(
                        out,
                        "<sdl:seg id=\"{}\"{}><sdl:comments><sdl:comment by=\"CAT Rust\">{}</sdl:comment></sdl:comments></sdl:seg>",
                        escape_attr(&seg.id),
                        conf,
                        escape_attr(c)
                    )?;
                }
                None => write!(
                    out,
                    "<sdl:seg id=\"{}\"{} />",
                    escape_attr(&seg.id),
                    conf
                )?,
            }
        }
        out.write_all(b"</sdl:seg-defs>")?;

        out.write_all(b"</trans-unit>")?;
    }

    out.write_all(b"</body></file></xliff>")?;
    out.flush()?;
    Ok(())
}

pub(crate) fn write_elements<W: Write>(out: &mut W, seg: &Segment) -> Result<()> {
    for el in &seg.elements {
        match el {
            SegmentElement::Text(t) => write_escaped(out, t)?,
            SegmentElement::Tag(tag) => {
                let (el_name, id, content) = match tag {
                    InlineTag::Opening { id, name } => ("bpt", *id, name),
                    InlineTag::Closing { id, name } => ("ept", *id, name),
                    InlineTag::Placeholder { id, name } => ("ph", *id, name),
                };
                write!(out, "<{} id=\"{}\">", el_name, id)?;
                write_escaped(out, content)?;
                write!(out, "</{}>", el_name)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

fn write_escaped<W: Write>(out: &mut W, s: &str) -> Result<()> {
    for c in s.chars() {
        match c {
            '<' => out.write_all(b"&lt;")?,
            '>' => out.write_all(b"&gt;")?,
            '&' => out.write_all(b"&amp;")?,
            '\'' => out.write_all(b"&apos;")?,
            '"' => out.write_all(b"&quot;")?,
            _ => write!(out, "{}", c)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<xliff xmlns:sdl=\"http://sdl.com/FileTypes/SdlXliff/1.0\" xmlns=\"urn:oasis:names:tc:xliff:document:1.2\" version=\"1.2\" sdl:version=\"1.0\">\
<file original=\"test.txt\" datatype=\"x-sdlfilterframework2\" source-language=\"en-US\" target-language=\"ru-RU\">\
<header><reference><internal-file form=\"base64\">UEsDB</internal-file></reference></header>\
<body><group>\
<trans-unit id=\"f59f8fad-95ed-4762-bff4-4926fb982a3e\">\
<source>INVOICE#BOMIG2024/57</source>\
<seg-source><mrk mtype=\"seg\" mid=\"1\">INVOICE#BOMIG2024/57</mrk></seg-source>\
<target><mrk mtype=\"seg\" mid=\"1\">СЧЕТ № BOMIG2024/57</mrk></target>\
<sdl:seg-defs><sdl:seg id=\"1\" conf=\"Translated\"/></sdl:seg-defs>\
</trans-unit>\
<trans-unit id=\"16649b6e\">\
<source>Click &lt;b&gt;here&lt;/b&gt;</source>\
<seg-source><mrk mtype=\"seg\" mid=\"2\">Click <bpt id=\"1\">&lt;b&gt;</bpt>here<ept id=\"1\">&lt;/b&gt;</ept></mrk></seg-source>\
<target><mrk mtype=\"seg\" mid=\"2\">Нажмите <bpt id=\"1\">&lt;b&gt;</bpt>сюда<ept id=\"1\">&lt;/b&gt;</ept></mrk></target>\
<sdl:seg-defs><sdl:seg id=\"2\" conf=\"Draft\"/></sdl:seg-defs>\
</trans-unit>\
</group></body></file></xliff>";

    #[test]
    fn reads_real_sdlxliff_structure() {
        let doc = read_sdlxliff_bytes(SAMPLE.as_bytes()).unwrap();
        assert_eq!(doc.source_lang, "en-US");
        assert_eq!(doc.target_lang, "ru-RU");
        assert_eq!(doc.original.as_deref(), Some("test.txt"));
        assert_eq!(doc.units.len(), 2);
        assert_eq!(doc.segment_count(), 2);

        let s1 = &doc.units[0].segments[0];
        assert_eq!(s1.source.text(), "INVOICE#BOMIG2024/57");
        assert_eq!(s1.target.as_ref().unwrap().text(), "СЧЕТ № BOMIG2024/57");
        assert_eq!(s1.status.as_deref(), Some("Translated"));

        let s2 = &doc.units[1].segments[0];
        assert_eq!(s2.source.text(), "Click here");
        assert_eq!(s2.source.tag_count(), 2);
        assert_eq!(s2.status.as_deref(), Some("Draft"));
        // tag content preserved
        let tags: Vec<_> = s2
            .source
            .elements
            .iter()
            .filter_map(|e| match e {
                SegmentElement::Tag(t) => Some(t.name().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(tags, vec!["<b>", "</b>"]);
    }

    #[test]
    fn write_read_roundtrip() {
        let doc = read_sdlxliff_bytes(SAMPLE.as_bytes()).unwrap();
        let tmp = std::env::temp_dir().join("cat-rust-roundtrip.sdlxliff");
        write_sdlxliff(&doc, &tmp).unwrap();
        let doc2 = read_sdlxliff(&tmp).unwrap();
        assert_eq!(doc.units.len(), doc2.units.len());
        assert_eq!(doc.source_lang, doc2.source_lang);
        let a = &doc.units[1].segments[0];
        let b = &doc2.units[1].segments[0];
        assert_eq!(a.source.text(), b.source.text());
        assert_eq!(a.target.as_ref().unwrap().text(), b.target.as_ref().unwrap().text());
        assert_eq!(a.status, b.status);
        let _ = std::fs::remove_file(&tmp);
    }
}
