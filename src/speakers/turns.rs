//! Turns what the network hears in each frame into turns of speakers.

use std::collections::BTreeMap;
use std::time::Duration;

use super::mel::STEP;
use super::network::{Activity, SPEAKERS};
use super::{Analysis, Place, Speaker, SpeakerId, Turn};
use crate::audio::Clip;

/// A voice starts above the first and lasts until it is below the second.
const STARTS: f32 = 0.4;
const ENDS: f32 = 0.3;
/// All lengths are in frames of 10 ms. A shorter pause is a part of the turn.
const PAUSE: usize = 50;
/// Less is a cough, a click or a doubt of the network.
const SHORTEST: usize = 10;

/// The power of a track is a decaying mean over about so many frames, because words have pauses.
const SMOOTH: f32 = 8.0;
/// This Mac plays a voice if the system track has more power than the microphone. Or if it has at
/// least this part of it, for loud loudspeakers, and is 6 dB above its own background, which music is
/// not.
const LEAST: f32 = 0.01;
const RISE: f32 = 4.0;
/// The background is the mean of about so many frames without a voice.
const BACKGROUND: f32 = 1000.0;
/// The same voice in the other place for so long is a new turn.
const MOVES: usize = 40;
/// Two people whom the network takes for one have both spoken alone at least this long.
const SECOND_PERSON: usize = 200;

/// Collects the turns of a recording, frame by frame.
#[derive(Default)]
pub struct Turns {
    frame: usize,
    open: [Option<Heard>; SPEAKERS],
    closed: Vec<Heard>,
    /// The smooth power of each track.
    microphone: f32,
    system: f32,
    /// The power of the system track without a voice, and in how many frames that was, up to
    /// [`BACKGROUND`].
    background: (f32, f32),
}

/// A turn of one of the voices of the network.
#[derive(Clone, Debug)]
struct Heard {
    voice: usize,
    start: usize,
    /// After the last frame with the voice.
    end: usize,
    /// The sum over the frames with the voice, and their number.
    probability: f32,
    frames: usize,
    /// The frames with only this voice, for each [`Place`].
    alone: [usize; 2],
    /// The newest of them that were all in the other place than most, and where they start.
    moved: (usize, usize),
}

impl Heard {
    fn new(voice: usize, start: usize) -> Self {
        Self {
            voice,
            start,
            end: start,
            probability: 0.0,
            frames: 0,
            alone: [0; 2],
            moved: (0, start),
        }
    }

    /// None if the voice was never alone.
    fn place(&self) -> Option<Place> {
        let [here, there] = self.alone;
        (here + there > 0).then_some(if here >= there {
            Place::Here
        } else {
            Place::There
        })
    }
}

impl Turns {
    /// Adds a frame, with the power of each track in it.
    pub fn add(&mut self, activity: &Activity, microphone: f32, system: f32) {
        let now = self.frame;
        let voices = activity
            .iter()
            .filter(|probability| **probability > ENDS)
            .count();
        self.microphone += (microphone - self.microphone) / SMOOTH;
        self.system += (system - self.system) / SMOOTH;
        let (background, frames) = &mut self.background;
        if voices == 0 {
            *frames = (*frames + 1.0).min(BACKGROUND);
            *background += (system - *background) / *frames;
        }
        let rises = self.system > *background * RISE;
        let plays = self.system > self.microphone || rises && self.system > self.microphone * LEAST;
        let place = if plays { Place::There } else { Place::Here };

        for (voice, &probability) in activity.iter().enumerate() {
            let open = &mut self.open[voice];
            if open.as_ref().is_some_and(|turn| now - turn.end >= PAUSE) {
                self.closed.extend(open.take());
            }
            let speaks = open.as_ref().is_some_and(|turn| turn.end == now);
            if probability <= if speaks { ENDS } else { STARTS } {
                continue;
            }
            let turn = open.get_or_insert_with(|| Heard::new(voice, now));
            turn.end = now + 1;
            turn.probability += probability;
            turn.frames += 1;
            if voices > 1 {
                continue;
            }
            if turn.place().is_none_or(|most| most == place) {
                turn.moved = (0, now + 1);
                turn.alone[place as usize] += 1;
                continue;
            }
            turn.moved.0 += 1;
            if turn.moved.0 == MOVES {
                let start = turn.moved.1;
                let mut next = Heard::new(voice, start);
                next.end = turn.end;
                next.frames = MOVES;
                next.probability = turn.probability / turn.frames as f32 * MOVES as f32;
                next.alone[place as usize] = MOVES;
                next.moved = (0, now + 1);
                turn.probability -= next.probability;
                turn.frames = turn.frames.saturating_sub(MOVES).max(1);
                turn.end = start;
                self.closed.push(std::mem::replace(turn, next));
            }
        }
        self.frame += 1;
    }

    pub fn finish(mut self) -> Analysis {
        self.closed.extend(self.open.into_iter().flatten());
        self.closed.retain(|turn| turn.end - turn.start >= SHORTEST);
        self.closed.sort_by_key(|turn| (turn.start, turn.voice));

        let mut alone = [[0; 2]; SPEAKERS];
        for turn in &self.closed {
            for (sum, frames) in alone[turn.voice].iter_mut().zip(turn.alone) {
                *sum += frames;
            }
        }
        let mut ids = BTreeMap::new();
        let mut turns: Vec<(SpeakerId, Heard)> = Vec::new();
        let mut analysis = Analysis::default();
        for turn in &self.closed {
            let [here, there] = alone[turn.voice];
            let most = if here >= there {
                Place::Here
            } else {
                Place::There
            };
            let place = match turn.place() {
                Some(place) if here.min(there) >= SECOND_PERSON => place,
                _ => most,
            };
            let id = SpeakerId(ids.len() as u32 + 1);
            let id = *ids.entry((turn.voice, place)).or_insert_with(|| {
                analysis.speakers.push(Speaker { id, place });
                id
            });
            let last = turns.iter_mut().rev().find(|(speaker, _)| *speaker == id);
            match last {
                // Only the place seemed to change.
                Some((_, last)) if turn.start < last.end + PAUSE => {
                    last.end = turn.end;
                    last.probability += turn.probability;
                    last.frames += turn.frames;
                }
                _ => turns.push((id, turn.clone())),
            }
        }
        let turns = turns.into_iter().map(|(speaker, turn)| Turn {
            start: time(turn.start),
            end: time(turn.end),
            speaker,
            certainty: (turn.probability / turn.frames as f32).clamp(0.0, 1.0),
        });
        analysis.turns = turns.collect();
        analysis
    }
}

fn time(frame: usize) -> Duration {
    Duration::from_millis(frame as u64 * STEP as u64 * 1000 / u64::from(Clip::RATE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The power of the microphone and of the system track, and the voices of the network, for so many
    /// frames of 10 ms.
    type Part<'a> = (usize, [f32; 2], &'a [usize]);

    const SILENCE: [f32; 2] = [0.0, 0.0];
    const USER: [f32; 2] = [1e-3, 0.0];
    /// The microphone hears the loudspeakers.
    const CALL: [f32; 2] = [3e-4, 1e-3];

    fn analyze(parts: &[Part]) -> Analysis {
        let mut turns = Turns::default();
        for &(frames, [microphone, system], voices) in parts {
            let probability = |voice| if voices.contains(&voice) { 0.9 } else { 0.1 };
            let activity = std::array::from_fn(probability);
            (0..frames).for_each(|_| turns.add(&activity, microphone, system));
        }
        turns.finish()
    }

    /// The speaker, their place, and the start and the end in milliseconds.
    fn turns(parts: &[Part]) -> Vec<(u32, Place, u128, u128)> {
        let Analysis { speakers, turns } = analyze(parts);
        let turns = turns.iter().map(|turn| {
            let speaker = speakers.iter().find(|speaker| speaker.id == turn.speaker);
            let (start, end) = (turn.start.as_millis(), turn.end.as_millis());
            (turn.speaker.0, speaker.unwrap().place, start, end)
        });
        turns.collect()
    }

    use Place::{Here, There};

    #[test]
    fn silence_has_no_speakers() {
        assert_eq!(analyze(&[(500, SILENCE, &[])]), Analysis::default());
        assert_eq!(analyze(&[]), Analysis::default());
    }

    #[test]
    fn a_short_pause_does_not_end_a_turn_and_a_click_does_not_start_one() {
        let parts: &[Part] = &[
            (100, SILENCE, &[]),
            (100, USER, &[3]),
            (20, SILENCE, &[]),
            (100, USER, &[3]),
            (50, SILENCE, &[]),
            (5, USER, &[5]),
            (50, SILENCE, &[]),
            (100, USER, &[3]),
        ];
        assert_eq!(turns(parts), [(1, Here, 1000, 3200), (1, Here, 4250, 5250)]);
    }

    #[test]
    fn speakers_are_numbered_as_they_start_and_can_overlap() {
        let parts: &[Part] = &[(100, CALL, &[6]), (100, CALL, &[6, 2]), (300, USER, &[2])];
        assert_eq!(turns(parts), [(1, There, 0, 2000), (2, Here, 1000, 5000)]);
    }

    #[test]
    fn one_voice_in_two_places_is_two_people() {
        let pause = (100, SILENCE, &[][..]);
        let parts = [(300, CALL, &[0][..]), pause, (300, USER, &[0]), pause];
        // Then without a pause between them.
        let parts = [&parts[..], &[(300, CALL, &[0]), (300, USER, &[0])]].concat();
        let turns = turns(&parts);
        let who: Vec<_> = turns.iter().map(|turn| (turn.0, turn.1)).collect();
        assert_eq!(who, [(1, There), (2, Here), (1, There), (2, Here)]);
        // The power is smooth, so the change comes a little late.
        assert!((11_000..11_400).contains(&turns[3].2), "{turns:?}");
        assert_eq!(turns[2].3, turns[3].2);
    }

    #[test]
    fn a_short_sound_from_this_mac_does_not_make_a_second_person() {
        let parts: &[Part] = &[(500, USER, &[0]), (100, CALL, &[0]), (500, USER, &[0])];
        assert_eq!(turns(parts), [(1, Here, 0, 11_000)]);
    }

    #[test]
    fn a_soft_voice_with_loud_loudspeakers_and_music() {
        let echo = [1e-3, 5e-5];
        let hiss = [1e-7, 1e-7];
        let soft = [1e-5, 1e-7];
        let parts: &[Part] = &[
            (300, hiss, &[]),
            (300, echo, &[1]),
            (300, hiss, &[]),
            (300, soft, &[0]),
        ];
        assert_eq!(
            turns(parts),
            [(1, There, 3000, 6000), (2, Here, 9000, 12_000)]
        );
        let music = [1e-4, 5e-5];
        let parts: &[Part] = &[(3000, music, &[]), (500, [1e-3, 5e-5], &[0])];
        assert_eq!(turns(parts), [(1, Here, 30_000, 35_000)]);
    }

    #[test]
    fn a_recording_with_one_track_has_one_place() {
        assert_eq!(turns(&[(300, [0.0, 1e-8], &[0])]), [(1, There, 0, 3000)]);
        assert_eq!(turns(&[(300, [1e-8, 0.0], &[0])]), [(1, Here, 0, 3000)]);
    }
}
