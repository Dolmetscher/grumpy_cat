//! TBX (TermBase eXchange) reader — terminology source/target pairs.
//!
//! Supports the common `termEntry > langSet[@xml:lang] > tig > term`
//! structure (TBX v2 / Martif). Each termEntry that has terms in two or
//! more languages yields pairs: the first lang is the source, any other
//! lang produces (src, trg) pairs. Descriptions (`descrip`) are ignored.

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct TermEntry {
    pub source: String,
    pub target: String,
    pub source_lang: String,
    pub target_lang: String,
}

fn local(qname: &[u8]) -> String {
    let s = std::str::from_utf8(qname).unwrap_or("");
    match s.split_once(':') {
        Some((_, l)) => l.to_string(),
        None => s.to_string(),
    }
}

pub fn read_tbx(path: impl AsRef<Path>) -> std::io::Result<Vec<TermEntry>> {
    read_tbx_bytes(std::fs::read(path)?)
}

pub fn read_tbx_bytes(data: Vec<u8>) -> std::io::Result<Vec<TermEntry>> {
    let xml = String::from_utf8_lossy(&data).into_owned();
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);

    let mut terms = Vec::new();
    let mut in_term_entry = false;
    let mut in_lang_set = false;
    let mut in_term = false;
    let mut cur_lang = String::new();
    let mut cur_term = String::new();
    let mut entry_langs: Vec<(String, String)> = Vec::new(); // (lang, term)

    let mut flush_entry = |terms: &mut Vec<TermEntry>,
                           entry_langs: &mut Vec<(String, String)>| {
        if entry_langs.len() >= 2 {
            let (src_lang, src_term) = entry_langs[0].clone();
            for (lang, term) in entry_langs.iter().skip(1) {
                terms.push(TermEntry {
                    source: src_term.clone(),
                    target: term.clone(),
                    source_lang: src_lang.clone(),
                    target_lang: lang.clone(),
                });
            }
        }
        entry_langs.clear();
    };

    let mut buf = Vec::new();
    loop {
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(e) => return Err(std::io::Error::other(e)),
        };
        match ev {
            Event::Start(e) => {
                let name = local(e.name().as_ref());
                match name.as_str() {
                    "termEntry" => {
                        in_term_entry = true;
                        entry_langs.clear();
                    }
                    "langSet" if in_term_entry => {
                        in_lang_set = true;
                        cur_lang = e
                            .attributes()
                            .flatten()
                            .find(|a| local(a.key.as_ref()) == "lang")
                            .map(|a| String::from_utf8_lossy(&a.value).to_string())
                            .unwrap_or_default();
                    }
                    "tig" | "ntig" => {}
                    "term" if in_lang_set => {
                        in_term = true;
                        cur_term.clear();
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if in_term {
                    cur_term.push_str(&t.unescape().map_err(std::io::Error::other)?);
                }
            }
            Event::End(e) => {
                let name = local(e.name().as_ref());
                match name.as_str() {
                    "term" => {
                        if in_lang_set && !cur_term.trim().is_empty() {
                            entry_langs.push((cur_lang.clone(), cur_term.trim().to_string()));
                        }
                        in_term = false;
                    }
                    "langSet" => in_lang_set = false,
                    "termEntry" => {
                        flush_entry(&mut terms, &mut entry_langs);
                        in_term_entry = false;
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(terms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tbx_read() {
        let data: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<martif type="TBX" xml:lang="en">
<text><body>
<termEntry id="t1"><descrip type="definition">Invoice document</descrip>
<langSet xml:lang="en-US"><tig><term>invoice</term></tig></langSet>
<langSet xml:lang="ru-RU"><tig><term>счёт-фактура</term></tig></langSet>
</termEntry>
<termEntry id="t2">
<langSet xml:lang="en-US"><tig><term>shipping terms</term></tig></langSet>
<langSet xml:lang="ru-RU"><tig><term>условия поставки</term></tig></langSet>
</termEntry>
</body></text></martif>"#;
        let data = data.as_bytes();
        let terms = read_tbx_bytes(data.to_vec()).unwrap();
        assert_eq!(terms.len(), 2);
        assert_eq!(terms[0].source, "invoice");
        assert_eq!(terms[0].target, "счёт-фактура");
        assert_eq!(terms[0].source_lang, "en-US");
        assert_eq!(terms[1].target, "условия поставки");
    }
}
