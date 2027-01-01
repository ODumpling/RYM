//! Takes text apart for comparisons: words, names and numbers. English only, as the speech recognition.

use std::collections::HashSet;

pub struct Word<'a> {
    pub text: &'a str,
    /// Without the ending of a genitive.
    pub lower: String,
    /// The first of a sentence has a capital letter in any case.
    pub first: bool,
}

impl Word<'_> {
    pub fn is_name(&self) -> bool {
        let capital = self.text.starts_with(char::is_uppercase);
        let inside = self.text.chars().skip(1).any(char::is_uppercase);
        let me = self.lower == "i" || self.lower.starts_with("i'");
        inside || capital && !self.first && !me
    }

    /// Whether this first word of a sentence can be a name, from the word after it: "Sarah will", "Sarah
    /// to". Words that everybody uses are not, nor are those in `common`.
    pub fn may_be_name(&self, next: Option<&Word>, common: &HashSet<String>) -> bool {
        const AFTER: [&str; 22] = [
            "will",
            "to",
            "has",
            "is",
            "was",
            "should",
            "can",
            "must",
            "needs",
            "wants",
            "said",
            "says",
            "agreed",
            "asked",
            "offered",
            "suggested",
            "mentioned",
            "reported",
            "explained",
            "plans",
            "confirmed",
            "volunteered",
        ];
        const USUAL: [&str; 22] = [
            "it",
            "he",
            "she",
            "they",
            "we",
            "you",
            "this",
            "that",
            "these",
            "those",
            "there",
            "everybody",
            "everyone",
            "nobody",
            "somebody",
            "someone",
            "team",
            "all",
            "both",
            "one",
            "what",
            "who",
        ];
        self.first
            && self.text.starts_with(char::is_uppercase)
            && next.is_some_and(|next| AFTER.contains(&&*next.lower))
            && !self.lower.ends_with("ing")
            && !USUAL.contains(&&*self.lower)
            && !common.contains(&self.lower)
    }

    /// In lower case in the text, so it is no name.
    pub fn is_common(&self) -> bool {
        self.text.starts_with(char::is_lowercase)
    }
}

pub fn words(text: &str) -> Vec<Word<'_>> {
    let mut words = Vec::new();
    let mut first = true;
    let mut rest = text;
    while let Some(start) = rest.find(char::is_alphanumeric) {
        first |= rest[..start].contains(['.', '!', '?', ':', '"', '“']);
        rest = &rest[start..];
        // An apostrophe, or a comma or point in a number, is part of a word if it goes on after that.
        let mut end = rest.len();
        let mut characters = rest.char_indices().peekable();
        let mut last = ' ';
        while let Some((at, character)) = characters.next() {
            let next = characters.peek().map_or(' ', |(_, next)| *next);
            let inside = match character {
                '\'' | '’' => next.is_alphabetic(),
                ',' | '.' => last.is_ascii_digit() && next.is_ascii_digit(),
                _ => character.is_alphanumeric(),
            };
            if !inside {
                end = at;
                break;
            }
            last = character;
        }
        let text = &rest[..end];
        let lower = text.to_lowercase().replace('’', "'");
        let lower = lower.strip_suffix("'s").unwrap_or(&lower).to_owned();
        words.push(Word { text, lower, first });
        first = false;
        rest = &rest[end..];
    }
    words
}

/// All words of a text, and its numbers as digits.
pub fn known(text: &str) -> impl Iterator<Item = String> {
    let words = words(text);
    let numbers: Vec<_> = (0..words.len())
        .filter_map(|index| number(&words[index..]).map(|(value, _)| value))
        .collect();
    let words: Vec<_> = words.into_iter().map(|word| word.lower).collect();
    words.into_iter().chain(numbers)
}

/// The words that say what a text is about, and its numbers. Only their starts, so that "translate" is like
/// "translation".
pub fn content(text: &str) -> HashSet<String> {
    const START: usize = 5;
    const SMALL: &str = " the a an of to in on for and or is are be will with it that this by at from was \
        has have had do does did not no they we i you he she but as if can could should would there what \
        who which so all up out about after before one them their us me my our your his her its been than \
        then when how just only also any some more ";
    let words = known(text).filter(|word| !SMALL.contains(&format!(" {word} ")));
    words
        .map(|word| word.chars().take(START).collect())
        .collect()
}

/// The number at the start, as digits, and how many words it has: "40,000", "12th", "forty thousand".
pub fn number(words: &[Word]) -> Option<(String, usize)> {
    let digits = words.first()?.lower.replace(',', "");
    if digits.starts_with(|c: char| c.is_ascii_digit()) {
        let value = digits.trim_end_matches(char::is_alphabetic);
        let thousand = words.get(1);
        let thousand = thousand.is_some_and(|word| !word.first && word.lower == "thousand");
        return Some(match (digits.ends_with('k'), thousand) {
            (true, _) => (format!("{value}000"), 1),
            (_, true) => (format!("{value}000"), 2),
            _ => (value.to_owned(), 1),
        });
    }
    let mut total = 0;
    // What a "thousand" after it would multiply.
    let mut part = 0;
    let mut length = 0;
    for (index, word) in words.iter().enumerate() {
        // "On April twenty. One of us can come."
        if word.first && index > 0 {
            break;
        }
        let fits = match value(&word.lower) {
            // "a thousand" and "a hundred" have no number before them.
            Some(1000) if total == 0 => {
                total = part.max(1) * 1000;
                part = 0;
                true
            }
            Some(100) if part < 10 => {
                part = part.max(1) * 100;
                true
            }
            Some(100 | 1000) => false,
            // "forty one", "hundred and twelve", but not "two three"
            Some(value) => {
                let room = match part % 100 {
                    0 => 100,
                    tens if tens % 10 == 0 => 10,
                    _ => 0,
                };
                let fits = value < room;
                part += if fits { value } else { 0 };
                fits
            }
            None if word.lower == "and" && part >= 100 && part % 100 == 0 => continue,
            None => false,
        };
        if !fits {
            break;
        }
        length = index + 1;
    }
    (length > 0).then(|| ((total + part).to_string(), length))
}

/// Of one word that is a number or an ordinal.
fn value(word: &str) -> Option<u64> {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    const IRREGULAR: [(&str, u64); 7] = [
        ("first", 1),
        ("second", 2),
        ("third", 3),
        ("fifth", 5),
        ("eighth", 8),
        ("ninth", 9),
        ("twelfth", 12),
    ];
    let cardinal = |word: &str| {
        let small = SMALL
            .iter()
            .position(|small| *small == word)
            .map(|n| n as u64);
        let tens = || {
            TENS.iter()
                .position(|tens| *tens == word)
                .map(|n| n as u64 * 10 + 20)
        };
        small.or_else(tens).or(match word {
            "hundred" => Some(100),
            "thousand" => Some(1000),
            _ => None,
        })
    };
    let irregular = || {
        IRREGULAR
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, value)| *value)
    };
    let ordinal = || match word.strip_suffix("ieth") {
        Some(start) => cardinal(&format!("{start}y")),
        None => cardinal(word.strip_suffix("th")?),
    };
    cardinal(word).or_else(irregular).or_else(ordinal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_the_same_in_words_and_digits() {
        for (text, expected) in [
            ("forty thousand", "40000"),
            ("40,000", "40000"),
            ("40 thousand", "40000"),
            ("40k", "40000"),
            ("twelfth", "12"),
            ("12th", "12"),
            ("thirtieth", "30"),
            ("two hundred and seventy", "270"),
            ("hundred and ten", "110"),
            ("two thousand three hundred", "2300"),
            ("thousand", "1000"),
            ("twenty-six", "26"),
            ("4.4", "4.4"),
            ("nineteen", "19"),
        ] {
            let words = words(text);
            assert_eq!(
                number(&words),
                Some((expected.into(), words.len())),
                "{text}"
            );
        }
        assert_eq!(number(&words("two three")).unwrap(), ("2".into(), 1));
        assert_eq!(number(&words("twenty. One")).unwrap(), ("20".into(), 1));
        assert_eq!(number(&words("month")), None);
    }
}
