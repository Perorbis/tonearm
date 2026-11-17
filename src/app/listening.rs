//! The History page's side: reading the listening history off the UI thread, playing from it,
//! clearing it.

use super::App;
use crate::i18n::tr;

impl App {
    /// Reads the history for the page (once per visit).
    pub fn load_history(&mut self) {
        if self.history.entries.is_some() {
            return;
        }
        let file = self.history.file();
        if self.sync {
            self.history.entries = Some(crate::history::read(&file));
            return;
        }
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new().name("tonearm-history-read".into()).spawn(move || {
            let list = crate::history::read(&file);
            bus.send(Box::new(move |s: &mut App| {
                if s.route == super::Route::History && s.history.entries.is_none() {
                    s.history.entries = Some(list);
                }
            }));
        });
    }

    /// The plays shown, newest first.
    pub fn history_songs(&self) -> Vec<crate::subsonic::Song> {
        self.history.entries.as_ref().map(|l| l.iter().rev().take(self.history_shown).map(|e| e.song.clone()).collect()).unwrap_or_default()
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.toast(tr("Listening history cleared"));
    }

    pub fn set_history_enabled(&mut self, on: bool) {
        self.settings.history = on;
        self.save_settings();
    }
}
