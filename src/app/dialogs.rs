//! What opens over the window and waits for an answer: a song's details, and questions before
//! something that can't be taken back (deleting a playlist) or that's probably a slip (adding
//! a song a playlist already has).

use super::{App, Load};
use crate::i18n::{tr, trf};
use crate::subsonic::{Song, SongDetails};

pub enum Dialog {
    SongInfo(Box<SongInfo>),
    Confirm(Confirm),
}

/// A song's details: what the list knew at once, and what the server adds.
pub struct SongInfo {
    pub song: Song,
    pub more: Load<SongDetails>,
}

/// A question with one or two answers besides "Cancel".
pub struct Confirm {
    pub title: String,
    pub text: String,
    /// The answer Enter gives.
    pub primary: (String, Then),
    pub secondary: Option<(String, Then)>,
    /// The primary answer destroys something.
    pub danger: bool,
}

/// What an answer does.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    AddToPlaylist { playlist: String, name: String, ids: Vec<String> },
    DeletePlaylist(String),
    Nothing,
}

/// The songs of `adding` a playlist holding `have` lacks, and how many it has already. A song
/// that comes twice in `adding` counts as new once.
pub fn split_new(have: &[String], adding: &[String]) -> (Vec<String>, usize) {
    let mut seen: std::collections::HashSet<&str> = have.iter().map(String::as_str).collect();
    let mut fresh = Vec::new();
    for id in adding {
        if seen.insert(id) {
            fresh.push(id.clone());
        }
    }
    let dupes = adding.len() - fresh.len();
    (fresh, dupes)
}

/// The places of the songs that come again later in a playlist: all but each song's first.
pub fn duplicate_indexes(ids: &[String]) -> Vec<usize> {
    let mut seen = std::collections::HashSet::new();
    ids.iter().enumerate().filter(|(_, id)| !seen.insert(id.as_str())).map(|(i, _)| i).collect()
}

impl App {
    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    /// Opens a song's details, and asks the server for what lists leave out.
    pub fn show_song_info(&mut self, song: Song) {
        let id = song.id.clone();
        // Without a server (offline, on the downloads), what the list knew is all there is.
        let more = if self.client.is_some() { Load::Loading } else { Load::Failed(String::new()) };
        self.dialog = Some(Dialog::SongInfo(Box::new(SongInfo { song, more })));
        let want = id.clone();
        self.fetch(move |c| c.song_details(&id), move |s, r| {
            if let Some(Dialog::SongInfo(info)) = &mut s.dialog
                && info.song.id == want
            {
                info.more = match r {
                    // A server that doesn't know the song answers with an empty one.
                    Ok(d) if d.song.id == want => {
                        info.song = d.song.clone();
                        Load::Ready(d)
                    }
                    Ok(_) => Load::Failed(String::new()),
                    Err(e) => Load::Failed(e),
                };
            }
        });
    }

    /// Details of the song that plays.
    pub fn show_current_song_info(&mut self) {
        if let Some(song) = self.queue.current_item().map(|i| i.song.clone()) {
            self.show_song_info(song);
        }
    }

    /// The answer to the question that's open: 0 for the primary, 1 for the secondary.
    pub fn answer_dialog(&mut self, which: usize) {
        let Some(Dialog::Confirm(c)) = self.dialog.take() else { return };
        let then = match which {
            0 => c.primary.1,
            _ => c.secondary.map_or(Then::Nothing, |s| s.1),
        };
        match then {
            Then::AddToPlaylist { playlist, name, ids } => self.add_ids_to_playlist(&playlist, name, ids),
            Then::DeletePlaylist(id) => self.delete_playlist(&id),
            Then::Nothing => {}
        }
    }

    /// Asks before deleting a playlist: the server keeps no copy.
    pub fn ask_delete_playlist(&mut self, id: &str, name: &str) {
        self.dialog = Some(Dialog::Confirm(Confirm {
            title: trf("Delete “{name}”?", &[("name", &name)]),
            text: tr("The playlist is deleted from the server and can't be brought back. Its songs stay in your library.").to_string(),
            primary: (tr("Delete").to_string(), Then::DeletePlaylist(id.to_string())),
            secondary: None,
            danger: true,
        }));
    }

    /// Asks what to do with songs a playlist already has: `fresh` are the ones it lacks.
    pub(super) fn ask_about_duplicates(&mut self, playlist: &str, name: &str, songs: &[Song], fresh: Vec<String>) {
        let all: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
        let add = |ids: Vec<String>| Then::AddToPlaylist { playlist: playlist.to_string(), name: name.to_string(), ids };
        let (n, dupes) = (all.len(), all.len() - fresh.len());
        let confirm = if fresh.is_empty() {
            let text = match songs {
                [one] => trf("“{title}” is already in “{name}”.", &[("title", &one.title), ("name", &name)]),
                _ => trf("All {n} songs are already in “{name}”.", &[("n", &n), ("name", &name)]),
            };
            Confirm { title: tr("Already in the playlist").to_string(), text, primary: (tr("Don't Add").to_string(), Then::Nothing), secondary: Some((tr("Add Anyway").to_string(), add(all))), danger: false }
        } else {
            Confirm {
                title: tr("Some are already in the playlist").to_string(),
                text: trf("{m} of {n} songs are already in “{name}”.", &[("m", &dupes), ("n", &n), ("name", &name)]),
                primary: (tr("Add New Ones").to_string(), add(fresh)),
                secondary: Some((tr("Add All").to_string(), add(all))),
                danger: false,
            }
        };
        self.dialog = Some(Dialog::Confirm(confirm));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn songs_a_playlist_has_are_told_from_new_ones() {
        assert_eq!(split_new(&ids("a b c"), &ids("d e")), (ids("d e"), 0));
        assert_eq!(split_new(&ids("a b c"), &ids("b d")), (ids("d"), 1));
        assert_eq!(split_new(&ids("a b c"), &ids("a c")), (vec![], 2));
        // The same song twice in what's added is new only once.
        assert_eq!(split_new(&ids("a"), &ids("d d")), (ids("d"), 1));
        assert_eq!(split_new(&[], &[]), (vec![], 0));
    }

    #[test]
    fn duplicates_are_every_place_after_the_first() {
        assert_eq!(duplicate_indexes(&ids("a b a c b a")), vec![2, 4, 5]);
        assert!(duplicate_indexes(&ids("a b c")).is_empty());
        assert!(duplicate_indexes(&[]).is_empty());
    }
}
