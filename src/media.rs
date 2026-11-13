//! The system's media controls: the keyboard's play/pause/next keys, Control Center's Now
//! Playing on macOS and the media overlay on Windows. Elsewhere this does nothing.
#![cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCmd {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    SeekTo(f64),
    SeekBy(f64),
}

pub struct NowPlaying<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub cover: Option<std::path::PathBuf>,
    pub duration: f64,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod imp {
    use super::*;
    use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
    use std::time::Duration;

    pub struct Media {
        controls: MediaControls,
        last: Option<(String, String, Option<std::path::PathBuf>)>,
    }

    impl Media {
        pub fn new(hwnd: Option<*mut std::ffi::c_void>, send: impl Fn(MediaCmd) + Send + 'static) -> Option<Media> {
            let config = PlatformConfig { display_name: "Tonearm", dbus_name: "tonearm", hwnd };
            let mut controls = MediaControls::new(config).ok()?;
            controls
                .attach(move |e| {
                    let cmd = match e {
                        MediaControlEvent::Play => MediaCmd::Play,
                        MediaControlEvent::Pause => MediaCmd::Pause,
                        MediaControlEvent::Toggle => MediaCmd::Toggle,
                        MediaControlEvent::Next => MediaCmd::Next,
                        MediaControlEvent::Previous => MediaCmd::Previous,
                        MediaControlEvent::Stop => MediaCmd::Stop,
                        MediaControlEvent::SetPosition(MediaPosition(p)) => MediaCmd::SeekTo(p.as_secs_f64()),
                        MediaControlEvent::SeekBy(SeekDirection::Forward, d) => MediaCmd::SeekBy(d.as_secs_f64()),
                        MediaControlEvent::SeekBy(SeekDirection::Backward, d) => MediaCmd::SeekBy(-d.as_secs_f64()),
                        MediaControlEvent::Seek(SeekDirection::Forward) => MediaCmd::SeekBy(10.0),
                        MediaControlEvent::Seek(SeekDirection::Backward) => MediaCmd::SeekBy(-10.0),
                        _ => return,
                    };
                    send(cmd);
                })
                .ok()?;
            Some(Media { controls, last: None })
        }

        pub fn set_now_playing(&mut self, np: &NowPlaying) {
            let key = (np.title.to_string(), np.artist.to_string(), np.cover.clone());
            if self.last.as_ref() == Some(&key) {
                return;
            }
            let url = np.cover.as_ref().map(|p| format!("file://{}", p.display()));
            let _ = self.controls.set_metadata(MediaMetadata {
                title: Some(np.title),
                artist: Some(np.artist),
                album: Some(np.album),
                cover_url: url.as_deref(),
                duration: (np.duration > 0.0).then(|| Duration::from_secs_f64(np.duration)),
            });
            self.last = Some(key);
        }

        pub fn set_playback(&mut self, playing: Option<bool>, position: f64) {
            let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
            let _ = self.controls.set_playback(match playing {
                None => MediaPlayback::Stopped,
                Some(true) => MediaPlayback::Playing { progress },
                Some(false) => MediaPlayback::Paused { progress },
            });
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use super::*;

    pub struct Media;

    impl Media {
        pub fn new(_hwnd: Option<*mut std::ffi::c_void>, _send: impl Fn(MediaCmd) + Send + 'static) -> Option<Media> {
            None
        }
        pub fn set_now_playing(&mut self, _np: &NowPlaying) {}
        pub fn set_playback(&mut self, _playing: Option<bool>, _position: f64) {}
    }
}

pub use imp::Media;
