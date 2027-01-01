//! What the user says about the speakers. It is kept apart from the [`Analysis`], so a new analysis
//! never overwrites it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Analysis, Place, SpeakerId};
use crate::archive::SegmentId;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edits {
    /// An empty one hides those of the speakers who were merged into this one.
    names: BTreeMap<SpeakerId, String>,
    /// Who is in truth whom, in the order in which the user said so.
    merged: Vec<(SpeakerId, SpeakerId)>,
    /// People whom the analysis did not find.
    added: BTreeSet<SpeakerId>,
    assigned: BTreeMap<SegmentId, SpeakerId>,
}

/// A speaker as the user knows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub id: SpeakerId,
    /// Only the user gives names. The app never guesses one.
    pub name: Option<String>,
    /// None if the analysis did not find them.
    pub place: Option<Place>,
    /// The speakers that the user says are this person too, see [`Edits::separate`].
    pub merged: Vec<SpeakerId>,
}

impl Person {
    /// The name, or the number.
    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.id.to_string())
    }
}

impl Edits {
    /// An empty name takes the name away.
    pub fn rename(&mut self, speaker: SpeakerId, name: &str) {
        let speaker = self.resolve(speaker);
        self.names.remove(&speaker);
        let name = name.trim();
        if !name.is_empty() || self.name(speaker).is_some() {
            self.names.insert(speaker, name.into());
        }
    }

    /// Both are the same person from now on, with the name of `into` if it has one.
    pub fn merge(&mut self, speaker: SpeakerId, into: SpeakerId) {
        let (speaker, into) = (self.resolve(speaker), self.resolve(into));
        if speaker != into {
            self.merged.push((speaker, into));
        }
    }

    /// Takes back the merge of this speaker into another.
    pub fn separate(&mut self, speaker: SpeakerId) {
        self.merged.retain(|(from, _)| *from != speaker);
    }

    /// The segment is from this speaker, whatever any analysis says.
    pub fn assign(&mut self, segment: SegmentId, speaker: SpeakerId) {
        self.assigned.insert(segment, speaker);
    }

    /// Takes back an [`assign`](Self::assign).
    pub fn release(&mut self, segment: SegmentId) {
        self.assigned.remove(&segment);
    }

    /// Adds a person whom the analysis did not find.
    pub fn add(&mut self, analysis: &Analysis) -> SpeakerId {
        let id = self.unused(analysis);
        self.added.insert(id);
        id
    }

    /// Everybody in the meeting, in the order of their numbers.
    pub fn people(&self, analysis: &Analysis) -> Vec<Person> {
        let mut places = BTreeMap::new();
        // Also those who are gone from the analysis, so that the user can say who they are now.
        let named = self.names.iter().filter(|(_, name)| !name.is_empty());
        let named = named.map(|(id, _)| id);
        for id in named.chain(&self.added).chain(self.assigned.values()) {
            places.entry(self.resolve(*id)).or_insert(None);
        }
        for speaker in &analysis.speakers {
            let place = places.entry(self.resolve(speaker.id)).or_insert(None);
            *place = place.or(Some(speaker.place));
        }
        let people = places.into_iter().map(|(id, place)| Person {
            id,
            name: self.name(id).map(Into::into),
            place,
            merged: self.merged_into(id),
        });
        people.collect()
    }

    /// Every name that the user gave, also those that a merge hides.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let names = self.names.values().map(String::as_str);
        names.filter(|name| !name.is_empty())
    }

    pub fn name(&self, speaker: SpeakerId) -> Option<&str> {
        self.name_from(self.resolve(speaker), self.merged.len())
    }

    /// The name of the speaker, or else of the first one who was merged into them, so that a later
    /// merge does not change it. An empty one also hides those behind it. The circle of a damaged file is at most `depth` long.
    fn name_from(&self, speaker: SpeakerId, depth: usize) -> Option<&str> {
        if let Some(name) = self.names.get(&speaker) {
            return Some(name.as_str()).filter(|name| !name.is_empty());
        }
        let depth = depth.checked_sub(1)?;
        let mut merged = self.merged.iter().filter(|(_, into)| *into == speaker);
        merged.find_map(|(from, _)| self.name_from(*from, depth))
    }

    /// The person that this speaker was merged into, or the speaker.
    pub fn resolve(&self, mut speaker: SpeakerId) -> SpeakerId {
        // It ends even if a damaged file has a circle.
        for _ in 0..self.merged.len() {
            match self.merged.iter().find(|(from, _)| *from == speaker) {
                Some((_, into)) => speaker = *into,
                None => break,
            }
        }
        speaker
    }

    fn merged_into(&self, person: SpeakerId) -> Vec<SpeakerId> {
        let speakers = self.merged.iter().map(|(from, _)| *from);
        speakers
            .filter(|speaker| *speaker != person && self.resolve(*speaker) == person)
            .collect()
    }

    pub(super) fn assigned(&self, segment: SegmentId) -> Option<SpeakerId> {
        self.assigned
            .get(&segment)
            .map(|speaker| self.resolve(*speaker))
    }

    /// A number that means nobody yet, neither here nor in the analysis.
    pub(super) fn unused(&self, analysis: &Analysis) -> SpeakerId {
        let merged = self.merged.iter().flat_map(|(from, into)| [from, into]);
        let own = self
            .names
            .keys()
            .chain(&self.added)
            .chain(self.assigned.values());
        let found = analysis.speakers.iter().map(|speaker| &speaker.id);
        let last = own.chain(merged).chain(found).max();
        SpeakerId(last.map_or(1, |last| last.0.saturating_add(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Speaker;
    use super::*;

    const ONE: SpeakerId = SpeakerId(1);
    const TWO: SpeakerId = SpeakerId(2);
    const THREE: SpeakerId = SpeakerId(3);

    fn found(speakers: &[SpeakerId]) -> Analysis {
        let place = Place::There;
        Analysis {
            speakers: speakers.iter().map(|&id| Speaker { id, place }).collect(),
            turns: Vec::new(),
        }
    }

    fn people(edits: &Edits, analysis: &Analysis) -> Vec<(u32, Option<String>)> {
        let people = edits.people(analysis).into_iter();
        people.map(|person| (person.id.0, person.name)).collect()
    }

    #[test]
    fn nobody_has_a_name_until_the_user_gives_one() {
        let mut edits = Edits::default();
        let analysis = found(&[ONE, TWO]);
        assert_eq!(people(&edits, &analysis), [(1, None), (2, None)]);
        edits.rename(TWO, " Anna ");
        assert_eq!(
            people(&edits, &analysis),
            [(1, None), (2, Some("Anna".into()))]
        );
        edits.rename(TWO, " ");
        assert_eq!(edits, Edits::default());
    }

    #[test]
    fn a_merge_keeps_a_name_and_can_be_taken_back() {
        let mut edits = Edits::default();
        let analysis = found(&[ONE, TWO, THREE]);
        edits.rename(ONE, "Anna");
        edits.merge(ONE, TWO);
        edits.merge(TWO, THREE);
        // A circle would have no end.
        edits.merge(THREE, ONE);
        assert_eq!(people(&edits, &analysis), [(3, Some("Anna".into()))]);
        edits.rename(ONE, "Bea");
        assert_eq!(edits.name(TWO), Some("Bea"));
        assert_eq!(edits.people(&analysis)[0].merged, [ONE, TWO]);
        edits.separate(TWO);
        let expected = [(2, Some("Anna".into())), (3, Some("Bea".into()))];
        assert_eq!(people(&edits, &analysis), expected);

        // Without a name again, although a merged one still has its own.
        edits.merge(TWO, THREE);
        edits.rename(THREE, "");
        assert_eq!(people(&edits, &analysis), [(3, None)]);
        // Also behind one more person.
        let four = SpeakerId(4);
        edits.merge(THREE, four);
        assert_eq!(edits.name(four), None);
        edits.separate(THREE);
        edits.separate(TWO);
        let expected = [(2, Some("Anna".into())), (3, None)];
        assert_eq!(people(&edits, &analysis), expected);
    }

    #[test]
    fn who_has_a_name_stays_when_an_analysis_misses_them() {
        let mut edits = Edits::default();
        edits.rename(ONE, "Anna");
        let missed = found(&[TWO]);
        assert_eq!(
            people(&edits, &missed),
            [(1, Some("Anna".into())), (2, None)]
        );
        edits.merge(TWO, ONE);
        assert_eq!(people(&edits, &missed), [(1, Some("Anna".into()))]);
    }

    #[test]
    fn a_later_merge_does_not_change_the_name() {
        const FOUR: SpeakerId = SpeakerId(4);
        for [first, second] in [[ONE, TWO], [TWO, ONE]] {
            let mut edits = Edits::default();
            edits.rename(first, "Anna");
            edits.rename(second, "Bert");
            edits.merge(first, THREE);
            edits.merge(THREE, FOUR);
            edits.merge(second, FOUR);
            assert_eq!(edits.name(FOUR), Some("Anna"));
            edits.separate(first);
            assert_eq!(edits.name(FOUR), Some("Bert"));
        }
    }

    #[test]
    fn a_new_person_gets_a_number_that_was_never_used() {
        let mut edits = Edits::default();
        edits.assign(SegmentId(7), THREE);
        let new = edits.add(&found(&[ONE, TWO]));
        assert_eq!(new, SpeakerId(4));
        assert_eq!(
            people(&edits, &found(&[ONE])),
            [(1, None), (3, None), (4, None)]
        );
    }

    #[test]
    fn edits_survive_storage_and_a_damaged_circle() {
        let mut edits = Edits::default();
        edits.rename(ONE, "Anna");
        edits.merge(TWO, ONE);
        edits.assign(SegmentId(7), TWO);
        let json = serde_json::to_string(&edits).unwrap();
        assert_eq!(serde_json::from_str::<Edits>(&json).unwrap(), edits);
        let circle: Edits = serde_json::from_str(r#"{"merged":[[1,2],[2,1]]}"#).unwrap();
        assert_eq!(circle.name(ONE), None);
    }
}
