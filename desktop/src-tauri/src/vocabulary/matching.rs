//! Finds the phrases of the vocabulary in a text and replaces them.
//!
//! A phrase matches complete words, in any case. A space and a hyphen are the same. Everything else
//! between the words must be the same too, so a phrase never spans two sentences.

use std::ops::Range;

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// What to look for. Equal phrases match the same text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phrase(Vec<String>);

impl Phrase {
    /// `None` if the text has no letter or digit to listen for.
    pub fn new(text: &str) -> Option<Self> {
        let mut parts: Vec<_> = tokens(text).into_iter().map(|token| token.folded).collect();
        let is_gap = |part: &String| part == GAP;
        if parts.last().is_some_and(is_gap) {
            parts.pop();
        }
        if parts.first().is_some_and(is_gap) {
            parts.remove(0);
        }
        let heard = parts.iter().any(is_word);
        heard.then_some(Self(parts))
    }

    fn starts(&self, tokens: &[Token]) -> bool {
        // "C++" is not in "C++17".
        let goes_on = |next: &Token| is_word(&next.folded) && !self.0.last().is_some_and(is_word);
        tokens.len() >= self.0.len()
            && self.0.iter().zip(tokens).all(|(a, b)| *a == b.folded)
            && !tokens.get(self.0.len()).is_some_and(goes_on)
    }
}

/// Replaces each phrase with the text next to it, exactly as that is written.
///
/// Goes through the text once, from left to right. Where several phrases match, the longest wins,
/// and of equal phrases the first. What was replaced is not looked at again, so a replacement never
/// sets off another one.
pub fn replace(text: &str, vocabulary: &[(Phrase, &str)]) -> String {
    let tokens = tokens(text);
    let mut replaced = String::with_capacity(text.len());
    let mut rest = tokens.as_slice();
    while let Some(token) = rest.first() {
        let longest = vocabulary
            .iter()
            .rev()
            .filter(|(phrase, _)| phrase.starts(rest))
            .max_by_key(|(phrase, _)| phrase.0.len());
        let used = match longest {
            Some((phrase, written)) => {
                replaced.push_str(written);
                phrase.0.len()
            }
            None => {
                replaced.push_str(&text[token.range.clone()]);
                1
            }
        };
        rest = &rest[used..];
    }
    replaced
}

/// A word, a mark, or a gap between two of them. All tokens together are the whole text.
struct Token {
    range: Range<usize>,
    /// The same for every spelling that matches.
    folded: String,
}

/// Any run of spaces and hyphens.
const GAP: &str = " ";

/// Before "'s", these are not owners: "let's" is "let us".
const CONTRACTED: [&str; 13] = [
    "it", "that", "there", "here", "he", "she", "who", "what", "where", "when", "why", "how", "let",
];

fn is_word(part: impl AsRef<str>) -> bool {
    part.as_ref().contains(char::is_alphanumeric)
}

fn tokens(text: &str) -> Vec<Token> {
    let mut tokens: Vec<Token> = Vec::new();
    for (start, part) in text.split_word_bound_indices() {
        let end = start + part.len();
        if part
            .chars()
            .all(|c| c.is_whitespace() || matches!(c, '-' | '\u{2010}' | '\u{2011}'))
        {
            match tokens.last_mut().filter(|last| last.folded == GAP) {
                Some(gap) => gap.range.end = end,
                None => tokens.push(Token {
                    range: start..end,
                    folded: GAP.into(),
                }),
            }
            continue;
        }
        // "Sarah's" is still Sarah, but "can't" is not "can" and "it's" is not "it".
        let owner = ["'s", "\u{2019}s", "'S", "\u{2019}S"]
            .iter()
            .find_map(|ending| part.strip_suffix(ending))
            .filter(|owner| !owner.is_empty() && !CONTRACTED.contains(&&*fold(owner)));
        let middle = start + owner.unwrap_or(part).len();
        for range in [start..middle, middle..end] {
            if !range.is_empty() {
                let folded = fold(&text[range.clone()]);
                tokens.push(Token { range, folded });
            }
        }
    }
    tokens
}

/// Upper case first, because "ß" and "SS" or the two small sigmas are equal only there.
fn fold(text: &str) -> String {
    text.replace('\u{2019}', "'")
        .to_uppercase()
        .to_lowercase()
        .nfc()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each entry is what is said and what is written.
    fn check(vocabulary: &[(&str, &str)], cases: &[(&str, &str)]) {
        let vocabulary: Vec<_> = vocabulary
            .iter()
            .map(|&(spoken, written)| (Phrase::new(spoken).unwrap(), written))
            .collect();
        for (text, expected) in cases {
            assert_eq!(replace(text, &vocabulary), *expected, "for {text:?}");
        }
    }

    #[test]
    fn an_empty_vocabulary_changes_nothing() {
        let text = " Two  spaces,\n\ttabs — “quotes”, e\u{301}, 👩‍👩‍👧 and a-hyphen… ";
        check(&[], &[(text, text), ("", "")]);
        check(&[("absent", "x")], &[(text, text), ("", "")]);
    }

    #[test]
    fn only_complete_words_match_in_any_case() {
        check(
            &[("GitHub", "GitHub"), ("cat", "dog"), ("can", "tin")],
            &[
                ("github, GITHUB and Github.", "GitHub, GitHub and GitHub."),
                (
                    "The cat, a category, a bobcat.",
                    "The dog, a category, a bobcat.",
                ),
                ("I can't, cannot, but can.", "I can't, cannot, but tin."),
                ("cat_name cat2 3cat", "cat_name cat2 3cat"),
            ],
        );
    }

    #[test]
    fn punctuation_around_a_phrase_stays() {
        check(
            &[("sarah", "Sara"), ("my email", "me@example.com")],
            &[
                ("“Sarah”? (sarah)…", "“Sara”? (Sara)…"),
                ("Sarah's and sarah’s desk", "Sara's and Sara’s desk"),
                ("Write to my email.", "Write to me@example.com."),
                (
                    "My\nemail! My-email, my  email",
                    "me@example.com! me@example.com, me@example.com",
                ),
                // A phrase does not go on after a comma or the end of a sentence.
                (
                    "That is my. Email her, my, email",
                    "That is my. Email her, my, email",
                ),
            ],
        );
    }

    #[test]
    fn a_contraction_is_another_word() {
        check(
            &[("IT", "IT"), ("let", "allow"), ("what's", "what is")],
            &[
                ("It's it, IT’s it.", "It's IT, IT’s IT."),
                ("Let's let what’s let", "Let's allow what is allow"),
            ],
        );
    }

    #[test]
    fn a_phrase_can_have_punctuation() {
        check(
            &[
                ("C++", "C plus plus"),
                ("whisper.cpp", "whisper.cpp"),
                ("a t & t", "AT&T"),
                ("o'brien", "O’Brien"),
                (" -e-mail- ", "email"),
            ],
            &[
                ("c++, C and C++.", "C plus plus, C and C plus plus."),
                ("C++17 or C++ 17", "C++17 or C plus plus 17"),
                ("Whisper.CPP is fast.", "whisper.cpp is fast."),
                ("I whisper. CPP is fast.", "I whisper. CPP is fast."),
                ("A T & T, not A T and T", "AT&T, not A T and T"),
                ("O'brien and O’BRIEN's", "O’Brien and O’Brien's"),
                ("An E-mail or e mail", "An email or email"),
            ],
        );
    }

    #[test]
    fn numbers_are_complete_words() {
        check(
            &[("5", "five"), ("gpt 4", "GPT-4")],
            &[
                ("5, 3.5, 5,000 and 5%", "five, 3.5, 5,000 and five%"),
                ("gpt 4, GPT-4 and GPT 4.1", "GPT-4, GPT-4 and GPT 4.1"),
            ],
        );
    }

    #[test]
    fn unicode_spellings_of_a_word_are_equal() {
        check(
            &[
                ("jose\u{301}", "José"),
                ("Straße", "Str."),
                ("οδός", "ΟΔΟΣ"),
                ("東京", "Tokyo"),
                ("łódź", "Łódź"),
            ],
            &[
                ("JOSÉ, JOSE\u{301} and Jose", "José, José and Jose"),
                ("STRASSE, strasse, Straße", "Str., Str., Str."),
                ("Οδός ΟΔΌΣ", "ΟΔΟΣ ΟΔΟΣ"),
                ("go to 東京 today", "go to Tokyo today"),
                ("ŁÓDŹ 👍🏽 łódź", "Łódź 👍🏽 Łódź"),
            ],
        );
    }

    #[test]
    fn the_first_match_wins_then_the_longest_then_the_first_entry() {
        check(
            &[
                ("new", "old"),
                ("new york", "NY"),
                ("new york times", "NYT"),
                ("york times square", "YTS"),
                ("times square", "TSQ"),
                ("NEW-YORK", "never"),
            ],
            &[
                ("New York Times", "NYT"),
                ("new york", "NY"),
                ("new yorker", "old yorker"),
                // "new york times" starts before "york times square", which is as long.
                ("new york times square", "NYT square"),
                ("a york times square", "a YTS"),
                ("times square", "TSQ"),
            ],
        );
    }

    #[test]
    fn a_replacement_is_not_replaced_again() {
        check(
            &[
                ("a", "b"),
                ("b", "a a"),
                ("rym", "the RYM app"),
                ("big", "very big"),
                ("app store", "shop"),
            ],
            &[
                ("a b a", "b a a b"),
                ("rym store", "the RYM app store"),
                ("big big", "very big very big"),
            ],
        );
    }

    #[test]
    fn repeated_words_each_match_once() {
        check(
            &[("no", "yes"), ("bye bye", "goodbye")],
            &[
                ("No no, no.", "yes yes, yes."),
                ("bye bye bye", "goodbye bye"),
                ("bye bye bye bye", "goodbye goodbye"),
            ],
        );
    }

    #[test]
    fn a_phrase_needs_a_word() {
        for text in ["", "  ", "-", "?!", "👍"] {
            assert_eq!(Phrase::new(text), None, "for {text:?}");
        }
        assert_eq!(Phrase::new(" New-York "), Phrase::new("new  york"));
        assert_ne!(Phrase::new("new york"), Phrase::new("newyork"));
    }
}
