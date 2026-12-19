//! QA checks for bilingual documents — a Trados-style verification model.
//!
//! Checks operate on the display form of segments (plain text with tags
//! shown as `{name}` markers), so tag accounting works across all formats.

use cat_formats::{elements_to_display, BilingualDoc};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct QaIssue {
    pub severity: Severity,
    /// Machine-readable code: untranslated / tag_mismatch / number_mismatch /
    /// punctuation_mismatch / same_as_source / empty_target.
    pub code: String,
    pub message: String,
    pub unit_id: String,
    pub seg_id: String,
}

#[cfg(test)]
pub(crate) fn __test_seg(text: &str) -> cat_core::Segment {
    cat_core::Segment {
        elements: vec![cat_core::SegmentElement::Text(text.to_string())],
    }
}

/// Extract `{tag}` marker names in order of appearance.
fn tag_markers(display: &str) -> Vec<String> {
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

/// Extract digit sequences in order.
fn numbers(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Normalize punctuation to equivalence classes: any quote → '«',
/// any dash → '–'. Prevents false positives on en/ru quote pairs.
fn canon(c: char) -> char {
    match c {
        '"' | '\'' | '„' | '‘' | '“' | '«' | '»' | '’' => '«', // all quote marks -> one class
        '—' | '–' | '-' => '–',
        _ => c,
    }
}

fn leading_punct(text: &str) -> Option<char> {
    text.trim_start()
        .chars()
        .find(|c| matches!(c, '«' | '"' | '\'' | '(' | '„' | '‘' | '“' | '¿' | '¡' | '—' | '–' | '-' | '*'))
        .map(canon)
}

fn trailing_punct(text: &str) -> Option<char> {
    text.trim_end()
        .chars()
        .rev()
        .find(|c| matches!(c, '»' | '"' | '\'' | ')' | '“' | '’' | '”' | '.' | ',' | ':' | ';' | '!' | '?' | '…'))
        .map(canon)
}

/// Check one source/target pair; returns issue (code, message) pairs.
pub fn check_pair(src_display: &str, tgt_display: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let src = src_display.trim();
    let tgt = tgt_display.trim();

    if src.is_empty() && tgt.is_empty() {
        return out;
    }
    if tgt.is_empty() {
        out.push(("empty_target".into(), "Перевод отсутствует (пустой target)".into()));
        return out;
    }

    // inline tags must match 1:1 in count and order
    let st = tag_markers(src);
    let tt = tag_markers(tgt);
    if st.len() != tt.len() {
        out.push((
            "tag_mismatch".into(),
            format!("Теги: {} в исходном vs {} в переводе", st.len(), tt.len()),
        ));
    } else if st != tt {
        out.push(("tag_mismatch".into(), "Порядок или тип тегов различается".into()));
    }

    // numbers must appear as the same multiset (allow reorder)
    let mut sn = numbers(src);
    let mut tn = numbers(tgt);
    sn.sort();
    tn.sort();
    if sn != tn {
        out.push((
            "number_mismatch".into(),
            format!("Числа различаются: {:?} vs {:?}", sn, tn),
        ));
    }

    // leading/trailing punctuation: only flag when the SOURCE has
    // punctuation that the target lacks or changes to another class.
    // Translator additions (quotes/parens present only in the target)
    // are legitimate and must not raise warnings.
    if let Some(sp) = leading_punct(src) {
        let tp = leading_punct(tgt);
        if tp != Some(sp) && tgt.len() > 3 {
            out.push(("punctuation_mismatch".into(), "Начальная пунктуация различается".into()));
        }
    }
    if let Some(sp) = trailing_punct(src) {
        let tp = trailing_punct(tgt);
        if tp != Some(sp) && tgt.len() > 3 {
            out.push(("punctuation_mismatch".into(), "Конечная пунктуация различается".into()));
        }
    }

    // target identical to source (suspicious for >5 chars, letters only match)
    if src == tgt && src.chars().any(|c| c.is_alphabetic()) && src.chars().count() > 5 {
        out.push(("same_as_source".into(), "Перевод совпадает с исходным текстом".into()));
    }

    out
}

/// Run all checks over a document (segments with a target).
pub fn check_doc(doc: &BilingualDoc) -> Vec<QaIssue> {
    let mut issues = Vec::new();
    for (u, seg) in doc.iter_segments() {
        let src = elements_to_display(&seg.source.elements);
        let tgt = seg
            .target
            .as_ref()
            .map(|t| elements_to_display(&t.elements))
            .unwrap_or_default();
        for (code, message) in check_pair(&src, &tgt) {
            issues.push(QaIssue {
                severity: match code.as_str() {
                    "tag_mismatch" | "empty_target" => Severity::Error,
                    _ => Severity::Warning,
                },
                code,
                message,
                unit_id: u.id.clone(),
                seg_id: seg.id.clone(),
            });
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_checks() {
        // numbers mismatch
        let r = check_pair("Call 555-0100 now", "Позвоните сейчас");
        assert!(r.iter().any(|(c, _)| c == "number_mismatch"));

        // numbers ok (reordered allowed)
        let r = check_pair("Buy 3 apples and 2 pears", "Купите 2 груши и 3 яблока");
        assert!(!r.iter().any(|(c, _)| c == "number_mismatch"));

        // tags mismatch
        let r = check_pair("Click {<b>}here{</b>}", "Нажмите здесь");
        assert!(r.iter().any(|(c, _)| c == "tag_mismatch"));

        // punctuation: leading quote lost
        let r = check_pair("«Quote» text.", "Quote text.");
        assert!(r.iter().any(|(c, _)| c == "punctuation_mismatch"));

        // same as source
        let r = check_pair("Internationalization", "Internationalization");
        assert!(r.iter().any(|(c, _)| c == "same_as_source"));

        // untranslated
        let r = check_pair("Hello", "");
        assert!(r.iter().any(|(c, _)| c == "empty_target"));

        // clean pair
        let r = check_pair("Hello world.", "Привет мир.");
        assert!(r.is_empty(), "unexpected: {:?}", r);
    }

    #[test]
    fn doc_check() {
        use cat_formats::{BiSegment, TransUnit};
        use cat_core::SegmentElement;
        let doc = BilingualDoc {
            format: "sdlxliff".into(),
            source_lang: "en".into(),
            target_lang: "ru".into(),
            original: None,
            units: vec![
                TransUnit {
                    id: "u1".into(),
                    para_source: "src".into(),
                    segments: vec![
                        BiSegment {
                            id: "1".into(),
                            source: crate::__test_seg("Price: 10 USD."),
                            target: Some(crate::__test_seg("Цена: 20 руб.")),
                            status: None,
                            comment: None,
                        },
                        BiSegment {
                            id: "2".into(),
                            source: crate::__test_seg("Translated"),
                            target: Some(crate::__test_seg("Переведено")),
                            status: None,
                            comment: None,
                        },
                        BiSegment {
                            id: "3".into(),
                            source: crate::__test_seg("Missing"),
                            target: None,
                            status: None,
                            comment: None,
                        },
                    ],
                },
            ],
        };
        let issues = check_doc(&doc);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].code, "number_mismatch");
        assert_eq!(issues[0].seg_id, "1");
        assert_eq!(issues[1].code, "empty_target");
        assert_eq!(issues[1].severity, Severity::Error);
    }
}
