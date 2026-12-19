//! CAT file formats: TMX 1.4b, XLIFF 1.2 / SDLXLIFF.
//!
//! Model: a bilingual document is a list of trans-units, each split into
//! segments (`mrk mtype="seg"` in SDLXLIFF). Every segment carries source
//! and optional target content with inline tags.

pub mod docx;
pub mod markdown;
pub mod po;
pub mod sdlxliff;
pub mod tbx;
pub mod tmx;
pub mod xliff;

pub use docx::{read_docx, read_docx_bytes, write_docx};
pub use markdown::{read_markdown, read_markdown_bytes, write_markdown};
pub use po::{read_po, read_po_bytes, write_po};
pub use sdlxliff::{read_sdlxliff, write_sdlxliff};
pub use tbx::{read_tbx, read_tbx_bytes, TermEntry};
pub use tmx::{doc_to_tus, read_tmx, write_tmx};

use cat_core::{Segment, SegmentElement};

/// Segment confirmation status (Trados values).
pub const STATUS_DRAFT: &str = "Draft";
pub const STATUS_TRANSLATED: &str = "Translated";
pub const STATUS_REVIEW: &str = "ReviewRejected";
pub const STATUS_SIGNED_OFF: &str = "ReviewAccepted";

/// One segment inside a trans-unit.
#[derive(Debug, Clone, PartialEq)]
pub struct BiSegment {
    /// Segment id, XLIFF `mid` (sdl:seg id in SDLXLIFF).
    pub id: String,
    pub source: Segment,
    pub target: Option<Segment>,
    /// Confirmation status (Draft / Translated / ReviewAccepted / …).
    pub status: Option<String>,
    /// Translator comment (SDLXLIFF sdl:comments).
    pub comment: Option<String>,
}

/// A trans-unit: one paragraph-like unit of the original file.
#[derive(Debug, Clone, PartialEq)]
pub struct TransUnit {
    /// XLIFF trans-unit id (GUID in sdlxliff).
    pub id: String,
    /// Unsegmented source paragraph text (as in <source>).
    pub para_source: String,
    /// Segments in document order.
    pub segments: Vec<BiSegment>,
}

/// A bilingual document read from XLIFF / SDLXLIFF.
#[derive(Debug, Clone, PartialEq)]
pub struct BilingualDoc {
    /// Source format: "sdlxliff" | "xliff12" | "xliff20" | "docx" | "markdown" | "po" | "tmx"
    pub format: String,
    pub source_lang: String,
    pub target_lang: String,
    /// Original file path recorded in the xliff header, if any.
    pub original: Option<String>,
    pub units: Vec<TransUnit>,
}

impl BilingualDoc {
    pub fn segment_count(&self) -> usize {
        self.units.iter().map(|u| u.segments.len()).sum()
    }

    /// All segments flattened (unit id, segment).
    pub fn iter_segments(&self) -> impl Iterator<Item = (&TransUnit, &BiSegment)> {
        self.units.iter().flat_map(|u| u.segments.iter().map(move |s| (u, s)))
    }

    /// Mutable variant for applying edits.
    pub fn iter_segments_mut(&mut self) -> impl Iterator<Item = &mut BiSegment> {
        self.units.iter_mut().flat_map(|u| u.segments.iter_mut())
    }

    /// Re-split every unit into sentence-level units (Trados-style).
    /// Tagless units (docx / md / po content) always split. Tagged units
    /// split only when every resulting sentence keeps its tags balanced
    /// (an opening tag and its closing tag stay in the same sentence);
    /// otherwise the unit is kept whole.
    pub fn split_into_sentences(mut self) -> BilingualDoc {
        let mut new_units = Vec::new();
        let lang = self.source_lang.clone();
        for u in std::mem::take(&mut self.units) {
            let mut handled = false;
            if u.segments.len() == 1 {
                let source = &u.segments[0].source;
                if source.tag_count() == 0 {
                    handled = true;
                    let source_text = source.text();
                    let sentences = cat_core::sentence::sentence_split(&source_text, &lang);
                    if sentences.len() > 1 {
                        push_sentence_units(&mut new_units, &u, sentences);
                    }
                } else {
                    // tagged: split display text, check tag balance per sentence
                    let display = elements_to_display(&source.elements);
                    let sentences = cat_core::sentence::sentence_split(&display, &lang);
                    let bal = tags_balanced_per_sentence(&sentences);
                    if sentences.len() > 1 && bal {
                        handled = true;
                        let rebuilt = rebuild_by_sentences(&source.elements, &sentences);
                        for (n, elems) in rebuilt.into_iter().enumerate() {
                            let id = if u.id.contains('|') {
                                format!("{}-{}", u.id, n + 1)
                            } else {
                                format!("{}|{}", u.id, n + 1)
                            };
                            new_units.push(TransUnit {
                                id,
                                para_source: crate::elements_to_display(&elems),
                                segments: vec![BiSegment {
                                    id: "1".into(),
                                    source: Segment { elements: elems },
                                    target: None,
                                    status: None,
                                    comment: None,
                                }],
                            });
                        }
                    }
                }
            }
            if !handled {
                new_units.push(u);
            }
        }
        self.units = new_units;
        self
    }
}

/// Push plain-text sentence units cloned from a paragraph unit.
fn push_sentence_units(
    new_units: &mut Vec<TransUnit>,
    u: &TransUnit,
    sentences: Vec<String>,
) {
    for (n, sent) in sentences.into_iter().enumerate() {
        let id = if u.id.contains('|') {
            format!("{}-{}", u.id, n + 1)
        } else {
            format!("{}|{}", u.id, n + 1)
        };
        new_units.push(TransUnit {
            id,
            para_source: sent.clone(),
            segments: vec![BiSegment {
                id: "1".into(),
                source: Segment {
                    elements: vec![SegmentElement::Text(sent)],
                },
                target: None,
                status: None,
                comment: None,
            }],
        });
    }
}

/// Check every sentence has balanced tag markers ({open} ... {close} pairs).
fn tags_balanced_per_sentence(sentences: &[String]) -> bool {
    let markers: Vec<Vec<String>> = sentences
        .iter()
        .map(|s| extract_markers(s))
        .collect();
    let mut open: Vec<(u32, String)> = Vec::new(); // stack of open tag ids
    let mut next_id = 1u32;
    let mut ids_by_sentence = Vec::new();
    for sent in &markers {
        let mut sent_ids = Vec::new();
        for m in sent {
            // markers are raw tag names: "<b>" opens, "</b>" closes
            let is_close = m.starts_with("</") || m.starts_with('/');
            if is_close {
                // compare tag bodies: open "<b>" vs close "</b>" -> body "b>"
                let base = m
                    .strip_prefix("</")
                    .or_else(|| m.strip_prefix('/'))
                    .unwrap_or(m);
                // closing must match the innermost open
                match open.pop() {
                    Some((id, name)) if name.strip_prefix('<').unwrap_or(&name) == base => {
                        sent_ids.push(TagToken::Close(id))
                    }
                    _ => return false, // unbalanced
                }
            } else if m.starts_with('<') {
                // opening: remember name, wait for matching /name
                let id = next_id;
                next_id += 1;
                open.push((id, m.clone()));
                sent_ids.push(TagToken::Open(id, m.clone()));
            } else {
                // standalone marker (placeholder-like)
                sent_ids.push(TagToken::Open(next_id, m.clone()));
                sent_ids.push(TagToken::Close(next_id));
                next_id += 1;
            }
        }
        ids_by_sentence.push(sent_ids);
        // a tag spanning two sentences would break segmentation -> not balanced
        if !open.is_empty() {
            return false;
        }
    }
    let _ = ids_by_sentence;
    true
}

enum TagToken {
    Open(u32, String),
    Close(u32),
}

fn extract_markers(display: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = display;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('}') {
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

/// Rebuild per-sentence element lists from the original element stream:
/// text runs are sliced by sentence boundaries, tags go to the sentence
/// containing their position.
fn rebuild_by_sentences(
    elements: &[SegmentElement],
    sentences: &[String],
) -> Vec<Vec<SegmentElement>> {
    // display form of each element and global display text
    let mut elem_display: Vec<String> = elements.iter().map(|e| elements_to_display(std::slice::from_ref(e))).collect();
    let global: String = elem_display.concat();

    // position of each sentence in the global display string
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    {
        let mut pos = 0usize;
        for s in sentences {
            let start = global[pos..].find(s).map(|p| pos + p).unwrap_or(pos);
            let end = start + s.len();
            bounds.push((start, end));
            pos = end;
        }
    }

    let mut result: Vec<Vec<SegmentElement>> = vec![Vec::new(); sentences.len()];
    let mut cursor = 0usize; // global position of element start
    for (ei, e) in elements.iter().enumerate() {
        let len = elem_display[ei].len();
        let estart = cursor;
        let eend = cursor + len;
        match e {
            SegmentElement::Tag(t) => {
                // put the tag into the sentence covering its middle
                let mid = estart + len / 2;
                let si = bounds
                    .iter()
                    .position(|(a, b)| mid >= *a && mid < *b)
                    .unwrap_or(sentences.len() - 1);
                result[si].push(e.clone());
            }
            SegmentElement::Text(txt) => {
                // slice text by sentence bounds
                for (si, (a, b)) in bounds.iter().enumerate() {
                    let s = estart.max(*a);
                    let epos = eend.min(*b);
                    if epos > s {
                        let slice = &txt[s - estart..epos - estart];
                        if !slice.is_empty() {
                            result[si].push(SegmentElement::Text(slice.to_string()));
                        }
                    }
                }
            }
        }
        cursor = eend;
    }
    // note: elem_display is only used for lengths; silence unused-mut
    let _ = &mut elem_display;
    result
}

// ---- inline tag helpers shared by parsers ----

/// Decode inner text of inline tag elements (e.g. `&lt;b&gt;` inside <bpt>).
pub(crate) fn tag_name_from_content(content: &str) -> String {
    let t = content.trim();
    if t.is_empty() {
        "tag".to_string()
    } else {
        t.to_string()
    }
}

/// Extract plain text from elements (tags become {name} markers).
pub fn elements_to_display(elements: &[SegmentElement]) -> String {
    let mut out = String::new();
    for el in elements {
        match el {
            SegmentElement::Text(t) => out.push_str(t),
            SegmentElement::Tag(t) => {
                out.push('{');
                out.push_str(t.name());
                out.push('}');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_marks_tags() {
        let seg = Segment {
            elements: vec![
                SegmentElement::Text("Hello ".into()),
                SegmentElement::Tag(cat_core::InlineTag::Opening {
                    id: 1,
                    name: "<b>".into(),
                }),
                SegmentElement::Text("world".into()),
                SegmentElement::Tag(cat_core::InlineTag::Closing {
                    id: 1,
                    name: "</b>".into(),
                }),
            ],
        };
        assert_eq!(elements_to_display(&seg.elements), "Hello {<b>}world{</b>}");
    }

    #[test]
    fn split_sentences() {
        let mut doc = BilingualDoc {
            format: "sdlxliff".into(),
            source_lang: "ru".into(),
            target_lang: String::new(),
            original: None,
            units: vec![TransUnit {
                id: "md-1".into(),
                para_source: "Первое предложение. Второе — уже другое! А это третье?".into(),
                segments: vec![BiSegment {
                    id: "1".into(),
                    source: Segment {
                        elements: vec![SegmentElement::Text(
                            "Первое предложение. Второе — уже другое! А это третье?".into(),
                        )],
                    },
                    target: None,
                    status: None,
                    comment: None,
                }],
            }],
        };
        let doc = doc.clone().split_into_sentences();
        assert_eq!(doc.units.len(), 3);
        assert_eq!(doc.units[0].id, "md-1|1");
        assert_eq!(doc.units[0].segments[0].source.text(), "Первое предложение.");
        assert_eq!(doc.units[2].segments[0].source.text(), "А это третье?");
    }

    #[test]
    fn split_tagged_keeps_unbalanced_whole() {
        // <b> spans two sentences -> must NOT be split
        let text = "Bold start. And end.";
        let mut doc = BilingualDoc {
            format: "sdlxliff".into(),
            source_lang: "en".into(),
            target_lang: String::new(),
            original: None,
            units: vec![TransUnit {
                id: "u1".into(),
                para_source: text.into(),
                segments: vec![BiSegment {
                    id: "1".into(),
                    source: Segment {
                        elements: vec![
                            SegmentElement::Tag(cat_core::InlineTag::Opening { id: 1, name: "<b>".into() }),
                            SegmentElement::Text("Bold start. And end.".into()),
                            SegmentElement::Tag(cat_core::InlineTag::Closing { id: 1, name: "</b>".into() }),
                        ],
                    },
                    target: None,
                    status: None,
                    comment: None,
                }],
            }],
        };
        let doc = doc.split_into_sentences();
        assert_eq!(doc.units.len(), 1, "tag span must prevent splitting");
        assert_eq!(doc.units[0].id, "u1");
    }

    #[test]
    fn split_tagged_balanced() {
        // each sentence has its own tag -> must split, tags preserved
        let mut doc = BilingualDoc {
            format: "sdlxliff".into(),
            source_lang: "en".into(),
            target_lang: String::new(),
            original: None,
            units: vec![TransUnit {
                id: "u1".into(),
                para_source: "Buy <b>apples</b>. Eat <b>pears</b>.".into(),
                segments: vec![BiSegment {
                    id: "1".into(),
                    source: Segment {
                        elements: vec![
                            SegmentElement::Text("Buy ".into()),
                            SegmentElement::Tag(cat_core::InlineTag::Opening { id: 1, name: "<b>".into() }),
                            SegmentElement::Text("apples".into()),
                            SegmentElement::Tag(cat_core::InlineTag::Closing { id: 1, name: "</b>".into() }),
                            SegmentElement::Text(". Eat ".into()),
                            SegmentElement::Tag(cat_core::InlineTag::Opening { id: 2, name: "<b>".into() }),
                            SegmentElement::Text("pears".into()),
                            SegmentElement::Tag(cat_core::InlineTag::Closing { id: 2, name: "</b>".into() }),
                            SegmentElement::Text(".".into()),
                        ],
                    },
                    target: None,
                    status: None,
                    comment: None,
                }],
            }],
        };
        let doc = doc.split_into_sentences();
        assert_eq!(doc.units.len(), 2, "balanced tags must allow splitting");
        let s0 = &doc.units[0].segments[0].source;
        assert_eq!(s0.text(), "Buy apples.");
        assert_eq!(s0.tag_count(), 2);
        let s1 = &doc.units[1].segments[0].source;
        assert_eq!(s1.text(), "Eat pears.");
        assert_eq!(s1.tag_count(), 2);
    }

    #[test]
    fn tmx_roundtrip() {
        let tmx = tmx::read_tmx_bytes(
            br#"<?xml version="1.0" encoding="utf-8"?>
<tmx version="1.4"><header creationtool="x" srclang="en-US" datatype="plaintext" segtype="sentence" adminlang="en-US" o-tmf="x"/>
<body>
<tu><tuv xml:lang="en-US"><seg>Hello &amp; welcome</seg></tuv><tuv xml:lang="ru-RU"><seg>Privet i dobro pozhalovat</seg></tuv></tu>
<tu><tuv xml:lang="en-US"><seg>Click <bpt id="1">&lt;b&gt;</bpt>here<ept id="1">&lt;/b&gt;</ept></seg></tuv><tuv xml:lang="ru-RU"><seg>Nazhmite <bpt id="1">&lt;b&gt;</bpt>suda<ept id="1">&lt;/b&gt;</ept></seg></tuv></tu>
</body></tmx>"#.to_vec().as_slice(),
        )
        .unwrap();
        assert_eq!(tmx.source_lang, "en-US");
        assert_eq!(tmx.units.len(), 2);
        let s0 = &tmx.units[0].segments[0];
        assert_eq!(s0.source.text(), "Hello & welcome");
        assert_eq!(s0.target.as_ref().unwrap().text(), "Privet i dobro pozhalovat");
        let s1 = &tmx.units[1].segments[0];
        assert_eq!(s1.source.text(), "Click here");
        assert_eq!(s1.source.tag_count(), 2);
        assert_eq!(tmx.target_lang, "ru-RU");

        // write and re-read
        let tmp = std::env::temp_dir().join("cat-rust-roundtrip.tmx");
        tmx::write_tmx(&tmx, &tmp).unwrap();
        let tmx2 = tmx::read_tmx(&tmp).unwrap();
        assert_eq!(tmx2.units.len(), 2);
        assert_eq!(tmx2.units[0].segments[0].source.text(), "Hello & welcome");
        let _ = std::fs::remove_file(&tmp);
    }
}
