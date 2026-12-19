//! Core bilingual content model, inspired by SDL's LanguagePlatform.Core:
//! segments contain a list of elements (text runs and inline tags),
//! tokenization for the fuzzy matcher, and language codes.

use serde::{Deserialize, Serialize};
use std::fmt;
use unicode_normalization::UnicodeNormalization;

/// BCP-47 language code ("en-US", "ru-RU", "de-DE"…).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanguageCode(pub String);

impl LanguageCode {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// Base language ("ru-RU" -> "ru") for coarse matching.
    pub fn base(&self) -> &str {
        self.0.split(['-', '_']).next().unwrap_or(&self.0)
    }
}

impl fmt::Display for LanguageCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Inline tag: either an opening/closing tag pair member or a standalone placeholder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InlineTag {
    /// Opening tag of a pair, e.g. `<b>`. `id` links to the matching `Closing`.
    Opening { id: u32, name: String },
    Closing { id: u32, name: String },
    /// Standalone tag / placeholder, e.g. `<br/>`, `{0}`.
    Placeholder { id: u32, name: String },
}

impl InlineTag {
    pub fn name(&self) -> &str {
        match self {
            InlineTag::Opening { name, .. }
            | InlineTag::Closing { name, .. }
            | InlineTag::Placeholder { name, .. } => name,
        }
    }
    pub fn id(&self) -> u32 {
        match self {
            InlineTag::Opening { id, .. }
            | InlineTag::Closing { id, .. }
            | InlineTag::Placeholder { id, .. } => *id,
        }
    }
}

/// A minimal SDP-like (SDL) segment: ordered runs of text and inline tags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub elements: Vec<SegmentElement>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SegmentElement {
    Text(String),
    Tag(InlineTag),
}

impl Segment {
    pub fn from_text(s: impl Into<String>) -> Self {
        Self {
            elements: vec![SegmentElement::Text(s.into())],
        }
    }

    pub fn empty() -> Self {
        Self {
            elements: Vec::new(),
        }
    }

    /// Plain text with tags removed.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for el in &self.elements {
            if let SegmentElement::Text(t) = el {
                out.push_str(t);
            }
        }
        out
    }

    /// Number of inline tags.
    pub fn tag_count(&self) -> usize {
        self.elements
            .iter()
            .filter(|e| matches!(e, SegmentElement::Tag(_)))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.text().trim().is_empty()
    }
}

impl fmt::Display for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for el in &self.elements {
            match el {
                SegmentElement::Text(t) => f.write_str(t)?,
                SegmentElement::Tag(t) => write!(f, "{{{}}}", t.name())?,
            }
        }
        Ok(())
    }
}

/// Word token: normalized lowercase surface + whether it contains digits
/// (numbers are strong signals in fuzzy matching, Trados treats them specially).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Token {
    /// Lowercased, NFKC-normalized surface form.
    pub surface: String,
    /// Token contains digits (numbers, dates, codes).
    pub has_digit: bool,
    /// Token length in characters (normalized form).
    pub len: usize,
}

/// Tokenize a segment text into word tokens.
/// Language-agnostic approach: alphanumeric runs are tokens.
/// (CJK handling to be refined: split runs of CJK chars individually.)
pub fn tokenize(text: &str) -> Vec<Token> {
    let normalized: String = text.nfkc().collect();
    let mut tokens = Vec::new();
    let mut cur = String::new();

    let flush = |cur: &mut String, tokens: &mut Vec<Token>| {
        if !cur.is_empty() {
            let surface = cur.to_lowercase();
            let has_digit = surface.chars().any(|c| c.is_ascii_digit() || c.is_numeric());
            tokens.push(Token {
                len: surface.chars().count(),
                surface,
                has_digit,
            });
            cur.clear();
        }
    };

    for ch in normalized.chars() {
        if ch.is_alphanumeric() || ch == '\'' || ch == '’' {
            cur.push(ch);
        } else {
            flush(&mut cur, &mut tokens);
        }
    }
    flush(&mut cur, &mut tokens);
    tokens
}

/// A translation unit: source segment + target segment + metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationUnit {
    pub source: Segment,
    pub target: Segment,
    pub creation_user: String,
    pub creation_date: Option<chrono_compat::DateTime>,
    pub change_user: String,
    pub usage_counter: u32,
    /// Confirmation status of the TU source segment (Trados: Translated, Draft…).
    pub status: Option<String>,
}

/// Minimal datetime we control ourselves (no chrono dependency for now).
pub mod chrono_compat {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
    pub struct DateTime {
        pub secs: i64,
    }

    impl DateTime {
        pub fn from_unix(secs: i64) -> Self {
            Self { secs }
        }
    }
}

pub mod sentence;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_basic() {
        let t = tokenize("Date: 03.10.2024, Tel: +381640405439");
        let surfaces: Vec<_> = t.iter().map(|t| t.surface.as_str()).collect();
        assert_eq!(surfaces, vec!["date", "03", "10", "2024", "tel", "381640405439"]);
    }

    #[test]
    fn tokenize_cyrillic() {
        let t = tokenize("Адрес: НОВЫЙ САД");
        let surfaces: Vec<_> = t.iter().map(|t| t.surface.as_str()).collect();
        assert_eq!(surfaces, vec!["адрес", "новый", "сад"]);
    }

    #[test]
    fn segment_with_tags() {
        let seg = Segment {
            elements: vec![
                SegmentElement::Text("Hello ".into()),
                SegmentElement::Tag(InlineTag::Opening {
                    id: 1,
                    name: "b".into(),
                }),
                SegmentElement::Text("world".into()),
                SegmentElement::Tag(InlineTag::Closing {
                    id: 1,
                    name: "b".into(),
                }),
            ],
        };
        assert_eq!(seg.text(), "Hello world");
        assert_eq!(seg.tag_count(), 2);
        assert_eq!(seg.to_string(), "Hello {b}world{b}");
    }
}
