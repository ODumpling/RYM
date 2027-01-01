//! Finds the notes that say the same. A meeting repeats itself, and so does a small model. A repeat that
//! stays is better than a decision that is gone, so notes with different names or numbers both stay.

use std::collections::HashSet;

use super::notes::{Kind, Note};
use super::words::{content, number, words};

/// In the order of the notes. What is in two of them has the sources of both.
pub fn merge(notes: &[Note]) -> Vec<Note> {
    let mut kept: Vec<(Note, Content)> = Vec::new();
    for note in notes {
        let content = Content::new(&note.text);
        let same = kept.iter_mut().find(|(other, theirs)| {
            other.kind == note.kind && agrees(note, other) && content.is_like(theirs, note, other)
        });
        match same {
            Some((other, theirs)) => {
                // The longer one says more.
                if content.words.len() > theirs.words.len() {
                    other.text = note.text.clone();
                    *theirs = content;
                }
                other.sources.extend(&note.sources);
                other.owner = other.owner.take().or_else(|| note.owner.clone());
                other.due = other.due.take().or_else(|| note.due.clone());
            }
            None => kept.push((note.clone(), content)),
        }
    }
    // The overview needs what was decided only once.
    let (points, mut rest): (Vec<_>, Vec<_>) = kept
        .into_iter()
        .partition(|(note, _)| note.kind == Kind::Point);
    let news = points.into_iter().filter(|(point, content)| {
        !rest
            .iter()
            .any(|(note, theirs)| content.is_like(theirs, point, note))
    });
    let news: Vec<_> = news.collect();
    rest.extend(news);
    rest.sort_by_key(|(note, _)| note.sources.first().copied());
    rest.into_iter().map(|(note, _)| note).collect()
}

/// Two people or two dates are two tasks.
fn agrees(note: &Note, other: &Note) -> bool {
    let same = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => true,
    };
    same(&note.owner, &other.owner) && same(&note.due, &other.due)
}

struct Content {
    words: HashSet<String>,
    names: HashSet<String>,
    /// "Build no fence" is not like "Build a fence".
    negative: bool,
}

impl Content {
    fn new(text: &str) -> Self {
        const NOT: [&str; 4] = ["not", "no", "never", "without"];
        let words = words(text);
        let mut names = HashSet::new();
        let mut index = 0;
        while index < words.len() {
            let length = match number(&words[index..]) {
                Some((value, length)) => {
                    names.insert(value);
                    length
                }
                None => {
                    if words[index].is_name() {
                        names.insert(words[index].lower.clone());
                    }
                    1
                }
            };
            index += length;
        }
        Self {
            words: content(text),
            names,
            negative: words.iter().any(|word| NOT.contains(&&*word.lower)),
        }
    }

    /// Whether the shorter one says nothing that the longer one does not.
    fn is_like(&self, other: &Self, note: &Note, of_other: &Note) -> bool {
        let differ = |a: &HashSet<String>, b: &HashSet<String>| a.difference(b).next().is_some();
        if differ(&self.names, &other.names) && differ(&other.names, &self.names)
            || self.negative != other.negative
        {
            return false;
        }
        let both = self.words.intersection(&other.words).count();
        let less = self.words.len().min(other.words.len());
        // One word can make it another task: "Send the draft to legal", "Send the draft to finance". A
        // shorter one is the same again only if all its lines are those of the longer one.
        if note.kind != Kind::Point && of_other.kind != Kind::Point {
            let (short, long) = if self.words.len() < other.words.len() {
                (note, of_other)
            } else {
                (of_other, note)
            };
            let more = self.words.len().max(other.words.len());
            let covered = !short.sources.is_empty() && short.sources.is_subset(&long.sources);
            return both == if covered { less } else { more } && both >= 2;
        }
        let same_place = !note.sources.is_disjoint(&of_other.sources);
        let enough = if same_place {
            less.div_ceil(2)
        } else {
            (less * 3).div_ceil(4)
        };
        both >= 2 && both >= enough
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(kind: Kind, text: &str, owner: &str, sources: &[usize]) -> Note {
        Note {
            kind,
            text: text.into(),
            owner: (!owner.is_empty()).then(|| owner.into()),
            due: None,
            sources: sources.iter().copied().collect(),
        }
    }

    fn texts(notes: &[Note]) -> Vec<String> {
        let texts = merge(notes).into_iter().map(|note| note.text);
        texts.collect()
    }

    #[test]
    fn what_is_said_twice_is_there_once_with_both_places() {
        let merged = merge(&[
            note(Kind::Task, "Translate French texts", "", &[30]),
            note(Kind::Task, "Water the plants", "", &[31]),
            note(
                Kind::Point,
                "The French texts have to be translated",
                "",
                &[29],
            ),
            note(
                Kind::Task,
                "Find someone to translate the French texts",
                "Ben",
                &[30, 35],
            ),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text, "Find someone to translate the French texts");
        assert_eq!(merged[0].owner.as_deref(), Some("Ben"));
        assert_eq!(merged[0].sources, [30, 35].into());
    }

    #[test]
    fn different_people_things_and_numbers_stay_apart() {
        let all = [
            note(
                Kind::Decision,
                "The price for teams is eight euros",
                "",
                &[1],
            ),
            note(Kind::Decision, "The price for teams is 9 euros", "", &[2]),
            note(Kind::Decision, "Build a fence this year", "", &[2]),
            note(Kind::Decision, "Build no fence this year", "", &[2]),
            note(Kind::Task, "Test the app on an iPhone", "", &[3]),
            note(Kind::Task, "Test the app on an iPad", "", &[3]),
            note(Kind::Task, "Read the contract", "Ben", &[4]),
            note(Kind::Task, "Read the contract", "David", &[4]),
            note(Kind::Task, "Send the new draft to legal", "", &[5]),
            note(Kind::Task, "Send the new draft to finance", "", &[5]),
            note(Kind::Decision, "Cancel the launch", "", &[6, 7]),
            note(Kind::Decision, "Cancel the launch rehearsal", "", &[7]),
            note(Kind::Decision, "Sell the old boat", "", &[]),
            note(Kind::Decision, "Sell the old boat trailer", "", &[8]),
        ];
        assert_eq!(texts(&all).len(), all.len());
    }
}
