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

fn app() -> Option<App> {
    let (Ok(server), Ok(user), Ok(pass)) =
        (std::env::var("TONEARM_TEST_SERVER"), std::env::var("TONEARM_TEST_USER"), std::env::var("TONEARM_TEST_PASS"))
    else {
        return None;
    };
    // SAFETY: set before the app's threads start; this is the only test that sets them.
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
    Some(s)
}

#[test]
fn plays_an_album_through_the_queue() {
    let Some(mut s) = app() else { return };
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
