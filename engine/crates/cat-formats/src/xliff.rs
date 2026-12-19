//! Generic XLIFF 1.2 and 2.0 reader/writer.
//! Handles trans-unit (1.2) and unit/segment (2.0), seg-source/mrk segmentation,
//! <g>/<x>/<ph>/<bpt>/<ept> inline tags (as {name} display markers) and
//! <note> → segment comment. Plurals arrive as plain units; ICU placeholders
//! are preserved verbatim in text.

use crate::{BiSegment, BilingualDoc, Segment, SegmentElement, TransUnit};
use anyhow::Result;
use quick_xml::events::Event;
use quick_xml::Reader;

fn detect_version(xml: &[u8]) -> &'static str {
    let head = String::from_utf8_lossy(&xml[..xml.len().min(2048)]);
    if head.contains("urn:oasis:names:tc:xliff:document:2.0") || head.contains("version=\"2") {
        "xliff20"
    } else {
        "xliff12"
    }
}

/// Read XLIFF 1.2 or 2.0. Returns the document.
pub fn read_xliff(path: impl AsRef<Path>) -> Result<BilingualDoc> {
    let xml = std::fs::read(&path)?;
    read_xliff_bytes(&xml)
}

pub fn read_xliff_bytes(xml: &[u8]) -> Result<BilingualDoc> {
    match detect_version(xml) {
        "xliff20" => read_xliff20(xml),
        _ => read_xliff12(xml),
    }
}

// ---------------- XLIFF 1.2 ----------------

fn read_xliff12(xml: &[u8]) -> Result<BilingualDoc> {
    use std::collections::HashMap;
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut doc = BilingualDoc {
        format: "xliff12".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };

    #[derive(PartialEq, Clone, Copy)]
    enum R {
        None,
        Source,
        Target,
    }
    let mut region = R::None;

    let mut unit_id = String::new();
    let mut src_plain: Vec<SegmentElement> = Vec::new();
    let mut tgt_plain: Vec<SegmentElement> = Vec::new();
    let mut src_segs: Vec<BiSegment> = Vec::new();
    let mut cur_src: Option<BiSegment> = None;
    let mut cur_tgt_mid: Option<String> = None;
    let mut tgt_by_mid: HashMap<String, Vec<SegmentElement>> = HashMap::new();
    let mut note_buf = String::new();
    let mut unit_state: Option<String> = None;
    let mut in_note = false;
    let mut bpt_stack: Vec<(u32, String)> = Vec::new();
    let mut tag_counter = 0u32;

    macro_rules! put {
        ($el:expr) => {{
            let el = $el;
            match region {
                R::Source => {
                    if let Some(seg) = cur_src.as_mut() {
                        seg.source.elements.push(el.clone());
                    }
                    src_plain.push(el.clone());
                }
                R::Target => {
                    if let Some(mid) = cur_tgt_mid.as_ref() {
                        tgt_by_mid.entry(mid.clone()).or_default().push(el.clone());
                    }
                    if let Some(seg) = cur_src.as_mut() {
                        seg.target.get_or_insert_with(Segment::empty).elements.push(el.clone());
                    }
                    tgt_plain.push(el.clone());
                }
                R::None => {}
            }
        }};
    }

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                match name.as_str() {
                    "file" => {
                        for a in e.attributes().flatten() {
                            let k = crate::sdlxliff::local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            match k.as_str() {
                                "source-language" | "srcLang" => doc.source_lang = v,
                                "target-language" | "trgLang" => doc.target_lang = v,
                                "original" => doc.original = Some(v),
                                _ => {}
                            }
                        }
                    }
                    "trans-unit" => {
                        unit_id = String::new();
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "id" {
                                unit_id = String::from_utf8_lossy(&a.value).to_string();
                            }
                        }
                        src_plain.clear();
                        tgt_plain.clear();
                        src_segs.clear();
                        tgt_by_mid.clear();
                        unit_state = None;
                        tag_counter = 0;
                    }
                    "source" | "seg-source" => region = R::Source,
                    "target" => {
                        region = R::Target;
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "state" {
                                unit_state = match String::from_utf8_lossy(&a.value).to_string().as_str() {
                                    "translated" => Some("Translated".into()),
                                    "reviewed" => Some("ApprovedTranslation".into()),
                                    "final" => Some("ApprovedSignOff".into()),
                                    "rejected" => Some("RejectedTranslation".into()),
                                    _ => None,
                                };
                            }
                        }
                    }
                    "note" => {
                        in_note = true;
                        note_buf.clear();
                    }
                    "mrk" => {
                        let mut mid = String::new();
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "mid" {
                                mid = String::from_utf8_lossy(&a.value).to_string();
                            }
                        }
                        if region == R::Source {
                            cur_src = Some(BiSegment {
                                id: mid,
                                source: Segment::empty(),
                                target: None,
                                status: None,
                                comment: None,
                            });
                        } else if region == R::Target {
                            cur_tgt_mid = Some(mid);
                        }
                    }
                    "g" | "bpt" => {
                        tag_counter += 1;
                        let mut tname = name.clone();
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "id" {
                                tname = format!("{}{}", name, String::from_utf8_lossy(&a.value));
                            }
                        }
                        if name == "bpt" {
                            bpt_stack.push((tag_counter, tname.clone()));
                        }
                        put!(SegmentElement::Tag(cat_core::InlineTag::Opening {
                            id: tag_counter,
                            name: tname.clone(),
                        }));
                    }
                    "x" | "ph" => {
                        tag_counter += 1;
                        let mut tname = name.clone();
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "id" {
                                tname = format!("{}{}", name, String::from_utf8_lossy(&a.value));
                            }
                        }
                        put!(SegmentElement::Tag(cat_core::InlineTag::Placeholder {
                            id: tag_counter,
                            name: tname,
                        }));
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                if name == "x" || name == "ph" {
                    tag_counter += 1;
                    let mut tname = name.clone();
                    for a in e.attributes().flatten() {
                        if crate::sdlxliff::local_name(a.key.as_ref()) == "id" {
                            tname = format!("{}{}", name, String::from_utf8_lossy(&a.value));
                        }
                    }
                    put!(SegmentElement::Tag(cat_core::InlineTag::Placeholder {
                        id: tag_counter,
                        name: tname,
                    }));
                }
            }
            Ok(Event::Text(t)) => {
                let s = t.unescape()?.to_string();
                if in_note {
                    note_buf.push_str(&s);
                    continue;
                }
                if matches!(region, R::Source | R::Target)
                    && !s.is_empty()
                    && !(s.trim().is_empty() && s.contains('\n'))
                {
                    put!(SegmentElement::Text(s));
                }
            }
            Ok(Event::End(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                match name.as_str() {
                    "note" => in_note = false,
                    "g" | "bpt" => {
                        let el = if name == "bpt" {
                            let (id, tn) = bpt_stack.pop().unwrap_or((0, "bpt".into()));
                            SegmentElement::Tag(cat_core::InlineTag::Closing {
                                id,
                                name: format!("/{}", tn),
                            })
                        } else {
                            SegmentElement::Tag(cat_core::InlineTag::Closing {
                                id: 0,
                                name: format!("/{}", name),
                            })
                        };
                        put!(el);
                    }
                    "mrk" => {
                        if region == R::Source {
                            if let Some(seg) = cur_src.take() {
                                src_segs.push(seg);
                            }
                        } else if region == R::Target {
                            cur_tgt_mid = None;
                        }
                    }
                    "source" | "seg-source" | "target" => region = R::None,
                    "trans-unit" => {
                        let para_src =
                            crate::elements_to_display(&src_plain);
                        let single_target = tgt_by_mid.is_empty()
                            && !tgt_plain.is_empty()
                            && src_segs.len() == 1;
                        let mut segments: Vec<BiSegment> = if !src_segs.is_empty() {
                            let mut out = src_segs.clone();
                            for seg in out.iter_mut() {
                                if unit_state.is_some() && seg.status.is_none() {
                                    seg.status = unit_state.clone();
                                }
                                if let Some(parts) = tgt_by_mid.get(&seg.id) {
                                    seg.target = Some(Segment {
                                        elements: parts.clone(),
                                    });
                                } else if single_target {
                                    seg.target = Some(Segment {
                                        elements: tgt_plain.clone(),
                                    });
                                }
                            }
                            out
                        } else {
                            vec![BiSegment {
                                id: unit_id.clone(),
                                source: Segment {
                                    elements: src_plain.clone(),
                                },
                                target: if tgt_plain.is_empty() {
                                    None
                                } else {
                                    Some(Segment {
                                        elements: tgt_plain.clone(),
                                    })
                                },
                                status: unit_state.clone(),
                                comment: None,
                            }]
                        };
                        if !note_buf.trim().is_empty() {
                            if let Some(first) = segments.first_mut() {
                                first.comment = Some(note_buf.trim().to_string());
                            }
                        }
                        doc.units.push(TransUnit {
                            id: unit_id.clone(),
                            para_source: para_src,
                            segments,
                        });
                        note_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(e.into()),
            _ => {}
        }
        buf.clear();
    }
    if doc.source_lang.is_empty() {
        doc.source_lang = "und".into();
    }
    Ok(doc)
}

// ---------------- XLIFF 2.0 ----------------

fn read_xliff20(xml: &[u8]) -> Result<BilingualDoc> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut doc = BilingualDoc {
        format: "xliff20".into(),
        source_lang: String::new(),
        target_lang: String::new(),
        original: None,
        units: Vec::new(),
    };

    #[derive(PartialEq)]
    enum R2 {
        None,
        Source,
        Target,
        Note,
    }
    let mut region = R2::None;
    let mut cur: Option<TransUnit> = None;
    let mut cur_seg: Option<BiSegment> = None;
    let mut status: Option<String> = None;
    let mut note_buf = String::new();
    let mut unit_note = String::new();
    let mut tag_counter = 0u32;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                match name.as_str() {
                    "xliff" => {
                        for a in e.attributes().flatten() {
                            let k = crate::sdlxliff::local_name(a.key.as_ref());
                            let v = String::from_utf8_lossy(&a.value).to_string();
                            if k == "srcLang" {
                                doc.source_lang = v;
                            } else if k == "trgLang" {
                                doc.target_lang = v;
                            }
                        }
                    }
                    "file" => {
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "original" {
                                doc.original =
                                    Some(String::from_utf8_lossy(&a.value).to_string());
                            }
                        }
                    }
                    "unit" => {
                        unit_note.clear();
                        let mut id = String::new();
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "id" {
                                id = String::from_utf8_lossy(&a.value).to_string();
                            }
                        }
                        cur = Some(TransUnit {
                            id,
                            para_source: String::new(),
                            segments: Vec::new(),
                        });
                        tag_counter = 0;
                    }
                    "segment" => {
                        status = None;
                        for a in e.attributes().flatten() {
                            if crate::sdlxliff::local_name(a.key.as_ref()) == "state" {
                                status = match String::from_utf8_lossy(&a.value).to_string().as_str() {
                                    "translated" => Some("Translated".into()),
                                    "reviewed" => Some("ApprovedTranslation".into()),
                                    "final" => Some("ApprovedSignOff".into()),
                                    _ => None,
                                };
                            }
                        }
                        cur_seg = Some(BiSegment {
                            id: "1".into(),
                            source: Segment::empty(),
                            target: None,
                            status,
                            comment: if !unit_note.is_empty() {
                                Some(unit_note.clone())
                            } else {
                                None
                            },
                        });
                    }
                    "source" => region = R2::Source,
                    "target" => region = R2::Target,
                    "note" => {
                        region = R2::Note;
                        note_buf.clear();
                    }
                    "g" => {
                        tag_counter += 1;
                        let el = SegmentElement::Tag(cat_core::InlineTag::Opening {
                            id: tag_counter,
                            name: "g".into(),
                        });
                        if region == R2::Source {
                            if let Some(seg) = cur_seg.as_mut() {
                                seg.source.elements.push(el);
                            }
                        }
                    }
                    "ph" | "pc" => {
                        tag_counter += 1;
                        let el = SegmentElement::Tag(cat_core::InlineTag::Placeholder {
                            id: tag_counter,
                            name: name.clone(),
                        });
                        if region == R2::Source {
                            if let Some(seg) = cur_seg.as_mut() {
                                seg.source.elements.push(el);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                if name == "ph" && region == R2::Source {
                    if let Some(seg) = cur_seg.as_mut() {
                        seg.source.elements.push(SegmentElement::Tag(
                            cat_core::InlineTag::Placeholder {
                                id: tag_counter,
                                name: "ph".into(),
                            },
                        ));
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let s = t.unescape()?.to_string();
                match region {
                    R2::Source => {
                        if let Some(seg) = cur_seg.as_mut() {
                            seg.source.elements.push(SegmentElement::Text(s.clone()));
                        }
                        if let Some(u) = cur.as_mut() {
                            u.para_source.push_str(&s);
                        }
                    }
                    R2::Target => {
                        if let Some(seg) = cur_seg.as_mut() {
                            seg.target
                                .get_or_insert_with(Segment::empty)
                                .elements
                                .push(SegmentElement::Text(s));
                        }
                    }
                    R2::Note => note_buf.push_str(&s),
                    R2::None => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = crate::sdlxliff::local_name(e.name().as_ref());
                match name.as_str() {
                    "g" => {
                        if region == R2::Source {
                            if let Some(seg) = cur_seg.as_mut() {
                                seg.source.elements.push(SegmentElement::Tag(
                                    cat_core::InlineTag::Closing {
                                        id: 0,
                                        name: "/g".into(),
                                    },
                                ));
                            }
                        }
                    }
                    "note" => {
                        region = R2::None;
                        unit_note = note_buf.trim().to_string();
                    }
                    "source" | "target" => region = R2::None,
                    "segment" => {
                        if let (Some(seg), Some(u)) = (cur_seg.take(), cur.as_mut()) {
                            u.segments.push(seg);
                        }
                    }
                    "unit" => {
                        if let Some(u) = cur.take() {
                            doc.units.push(u);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(e.into()),
            _ => {}
        }
        buf.clear();
    }
    if doc.source_lang.is_empty() {
        doc.source_lang = "und".into();
    }
    Ok(doc)
}

// ---------------- writers (XLIFF 1.2) ----------------

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Write as XLIFF 1.2 (one trans-unit per segment).
pub fn write_xliff12(doc: &BilingualDoc, path: impl AsRef<Path>) -> Result<()> {
    use std::io::Write;
    let mut out = Vec::new();
    writeln!(
        out,
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>"
    )?;
    writeln!(
        out,
        "<xliff version=\"1.2\" xmlns=\"urn:oasis:names:tc:xliff:document:1.2\" xmlns:gc=\"urn:grumpycat:state\">"
    )?;
    let sl = esc(&doc.source_lang);
    let tl = esc(&doc.target_lang);
    writeln!(
        out,
        " <file source-language=\"{}\" target-language=\"{}\" datatype=\"plaintext\" original=\"{}\">",
        sl,
        tl,
        esc(doc.original.as_deref().unwrap_or("document"))
    )?;
    writeln!(out, "  <body>")?;
    for (si, (_unit, seg)) in doc.iter_segments().enumerate() {
        let src = crate::elements_to_display(&seg.source.elements);
        let tgt = seg
            .target
            .as_ref()
            .map(|t| crate::elements_to_display(&t.elements));
        writeln!(out, "   <trans-unit id=\"{}\" xml:space=\"preserve\">", esc(&seg.id))?;
        writeln!(out, "    <source xml:lang=\"{}\">{}</source>", sl, esc(&src))?;
        if let Some(t) = tgt {
            let st = match seg.status.as_deref() {
                Some("Translated") => " translated",
                Some("ApprovedTranslation") => " reviewed",
                Some("ApprovedSignOff") => " final",
                Some("RejectedTranslation") => " rejected",
                _ => "",
            };
            let st_attr = match st.trim() {
                "" => String::new(),
                v => format!(" gc:state=\"{}\"", v),
            };
            writeln!(out, "    <target xml:lang=\"{}\"{}>{}</target>", tl, st_attr, esc(&t))?;
        }
        if let Some(c) = &seg.comment {
            writeln!(out, "    <note>{}</note>", esc(c))?;
        }
        writeln!(out, "   </trans-unit>")?;
    }
    writeln!(out, "  </body>")?;
    writeln!(out, " </file>")?;
    writeln!(out, "</xliff>")?;
    std::fs::write(path, out)?;
    Ok(())
}

/// Write as XLIFF 2.0 (one unit per segment, state from status).
pub fn write_xliff20(doc: &BilingualDoc, path: impl AsRef<Path>) -> Result<()> {
    use std::io::Write;
    let mut out = Vec::new();
    writeln!(
        out,
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>"
    )?;
    let sl = esc(&doc.source_lang);
    let tl = esc(&doc.target_lang);
    writeln!(
        out,
        "<xliff xmlns=\"urn:oasis:names:tc:xliff:document:2.0\" version=\"2.0\" srcLang=\"{}\"{}>",
        sl,
        if doc.target_lang.is_empty() {
            String::new()
        } else {
            format!(" trgLang=\"{}\"", tl)
        }
    )?;
    writeln!(
        out,
        " <file id=\"f1\" original=\"{}\">",
        esc(doc.original.as_deref().unwrap_or("document"))
    )?;
    for (si, (_unit, seg)) in doc.iter_segments().enumerate() {
        let state = match seg.status.as_deref() {
            Some("Translated") => "translated",
            Some("ApprovedTranslation") => "reviewed",
            Some("ApprovedSignOff") => "final",
            _ => "initial",
        };
        let src = crate::elements_to_display(&seg.source.elements);
        writeln!(
            out,
            "  <unit id=\"{}\">\n   <segment state=\"{}\">\n    <source>{}</source>",
            esc(&format!("u{}", si + 1)),
            state,
            esc(&src)
        )?;
        if let Some(t) = &seg.target {
            let tt = crate::elements_to_display(&t.elements);
            writeln!(out, "    <target>{}</target>", esc(&tt))?;
        }
        writeln!(out, "   </segment>")?;
        if let Some(c) = &seg.comment {
            writeln!(out, "   <notes>\n    <note>{}</note>\n   </notes>", esc(c))?;
        }
        writeln!(out, "  </unit>")?;
    }
    writeln!(out, " </file>")?;
    writeln!(out, "</xliff>")?;
    std::fs::write(path, out)?;
    Ok(())
}

/// Detect format by extension: returns "sdlxliff" | "xliff12" | "xliff20".
pub fn xliff_kind(path: impl AsRef<Path>) -> &'static str {
    let p = path.as_ref().display().to_string().to_lowercase();
    if p.ends_with(".sdlxliff") {
        "sdlxliff"
    } else if p.ends_with(".mqxliff") || p.ends_with(".xlf") || p.ends_with(".xliff") {
        "xliff12"
    } else {
        "sdlxliff"
    }
}

use std::path::Path;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xliff12_roundtrip() {
        let xml: &str = r#"<?xml version="1.0"?>
<xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">
 <file source-language="en" target-language="ru" datatype="plaintext" original="demo.txt">
  <body>
   <trans-unit id="1">
    <source>Hello <g id="1">world</g>!</source>
    <target>Привет <g id="1">мир</g>!</target>
    <note>проверка</note>
   </trans-unit>
   <trans-unit id="2">
    <seg-source><mrk mtype="seg" mid="1">One.</mrk><mrk mtype="seg" mid="2">Two.</mrk></seg-source>
    <target><mrk mtype="seg" mid="1">Раз.</mrk><mrk mtype="seg" mid="2">Два.</mrk></target>
   </trans-unit>
  </body>
 </file>
</xliff>"#;
        let doc = read_xliff_bytes(xml.as_bytes()).unwrap();
        assert_eq!(doc.format, "xliff12");
        assert_eq!(doc.source_lang, "en");
        assert_eq!(doc.units.len(), 2);
        let s1 = &doc.units[0].segments[0];
        assert_eq!(s1.comment.as_deref(), Some("проверка"));
        assert!(s1.source.text().contains("world"));
        // mrk segmentation: unit 2 has 2 segments
        assert_eq!(doc.units[1].segments.len(), 2);
        assert_eq!(doc.units[1].segments[1].source.text(), "Two.");
        assert_eq!(
            doc.units[1].segments[1].target.as_ref().unwrap().text(),
            "Два."
        );
    }

    #[test]
    fn xliff20_read_state() {
        let xml: &str = r#"<?xml version="1.0"?>
<xliff xmlns="urn:oasis:names:tc:xliff:document:2.0" version="2.0" srcLang="en" trgLang="ru">
 <file id="f1" original="demo.md">
  <unit id="1">
   <notes><note>комментарий</note></notes>
   <segment state="translated">
    <source>Hello</source><target>Привет</target>
   </segment>
  </unit>
 </file>
</xliff>"#;
        let doc = read_xliff_bytes(xml.as_bytes()).unwrap();
        assert_eq!(doc.format, "xliff20");
        assert_eq!(doc.target_lang, "ru");
        let s = &doc.units[0].segments[0];
        assert_eq!(s.status.as_deref(), Some("Translated"));
        assert_eq!(s.comment.as_deref(), Some("комментарий"));
    }

    #[test]
    fn xliff12_write_and_reread() {
        let mut doc = BilingualDoc {
            format: "xliff12".into(),
            source_lang: "en".into(),
            target_lang: "ru".into(),
            original: Some("t.txt".into()),
            units: vec![TransUnit {
                id: "u1".into(),
                para_source: "Hello.".into(),
                segments: vec![BiSegment {
                    id: "1".into(),
                    source: Segment {
                        elements: vec![SegmentElement::Text("Hello.".into())],
                    },
                    target: Some(Segment {
                        elements: vec![SegmentElement::Text("Привет.".into())],
                    }),
                    status: Some("Translated".into()),
                    comment: Some("note".into()),
                }],
            }],
        };
        let _ = &mut doc;
        let dir = std::env::temp_dir().join(format!("xliff-w-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.xlf");
        write_xliff12(&doc, &p).unwrap();
        let back = read_xliff(&p).unwrap();
        assert_eq!(back.units[0].segments[0].source.text(), "Hello.");
        assert_eq!(
            back.units[0].segments[0].target.as_ref().unwrap().text(),
            "Привет."
        );
        assert_eq!(back.units[0].segments[0].status.as_deref(), Some("Translated"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
