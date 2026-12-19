//! TMX 1.4b reader/writer.

use crate::{tag_name_from_content, BilingualDoc, BiSegment, TransUnit};
use anyhow::Result;
use cat_core::{InlineTag, Segment, SegmentElement, TranslationUnit};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::io::Write;
use std::path::Path;

/// Read a TMX file into our neutral model.
/// TMX is TU-based (no document segmentation): each <tu> becomes one
/// TransUnit with a single segment.
pub fn read_tmx(path: impl AsRef<Path>) -> Result<BilingualDoc> {
    let xml = std::fs::read(path)?;
    read_tmx_bytes(&xml)
}

pub fn read_tmx_bytes(xml: &[u8]) -> Result<BilingualDoc> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut doc = BilingualDoc {
        format: "tmx".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };
    let mut buf = Vec::new();

    let mut tuvs: Vec<(String, Vec<SegmentElement>)> = Vec::new();
    let mut cur_tuv: Option<usize> = None;
    let mut elems: Vec<SegmentElement> = Vec::new();
    let mut bpt_stack: Vec<u32> = Vec::new();
    let mut tag_counter: u32 = 0;

    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Eof => break,
            Event::Start(e) => {
                let name = local_name(e.name().as_ref());
                match name.as_str() {
                    "header" => {
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            if k == "srclang" && v != "*" {
                                doc.source_lang = v.clone();
                            }
                        }
                    }
                    // self-closing <header …/> arrives as Empty, not Start

                    "tu" => {
                        tuvs.clear();
                        cur_tuv = None;
                    }
                    "tuv" => {
                        let mut lang = String::new();
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            // TMX uses xml:lang; quick-xml delivers it as "lang"
                            if k == "lang" {
                                lang = v;
                            }
                        }
                        tuvs.push((lang, Vec::new()));
                        cur_tuv = Some(tuvs.len() - 1);
                        elems.clear();
                    }
                    "seg" => {
                        elems.clear();
                    }
                    "bpt" => {
                        tag_counter += 1;
                        bpt_stack.push(tag_counter);
                        let text = read_tag_content(&mut reader, &mut buf, "bpt")?;
                        elems.push(SegmentElement::Tag(InlineTag::Opening {
                            id: tag_counter,
                            name: tag_name_from_content(&text),
                        }));
                        continue; // End(bpt) already consumed
                    }
                    "ept" => {
                        let id = bpt_stack.pop().unwrap_or(tag_counter);
                        let text = read_tag_content(&mut reader, &mut buf, "ept")?;
                        elems.push(SegmentElement::Tag(InlineTag::Closing {
                            id,
                            name: tag_name_from_content(&text),
                        }));
                        continue;
                    }
                    "ph" => {
                        tag_counter += 1;
                        let text = read_tag_content(&mut reader, &mut buf, "ph")?;
                        elems.push(SegmentElement::Tag(InlineTag::Placeholder {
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
                if !s.trim().is_empty() {
                    elems.push(SegmentElement::Text(s));
                }
            }
            Event::Empty(e) => {
                let name = local_name(e.name().as_ref());
                if name == "header" {
                    for a in e.attributes().flatten() {
                        let k = local_name(a.key.as_ref());
                        let v = String::from_utf8_lossy(&a.value).to_string();
                        if k == "srclang" && v != "*" {
                            doc.source_lang = v.clone();
                        }
                    }
                } else if name == "ph" {
                    tag_counter += 1;
                    elems.push(SegmentElement::Tag(InlineTag::Placeholder {
                        id: tag_counter,
                        name: String::new(),
                    }));
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().as_ref());
                if name == "seg" {
                    if let Some(idx) = cur_tuv {
                        tuvs[idx].1 = elems.clone();
                    }
                } else if name == "tu" {
                    let srclang = doc.source_lang.clone();
                    finalize_tu(&mut doc, &tuvs, &srclang);
                }
            }
            _ => {}
        }
        buf.clear();
    }

    // infer target lang: first tuv language that differs from srclang
    if doc.target_lang.is_empty() {
        for (lang, _) in &tuvs {
            if *lang != doc.source_lang && !lang.is_empty() {
                doc.target_lang = lang.clone();
                break;
            }
        }
    }
    if doc.target_lang.is_empty() && !doc.source_lang.is_empty() {
        doc.target_lang = doc.source_lang.clone();
    }

    Ok(doc)
}

fn finalize_tu(doc: &mut BilingualDoc, tuvs: &[(String, Vec<SegmentElement>)], srclang: &str) {
    if tuvs.is_empty() {
        return;
    }
    let src = tuvs
        .iter()
        .find(|(l, _)| !l.is_empty() && *l == srclang)
        .or_else(|| tuvs.first());
    let Some(src) = src else { return };
    let tgt = tuvs
        .iter()
        .find(|(l, _)| *l != src.0 || l.is_empty());

    let unit = TransUnit {
        id: format!("tu-{}", doc.units.len() + 1),
        para_source: crate::elements_to_display(&src.1),
        segments: vec![BiSegment {
            id: "1".into(),
            source: Segment {
                elements: src.1.clone(),
            },
            target: tgt.map(|t| Segment {
                elements: t.1.clone(),
            }),
            status: None,
            comment: None,
        }],
    };
    doc.units.push(unit);
}



/// Read until </name>, returning the decoded inner text.
fn read_tag_content(reader: &mut Reader<&[u8]>, buf: &mut Vec<u8>, name: &str) -> Result<String> {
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

fn local_name(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    match s.split_once(':') {
        Some((_, l)) => l.to_string(),
        None => s.to_string(),
    }
}

/// Write our model as TMX 1.4b.
pub fn write_tmx(doc: &BilingualDoc, path: impl AsRef<Path>) -> Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);

    out.write_all(b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n")?;
    let mut tmx = BytesStart::new("tmx");
    tmx.push_attribute(("version", "1.4"));
    write_start(&mut out, &tmx)?;

    let mut header = BytesStart::new("header");
    header.push_attribute(("creationtool", "cat-rust"));
    header.push_attribute(("creationtoolversion", "0.1.0"));
    header.push_attribute(("segtype", "sentence"));
    header.push_attribute(("o-tmf", "cat-rust"));
    header.push_attribute(("adminlang", "en-US"));
    header.push_attribute(("srclang", doc.source_lang.as_str()));
    header.push_attribute(("datatype", "plaintext"));
    write_start(&mut out, &header)?;
    out.write_all(b"</header>\n<body>\n")?;

    for unit in &doc.units {
        for seg in &unit.segments {
            out.write_all(b"<tu>\n")?;
            write_tuv(&mut out, &doc.source_lang, &seg.source)?;
            if let Some(t) = &seg.target {
                write_tuv(&mut out, &doc.target_lang, t)?;
            }
            out.write_all(b"</tu>\n")?;
        }
    }
    out.write_all(b"</body>\n</tmx>\n")?;
    out.flush()?;
    Ok(())
}

fn write_start<W: Write>(out: &mut W, start: &BytesStart) -> Result<()> {
    out.write_all(b"<")?;
    out.write_all(start.name().as_ref())?;
    for a in start.attributes().flatten() {
        out.write_all(b" ")?;
        out.write_all(a.key.as_ref())?;
        out.write_all(b"=\"")?;
        out.write_all(&a.value)?;
        out.write_all(b"\"")?;
    }
    out.write_all(b">")?;
    Ok(())
}

fn write_tuv<W: Write>(out: &mut W, lang: &str, seg: &Segment) -> Result<()> {
    write!(out, "  <tuv xml:lang=\"{}\">\n    <seg>", escape_attr(lang))?;
    for el in &seg.elements {
        match el {
            SegmentElement::Text(t) => write_escaped(out, t)?,
            SegmentElement::Tag(tag) => {
                let (el_name, id, content) = match tag {
                    InlineTag::Opening { id, name } => ("bpt", *id, name),
                    InlineTag::Closing { id, name } => ("ept", *id, name),
                    InlineTag::Placeholder { id, name } => ("ph", *id, name),
                };
                if content.is_empty() {
                    write!(out, "<{} id=\"{}\"/>", el_name, id)?;
                } else {
                    write!(out, "<{} id=\"{}\">", el_name, id)?;
                    write_escaped(out, content)?;
                    write!(out, "</{}>", el_name)?;
                }
            }
        }
    }
    out.write_all(b"</seg>\n  </tuv>\n")?;
    Ok(())
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

/// XML-escape text content.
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

/// Convert doc segments to plain TUs (for TM import).
pub fn doc_to_tus(doc: &BilingualDoc) -> Vec<TranslationUnit> {
    let mut out = Vec::new();
    for unit in &doc.units {
        for seg in &unit.segments {
            let Some(target) = &seg.target else { continue };
            if seg.source.is_empty() {
                continue;
            }
            out.push(TranslationUnit {
                source: seg.source.clone(),
                target: target.clone(),
                creation_user: "tmx-import".into(),
                creation_date: None,
                change_user: String::new(),
                usage_counter: 0,
                status: seg.status.clone(),
            });
        }
    }
    out
}
