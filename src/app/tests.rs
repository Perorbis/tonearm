//! The app against a live server (`TONEARM_TEST_SERVER`, `_USER`, `_PASS`), with the virtual
//! sound device: sign in, play an album through the queue, radio, favourites, the server queue.

use std::time::{Duration, Instant};

use super::{App, Load, Screen};
use crate::subsonic::AlbumListKind;

impl App {
    /// Lands everything other threads sent, as `poll` does.
    fn pump(&mut self) -> usize {
        let mut n = 0;
        while let Ok(job) = self.rx.try_recv() {
            job(self);
            n += 1;
        }
        n
    }
}

/// One live test at a time: they share the process's environment and the settings folder.
static LIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn app() -> Option<(App, std::sync::MutexGuard<'static, ()>)> {
    let (Ok(server), Ok(user), Ok(pass)) =
        (std::env::var("TONEARM_TEST_SERVER"), std::env::var("TONEARM_TEST_USER"), std::env::var("TONEARM_TEST_PASS"))
    else {
        return None;
    };
    let alone = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: set under the lock, before the app's threads start; only these tests set them.
    unsafe {
        std::env::set_var("TONEARM_SERVER", server);
        std::env::set_var("TONEARM_USER", user);
        std::env::set_var("TONEARM_PASS", pass);
        std::env::set_var("TONEARM_SYNC", "1");
        std::env::set_var("TONEARM_VIRTUAL_OUTPUT", "16");
        std::env::set_var("RUNE_DIRS_ROOT", std::env::temp_dir().join(format!("tonearm-app-test-{}", std::process::id())));
    }
    let mut s = App::new();
    s.connect_saved();
    assert_eq!(s.screen, Screen::Main, "signed in: {:?}", s.login.error);
    Some((s, alone))
}

#[test]
fn plays_an_album_through_the_queue() {
    let Some((mut s, _alone)) = app() else { return };
    let albums = s.client.as_ref().unwrap().album_list(AlbumListKind::ByName, 50, 0).unwrap();
    let album = albums.iter().find(|a| a.name == "Glass Harbor").unwrap().clone();
    s.play_album(&album.id, false);
    assert_eq!(s.queue.len(), 5);
    assert_eq!(s.queue.source, "Glass Harbor");
    let mut seen = vec![];
    let deadline = Instant::now() + Duration::from_secs(40);
    while Instant::now() < deadline {
        s.pump();
        if let Some(i) = s.queue.current {
            if seen.last() != Some(&i) {
                seen.push(i);
            }
        }
        if s.player.status.token.is_none() && seen.len() == 5 && !s.player.status.playing {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 4], "every song in order, handed over by the engine");
    assert!(!s.player.status.playing, "stops at the end of the queue");
    assert_eq!(s.player.failures, 0);
    // The plays reached the server.
    let recent = s.client.as_ref().unwrap().album_list(AlbumListKind::Recent, 10, 0).unwrap();
    assert!(recent.iter().any(|a| a.id == album.id), "scrobbled: the album shows under recently played");

    // Radio from a song: a new queue seeded with it, topped up from the server.
    let seed = s.queue.items()[0].song.clone();
    s.start_radio(seed.clone());
    s.pump();
    assert_eq!(s.queue.items()[0].song.id, seed.id);
    assert!(s.queue.len() > 1, "radio found songs: {}", s.queue.len());
    assert!(s.queue.radio_seed.is_some());

    // Favourites show at once and reach the server.
    s.toggle_star(crate::subsonic::StarKind::Album, &album.id, false);
    s.load_favorites();
    assert!(s.favorites.ready().is_some_and(|f| f.albums.iter().any(|a| a.id == album.id)));
    s.toggle_star(crate::subsonic::StarKind::Album, &album.id, true);

    // The queue round-trips through the server.
    s.sync_queue_now();
    let q = s.client.as_ref().unwrap().play_queue().unwrap();
    assert_eq!(q.songs.len(), s.queue.len().min(1000));

    // Pages load.
    s.navigate(super::Route::Artists);
    assert!(matches!(s.artists, Load::Ready(_)));
    s.navigate(super::Route::Album(album.id.clone()));
    assert!(matches!(s.album_pages.get(&album.id), Some(Load::Ready(_))));
    s.navigate(super::Route::Artist(album.artist_id.clone()));
    let page = s.artist_pages.get(&album.artist_id).and_then(Load::ready).unwrap();
    assert!(!page.top.is_empty(), "an artist always has songs to play");
    s.engine.stop();
}

#[test]
fn a_playlist_takes_a_song_twice_only_when_told() {
    use super::dialogs::{Dialog, Then};
    let Some((mut s, _alone)) = app() else { return };
    let c = s.client.clone().unwrap();
    let songs = c.random_songs(3, None).unwrap();
    assert_eq!(songs.len(), 3, "the library has three songs");
    let name = format!("tonearm-test-dupes-{}", std::process::id());
    let pl = c.create_playlist(&name, &[songs[0].id.clone()]).unwrap();
    let ids = |c: &crate::subsonic::Client| -> Vec<String> { c.playlist(&pl.id).unwrap().songs.into_iter().map(|x| x.id).collect() };
    s.load_playlists();

    // A song it lacks goes in at once.
    s.add_to_playlist(&pl.id, vec![songs[1].clone()]);
    assert!(s.dialog.is_none());
    assert_eq!(ids(&c), [songs[0].id.as_str(), songs[1].id.as_str()]);

    // One it has: a question, and the answer Enter gives adds nothing.
    s.add_to_playlist(&pl.id, vec![songs[0].clone()]);
    assert!(matches!(&s.dialog, Some(Dialog::Confirm(q)) if q.primary.1 == Then::Nothing && q.text.contains(&songs[0].title)), "asks first");
    assert_eq!(ids(&c).len(), 2, "nothing added while it asks");
    s.answer_dialog(0);
    assert!(s.dialog.is_none());
    assert_eq!(ids(&c).len(), 2);
    s.add_to_playlist(&pl.id, vec![songs[0].clone()]);
    s.answer_dialog(1);
    assert_eq!(ids(&c), [songs[0].id.as_str(), songs[1].id.as_str(), songs[0].id.as_str()], "added anyway");

    // Some new, some not: only the new ones by default, all of them on request.
    s.add_to_playlist(&pl.id, vec![songs[1].clone(), songs[2].clone()]);
    assert!(matches!(&s.dialog, Some(Dialog::Confirm(q)) if q.secondary.is_some()));
    s.answer_dialog(0);
    assert_eq!(ids(&c), [songs[0].id.as_str(), songs[1].id.as_str(), songs[0].id.as_str(), songs[2].id.as_str()]);
    s.add_to_playlist(&pl.id, vec![songs[1].clone(), songs[2].clone()]);
    s.close_dialog();
    assert_eq!(ids(&c).len(), 4, "closing the question adds nothing");

    // The duplicates go, each song's first place stays.
    s.remove_duplicates(&pl.id);
    assert_eq!(ids(&c), [songs[0].id.as_str(), songs[1].id.as_str(), songs[2].id.as_str()]);
    s.remove_duplicates(&pl.id);
    assert_eq!(ids(&c).len(), 3);

    // A song's details come with what lists leave out.
    s.show_song_info(songs[0].clone());
    assert!(matches!(&s.dialog, Some(Dialog::SongInfo(i)) if i.more.ready().is_some_and(|m| !m.path.is_empty() && m.song.id == songs[0].id)), "the file's path is there");
    s.close_dialog();

    // The queue becomes a playlist, in its order.
    let before: Vec<String> = c.playlists().unwrap().into_iter().map(|p| p.id).collect();
    s.play_songs(vec![songs[2].clone(), songs[0].clone()], 0, "test".to_string(), false);
    s.save_queue_as_playlist();
    let saved = c.playlists().unwrap().into_iter().find(|p| !before.contains(&p.id)).expect("a new playlist");
    let saved_ids: Vec<String> = c.playlist(&saved.id).unwrap().songs.into_iter().map(|x| x.id).collect();
    assert_eq!(saved_ids, [songs[2].id.clone(), songs[0].id.clone()]);
    assert_eq!(s.route, super::Route::Playlist(saved.id.clone()), "opened, to be named");
    c.delete_playlist(&saved.id).unwrap();
    s.pause();

    // Deleting asks; only the answer deletes.
    s.ask_delete_playlist(&pl.id, &name);
    assert!(c.playlists().unwrap().iter().any(|p| p.id == pl.id));
    s.answer_dialog(0);
    assert!(!c.playlists().unwrap().iter().any(|p| p.id == pl.id), "deleted");
}
