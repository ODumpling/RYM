//! Reads what the language model wrote. It can be anything.

use std::collections::BTreeSet;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Point,
    Decision,
    Task,
}

/// One line of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub kind: Kind,
    pub text: String,
    pub owner: Option<String>,
    pub due: Option<String>,
    /// Indexes of what the model was given. They all exist.
    pub sources: BTreeSet<usize>,
}

/// Reads notes: one in each line. The model saw the lines `part` as 1 to its length.
pub fn parse(answer: &str, part: &Range<usize>) -> Vec<Note> {
    answer.lines().filter_map(|line| note(line, part)).collect()
}

fn note(line: &str, part: &Range<usize>) -> Option<Note> {
    let (line, sources) = references(line, part);
    let (line, due) = field(&line, "DUE:");
    let has_owner = line.contains("OWNER:");
    let (line, owner) = field(line, "OWNER:");
    let kinds = [
        ("DECISION:", Kind::Decision),
        ("TASK:", Kind::Task),
        ("POINT:", Kind::Point),
    ];
    // Without a kind, it is a remark such as "Here are the notes".
    let (text, kind) = kinds.into_iter().find_map(|(name, kind)| {
        let (_, text) = line.split_once(name)?;
        Some((clean(text), kind))
    })?;
    let owner = match kind {
        Kind::Task if !has_owner => doer(&text),
        _ => owner,
    };
    // "DECISION: None." is no decision.
    let nothing = said(text.split('.').next()?).is_none();
    let note = Note {
        kind,
        text,
        owner,
        due,
        sources,
    };
    (!nothing).then_some(note)
}

/// Who does it in "Anna will book a hotel", which small models write instead of an owner.
fn doer(task: &str) -> Option<String> {
    let (doer, _) = task.split_once(" will ")?;
    let short = doer.split(' ').count() <= 2 && doer.starts_with(char::is_uppercase);
    let first = doer.split(' ').next()?;
    let vague = ["They", "We", "It", "This", "That", "The", "A", "Our"].contains(&first);
    said(doer).filter(|_| short && !vague)
}

/// Reads running text. The references at the end of a sentence, or in it, are for what comes before them.
pub fn sentences(answer: &str, notes: &Range<usize>) -> Vec<(String, BTreeSet<usize>)> {
    let mut found = Vec::new();
    for line in answer.lines() {
        let mut start = 0;
        for (at, _) in line.match_indices(']') {
            let before = line[..at].rfind('[').map_or("", |open| &line[..open]);
            let after = line[at + 1..].trim_start();
            let ends = |text: &str| text.ends_with(['.', '!', '?']);
            // More brackets are more references for the same sentence.
            let more = after.starts_with(['[', ',']);
            if !more && (ends(before.trim_end()) || after.starts_with('.')) {
                found.push(references(&line[start..=at], notes));
                start = at + 1;
            }
        }
        found.push(references(&line[start..], notes));
    }
    let found = found.into_iter();
    let found = found.map(|(text, sources)| (clean(&text), sources));
    found.filter(|(text, _)| said(text).is_some()).collect()
}

/// The text before this field, and what it says.
fn field<'a>(line: &'a str, name: &str) -> (&'a str, Option<String>) {
    match line.split_once(name) {
        Some((before, value)) => (before, said(value)),
        None => (line, None),
    }
}

/// Without the marks of a list and what is left where references were.
fn clean(text: &str) -> String {
    let text = text.replace("**", "").replace(" .", ".").replace(" ,", ",");
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || "-*•#|:.,;".contains(c));
    let text = text.trim_end_matches(|c: char| c.is_whitespace() || "|,;[".contains(c));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Models have many words for nothing.
fn said(value: &str) -> Option<String> {
    const NOTHING: [&str; 12] = [
        "",
        "none",
        "no",
        "n/a",
        "nobody",
        "unknown",
        "unspecified",
        "not specified",
        "not said",
        "unassigned",
        "someone",
        "somebody",
    ];
    // "none (nobody took it)"
    let value = clean(value.split('(').next()?);
    let value = value.trim_matches(['.', '-', '"', ')', '<', '>', ']']);
    let nothing = NOTHING.contains(&value.to_lowercase().as_str());
    (!nothing).then(|| value.to_owned())
}

/// Takes the numbers in brackets out of a line, and a "[none]" in their place. Numbers that do not exist are
/// left out.
fn references(line: &str, part: &Range<usize>) -> (String, BTreeSet<usize>) {
    let mut text = String::new();
    let mut sources = BTreeSet::new();
    let mut rest = line;
    while let Some((before, after)) = rest.split_once('[') {
        let Some((inside, after)) = after.split_once(']') else {
            break;
        };
        text.push_str(before);
        if inside.contains(|c: char| c.is_ascii_digit()) && !inside.contains(char::is_alphabetic) {
            for number in inside.split([',', ';', ' ']).filter(|n| !n.is_empty()) {
                sources.extend(range(number).filter_map(|number| {
                    let index = part.start.checked_add(number.checked_sub(1)?)?;
                    part.contains(&index).then_some(index)
                }));
            }
        } else if !inside.trim().eq_ignore_ascii_case("none") {
            text.push_str(&format!("[{inside}]"));
        }
        rest = after;
    }
    text.push_str(rest);
    (text.trim().to_owned(), sources)
}

/// "7", or "7-9". A long range says nothing about where to look, so only its ends count.
fn range(number: &str) -> impl Iterator<Item = usize> {
    const LONG: usize = 6;
    let ends: Vec<usize> = number
        .split(['-', '–'])
        .filter_map(|end| end.trim().parse().ok())
        .collect();
    let numbers = match ends[..] {
        [first, last] if (first..first.saturating_add(LONG)).contains(&last) => {
            (first..=last).collect()
        }
        _ => ends,
    };
    numbers.into_iter()
}
