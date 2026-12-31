//! Notices a tap that has lost the sound of the Mac.
//!
//! If an app stalls for some milliseconds while it plays, a tap can hear cuts in the sound of that
//! app, or nothing at all, for as long as the app goes on. The user still hears the app, and macOS
//! reports no error. A new tap hears it again, see docs/meetings.md.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use super::{HostTime, JITTER, QUIET};

/// Nothing but zeros for this long is suspicious, if an app plays. If a new tap hears nothing
/// either, the app is silent, and the next look takes twice as long each time.
const FIRST: Duration = Duration::from_secs(1);
const LAST: Duration = Duration::from_secs(60);

/// A loud sample and then this many zeros are a cut. Sound that ends by itself fades.
const CUT: usize = 64;
/// So many cuts in a second are suspicious too. If a new tap hears them as well, they can be of the
/// app itself, and the next look takes twice as long each time.
const CUTS: usize = 5;
const FIRST_CUTS: Duration = Duration::from_millis(500);
const SECOND: Duration = Duration::from_secs(1);

/// If a new tap has sound within this time, the zeros before it were a loss. A longer time would
/// more often take the end of a real silence for one.
const AT_ONCE: Duration = Duration::from_millis(50);
/// Zeros wait this long for that at most, also while nothing plays.
const HOLD: Duration = Duration::from_secs(3);

pub struct Watch {
    now: HostTime,
    /// The last sound that was not zero, or the start.
    heard: Option<HostTime>,
    /// There was more than zeros.
    has_heard: bool,
    renewed: Option<HostTime>,
    /// When a new tap took over, if all was zero since.
    fresh: Option<HostTime>,
    /// How long a silence may last, and cuts after a new tap. They are apart: a tap that was new
    /// because of cuts can lose the app too.
    patience: Duration,
    patience_with_cuts: Duration,
    cuts: VecDeque<HostTime>,
    last_cut: Option<HostTime>,
    zeros: usize,
    was_loud: bool,
    held: Vec<Range<HostTime>>,
}

/// What to do with the sound of a tap.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// Nobody knows yet whether these zeros are silence.
    Wait,
    /// Record it, after these times of silence.
    Keep(Vec<Range<HostTime>>),
}

impl Watch {
    pub fn new() -> Self {
        Self {
            now: HostTime::default(),
            heard: None,
            has_heard: false,
            renewed: None,
            fresh: None,
            patience: FIRST,
            patience_with_cuts: FIRST_CUTS,
            cuts: VecDeque::new(),
            last_cut: None,
            zeros: 0,
            was_loud: false,
            held: Vec::new(),
        }
    }

    /// `samples` must be as the tap gave them, because a resampler leaves no exact zeros. Sound that
    /// the track does not take must not get here, or it could pass for the end of a loss.
    pub fn hear(&mut self, time: Range<HostTime>, samples: &[f32]) -> Verdict {
        let at = time.start;
        self.now = at;
        let mut is_zero = true;
        for sample in samples {
            if *sample == 0.0 {
                self.zeros += 1;
                if self.zeros == CUT && self.was_loud {
                    self.cuts.push_back(at);
                    self.last_cut = Some(at);
                }
            } else {
                is_zero = false;
                self.zeros = 0;
                self.was_loud = sample.abs() > QUIET;
            }
        }
        while self.cuts.front().is_some_and(|cut| at - *cut > SECOND) {
            self.cuts.pop_front();
        }
        let is_fresh = self.fresh.is_some_and(|fresh| at - fresh < AT_ONCE);
        if !is_zero {
            self.heard = Some(at);
            self.has_heard = true;
            self.fresh = None;
            self.patience = FIRST;
            if self.last_cut.is_none_or(|cut| at - cut > SECOND) {
                self.patience_with_cuts = FIRST_CUTS;
            }
            // Without the held zeros, the timeline reports the hole.
            let held = std::mem::take(&mut self.held);
            return Verdict::Keep(if is_fresh { Vec::new() } else { held });
        }
        let since = *self.heard.get_or_insert(at);
        // The user sees at once that the track records.
        if !self.has_heard || at - since > HOLD || self.fresh.is_some() && !is_fresh {
            return Verdict::Keep(self.release());
        }
        match self.held.last_mut() {
            Some(held) if at - held.end <= JITTER => held.end = held.end.max(time.end),
            _ => self.held.push(time),
        }
        Verdict::Wait
    }

    /// The zeros that wait, as silence.
    pub fn release(&mut self) -> Vec<Range<HostTime>> {
        std::mem::take(&mut self.held)
    }

    /// The end of the zeros that wait.
    pub fn end(&self) -> Option<HostTime> {
        self.held.last().map(|held| held.end)
    }

    /// Whether a new tap should hear more, if any app plays.
    pub fn suspects(&self) -> bool {
        let is_due = |since: HostTime| self.now - since >= self.patience_with_cuts;
        self.is_silent() || self.cuts.len() >= CUTS && self.renewed.is_none_or(is_due)
    }

    fn is_silent(&self) -> bool {
        let since = self.heard.max(self.renewed);
        since.is_some_and(|since| self.now - since >= self.patience)
    }

    /// A new tap was opened.
    pub fn renew(&mut self) {
        let patience = if self.is_silent() {
            &mut self.patience
        } else {
            &mut self.patience_with_cuts
        };
        *patience = (*patience * 2).min(LAST);
        self.renewed = Some(self.now);
        self.cuts.clear();
    }

    /// No new tap could be opened. That says nothing about the app, so the next time is no later.
    pub fn retry(&mut self) {
        self.renewed = Some(self.now);
    }

    /// The new tap has its first buffer. From here on, only its sound counts.
    pub fn take_over(&mut self, at: HostTime) {
        self.fresh = Some(at);
        for held in &mut self.held {
            held.end = held.end.min(at);
        }
        self.held.retain(|held| !held.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of sound in buffers of 10 ms, where `cut` says how much of each is missing.
    fn hear(watch: &mut Watch, second: u64, level: f32, cut: usize) -> Vec<Verdict> {
        let at = |i: u64| HostTime(second * 1_000_000_000 + i * 10_000_000);
        let mut samples = vec![level; 480];
        samples[480 - cut..].fill(0.0);
        let verdicts = (0..100).map(|i| watch.hear(at(i)..at(i + 1), &samples));
        verdicts.collect()
    }

    #[test]
    fn whole_sound_is_not_suspicious() {
        let mut watch = Watch::new();
        for second in 1..5 {
            hear(&mut watch, second, 0.1, 0);
            assert!(!watch.suspects());
        }
        // Not even a single sudden end.
        watch.hear(
            HostTime(5_000_000_000)..HostTime(5_010_000_000),
            &[0.0; 480],
        );
        assert_eq!(watch.cuts.len(), 1);
        assert!(!watch.suspects());
    }

    #[test]
    fn sound_in_pieces_is_suspicious_until_it_is_whole_again() {
        let mut watch = Watch::new();
        hear(&mut watch, 1, 0.1, 300);
        assert!(watch.suspects());
        watch.renew();
        assert!(!watch.suspects());
        hear(&mut watch, 2, 0.1, 0);
        assert!(!watch.suspects());
        hear(&mut watch, 3, 0.1, 0);
        assert_eq!(watch.patience_with_cuts, FIRST_CUTS);
    }

    #[test]
    fn an_app_that_cuts_its_own_sound_is_looked_at_less_and_less() {
        let mut watch = Watch::new();
        let mut looks = Vec::new();
        for second in 1..60 {
            hear(&mut watch, second, 0.1, 300);
            if watch.suspects() {
                watch.renew();
                looks.push(second);
            }
        }
        assert_eq!(looks, [1, 2, 4, 8, 16, 32]);
    }

    #[test]
    fn a_tap_that_is_new_because_of_cuts_can_lose_the_app_too() {
        let mut watch = Watch::new();
        hear(&mut watch, 1, 0.1, 300);
        watch.renew();
        watch.hear(
            HostTime(2_000_000_000)..HostTime(2_010_000_000),
            &[0.1; 480],
        );
        hear(&mut watch, 3, 0.0, 0);
        assert!(watch.suspects());
    }

    #[test]
    fn a_silence_waits_and_is_kept_unless_a_new_tap_has_sound_at_once() {
        for is_loss in [true, false] {
            let mut watch = Watch::new();
            hear(&mut watch, 1, 0.1, 0);
            let zeros = hear(&mut watch, 2, 0.0, 0);
            assert!(zeros.iter().all(|verdict| *verdict == Verdict::Wait));
            if is_loss {
                watch.renew();
                watch.take_over(HostTime(3_000_000_000));
            }
            let silence = [HostTime(2_000_000_000)..HostTime(3_000_000_000)].to_vec();
            let expected = if is_loss { Vec::new() } else { silence };
            let sound = hear(&mut watch, 3, 0.1, 0);
            assert_eq!(sound[0], Verdict::Keep(expected));
        }
    }

    #[test]
    fn silence_before_the_first_sound_does_not_wait() {
        let zeros = hear(&mut Watch::new(), 1, 0.0, 0);
        assert!(zeros.iter().all(|it| *it == Verdict::Keep(Vec::new())));
    }

    #[test]
    fn held_zeros_keep_their_end() {
        let mut watch = Watch::new();
        let ms = |ms: u64| HostTime(1_000_000_000 + ms * 1_000_000);
        watch.hear(ms(0)..ms(10), &[0.1; 480]);
        watch.hear(ms(10)..ms(100), &[0.0; 4320]);
        // The clock steps back.
        watch.hear(ms(96)..ms(97), &[0.0; 48]);
        assert_eq!(watch.end(), Some(ms(100)));
        // The old tap still sent zeros when the new one began.
        watch.take_over(ms(60));
        assert_eq!(watch.release(), [ms(10)..ms(60)]);
    }

    #[test]
    fn a_long_silence_stops_waiting() {
        let mut watch = Watch::new();
        hear(&mut watch, 1, 0.1, 0);
        for second in 2..5 {
            hear(&mut watch, second, 0.0, 0);
        }
        let late = hear(&mut watch, 5, 0.0, 0);
        let kept = late.iter().find(|verdict| **verdict != Verdict::Wait);
        let Some(Verdict::Keep(silence)) = kept else {
            panic!("{late:?}");
        };
        assert_eq!(silence[0].start, HostTime(2_000_000_000));
        assert_eq!(late[99], Verdict::Keep(Vec::new()));
    }
}
