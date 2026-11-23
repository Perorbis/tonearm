//! The play queue: what plays, in what order, with shuffle and repeat.

use crate::subsonic::Song;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// One entry: the same song queued twice is two entries with two ids.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub song: Song,
}

/// A playlist being played: the entries it put in the queue (songs added later aren't its own).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistRun {
    pub id: String,
    pub name: String,
    /// When it was started, seconds since the epoch.
    pub at: u64,
    /// Its entries' ids, which run from `first` to `last`.
    first: u64,
    last: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    items: Vec<Item>,
    /// The order before shuffling, to go back to.
    unshuffled: Option<Vec<u64>>,
    pub current: Option<usize>,
    pub repeat: Repeat,
    next_id: u64,
    /// What the queue was started from ("Night Market", "Radio: Undertow").
    pub source: String,
    /// When set, the queue tops itself up with songs like this one as it runs out.
    pub radio_seed: Option<Song>,
    /// The playlist the queue was started from, for the Statistics page.
    pub playlist: Option<PlaylistRun>,
    /// Bumped on every change, for memoized views.
    pub revision: u64,
    seed: u64,
}

impl Queue {
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn shuffled(&self) -> bool {
        self.unshuffled.is_some()
    }
    pub fn current_item(&self) -> Option<&Item> {
        self.current.and_then(|i| self.items.get(i))
    }
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }
    pub fn upcoming(&self) -> &[Item] {
        match self.current {
            Some(c) => &self.items[(c + 1).min(self.items.len())..],
            None => &self.items,
        }
    }

    fn wrap(&mut self, songs: impl IntoIterator<Item = Song>) -> Vec<Item> {
        songs
            .into_iter()
            .map(|song| {
                self.next_id += 1;
                Item { id: self.next_id, song }
            })
            .collect()
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    /// Replaces the queue with `songs`, `start` current. Shuffled: `start` first, the rest mixed.
    pub fn set(&mut self, songs: Vec<Song>, start: usize, source: impl Into<String>, shuffle: bool) {
        let items = self.wrap(songs);
        self.items = items;
        self.current = if self.items.is_empty() { None } else { Some(start.min(self.items.len() - 1)) };
        self.unshuffled = None;
        self.source = source.into();
        self.radio_seed = None;
        self.playlist = None;
        if shuffle {
            self.shuffle_on();
        }
        self.touch();
    }

    /// Inserts right after what plays.
    pub fn play_next(&mut self, songs: Vec<Song>) {
        let items = self.wrap(songs);
        let at = self.current.map_or(0, |c| c + 1);
        if let Some(order) = &mut self.unshuffled {
            let before = self.current.and_then(|c| self.items.get(c)).map(|i| i.id);
            let pos = before.and_then(|b| order.iter().position(|x| *x == b)).map_or(0, |p| p + 1);
            for (k, it) in items.iter().enumerate() {
                order.insert(pos + k, it.id);
            }
        }
        self.items.splice(at..at, items);
        if self.current.is_none() && !self.items.is_empty() {
            self.current = Some(0);
        }
        self.touch();
    }

    /// Inserts before the entry at `at` (a drop between rows).
    pub fn insert(&mut self, at: usize, songs: Vec<Song>) {
        let at = at.min(self.items.len());
        let items = self.wrap(songs);
        let n = items.len();
        if let Some(order) = &mut self.unshuffled {
            let before = self.items.get(at).map(|i| i.id);
            let pos = before.and_then(|b| order.iter().position(|x| *x == b)).unwrap_or(order.len());
            for (k, it) in items.iter().enumerate() {
                order.insert(pos + k, it.id);
            }
        }
        self.items.splice(at..at, items);
        match self.current {
            Some(c) if c >= at => self.current = Some(c + n),
            None if !self.items.is_empty() => self.current = Some(0),
            _ => {}
        }
        self.touch();
    }

    pub fn append(&mut self, songs: Vec<Song>) {
        let items = self.wrap(songs);
        if let Some(order) = &mut self.unshuffled {
            order.extend(items.iter().map(|i| i.id));
        }
        self.items.extend(items);
        if self.current.is_none() && !self.items.is_empty() {
            self.current = Some(0);
        }
        self.touch();
    }

    pub fn remove(&mut self, id: u64) {
        let Some(i) = self.index_of(id) else { return };
        self.items.remove(i);
        if let Some(order) = &mut self.unshuffled {
            order.retain(|x| *x != id);
        }
        self.current = match self.current {
            Some(c) if i < c => Some(c - 1),
            Some(c) if i == c && c >= self.items.len() => self.items.len().checked_sub(1),
            c => c,
        };
        if self.items.is_empty() {
            self.current = None;
        }
        self.touch();
    }

    /// Moves the entry `id` to position `to`.
    pub fn move_to(&mut self, id: u64, to: usize) {
        let Some(from) = self.index_of(id) else { return };
        let to = to.min(self.items.len() - 1);
        if from == to {
            return;
        }
        let current_id = self.current_item().map(|i| i.id);
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.current = current_id.and_then(|c| self.index_of(c));
        self.touch();
    }

    /// Empties everything after what plays.
    pub fn clear_upcoming(&mut self) {
        if let Some(c) = self.current {
            self.items.truncate(c + 1);
        } else {
            self.items.clear();
        }
        if let Some(order) = &mut self.unshuffled {
            let keep: Vec<u64> = self.items.iter().map(|i| i.id).collect();
            order.retain(|x| keep.contains(x));
        }
        self.radio_seed = None;
        self.touch();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
        self.unshuffled = None;
        self.radio_seed = None;
        self.playlist = None;
        self.source.clear();
        self.touch();
    }

    /// Marks the whole queue, as just [`Queue::set`], as the playlist `id` started at `at`.
    pub fn mark_playlist(&mut self, id: &str, name: &str, at: u64) {
        let (Some(first), Some(last)) = (self.items.iter().map(|i| i.id).min(), self.items.iter().map(|i| i.id).max()) else { return };
        self.playlist = Some(PlaylistRun { id: id.into(), name: name.into(), at, first, last });
    }

    /// The playlist the entry `item_id` came from.
    pub fn playlist_of(&self, item_id: u64) -> Option<&PlaylistRun> {
        self.playlist.as_ref().filter(|p| (p.first..=p.last).contains(&item_id))
    }

    /// The entry after the current one, following repeat (repeat-one repeats it).
    pub fn next_index(&self) -> Option<usize> {
        let c = self.current?;
        match self.repeat {
            Repeat::One => Some(c),
            _ if c + 1 < self.items.len() => Some(c + 1),
            Repeat::All if !self.items.is_empty() => Some(0),
            _ => None,
        }
    }

    /// For the Next button: repeat-one moves on anyway.
    pub fn skip_index(&self) -> Option<usize> {
        let c = self.current?;
        if c + 1 < self.items.len() {
            Some(c + 1)
        } else if self.repeat != Repeat::Off && !self.items.is_empty() {
            Some(0)
        } else {
            None
        }
    }

    pub fn prev_index(&self) -> Option<usize> {
        let c = self.current?;
        if c > 0 {
            Some(c - 1)
        } else if self.repeat == Repeat::All && !self.items.is_empty() {
            Some(self.items.len() - 1)
        } else {
            None
        }
    }

    fn rand(&mut self) -> u64 {
        // xorshift: shuffling needs no more than this.
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9E37, |d| d.as_nanos() as u64) | 1;
        }
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        x
    }

    /// Puts what plays first and mixes the rest; remembers the order to go back to.
    pub fn shuffle_on(&mut self) {
        if self.unshuffled.is_none() {
            self.unshuffled = Some(self.items.iter().map(|i| i.id).collect());
        }
        let start = match self.current {
            Some(c) => {
                let item = self.items.remove(c);
                self.items.insert(0, item);
                self.current = Some(0);
                1
            }
            None => 0,
        };
        for i in (start + 1..self.items.len()).rev() {
            let j = start + (self.rand() as usize) % (i - start + 1);
            self.items.swap(i, j);
        }
        self.touch();
    }

    pub fn shuffle_off(&mut self) {
        let Some(order) = self.unshuffled.take() else { return };
        let current = self.current_item().map(|i| i.id);
        let mut items = std::mem::take(&mut self.items);
        let mut sorted = Vec::with_capacity(items.len());
        for id in order {
            if let Some(p) = items.iter().position(|i| i.id == id) {
                sorted.push(items.swap_remove(p));
            }
        }
        sorted.extend(items);
        self.items = sorted;
        self.current = current.and_then(|c| self.index_of(c));
        self.touch();
    }

    pub fn toggle_shuffle(&mut self) {
        if self.shuffled() { self.shuffle_off() } else { self.shuffle_on() }
    }

    /// Restores a saved queue (the server's play queue).
    pub fn restore(&mut self, songs: Vec<Song>, current_song: Option<&str>) {
        let at = current_song.and_then(|id| songs.iter().position(|s| s.id == id)).unwrap_or(0);
        self.set(songs, at, "Resumed", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs(n: usize) -> Vec<Song> {
        (0..n).map(|i| Song { id: format!("s{i}"), title: format!("Song {i}"), ..Default::default() }).collect()
    }
    fn ids(q: &Queue) -> Vec<String> {
        q.items().iter().map(|i| i.song.id.clone()).collect()
    }

    #[test]
    fn knows_the_playlist_entries() {
        let mut q = Queue::default();
        q.set(songs(3), 0, "Road Trip", true);
        q.mark_playlist("pl1", "Road Trip", 7);
        let ids: Vec<u64> = q.items().iter().map(|i| i.id).collect();
        assert!(ids.iter().all(|id| q.playlist_of(*id).is_some_and(|p| p.id == "pl1" && p.at == 7)));
        q.append(songs(1));
        assert!(q.playlist_of(q.items().last().unwrap().id).is_none(), "songs added later aren't the playlist's");
        q.set(songs(2), 0, "Other", false);
        assert!(q.playlist.is_none());
    }

    #[test]
    fn plays_through_and_repeats() {
        let mut q = Queue::default();
        q.set(songs(3), 1, "x", false);
        assert_eq!(q.next_index(), Some(2));
        q.current = Some(2);
        assert_eq!(q.next_index(), None);
        q.repeat = Repeat::All;
        assert_eq!(q.next_index(), Some(0));
        q.repeat = Repeat::One;
        assert_eq!(q.next_index(), Some(2));
        assert_eq!(q.skip_index(), Some(0));
    }

    #[test]
    fn shuffle_keeps_the_current_song_and_goes_back() {
        let mut q = Queue::default();
        q.set(songs(30), 7, "x", false);
        q.shuffle_on();
        assert_eq!(q.current_item().unwrap().song.id, "s7");
        assert_eq!(q.current, Some(0));
        let mut sorted = ids(&q);
        sorted.sort();
        assert_eq!(sorted.len(), 30);
        q.shuffle_off();
        assert_eq!(ids(&q), ids(&{
            let mut r = Queue::default();
            r.set(songs(30), 0, "x", false);
            r
        }));
        assert_eq!(q.current, Some(7));
    }

    #[test]
    fn edits_keep_the_current_entry() {
        let mut q = Queue::default();
        q.set(songs(4), 2, "x", false);
        let first = q.items()[0].id;
        q.remove(first);
        assert_eq!(q.current_item().unwrap().song.id, "s2");
        q.play_next(songs(1));
        assert_eq!(q.items()[q.current.unwrap() + 1].song.id, "s0");
        let last = q.items().last().unwrap().id;
        q.move_to(last, 0);
        assert_eq!(q.current_item().unwrap().song.id, "s2");
        q.clear_upcoming();
        assert_eq!(q.upcoming().len(), 0);
    }
}
