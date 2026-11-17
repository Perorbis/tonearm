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

/// The transcodes the streaming-quality setting offers decode, at about the song's length.
#[test]
fn decodes_server_transcodes() {
    let Some(c) = client() else { return };
    let agent = crate::subsonic::agent(Duration::from_secs(30));
    let song = c.search("Silver Thread", 0, 0, 1).unwrap().songs.remove(0);
    for (format, rate) in [("opus", 96), ("mp3", 128)] {
        let (src, dl) = HttpSource::open(agent.clone(), c.transcode_url(&song.id, format, rate), Some(&dir()), Duration::from_secs(30)).unwrap();
        let mut dec = TrackDecoder::open(Box::new(src), format).unwrap_or_else(|e| panic!("{format}: {e}"));
        let mut out = Vec::new();
        let mut frames = 0u64;
        while dec.next(&mut out).unwrap() {
            frames += (out.len() / dec.format.channels) as u64;
            out.clear();
        }
        let secs = frames as f64 / dec.format.rate as f64;
        assert!((secs - song.duration as f64).abs() < 1.1, "{format}: decoded {secs:.2} s of {} s", song.duration);
        // Far smaller than the 24-bit/96 kHz original.
        assert!(dl.downloaded() < song.size / 4, "{format}: {} bytes of {}", dl.downloaded(), song.size);
        eprintln!("{format} {rate}k: {} of {} bytes, {} Hz, {secs:.2} s", dl.downloaded(), song.size, dec.format.rate);
    }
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
        crossfade: false,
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

/// Crossfading: the next song starts while the current one is still in its last seconds, so
/// the ear crosses over earlier than a gapless join; songs that don't allow it join gaplessly.
#[test]
fn crossfades_between_albums() {
    let Some(c) = client() else { return };
    // SAFETY: as in `plays_a_queue_gaplessly`.
    unsafe { std::env::set_var("TONEARM_VIRTUAL_OUTPUT", "10") };
    let album = |name: &str| {
        let id = c.album_list(AlbumListKind::ByName, 100, 0).unwrap().into_iter().find(|a| a.name == name).unwrap().id;
        c.album(&id).unwrap().songs
    };
    let a = album("Glass Harbor").remove(0);
    let b = album("Night Market").remove(0);
    let gap = |crossfade: bool| {
        let req = |token: u64, s: &crate::subsonic::Song| super::TrackRequest {
            token,
            url: c.stream_url(&s.id),
            fallback_url: None,
            crossfade,
            ext: s.suffix.clone(),
            gain: 1.0,
            duration: s.duration as f64,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let engine = super::Engine::new(dir(), move |e| {
            let _ = tx.send((std::time::Instant::now(), e));
        });
        // One device rate for both (the second resamples), so they can overlap.
        engine.set_match_rate(false);
        engine.set_crossfade(4.0);
        engine.load(req(1, &a), 0.0, true);
        engine.preload(vec![req(2, &b)]);
        // Where the first song was (on the audio clock) when the ear crossed into the second.
        let mut last = 0.0;
        loop {
            let (_, e) = rx.recv_timeout(Duration::from_secs(30)).expect("the second song starts");
            match e {
                super::Event::Second { token: 1, position } => last = position,
                super::Event::Started { token: 2 } => break,
                _ => {}
            }
        }
        engine.stop();
        last
    };
    let joined = gap(false);
    let faded = gap(true);
    eprintln!("the first song had reached {joined:.2} s (gapless) and {faded:.2} s (crossfaded) of {} s", a.duration);
    assert!(joined >= a.duration as f64 - 1.5, "gapless: the whole first song plays: {joined:.2}");
    assert!((joined - faded - 4.0).abs() < 1.5, "crossfade: the second song starts about 4 s before the end: {faded:.2}");
}

/// Plays to an AirPlay receiver given by `TONEARM_TEST_AIRPLAY` ("host:port"; shairport-sync
/// in classic mode works): the song starts, the clock runs at real time, about two seconds
/// behind what's sent, and pausing and seeking carry on from where the speaker was.
#[test]
fn plays_to_airplay() {
    let (Some(c), Ok(target)) = (client(), std::env::var("TONEARM_TEST_AIRPLAY")) else { return };
    let song = c.search("Silver Thread", 0, 0, 1).unwrap().songs.remove(0);
    let req = super::TrackRequest { token: 1, url: c.stream_url(&song.id), fallback_url: None, crossfade: false, ext: song.suffix.clone(), gain: 1.0, duration: song.duration as f64 };
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = super::Engine::new(dir(), move |e| {
        let _ = tx.send((std::time::Instant::now(), e));
    });
    engine.set_device(Some(format!("airplay://{target}/Test")));
    engine.set_gain(0.5);
    engine.load(req, 0.0, true);
    let started = loop {
        let (at, e) = rx.recv_timeout(Duration::from_secs(20)).expect("starts");
        match e {
            super::Event::Started { token: 1 } => break at,
            super::Event::Failed { message, .. } => panic!("{message}"),
            _ => {}
        }
    };
    // Seconds tick in real time once the speaker's two seconds have passed.
    let mut ticks = Vec::new();
    while ticks.len() < 4 {
        let (at, e) = rx.recv_timeout(Duration::from_secs(10)).expect("ticks");
        if let super::Event::Second { position, .. } = e {
            ticks.push((at.duration_since(started).as_secs_f64(), position));
        }
    }
    eprintln!("ticks (wall s, song s): {ticks:?}");
    let st = engine.status();
    assert_eq!(st.output_rate, 44_100);
    assert!(st.device.starts_with("AirPlay"), "{}", st.device);
    let (w0, p0) = ticks[0];
    let (w3, p3) = ticks[3];
    assert!(((w3 - w0) - (p3 - p0)).abs() < 0.5, "real time: {ticks:?}");
    assert!(w0 - p0 > 1.5, "the clock follows what's heard, ~2 s behind: {ticks:?}");
    // Pause: the position stays; resume carries on from it.
    engine.pause();
    std::thread::sleep(Duration::from_millis(1500));
    let paused = engine.status().position;
    std::thread::sleep(Duration::from_millis(1000));
    assert!((engine.status().position - paused).abs() < 0.05, "holds while paused");
    engine.play();
    std::thread::sleep(Duration::from_millis(3500));
    let resumed = engine.status().position;
    assert!(resumed > paused + 0.5 && resumed < paused + 3.0, "resumed from {paused:.2}: now {resumed:.2}");
    engine.seek(20.0);
    std::thread::sleep(Duration::from_millis(3000));
    let after = engine.status().position;
    assert!((20.0..22.5).contains(&after), "after seeking to 20 s: {after:.2}");
    engine.stop();
    drop(engine);
    std::thread::sleep(Duration::from_millis(300));
}
