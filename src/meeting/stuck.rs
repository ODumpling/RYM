//! Notices a tap that has lost the sound of the Mac.
//!
//! If an app stalls for some milliseconds while it plays, a tap can hear cuts in the sound of that
//! app, or nothing at all, for as long as the app goes on. The user still hears the app, and macOS
//! reports no error. A new tap hears it again, see docs/meetings.md.

use std::collections::VecDeque;
use std::time::Duration;

use super::{HostTime, QUIET};

/// Nothing but zeros for this long is suspicious, if an app plays. The next look takes twice as
/// long each time, because the app can also be silent.
const FIRST: Duration = Duration::from_secs(1);
const LAST: Duration = Duration::from_secs(60);

/// A loud sample and then this many zeros are a cut. Sound that ends by itself fades.
const CUT: usize = 64;
/// So many cuts in a second are suspicious too.
const CUTS: usize = 5;
const SECOND: Duration = Duration::from_secs(1);

pub struct Watch {
    /// The end of the last sound that was not zero, or the start of the watch.
    heard: Option<HostTime>,
    now: HostTime,
    renewed: Option<HostTime>,
    patience: Duration,
    cuts: VecDeque<HostTime>,
    zeros: usize,
    was_loud: bool,
}

impl Watch {
    pub fn new() -> Self {
        Self {
            heard: None,
            now: HostTime::default(),
            renewed: None,
            patience: FIRST,
            cuts: VecDeque::new(),
            zeros: 0,
            was_loud: false,
        }
    }

    /// `samples` must be as the tap gave them. A resampler leaves no exact zeros.
    pub fn hear(&mut self, at: HostTime, samples: &[f32]) {
        self.now = at;
        self.heard.get_or_insert(at);
        for sample in samples {
            if *sample == 0.0 {
                self.zeros += 1;
                if self.zeros == CUT && self.was_loud {
                    self.cuts.push_back(at);
                }
            } else {
                self.zeros = 0;
                self.was_loud = sample.abs() > QUIET;
                self.heard = Some(at);
            }
        }
        while self.cuts.front().is_some_and(|cut| at - *cut > SECOND) {
            self.cuts.pop_front();
        }
        let is_settled = self.renewed.is_none_or(|renewed| at - renewed > SECOND);
        if self.heard == Some(at) && self.cuts.is_empty() && is_settled {
            self.patience = FIRST;
        }
    }

    /// Whether a new tap should hear more, if any app plays.
    pub fn suspects(&self) -> bool {
        let since = self.heard.max(self.renewed).unwrap_or(self.now);
        let is_silent = self.now - since >= self.patience;
        let waited = self
            .renewed
            .is_none_or(|renewed| self.now - renewed >= self.patience);
        is_silent || waited && self.cuts.len() >= CUTS
    }

    /// A new tap was opened.
    pub fn renew(&mut self) {
        self.patience = (self.patience * 2).min(LAST);
        self.renewed = Some(self.now);
        self.cuts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of sound in buffers of 10 ms, where `cut` says how much of each is missing.
    fn hear(watch: &mut Watch, second: u64, level: f32, cut: usize) {
        for i in 0..100 {
            let at = HostTime(second * 1_000_000_000 + i * 10_000_000);
            let mut samples = vec![level; 480];
            samples[480 - cut..].fill(0.0);
            watch.hear(at, &samples);
        }
    }

    #[test]
    fn whole_sound_is_not_suspicious() {
        let mut watch = Watch::new();
        for second in 1..5 {
            hear(&mut watch, second, 0.1, 0);
            assert!(!watch.suspects());
        }
        // Not even a single sudden end.
        hear(&mut watch, 5, 0.0, 0);
        assert_eq!(watch.cuts.len(), 1);
    }

    #[test]
    fn sound_in_pieces_is_suspicious_until_it_is_whole_again() {
        let mut watch = Watch::new();
        hear(&mut watch, 1, 0.1, 300);
        assert!(watch.suspects());
        watch.renew();
        assert!(!watch.suspects());
        hear(&mut watch, 2, 0.1, 0);
        hear(&mut watch, 3, 0.1, 0);
        hear(&mut watch, 4, 0.1, 0);
        assert!(!watch.suspects());
        assert_eq!(watch.patience, FIRST);
    }
}
