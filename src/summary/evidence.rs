//! Looks for the names, dates and numbers of a claim in the segments that it names. It compares words, so
//! it finds what the model made up, but not a wrong statement in the right words. English only, as the
//! speech recognition.

use std::collections::HashSet;

use super::Segment;
use super::words::{known, number, words};

/// What a claim is from. An unclear segment is no evidence.
pub struct Evidence<'a> {
    segments: Vec<&'a Segment>,
    /// In lower case. A number is there as digits, however it was said.
    words: HashSet<String>,
    /// Words of the whole meeting that are no names.
    common: &'a HashSet<String>,
}

impl<'a> Evidence<'a> {
    pub fn new(mut segments: Vec<&'a Segment>, common: &'a HashSet<String>) -> Self {
        segments.retain(|segment| !segment.unclear);
        let texts = segments.iter().map(|segment| segment.text.as_str());
        let speakers = segments
            .iter()
            .filter_map(|segment| segment.speaker.as_deref());
        let words = texts.chain(speakers).flat_map(known).collect();
        Self {
            segments,
            words,
            common,
        }
    }

    /// The names, dates and numbers in `text` that are not there.
    pub fn unsupported(&self, text: &str) -> Vec<String> {
        let words = words(text);
        let mut found = Vec::new();
        let mut index = 0;
        while index < words.len() {
            let word = &words[index];
            let (length, checked) = match number(&words[index..]) {
                // "one of them", "at first"
                Some((_, 1)) if ["one", "first", "second"].contains(&&*word.lower) => (1, None),
                Some((value, length)) => (length, Some(value)),
                None if word.is_name()
                    || word.may_be_name(words.get(index + 1), self.common)
                    || DAYS.contains(&&*word.lower) =>
                {
                    (1, Some(word.lower.clone()))
                }
                None => (1, None),
            };
            if checked.is_some_and(|checked| !self.words.contains(&checked)) {
                let said = words[index..index + length].iter().map(|word| word.text);
                found.push(said.collect::<Vec<_>>().join(" "));
            }
            index += length;
        }
        found.sort();
        found.dedup();
        found
    }

    /// Whether a segment says when, in these words next to each other, in any order.
    pub fn has_date(&self, date: &str) -> bool {
        let mut date = date_words(date);
        date.sort();
        !date.is_empty()
            && self.segments.iter().any(|segment| {
                date_words(&segment.text).windows(date.len()).any(|said| {
                    let mut said = said.to_vec();
                    said.sort();
                    said == date
                })
            })
    }

    /// Whether each person was named, or said something about themselves. Who only speaks about a task
    /// does not have to do it.
    pub fn has_owner(&self, owner: &str) -> bool {
        let people = owner
            .split([',', '&', '/'])
            .flat_map(|part| part.split(" and "));
        let mut people = people
            .map(|person| known(person).collect::<Vec<_>>())
            .peekable();
        let has = |text: &str, person: &[String]| {
            let words: HashSet<_> = known(text).collect();
            !person.is_empty() && person.iter().all(|word| words.contains(word))
        };
        let about_me = |text: &str| {
            const ME: [&str; 8] = ["i", "i'll", "i'm", "i've", "i'd", "me", "my", "myself"];
            words(text).iter().any(|word| ME.contains(&&*word.lower))
        };
        people.peek().is_some()
            && people.all(|person| {
                self.segments.iter().any(|segment| {
                    let speaker = segment.speaker.as_deref().unwrap_or_default();
                    has(&segment.text, &person) || has(speaker, &person) && about_me(&segment.text)
                })
            })
    }
}

/// What matters in a date, with numbers as digits.
fn date_words(text: &str) -> Vec<String> {
    const SMALL: [&str; 11] = [
        "by", "on", "the", "of", "a", "an", "in", "at", "until", "for", "before",
    ];
    let words = words(text);
    let mut found = Vec::new();
    let mut index = 0;
    while index < words.len() {
        // "In March? Five people" is not March 5.
        if words[index].first && !found.is_empty() {
            found.push(".".into());
        }
        let (word, length) =
            number(&words[index..]).unwrap_or_else(|| (words[index].lower.clone(), 1));
        if !SMALL.contains(&&*word) {
            found.push(word);
        }
        index += length;
    }
    found
}

/// Dates without a capital letter. A month or a day of the week is a name.
const DAYS: [&str; 4] = ["today", "tomorrow", "tonight", "yesterday"];
