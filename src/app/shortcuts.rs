//! Keyboard shortcuts: a fixed set of actions, each bound to a key chord the user can change
//! in Settings. Only changes from the defaults are saved, so new defaults reach everyone who
//! kept theirs.

use rune::{Chord, ChordKey, ChordMod, Key, KeyEvent, Tx};

use super::{App, Route};
use crate::i18n::trf;

pub struct Shortcut {
    pub id: &'static str,
    pub label: &'static str,
    /// The chord out of the box ("" for none).
    pub default: &'static str,
}

const fn sc(id: &'static str, label: &'static str, default: &'static str) -> Shortcut {
    Shortcut { id, label, default }
}

pub const SHORTCUTS: &[Shortcut] = &[
    sc("play-pause", "Play / Pause", "space"),
    sc("next", "Next song", "mod+right"),
    sc("previous", "Previous song", "mod+left"),
    sc("seek-forward", "Skip ahead 10 seconds", "right"),
    sc("seek-back", "Skip back 10 seconds", "left"),
    sc("volume-up", "Volume up", "mod+up"),
    sc("volume-down", "Volume down", "mod+down"),
    sc("mute", "Mute", "mod+shift+m"),
    sc("shuffle", "Shuffle on / off", "mod+s"),
    sc("repeat", "Repeat", "mod+shift+r"),
    sc("favorite", "Add the song to Favorites", "mod+shift+h"),
    sc("song-info", "Info about the song that plays", "mod+i"),
    sc("palette", "Quick navigation", "mod+k"),
    sc("search", "Search", "mod+f"),
    sc("now-playing", "Now Playing", "mod+l"),
    sc("lyrics", "Lyrics", "mod+shift+l"),
    sc("queue", "Show / hide the queue", "mod+u"),
    sc("cast", "Cast to a speaker", ""),
    sc("back", "Back", "mod+["),
    sc("forward", "Forward", "mod+]"),
    sc("refresh", "Refresh", "mod+r"),
    sc("history", "History", "mod+y"),
    sc("settings", "Settings", "mod+comma"),
];

/// The chord a key press makes, for recording a new shortcut. Modifier keys alone and keys
/// that can't be bound give `None`.
pub fn chord_of(ev: &KeyEvent, base: Option<char>) -> Option<Chord> {
    let key = match &ev.key {
        Key::Text(t) => {
            let c = base.or_else(|| t.chars().next())?;
            ChordKey::Char(c.to_ascii_lowercase())
        }
        Key::Command(c) => ChordKey::Char(base.unwrap_or(*c).to_ascii_lowercase()),
        Key::Enter => ChordKey::Enter,
        Key::Tab => ChordKey::Tab,
        Key::Backspace => ChordKey::Backspace,
        Key::Delete => ChordKey::Delete,
        Key::Insert => ChordKey::Insert,
        Key::Home => ChordKey::Home,
        Key::End => ChordKey::End,
        Key::PageUp => ChordKey::PageUp,
        Key::PageDown => ChordKey::PageDown,
        Key::Left => ChordKey::Left,
        Key::Right => ChordKey::Right,
        Key::Up => ChordKey::Up,
        Key::Down => ChordKey::Down,
        Key::Function(n) => ChordKey::Function(*n),
        Key::Pause => ChordKey::Pause,
        Key::ScrollLock => ChordKey::ScrollLock,
        _ => return None,
    };
    let m = ev.mods;
    let mut chord = Chord::new(key);
    if m.cmd {
        chord = chord.with(ChordMod::Primary);
    }
    if m.ctrl && cfg!(target_os = "macos") {
        chord = chord.with(ChordMod::Ctrl);
    }
    if m.alt {
        chord = chord.with(ChordMod::Alt);
    }
    if m.shift {
        chord = chord.with(ChordMod::Shift);
    }
    if m.logo && !cfg!(target_os = "macos") {
        chord = chord.with(ChordMod::Super);
    }
    Some(chord)
}

/// A chord that leaves typing alone: it holds ⌘, Ctrl or Alt, or is a key that types nothing.
fn needs_no_focus_check(c: &Chord) -> bool {
    c.has(ChordMod::Primary) || c.has(ChordMod::Ctrl) || c.has(ChordMod::Alt) || c.has(ChordMod::Super) || matches!(c.key(), ChordKey::Function(_))
}

impl App {
    /// The chord bound to `id` now: the user's, or the default.
    pub fn chord_for(&self, id: &str) -> Option<Chord> {
        let text = match self.settings.shortcuts.get(id) {
            Some(t) => t.as_str(),
            None => SHORTCUTS.iter().find(|s| s.id == id)?.default,
        };
        if text.is_empty() { None } else { Chord::parse(text).ok() }
    }

    /// How the shortcut reads on this platform ("⇧⌘L", "Ctrl+Shift+L"), or "" when unset.
    pub fn shortcut_label(&self, id: &str) -> String {
        self.chord_for(id).map(|c| c.label()).unwrap_or_default()
    }

    /// Binds `id` to `chord` (`None` clears it). The action that had the chord before loses it.
    pub fn set_shortcut(&mut self, id: &str, chord: Option<Chord>) {
        if let Some(c) = chord {
            let taken: Vec<&'static str> = SHORTCUTS.iter().filter(|s| s.id != id && self.chord_for(s.id).is_some_and(|o| o.same_keys(&c, rune::KeyPlatform::current()))).map(|s| s.id).collect();
            for other in taken {
                let label = SHORTCUTS.iter().find(|s| s.id == other).map_or("", |s| s.label);
                self.store_shortcut(other, None);
                self.toast(trf("{chord} is no longer “{label}”", &[("chord", &c.label()), ("label", &label)]));
            }
        }
        self.store_shortcut(id, chord);
        self.save_settings();
    }

    fn store_shortcut(&mut self, id: &str, chord: Option<Chord>) {
        let text = chord.map(|c| c.to_string()).unwrap_or_default();
        let default = SHORTCUTS.iter().find(|s| s.id == id).map_or("", |s| s.default);
        let same = Chord::parse(default).ok().zip(chord).is_some_and(|(d, c)| d.same_keys(&c, rune::KeyPlatform::current())) || (default.is_empty() && text.is_empty());
        if same {
            self.settings.shortcuts.remove(id);
        } else {
            self.settings.shortcuts.insert(id.to_string(), text);
        }
    }

    pub fn reset_shortcuts(&mut self) {
        self.settings.shortcuts.clear();
        self.save_settings();
    }

    /// The key went to the shortcut being recorded: binds it (Escape cancels, Backspace
    /// clears). True when a recording took it.
    pub fn record_shortcut(&mut self, ev: &KeyEvent, tx: &Tx) -> bool {
        let Some(id) = self.recording_shortcut else { return false };
        match ev.key {
            Key::Escape => self.recording_shortcut = None,
            Key::Backspace | Key::Delete if ev.mods == Default::default() => {
                self.recording_shortcut = None;
                self.set_shortcut(id, None);
            }
            _ => {
                if let Some(c) = chord_of(ev, tx.key_base()) {
                    self.recording_shortcut = None;
                    self.set_shortcut(id, Some(c));
                }
            }
        }
        true
    }

    /// Runs the action whose shortcut `ev` is; false when none is.
    pub fn run_shortcut(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let typing = tx.focused().is_some();
        let hit = SHORTCUTS.iter().map(|s| s.id).find(|id| self.chord_for(id).is_some_and(|c| (!typing || needs_no_focus_check(&c)) && c.matches_tx(ev, tx)));
        let Some(id) = hit else { return false };
        self.shortcut_action(id, tx);
        true
    }

    pub fn shortcut_action(&mut self, id: &str, tx: &mut Tx) {
        match id {
            "play-pause" => self.toggle_play(),
            "next" => self.next(),
            "previous" => self.previous(),
            "seek-forward" => self.seek_to(self.player.position + 10.0),
            "seek-back" => self.seek_to(self.player.position - 10.0),
            "volume-up" => self.set_volume(self.player.volume + 0.06, true),
            "volume-down" => self.set_volume(self.player.volume - 0.06, true),
            "mute" => self.toggle_mute(),
            "shuffle" => self.toggle_shuffle(),
            "repeat" => self.cycle_repeat(),
            "favorite" => {
                if let Some(song) = self.queue.current_item().map(|i| i.song.clone()) {
                    let starred = self.is_starred(&song.id, song.is_starred());
                    self.toggle_star(crate::subsonic::StarKind::Song, &song.id, starred);
                    let msg = if starred {
                        trf("Removed {title} from Favorites", &[("title", &song.title)])
                    } else {
                        trf("Added {title} to Favorites", &[("title", &song.title)])
                    };
                    self.toast(msg);
                }
            }
            "song-info" => match self.dialog {
                Some(super::dialogs::Dialog::SongInfo(_)) => self.close_dialog(),
                _ => self.show_current_song_info(),
            },
            "palette" => {
                if self.palette.is_some() {
                    self.close_palette();
                } else {
                    self.open_palette();
                    tx.focus("palette-input", true);
                }
            }
            "search" => tx.focus("search", true),
            "now-playing" => self.now_playing = !self.now_playing,
            "lyrics" => {
                let open = self.now_playing && self.show_lyrics;
                self.now_playing = !open;
                self.show_lyrics = !open;
                if let Some(id) = self.queue.current_item().map(|i| i.song.id.clone()).filter(|_| !open) {
                    self.load_lyrics(&id);
                }
            }
            "queue" => {
                self.show_queue = !self.show_queue;
                self.settings.show_queue = self.show_queue;
                self.save_settings();
            }
            "cast" => self.open_cast_menu(tx),
            "back" => self.go_back(),
            "forward" => self.go_forward(),
            "refresh" => self.refresh(),
            "history" => self.navigate(Route::History),
            "settings" => self.navigate(Route::Settings),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse() {
        for s in SHORTCUTS {
            assert!(s.default.is_empty() || Chord::parse(s.default).is_ok(), "{}", s.default);
        }
    }

    #[test]
    fn records_a_chord() {
        let ev = KeyEvent { key: Key::Command('j'), mods: rune::Mods { cmd: true, shift: true, ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Default::default() } };
        let c = chord_of(&ev, None).unwrap();
        assert!(c.matches(&ev));
        assert_eq!(c.to_string(), "mod+shift+j");
    }
}
