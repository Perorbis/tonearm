//! Tonearm Sync in the app: connecting in Settings, syncing now and then, and the Statistics page
//! counting every computer. The work itself is `crate::stats_sync`.

use rune::{TextEdit, Tx};

use super::App;
use crate::i18n::tr;
use crate::stats_sync::{self, Device, Report, Target};

/// Seconds after launch before the first sync, so it doesn't compete with the library loading.
const FIRST_SYNC: f64 = 20.0;
/// Seconds between syncs while the app stays open.
const EVERY: f64 = 15.0 * 60.0;
/// Seconds after a song ends before its listen goes out (a few songs go together).
pub const AFTER_LISTEN: f64 = 90.0;

pub struct StatsSync {
    /// The server address and token being typed in Settings.
    pub url: TextEdit,
    pub token: TextEdit,
    pub connecting: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// The last sync that worked, seconds since the epoch.
    pub last: Option<u64>,
    /// The other computers, as the last sync (or the copies here) know them.
    pub others: Vec<Device>,
    /// The Statistics page counts every computer; off, only this one.
    pub everywhere: bool,
    /// When the next sync is due (app clock); none until the first poll.
    next: Option<f64>,
}

impl Default for StatsSync {
    fn default() -> Self {
        StatsSync { url: TextEdit::new(""), token: TextEdit::new("").secure(), connecting: false, busy: false, error: None, last: None, others: Vec::new(), everywhere: true, next: None }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl App {
    /// The Statistics page counts the other computers too.
    pub fn stats_everywhere(&self) -> bool {
        self.settings.stats_sync.on() && self.stats_sync.everywhere && !self.stats_sync.others.is_empty()
    }

    /// Switches the Statistics page between this computer and all of them.
    pub fn set_stats_everywhere(&mut self, on: bool) {
        self.stats_sync.everywhere = on;
        self.load_device_stats();
    }

    /// The account changed: the other computers are this account's, and a sync comes soon.
    pub fn stats_sync_account_changed(&mut self) {
        self.stats_sync.others = if self.settings.stats_sync.on() { stats_sync::cached_devices(&stats_sync::devices_dir(&self.listens.file())) } else { Vec::new() };
        self.stats_sync_soon(FIRST_SYNC);
    }

    /// A sync within `secs`, unless one is due sooner.
    pub fn stats_sync_soon(&mut self, secs: f64) {
        if self.settings.stats_sync.on() {
            let at = self.clock + secs;
            self.stats_sync.next = Some(self.stats_sync.next.map_or(at, |n| n.min(at)));
        }
    }

    /// The Statistics page opened: a sync now, unless the last one was a moment ago.
    pub fn stats_sync_if_stale(&mut self) {
        if self.stats_sync.last.is_none_or(|t| now_secs().saturating_sub(t) > 120) {
            self.stats_sync_soon(0.0);
        }
    }

    /// From `poll`: syncs when a sync is due.
    pub fn stats_sync_poll(&mut self, now: f64, tx: &mut Tx) {
        if !self.settings.stats_sync.on() || self.stats_sync.busy || self.stats_sync.connecting {
            return;
        }
        let due = match self.stats_sync.next {
            Some(due) => due,
            None => {
                // The copies kept here count before the first sync of this run.
                self.stats_sync.others = stats_sync::cached_devices(&stats_sync::devices_dir(&self.listens.file()));
                self.stats_sync.next = Some(now + FIRST_SYNC);
                now + FIRST_SYNC
            }
        };
        if now >= due {
            self.sync_stats_now();
        } else {
            tx.wake_at(due);
        }
    }

    fn sync_target(&self) -> Option<(crate::config::SyncSettings, Target)> {
        let s = &self.settings.stats_sync;
        if !s.on() || s.device.is_empty() {
            return None;
        }
        Some((s.clone(), Target { url: s.url.clone(), token: String::new(), device: s.device.clone(), device_name: s.device_name.clone() }))
    }

    /// Sends this computer's new listens and takes in the others', off the UI thread.
    pub fn sync_stats_now(&mut self) {
        if self.stats_sync.busy || self.settings.server.is_empty() {
            return;
        }
        let Some((settings, mut target)) = self.sync_target() else { return };
        self.stats_sync.busy = true;
        self.stats_sync.next = Some(self.clock + EVERY);
        let (library, file, generation) = (self.settings.tag(), self.listens.file(), self.listens.generation());
        // The log starts from the History when it's new, before it goes out.
        let history = self.listens.history_file();
        self.in_background(
            move || {
                let _ = crate::listens::read(&file, &history);
                target.token = crate::cloud::token(&settings)?;
                // What the account may use, which can change with its plan.
                let me = crate::cloud::me(&target.url, &target.token)?;
                let report = if settings.has(crate::cloud::STATS) || me.features.is_empty() { stats_sync::run(&target, &library, &file, &generation)? } else { Report::default() };
                Ok((library, report, me.features))
            },
            |s: &mut App, r: Result<(String, Report, Vec<String>), String>| {
                if let Ok((_, _, features)) = &r
                    && *features != s.settings.stats_sync.features
                {
                    s.settings.stats_sync.features = features.clone();
                    s.save_settings();
                }
                s.on_stats_synced(r.map(|(l, rep, _)| (l, rep)));
            },
        );
    }

    fn on_stats_synced(&mut self, r: Result<(String, Report), String>) {
        self.stats_sync.busy = false;
        self.quiet = self.route != super::Route::Settings && self.route != super::Route::Stats;
        match r {
            // Another account by now: its own sync comes.
            Ok((library, _)) if library != self.settings.tag() => {}
            Ok((_, report)) => {
                self.stats_sync.error = None;
                self.stats_sync.last = Some(now_secs());
                let changed = report.received > 0 || report.others.len() != self.stats_sync.others.len();
                self.stats_sync.others = report.others;
                if changed && self.route == super::Route::Stats {
                    self.load_device_stats();
                }
            }
            // A log restored from a backup: it goes again as a new generation.
            Err(e) if e == stats_sync::NEEDS_NEW_GENERATION => {
                self.listens.new_generation();
                self.stats_sync_soon(1.0);
            }
            Err(e) => self.stats_sync.error = Some(e),
        }
    }

    /// Connects to the sync server typed in Settings: checks the token, keeps it, then syncs.
    pub fn connect_stats_sync(&mut self) {
        let url = stats_sync::normalize_url(&self.stats_sync.url.text);
        let token = self.stats_sync.token.text.trim().to_string();
        if self.stats_sync.connecting {
            return;
        }
        if url.is_empty() || token.is_empty() {
            self.stats_sync.error = Some(tr("Enter the sync server's address and your token.").into());
            return;
        }
        self.stats_sync.token = TextEdit::new("").secure();
        self.stats_sync.connecting = true;
        self.stats_sync.error = None;
        let mut sync = self.settings.stats_sync.clone();
        self.in_background(
            move || {
                let me = crate::cloud::me(&url, &token)?;
                sync.url = url;
                sync.account = me.account;
                sync.features = me.features;
                if !stats_sync::valid_id(&sync.device) {
                    sync.device = stats_sync::random_id();
                }
                if sync.device_name.is_empty() {
                    sync.device_name = stats_sync::computer_name();
                }
                crate::config::store_sync_token(&mut sync, &token)?;
                crate::cloud::forget_token();
                Ok(sync)
            },
            |s: &mut App, r: Result<crate::config::SyncSettings, String>| {
                s.stats_sync.connecting = false;
                match r {
                    Ok(sync) => {
                        if sync.url != s.settings.stats_sync.url {
                            stats_sync::forget_others(&s.listens.file());
                        }
                        s.settings.stats_sync = sync;
                        s.save_settings();
                        s.stats_sync.url = TextEdit::new("");
                        s.stats_sync.others.clear();
                        s.sync_stats_now();
                    }
                    Err(e) => s.stats_sync.error = Some(e),
                }
            },
        );
    }

    /// Stops syncing on this computer and forgets the other computers' copies here. With
    /// `remove`, the server forgets this computer's listens too (in this library).
    pub fn disconnect_stats_sync(&mut self, remove: bool) {
        let target = self.sync_target();
        let library = self.settings.tag();
        let mut sync = std::mem::take(&mut self.settings.stats_sync);
        // This computer keeps its name for the server, should it connect again.
        self.settings.stats_sync.device = sync.device.clone();
        self.settings.stats_sync.device_name = sync.device_name.clone();
        self.save_settings();
        stats_sync::forget_others(&self.listens.file());
        self.stats_sync = super::stats_sync::StatsSync::default();
        self.cloud_stopped();
        if self.route == super::Route::Stats {
            self.load_device_stats();
        }
        self.in_background(
            move || {
                let mut r = Ok(());
                if remove
                    && let Some((_, mut target)) = target
                    && let Some(token) = crate::config::load_sync_token(&sync)
                {
                    target.token = token;
                    r = stats_sync::forget_device(&target, &library);
                }
                crate::config::forget_sync_token(&mut sync);
                crate::cloud::forget_token();
                r
            },
            move |s: &mut App, r: Result<(), String>| match r {
                Ok(()) if remove => s.toast(tr("This computer's listens were removed from the sync server")),
                Ok(()) => s.toast(tr("Tonearm Sync is off on this computer")),
                Err(e) => s.toast(crate::i18n::trf("Couldn't remove the listens from the sync server: {e}", &[("e", &e)])),
            },
        );
    }
}
