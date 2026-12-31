use std::time::Duration;

use anyhow::{Result, bail};
use rym::audio::Clip;
use rym::live::{Live, Segment};

const RATE: usize = Clip::RATE as usize;

/// Sound in which each word is a level of its own, with noise between the words.
struct Speech {
    samples: Vec<f32>,
    words: usize,
    noise: f32,
}

impl Default for Speech {
    fn default() -> Self {
        Self::over(0.001)
    }
}

impl Speech {
    fn over(noise: f32) -> Self {
        Self {
            samples: Vec::new(),
            words: 0,
            noise,
        }
    }

    fn say(mut self, words: usize) -> Self {
        for _ in 0..words {
            let level = level(self.words);
            self.words += 1;
            self.samples.extend([level; RATE * 3 / 10]);
            self = self.pause(0.09);
        }
        self
    }

    fn pause(mut self, seconds: f32) -> Self {
        let noise = (0..(seconds * RATE as f32) as usize).map(|i| [self.noise, -self.noise][i % 2]);
        self.samples.extend(noise);
        self
    }
}

fn level(word: usize) -> f32 {
    0.1 + word as f32 * 1e-4
}

/// Hears every word that has at least some samples in the window, also half a word.
fn hear(samples: &[f32]) -> Vec<Segment> {
    let time = |samples: usize| Duration::from_secs_f64(samples as f64 / RATE as f64);
    let mut end = 0;
    let mut heard = Vec::new();
    for run in samples.chunk_by(|a, b| a == b || a.abs() < 0.09 && b.abs() < 0.09) {
        let start = end;
        end += run.len();
        if run[0] > 0.09 {
            heard.push(Segment {
                start: time(start),
                end: time(end),
                text: (((run[0] - 0.1) * 1e4).round() as usize).to_string(),
            });
        }
    }
    heard
}

fn at(samples: usize) -> Duration {
    Duration::from_nanos(samples as u64 * 1_000_000_000 / RATE as u64)
}

/// Checks that these are the first `words` words, each once and in order.
#[track_caller]
fn check(segments: &[Segment], words: usize) {
    for (word, segment) in segments.iter().enumerate() {
        assert_eq!(segment.text, word.to_string(), "at {:?}", segment.start);
    }
    assert_eq!(segments.len(), words);
}

/// Feeds all of it in pieces and checks each update.
#[track_caller]
fn follow(speech: &Speech, piece: usize) -> Vec<Segment> {
    let mut live = Live::default();
    let mut stable: Vec<Segment> = Vec::new();
    let read = |samples: &[f32]| {
        assert!(samples.len() < 16 * RATE, "a window of {}", samples.len());
        Ok(hear(samples))
    };
    for (i, samples) in speech.samples.chunks(piece).enumerate() {
        let update = live.feed(at(i * piece), samples, read).unwrap();
        stable.extend(update.stable);
        assert!(stable.iter().all(|segment| segment.end <= update.settled));
        let mut all = stable.clone();
        all.extend_from_slice(live.provisional(read).unwrap());
        check(&all, all.len());
    }
    stable.extend(live.finish(read).unwrap().stable);
    check(&stable, speech.words);
    stable
}

#[test]
fn every_word_comes_once_and_in_order() {
    let pauses = Speech::default()
        .pause(3.0)
        .say(5)
        .pause(0.8)
        .say(1)
        .pause(20.0);
    for speech in [
        pauses.say(9).pause(0.3).say(30).pause(2.0),
        // No pause to end a window, for more than 30 s.
        Speech::default().say(200),
        // The words are only 6 dB louder than the noise, so there seems to be no speech at all.
        Speech::over(0.05).say(100).pause(3.0).say(20),
    ] {
        for piece in [RATE / 100, RATE / 2 + 7, RATE, 7 * RATE, 100 * RATE] {
            follow(&speech, piece);
        }
    }
}

#[test]
fn segments_have_the_time_of_their_words() {
    let speech = Speech::default().say(3).pause(9.0).say(60);
    let segments = follow(&speech, RATE);
    let mut end = 0;
    let mut heard = segments.iter();
    for run in speech.samples.chunk_by(|a, b| a == b) {
        let start = end;
        end += run.len();
        if run[0] > 0.01 {
            let segment = heard.next().unwrap();
            assert!(
                segment.start.abs_diff(at(start)) < Duration::from_millis(1),
                "{segment:?}"
            );
            assert!(
                segment.end.abs_diff(at(end)) < Duration::from_millis(1),
                "{segment:?}"
            );
        }
    }
}

#[test]
fn silence_is_never_read() {
    let mut live = Live::default();
    for samples in [
        &vec![0.0; 40 * RATE],
        &Speech::default().pause(40.0).samples,
    ] {
        let read = |_: &[f32]| panic!("read");
        let update = live.feed(Duration::ZERO, samples, read).unwrap();
        assert!(update.stable.is_empty());
        assert!(update.settled > Duration::from_secs(38));
        assert!(live.provisional(read).unwrap().is_empty());
        live.finish(read).unwrap();
    }
}

#[test]
fn a_short_word_in_silence_is_read() {
    let word = [0.1; RATE * 3 / 20];
    let sound = [&[0.0; RATE][..], &word, &[0.0; RATE]].concat();
    let mut live = Live::default();
    let read = |samples: &[f32]| Ok(hear(samples));
    live.feed(Duration::ZERO, &sound, read).unwrap();
    assert_eq!(live.finish(read).unwrap().stable.len(), 1);
}

/// The loud voice leaves no pause, so it seems to be the background.
#[test]
fn a_soft_voice_after_a_loud_one_is_read() {
    let loud = vec![0.3; 40 * RATE];
    let soft: Vec<f32> = Speech::default().say(20).samples;
    let soft: Vec<f32> = soft.iter().map(|sample| sample * 0.05).collect();
    let mut read = 0;
    let mut count = |samples: &[f32]| {
        read += samples.iter().filter(|sample| sample.abs() < 0.1).count();
        Ok(Vec::new())
    };
    let mut live = Live::default();
    for (i, samples) in [&loud[..], &soft].concat().chunks(RATE / 2).enumerate() {
        live.feed(at(i * RATE / 2), samples, &mut count).unwrap();
    }
    live.finish(&mut count).unwrap();
    assert!(read > soft.len() - RATE / 10, "{read} of {}", soft.len());
}

#[test]
fn a_late_caller_reads_no_window_twice() {
    let part = |speech: Speech| speech.say(20).pause(1.0);
    let speech = part(part(part(Speech::default()))).say(5);
    let mut live = Live::default();
    let mut readings = 0;
    let update = live.feed(Duration::ZERO, &speech.samples, |samples| {
        readings += 1;
        Ok(hear(samples))
    });
    assert_eq!(readings, 3);
    let provisional = live.provisional(|samples| Ok(hear(samples)));
    let provisional = provisional.unwrap().to_vec();
    check(&[update.unwrap().stable, provisional.clone()].concat(), 65);

    // Silence changes nothing, so the text stays without another reading.
    let read = |_: &[f32]| panic!("read");
    let quiet = Speech::default().pause(0.2).samples;
    live.feed(at(speech.samples.len()), &quiet, read).unwrap();
    assert_eq!(live.provisional(read).unwrap(), provisional);
}

#[test]
fn a_gap_ends_the_window_and_later_text_has_the_later_time() {
    let speech = Speech::default().say(4);
    let mut live = Live::default();
    let read = |samples: &[f32]| Ok(hear(samples));
    let update = live.feed(Duration::ZERO, &speech.samples, read).unwrap();
    assert!(update.stable.is_empty());

    let resumed = Duration::from_secs(60);
    let update = live.feed(resumed, &speech.samples, read).unwrap();
    assert_eq!(update.stable.len(), 4);
    assert!(update.stable[3].end < at(speech.samples.len()));
    let provisional = live.provisional(read).unwrap();
    assert_eq!(provisional.len(), 4);
    assert!(provisional[0].start >= resumed);
}

/// The input runs 0.1% slower than the clock, so after 6 min it is 0.35 s late.
#[test]
fn a_clock_that_drifts_is_no_gap() {
    let speech = Speech::default().say(900);
    let mut live = Live::default();
    let mut stable = Vec::new();
    let read = |samples: &[f32]| Ok(hear(samples));
    for (i, samples) in speech.samples.chunks(RATE / 10).enumerate() {
        let clock = at(i * RATE / 10).mul_f64(1.001);
        stable.extend(live.feed(clock, samples, read).unwrap().stable);
    }
    stable.extend(live.finish(read).unwrap().stable);
    check(&stable, speech.words);
    assert!(stable.windows(2).all(|pair| pair[0].end <= pair[1].start));
    let late = stable[899]
        .start
        .saturating_sub(at(speech.samples.len() - RATE / 2));
    assert!(late > Duration::from_millis(300), "{late:?}");
}

#[test]
fn after_an_error_the_rest_starts_where_the_text_was_settled() {
    let speech = Speech::default().say(40).pause(1.0).say(40);
    let read = |samples: &[f32]| Ok(hear(samples));
    let mut left = 2;
    let mut failing = |samples: &[f32]| -> Result<Vec<Segment>> {
        left -= 1;
        if left == 0 {
            bail!("out of memory");
        }
        Ok(hear(samples))
    };
    let (mut stable, mut settled) = (Vec::new(), Duration::ZERO);
    let mut live = Live::default();
    for (i, samples) in speech.samples.chunks(4 * RATE).enumerate() {
        match live.feed(at(i * 4 * RATE), samples, &mut failing) {
            Ok(update) => {
                stable.extend(update.stable);
                settled = update.settled;
            }
            Err(_) => break,
        }
    }
    assert!(!stable.is_empty() && settled < at(speech.samples.len()));
    let from = (settled.as_secs_f64() * RATE as f64).round() as usize;
    let mut live = Live::default();
    let rest = live.feed(settled, &speech.samples[from..], read).unwrap();
    stable.extend(rest.stable);
    stable.extend(live.finish(read).unwrap().stable);
    check(&stable, speech.words);
}

#[test]
fn hours_need_no_more_memory_than_a_minute() {
    let speech = Speech::default().say(150).pause(1.0);
    let mut live = Live::default();
    let (mut words, mut longest) = (0, 0);
    let mut read = |samples: &[f32]| {
        longest = longest.max(samples.len());
        Ok(hear(samples))
    };
    for minute in 0..180 {
        for (i, samples) in speech.samples.chunks(RATE).enumerate() {
            let at = at(minute * speech.samples.len() + i * RATE);
            words += live.feed(at, samples, &mut read).unwrap().stable.len();
        }
    }
    words += live.finish(&mut read).unwrap().stable.len();
    assert_eq!(words, 180 * speech.words);
    assert!(longest < 16 * RATE);
}
