//! Live checks against a Navidrome given by `TONEARM_TEST_SERVER`, `_USER` and `_PASS`.

use std::time::Duration;

use super::decode::TrackDecoder;
use super::source::HttpSource;
use crate::subsonic::{AlbumListKind, Client, Credentials};

fn client() -> Option<Client> {
    let (Ok(server), Ok(user), Ok(pass)) =
        (std::env::var("TONEARM_TEST_SERVER"), std::env::var("TONEARM_TEST_USER"), std::env::var("TONEARM_TEST_PASS"))
    else {
        return None;
    };
    Some(Client::new(Credentials::from_password(&server, &user, &pass)))
}

fn dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tonearm-test-{}", std::process::id()))
}

#[test]
fn streams_and_decodes_every_song() {
    let Some(c) = client() else { return };
    let agent = crate::subsonic::agent(Duration::from_secs(30));
    let mut seen = std::collections::BTreeSet::new();
    for album in c.album_list(AlbumListKind::ByName, 100, 0).unwrap() {
        for song in c.album(&album.id).unwrap().songs {
            let (src, dl) = HttpSource::open(agent.clone(), c.stream_url(&song.id), Some(&dir()), Duration::from_secs(10)).unwrap();
            let mut dec = TrackDecoder::open(Box::new(src), &song.suffix).unwrap_or_else(|e| panic!("{}: {e}", song.title));
            assert_eq!(dec.format.rate, song.sampling_rate, "{}", song.title);
            let mut out = Vec::new();
            let mut frames = 0u64;
            while dec.next(&mut out).unwrap() {
                frames += (out.len() / dec.format.channels) as u64;
                out.clear();
            }
            let secs = frames as f64 / dec.format.rate as f64;
            assert!((secs - song.duration as f64).abs() < 1.1, "{}: decoded {secs:.2} s of {} s", song.title, song.duration);
            assert!(dl.is_done() && dl.progress() >= 1.0);
            seen.insert(format!("{} {}", song.suffix, dec.format.rate));
        }
    }
    eprintln!("decoded: {seen:?}");
}

/// Seeks into a song before it has downloaded, through a range request.
#[test]
fn seeks_ahead_of_the_download() {
    let Some(c) = client() else { return };
    let agent = crate::subsonic::agent(Duration::from_secs(30));
    let found = c.search("Silver Thread", 0, 0, 1).unwrap();
    let Some(song) = found.songs.first() else { return };
    let (src, _dl) = HttpSource::open(agent, c.stream_url(&song.id), Some(&dir()), Duration::from_secs(10)).unwrap();
    let mut dec = TrackDecoder::open(Box::new(src), &song.suffix).unwrap();
    let frame = dec.seek(20.0).unwrap();
    assert_eq!(frame, 20 * dec.format.rate as u64, "lands on the exact sample");
    let mut out = Vec::new();
    assert!(dec.next(&mut out).unwrap());
    assert_eq!(dec.position - (out.len() / 2) as u64, frame);
}

/// The 24-bit FLAC decodes to exactly the samples ffmpeg decodes.
#[test]
fn hi_res_flac_is_bit_exact() {
    let Some(c) = client() else { return };
    let Ok(reference) = std::env::var("TONEARM_TEST_REFERENCE") else { return };
    let agent = crate::subsonic::agent(Duration::from_secs(30));
    let song = c.search("Silver Thread", 0, 0, 1).unwrap().songs.remove(0);
    let (src, _dl) = HttpSource::open(agent, c.stream_url(&song.id), Some(&dir()), Duration::from_secs(10)).unwrap();
    let mut dec = TrackDecoder::open(Box::new(src), "flac").unwrap();
    assert_eq!(dec.format.bits, Some(24));
    let mut ours = Vec::new();
    while dec.next(&mut ours).unwrap() {}
    // ffmpeg -i file -f s32le: 24-bit samples in the top bits of an i32.
    let bytes = std::fs::read(reference).unwrap();
    let theirs: Vec<i32> = bytes.chunks_exact(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 8).collect();
    assert_eq!(ours.len(), theirs.len());
    let mismatches = ours.iter().zip(&theirs).filter(|(a, b)| (**a * 8_388_608.0).round() as i32 != **b).count();
    assert_eq!(mismatches, 0, "every sample identical");
}

/// A queue through the engine on a virtual device at 20× speed: gapless from one song to the
/// next at the same rate, a reopen for a different rate, then the end.
#[test]
fn plays_a_queue_gaplessly() {
    let Some(c) = client() else { return };
    // SAFETY: set before any engine thread reads it; tests in this file don't race on it.
    unsafe { std::env::set_var("TONEARM_VIRTUAL_OUTPUT", "20") };
    let album = |name: &str| {
        let id = c.album_list(AlbumListKind::ByName, 100, 0).unwrap().into_iter().find(|a| a.name == name).unwrap().id;
        c.album(&id).unwrap().songs
    };
    let a = album("Glass Harbor");
    let b = album("Night Market");
    let songs = [a[0].clone(), a[1].clone(), b[0].clone()];
    let req = |i: usize| super::TrackRequest {
        token: i as u64 + 1,
        url: c.stream_url(&songs[i].id),
        fallback_url: None,
        ext: songs[i].suffix.clone(),
        gain: 1.0,
        duration: songs[i].duration as f64,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = super::Engine::new(dir(), move |e| {
        let _ = tx.send((std::time::Instant::now(), e));
    });
    engine.load(req(0), 0.0, true);
    let mut log = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(40);
    let mut rates = Vec::new();
    loop {
        let (at, e) = rx.recv_timeout(deadline - std::time::Instant::now()).expect("the queue plays out in time");
        match &e {
            super::Event::Started { token } => {
                let i = *token as usize;
                engine.preload((i < songs.len()).then(|| req(i)).into_iter().collect());
                std::thread::sleep(Duration::from_millis(50));
                rates.push(engine.status().output_rate);
                log.push((at, e.clone()));
            }
            super::Event::Ended { .. } | super::Event::Failed { .. } => {
                log.push((at, e.clone()));
                break;
            }
            super::Event::Second { .. } => {}
        }
    }
    let events: Vec<_> = log.iter().map(|(_, e)| e.clone()).collect();
    assert_eq!(
        events,
        vec![
            super::Event::Started { token: 1 },
            super::Event::Started { token: 2 },
            super::Event::Started { token: 3 },
            super::Event::Ended { token: 3 }
        ]
    );
    assert_eq!(rates, vec![44_100, 44_100, 96_000], "the device follows each song's rate");
    let gap = log[1].0 - log[0].0;
    let expected = Duration::from_secs_f64(songs[0].duration as f64 / 20.0);
    assert!(gap.abs_diff(expected) < Duration::from_millis(400), "song 1 lasted {gap:?}, expected {expected:?}");
    let st = engine.status();
    assert!(st.underruns <= 1, "no stutter on the 96 kHz song (one partial buffer at its end): {}", st.underruns);
}
