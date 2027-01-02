//! What S1-mini is told. It was trained on exactly this prompt, and garbles the text after any other.

use rym::mode::{Clean, Structure, Styling, TextKind};

pub const TASK: &str = "\
You are a text normalizer for speech-to-text transcripts. The input begins with a control line \
specifying the styling, structure, and context settings; clean the transcript to match those settings \
and output only the cleaned text.";

/// In bytes. The publisher wants less than about 1000 tokens at once.
const LONGEST: usize = 3000;

/// Tidies the transcript, a long one in parts. `ask` gets what the user says to the model, and returns
/// its answer. The result is empty if there were only filler words.
pub fn tidy<E>(
    clean: &Clean,
    transcript: &str,
    mut ask: impl FnMut(String) -> Result<String, E>,
) -> Result<String, E> {
    let mut answers = Vec::new();
    for part in parts(transcript) {
        let answer = ask(format!("{}\n{part}", control(clean)))?;
        answers.push(answer.trim().to_owned());
    }
    answers.retain(|answer| !answer.is_empty());
    let has_lines = clean.structure == Structure::Lists || clean.context == TextKind::Email;
    Ok(answers.join(if has_lines { "\n" } else { " " }))
}

fn control(clean: &Clean) -> String {
    let styling = match clean.styling {
        Styling::Casual => "casual",
        Styling::SemiCasual => "semi-casual",
        Styling::SemiFormal => "semi-formal",
        Styling::Formal => "formal",
    };
    let structure = match clean.structure {
        Structure::Prose => "prose",
        Structure::Lists => "lists",
    };
    let context = match clean.context {
        TextKind::General => "general",
        TextKind::Email => "email",
    };
    format!("[Styling: {styling}] [Structure: {structure}] [Context: {context}]")
}

fn parts(transcript: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = transcript.trim();
    while rest.len() > LONGEST {
        let (part, others) = rest.split_at(end(rest));
        parts.push(part);
        rest = others.trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

/// Where the first part of a text ends that is too long: after a sentence, or else after a word.
fn end(text: &str) -> usize {
    let most = &text[..text.floor_char_boundary(LONGEST)];
    let mut spaces = most.rmatch_indices(char::is_whitespace).map(|(at, _)| at);
    let ends_sentence = |at: &usize| most[..*at].ends_with(['.', '!', '?']);
    let sentence = spaces.clone().find(ends_sentence);
    sentence.or_else(|| spaces.next()).unwrap_or(most.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the model is asked, and what the user gets if it answers with `answer` of each transcript.
    fn run(clean: Clean, transcript: &str, answer: fn(&str) -> &str) -> (Vec<String>, String) {
        let mut asked = Vec::new();
        let text = tidy(&clean, transcript, |message| {
            let (_, part) = message.split_once('\n').unwrap();
            let answer = answer(part).to_owned();
            asked.push(message);
            Ok::<_, ()>(answer)
        });
        (asked, text.unwrap())
    }

    fn same(part: &str) -> &str {
        part
    }

    #[test]
    fn asks_exactly_as_the_publisher_says() {
        assert_eq!(
            TASK,
            "You are a text normalizer for speech-to-text transcripts. The input begins with a control line specifying the styling, structure, and context settings; clean the transcript to match those settings and output only the cleaned text."
        );
        let (asked, text) = run(Clean::default(), " um hello there ", |_| " Hello there.\n");
        assert_eq!(
            asked,
            ["[Styling: semi-formal] [Structure: prose] [Context: general]\num hello there"]
        );
        assert_eq!(text, "Hello there.");

        let lines = [
            (Styling::Casual, Structure::Lists, TextKind::Email),
            (Styling::SemiCasual, Structure::Prose, TextKind::Email),
            (Styling::Formal, Structure::Lists, TextKind::General),
        ]
        .map(|(styling, structure, context)| {
            let clean = Clean {
                styling,
                structure,
                context,
            };
            run(clean, "hi", same).0.remove(0)
        });
        assert_eq!(
            lines,
            [
                "[Styling: casual] [Structure: lists] [Context: email]\nhi",
                "[Styling: semi-casual] [Structure: prose] [Context: email]\nhi",
                "[Styling: formal] [Structure: lists] [Context: general]\nhi",
            ]
        );
    }

    #[test]
    fn a_long_transcript_keeps_every_word_once() {
        let words = |count: usize, end: &str| -> String {
            let words: Vec<_> = (0..count).map(|n| format!("wörd{n}{end}")).collect();
            words.join(" ")
        };
        for transcript in [words(2000, ""), words(2000, "."), words(300, "")] {
            let (asked, text) = run(Clean::default(), &transcript, same);
            assert_eq!(asked.len(), transcript.len().div_ceil(LONGEST));
            assert_eq!(text, transcript);
        }
        // Without a space, it still does not cut a character in two.
        let characters: String = ('一'..).take(1999).collect();
        let (asked, text) = run(Clean::default(), &characters, same);
        assert_eq!(asked.len(), 2);
        assert_eq!(text.replace(' ', ""), characters);
    }

    #[test]
    fn a_part_ends_with_a_sentence_if_it_can() {
        let sentence = "We met at 3.5 miles from here today. ";
        let transcript = sentence.repeat(200);
        let (asked, text) = run(Clean::default(), &transcript, same);
        assert!(asked.len() > 2);
        assert!(asked.iter().all(|message| message.ends_with("today.")));
        assert_eq!(text, transcript.trim());
    }

    #[test]
    fn empty_answers_leave_no_gap_and_a_failure_ends_it() {
        let transcript = format!(
            "{} {} {}",
            "a".repeat(2900),
            "b".repeat(2900),
            "c".repeat(2900)
        );
        fn first(part: &str) -> &str {
            part.strip_prefix('b').map_or(&part[..1], |_| "")
        }
        let join = |structure, context| {
            let clean = Clean {
                structure,
                context,
                ..Clean::default()
            };
            run(clean, &transcript, first).1
        };
        assert_eq!(join(Structure::Prose, TextKind::General), "a c");
        assert_eq!(join(Structure::Lists, TextKind::General), "a\nc");
        assert_eq!(join(Structure::Prose, TextKind::Email), "a\nc");
        assert_eq!(run(Clean::default(), "um, uh", |_| "").1, "");

        let mut asked = 0;
        let failed = tidy(&Clean::default(), &transcript, |_| {
            asked += 1;
            Err("too long")
        });
        assert_eq!((failed, asked), (Err("too long"), 1));
    }
}
