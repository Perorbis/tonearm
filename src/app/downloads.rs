//! Offline downloads from the app's side: keeping albums and playlists, fetching their songs
//! in the format the settings ask for, and playing them from disk.

use super::{App, Load};
use crate::i18n::{tr, trf};
use crate::offline::{Done, Job, List};
use crate::subsonic::Song;

impl App {
    pub fn toggle_album_download(&mut self, id: &str) {
        if self.offline.has_album(id) {
            self.offline.forget(id, false);
            self.toast(tr("Download removed"));
            return;
        }
        let key = id.to_string();
        self.with_album_songs(id, move |s, songs| {
            let Some(a) = s.album_pages.get(&key).and_then(Load::ready) else { return };
            let list = List { id: a.id.clone(), name: a.name.clone(), artist: a.artist.clone(), cover_art: a.cover_art.clone(), songs };
            s.keep_offline(list, false);
        });
    }

    pub fn toggle_playlist_download(&mut self, id: &str) {
        if self.offline.has_playlist(id) {
            self.offline.forget(id, true);
            self.toast(tr("Download removed"));
            return;
        }
        let key = id.to_string();
        self.fetch(move |c| c.playlist(&key), |s, r| match r {
            Ok(p) => {
                let list = List { id: p.id.clone(), name: p.name.clone(), artist: String::new(), cover_art: p.cover_art.clone(), songs: p.songs };
                s.keep_offline(list, true);
            }
            Err(e) => s.toast(trf("Couldn't load the playlist: {e}", &[("e", &e)])),
        });
    }

    fn keep_offline(&mut self, list: List, playlist: bool) {
        let name = list.name.clone();
        let missing = self.offline.keep(list, playlist);
        self.offline.save();
        let msg = if missing.is_empty() {
            trf("“{name}” is on this computer", &[("name", &name)])
        } else {
            trf("Downloading “{name}”: {count} songs", &[("name", &name), ("count", &missing.len())])
        };
        self.toast(msg);
        self.download_songs(missing);
    }

    fn download_songs(&mut self, songs: Vec<Song>) {
        let Some(client) = self.client.as_ref() else { return };
        let tc = self.settings.offline_quality;
        let jobs = songs
            .into_iter()
            .map(|s| match tc {
                Some(tc) => Job { url: client.transcode_url(&s.id, tc.format.param(), tc.bit_rate), ext: tc.format.param().to_string(), song_id: s.id },
                None => Job { url: client.stream_url(&s.id), ext: s.suffix.clone(), song_id: s.id },
            })
            .collect();
        let bus = self.bus.clone();
        self.offline.fetch(jobs, move |done: Done| {
            bus.send(Box::new(move |s: &mut App| s.offline.landed(done)));
        });
    }

    /// Fetches what kept lists still miss (after a restart, or failures), from the start.
    pub fn resume_downloads(&mut self) {
        self.offline.failed.clear();
        let have = &self.offline.index.songs;
        let queued = &self.offline.queued;
        let mut seen = std::collections::HashSet::new();
        let missing: Vec<Song> = self
            .offline
            .index
            .albums
            .iter()
            .chain(&self.offline.index.playlists)
            .flat_map(|l| l.songs.iter())
            .filter(|s| !have.contains_key(&s.id) && !queued.contains(&s.id) && seen.insert(s.id.clone()))
            .cloned()
            .collect();
        self.download_songs(missing);
    }

    /// Plays a kept list from disk.
    pub fn play_offline(&mut self, id: &str, shuffle: bool) {
        let Some(list) = self.offline.index.albums.iter().chain(&self.offline.index.playlists).find(|l| l.id == id).cloned() else { return };
        let songs: Vec<Song> = if self.offline_mode { list.songs.into_iter().filter(|s| self.offline.file(&s.id).is_some()).collect() } else { list.songs };
        let playlist = self.offline.index.playlists.iter().any(|l| l.id == id);
        self.play_songs(songs, 0, list.name.clone(), shuffle);
        if playlist {
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            self.queue.mark_playlist(id, &list.name, at);
        }
    }
}
