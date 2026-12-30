//! The play queue as plain data: what plays now, what comes next, shuffle and repeat.

use super::item::Item;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// The same song can be queued twice, so entries are told apart by `uid`, not by song id.
#[derive(Clone, Debug)]
pub struct Entry {
    pub uid: u64,
    pub item: Rc<Item>,
}

#[derive(Default)]
pub struct Queue {
    entries: Vec<Entry>,
    current: Option<usize>,
    /// Order to go back to when shuffle is turned off.
    original: Vec<Entry>,
    shuffled: bool,
    pub repeat: Repeat,
    last_uid: u64,
}

/// Random number below its argument.
type Random<'a> = &'a mut dyn FnMut(usize) -> usize;

fn shuffle(entries: &mut [Entry], random: Random) {
    for last in (1..entries.len()).rev() {
        entries.swap(last, random(last + 1));
    }
}

impl Queue {
    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.current?)
    }

    pub fn up_next(&self) -> &[Entry] {
        self.current.map_or(&[], |current| &self.entries[current + 1..])
    }

    /// Up to so many entries before and after the current one, and its place among them.
    pub fn around(&self, before: usize, after: usize) -> Option<(Vec<Entry>, usize)> {
        let current = self.current?;
        let first = current.saturating_sub(before);
        let entries = self.entries[first..].iter().take(current - first + 1 + after).cloned().collect();
        Some((entries, current - first))
    }

    pub fn shuffled(&self) -> bool {
        self.shuffled
    }

    pub fn is_first(&self) -> bool {
        self.current == Some(0)
    }

    fn entries_for(&mut self, items: Vec<Item>) -> Vec<Entry> {
        items
            .into_iter()
            .map(|item| {
                self.last_uid += 1;
                Entry { uid: self.last_uid, item: Rc::new(item) }
            })
            .collect()
    }

    pub fn play(&mut self, items: Vec<Item>, start: usize, shuffled: bool, random: Random) {
        let mut entries = self.entries_for(items);
        let start = start.min(entries.len().saturating_sub(1));
        self.shuffled = shuffled;
        self.original = if shuffled { entries.clone() } else { Vec::new() };
        self.current = (!entries.is_empty()).then_some(start);
        if shuffled {
            // "Shuffle" from the top mixes everything; starting at a song keeps it first.
            if start > 0 {
                let first = entries.remove(start);
                shuffle(&mut entries, random);
                entries.insert(0, first);
            } else {
                shuffle(&mut entries, random);
            }
            self.current = self.current.map(|_| 0);
        }
        self.entries = entries;
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.original.clear();
        self.current = None;
    }

    pub fn play_next(&mut self, items: Vec<Item>) {
        let Some(current) = self.current else { return };
        let new = self.entries_for(items);
        if self.shuffled {
            let uid = self.entries[current].uid;
            let position = self.original.iter().position(|entry| entry.uid == uid).map_or(self.original.len(), |index| index + 1);
            self.original.splice(position..position, new.iter().cloned());
        }
        self.entries.splice(current + 1..current + 1, new);
    }

    pub fn play_later(&mut self, items: Vec<Item>) {
        let new = self.entries_for(items);
        if self.shuffled {
            self.original.extend(new.iter().cloned());
        }
        self.entries.extend(new);
    }

    fn index_up_next(&self, uid: u64) -> Option<usize> {
        let first = self.current? + 1;
        Some(first + self.up_next().iter().position(|entry| entry.uid == uid)?)
    }

    pub fn remove(&mut self, uid: u64) -> bool {
        let Some(index) = self.index_up_next(uid) else { return false };
        self.entries.remove(index);
        self.original.retain(|entry| entry.uid != uid);
        true
    }

    /// Moves an upcoming entry to where another one is.
    pub fn move_to(&mut self, uid: u64, target: u64) -> bool {
        let (Some(from), Some(to)) = (self.index_up_next(uid), self.index_up_next(target)) else { return false };
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        from != to
    }

    /// Makes an entry the current one, wherever it is in the queue.
    pub fn jump(&mut self, uid: u64) -> bool {
        let position = self.entries.iter().position(|entry| entry.uid == uid);
        self.current = position.or(self.current);
        position.is_some()
    }

    pub fn toggle_shuffle(&mut self, random: Random) {
        self.shuffled = !self.shuffled;
        let Some(current) = self.current else { return };
        if self.shuffled {
            self.original = self.entries.clone();
            self.entries.drain(..current);
            shuffle(&mut self.entries[1..], random);
            self.current = Some(0);
        } else {
            let uid = self.entries[current].uid;
            self.entries = std::mem::take(&mut self.original);
            self.current = Some(self.entries.iter().position(|entry| entry.uid == uid).unwrap_or(0));
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }

    /// Index after the current one, wrapping around with repeat all.
    fn following(&self) -> Option<usize> {
        let next = self.current? + 1;
        if next < self.entries.len() { Some(next) } else { (self.repeat == Repeat::All).then_some(0) }
    }

    /// The user pressed "next": repeat one doesn't hold them back.
    pub fn next(&mut self) -> bool {
        let following = self.following();
        self.current = following.or(self.current);
        following.is_some()
    }

    pub fn previous(&mut self) {
        self.current = self.current.map(|current| current.saturating_sub(1));
    }

    /// What plays by itself when the current item ends.
    pub fn automatic_next(&self) -> Option<&Entry> {
        if self.repeat == Repeat::One { self.current() } else { self.entries.get(self.following()?) }
    }
}

#[cfg(test)]
mod tests {
    use super::super::item::Source;
    use super::*;

    fn item(id: &str) -> Item {
        Item {
            id: id.into(), source: Source::Song, title: id.into(), subtitle: String::new(), album_title: None, duration: None,
            album_id: None, artist_id: None, cover_id: None, starred: false, stream_url: String::new(), artwork_url: None,
        }
    }

    fn items(ids: &str) -> Vec<Item> {
        ids.chars().map(|id| item(&id.to_string())).collect()
    }

    /// Deterministic: always picks the first candidate, which rotates the list.
    fn zero(_: usize) -> usize {
        0
    }

    fn next_ids(queue: &Queue) -> String {
        queue.up_next().iter().map(|entry| entry.item.id.as_str()).collect()
    }

    fn current(queue: &Queue) -> &str {
        &queue.current().unwrap().item.id
    }

    fn playing(ids: &str, start: usize) -> Queue {
        let mut queue = Queue::default();
        queue.play(items(ids), start, false, &mut zero);
        queue
    }

    #[test]
    fn plays_from_the_chosen_song() {
        let queue = playing("abcd", 2);
        assert_eq!((current(&queue), &*next_ids(&queue)), ("c", "d"));
    }

    #[test]
    fn shuffling_from_a_song_keeps_it_first_and_loses_nothing() {
        let mut queue = Queue::default();
        queue.play(items("abcd"), 2, true, &mut zero);
        assert_eq!(current(&queue), "c");
        let mut rest: Vec<_> = next_ids(&queue).chars().collect();
        rest.sort();
        assert_eq!(rest, ['a', 'b', 'd']);
    }

    #[test]
    fn turning_shuffle_off_restores_the_order_around_the_current_song() {
        let mut queue = playing("abcde", 1);
        queue.toggle_shuffle(&mut zero);
        assert_eq!(current(&queue), "b");
        assert_ne!(next_ids(&queue), "cde");
        queue.toggle_shuffle(&mut zero);
        assert_eq!((current(&queue), &*next_ids(&queue)), ("b", "cde"));
    }

    #[test]
    fn songs_added_or_removed_while_shuffled_survive_unshuffling() {
        let mut queue = playing("abc", 0);
        queue.toggle_shuffle(&mut zero);
        queue.play_next(items("x"));
        queue.play_later(items("z"));
        assert!(next_ids(&queue).starts_with('x') && next_ids(&queue).ends_with('z'));
        let b = queue.up_next().iter().find(|entry| entry.item.id == "b").unwrap().uid;
        assert!(queue.remove(b));
        queue.toggle_shuffle(&mut zero);
        assert_eq!(next_ids(&queue), "xcz");
    }

    #[test]
    fn the_same_song_twice_is_two_entries() {
        let mut queue = playing("aab", 0);
        let second = queue.up_next()[0].uid;
        assert_ne!(queue.current().unwrap().uid, second);
        assert!(queue.jump(second));
        assert_eq!(next_ids(&queue), "b");
    }

    #[test]
    fn reorders_up_next() {
        let mut queue = playing("abcd", 0);
        let uids: Vec<_> = queue.up_next().iter().map(|entry| entry.uid).collect();
        assert!(queue.move_to(uids[2], uids[0]));
        assert_eq!(next_ids(&queue), "dbc");
        assert!(queue.move_to(uids[2], uids[2 - 1]));
        assert_eq!(next_ids(&queue), "bcd");
        assert!(!queue.move_to(uids[0], uids[0]));
    }

    #[test]
    fn repeat_modes() {
        let mut queue = playing("ab", 1);
        assert!(queue.automatic_next().is_none());
        assert!(!queue.next());
        assert_eq!(current(&queue), "b");
        queue.cycle_repeat();
        assert_eq!(queue.automatic_next().unwrap().item.id, "a");
        queue.cycle_repeat();
        assert_eq!(queue.automatic_next().unwrap().item.id, "b");
        assert!(!queue.next(), "repeat one behaves like no repeat for the next button at the end");
        queue.cycle_repeat();
        assert_eq!(queue.repeat, Repeat::Off);
    }

    #[test]
    fn empty_queue_is_harmless() {
        let mut queue = Queue::default();
        queue.play(Vec::new(), 3, true, &mut zero);
        assert!(queue.current().is_none() && queue.up_next().is_empty());
        queue.toggle_shuffle(&mut zero);
        queue.previous();
        assert!(!queue.next() && !queue.remove(1) && !queue.jump(1));
    }
}
