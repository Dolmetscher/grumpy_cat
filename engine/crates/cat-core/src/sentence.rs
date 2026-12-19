//! Sentence segmentation — Trados-style splitting of paragraphs into
//! sentence segments.
//!
//! Rules (applied to plain text; tags have been removed by the caller):
//! - sentence ends on `. ! ? … ?!` followed by whitespace + a letter
//! - abbreviations do not end a sentence (multilingual list, case-insensitive
//!   final dot: Mr., Dr., Prof., e.g., i.e., etc., Jr., Vs., ст., г., ул.,
//!   стр., рис., табл., см., пр., мес., млн, млрд, проф., акад.)
//! - single capital letters ("И. Иванов") are initials, not sentence ends
//! - decimals and dotted number sequences (3.10.2024, 1.5) are not ends
//! - quotes/brackets directly after the end mark belong to the sentence

/// Split plain text into sentences. `lang` (e.g. "ru-RU", "en") only selects
/// the abbreviation list; both lists are always applied, so passing "" is fine.
pub fn sentence_split(text: &str, _lang: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;

    let is_end = |c: char| matches!(c, '.' | '!' | '?' | '…');
    let is_word = |c: char| c.is_alphanumeric() || c == '\'' || c == '’';

    while i < chars.len() {
        let c = chars[i];
        if !is_end(c) {
            i += 1;
            continue;
        }
        // consume a run of end marks ("?!", "…", "!!!" may include quotes)
        let mut j = i + 1;
        while j < chars.len() && (is_end(chars[j]) || matches!(chars[j], '"' | '»' | '”' | '\'' | ')')) {
            j += 1;
        }
        // next non-space char decides
        let mut k = j;
        while k < chars.len() && chars[k] == ' ' {
            k += 1;
        }
        if k >= chars.len() {
            // end of text: flush
            break;
        }
        let next = chars[k];
        if !next.is_alphabetic() {
            // e.g. "10. " numbers, dash continuation, newline
            i = j;
            continue;
        }

        // word ending at the end mark
        let mut w = i;
        while w > start && is_word(chars[w - 1]) {
            w -= 1;
        }
        let word: String = chars[w..i].iter().collect();

        if is_abbreviation(&word) {
            i = j;
            continue;
        }
        // single capital initial ("И.", "J.") — needs another word after
        if word.chars().count() == 1 && word.chars().next().unwrap().is_uppercase() {
            i = j;
            continue;
        }
        // lowercase letter dot lowercase letter ("p.m.", "a.m.")
        if word.chars().count() == 1
            && word.chars().next().unwrap().is_lowercase()
            && chars.get(i + 1).map_or(false, |c| c.is_lowercase())
        {
            i = j;
            continue;
        }
        // decimal / dotted number continuation: digit right after the dot
        // ("1.5", "3.10.2024") — but "д. 5. Работаем" ends normally
        if i + 1 < chars.len() && chars[i + 1].is_ascii_digit() {
            i = j;
            continue;
        }
        // empty word = end mark right after a non-word char (e.g. "}"):
        // real end, unless preceded by a digit ("2024. ")
        if word.is_empty() && i > 0 && chars[i - 1].is_ascii_digit() {
            i = j;
            continue;
        }

        // real sentence end
        sentences.push(chars[start..j].iter().collect::<String>().trim().to_string());
        start = j;
        i = j;
    }
    let tail: String = chars[start..].iter().collect::<String>().trim().to_string();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    sentences
}

/// Abbreviations that don't terminate a sentence (final dot excluded).
fn is_abbreviation(word: &str) -> bool {
    let w = word.to_lowercase();
    const EN: &[&str] = &[
        "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "e.g", "i.e", "fig",
        "approx", "dept", "est", "no", "inc", "ltd", "co", "corp",
    ];
    const RU: &[&str] = &[
        "г", "гг", "ст", "ул", "стр", "рис", "табл", "см", "пр", "мес", "млн", "млрд", "проф",
        "акад", "докт", "канд", "т", "т.е", "т.к", "напр", "ед", "ч", "мин", "сек", "руб", "коп",
        "им", "дер", "обл", "кв",
    ];
    EN.iter().chain(RU.iter()).any(|a| *a == w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_split() {
        let s = sentence_split("Hello world. How are you? Fine!", "");
        assert_eq!(s, vec!["Hello world.", "How are you?", "Fine!"]);
    }

    #[test]
    fn abbreviations() {
        let s = sentence_split("Dr. Smith went to Washington. He left at 5 p.m.", "");
        assert_eq!(s.len(), 2);
        assert!(s[0].starts_with("Dr. Smith"));

        let s = sentence_split("Фирма ООО «Пример», г. Москва, ул. Ленина, д. 5. Работаем с 2020 года.", "");
        // "г.", "ул.", "д." are abbreviations; the sentence ends after "5."
        assert_eq!(s.len(), 2);
        assert!(s[0].contains("ул. Ленина"));
    }

    #[test]
    fn initials() {
        let s = sentence_split("Об этом сказал И. Иванов. Дальше новый текст.", "");
        assert_eq!(s.len(), 2);
        assert!(s[0].starts_with("Об этом"));
    }

    #[test]
    fn numbers_and_dates() {
        let s = sentence_split("Price is 1.5 dollars. The invoice dated 03.10.2024 was paid. Next line here.", "");
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn punctuation_runs() {
        let s = sentence_split("Really?! Yes!!! What…", "");
        assert_eq!(s, vec!["Really?!", "Yes!!!", "What…"]);
    }

    #[test]
    fn empty_and_single() {
        assert!(sentence_split("", "").is_empty());
        assert_eq!(sentence_split("One sentence only", ""), vec!["One sentence only"]);
    }
}
