//! Tonearm Sync's premium features in the app: settings that follow you, and recaps. Remote
//! control is `remote.rs`, listening together `together.rs`; the calls are `crate::cloud`.

use rune::{TextEdit, Tx};

use super::{App, Load};
use crate::cloud::{self, Recap, RecapSettings};
use crate::i18n::{tr, trf};

/// Seconds after a setting changes before it goes out (a few changes go together).
const AFTER_CHANGE: f64 = 8.0;
/// Seconds after launch before the settings first sync.
const FIRST: f64 = 6.0;
/// Seconds between settings syncs while the app stays open, to take in changes made elsewhere.
const EVERY: f64 = 10.0 * 60.0;

pub struct Cloud {
    pub settings_busy: bool,
    pub settings_error: Option<String>,
    settings_next: Option<f64>,
    pub recap_settings: Load<RecapSettings>,
    /// The address recaps go to, being typed.
    pub recap_email: TextEdit,
    pub recaps: Load<Vec<Recap>>,
    pub remote: Option<super::remote::Link>,
    pub together: Option<super::together::Together>,
    /// A session's code, being typed.
    pub together_code: TextEdit,
    pub together_busy: bool,
    pub together_error: Option<String>,
}

impl Default for Cloud {
    fn default() -> Self {
        Cloud {
            settings_busy: false,
            settings_error: None,
            settings_next: None,
            recap_settings: Load::Idle,
            recap_email: TextEdit::new(""),
            recaps: Load::Idle,
            remote: None,
            together: None,
            together_code: TextEdit::new(""),
            together_busy: false,
            together_error: None,
        }
    }
}

impl App {
    /// Has the Tonearm Sync account `feature`?
    pub fn has_feature(&self, feature: &str) -> bool {
        self.settings.stats_sync.has(feature)
    }

    /// From `poll`: the settings sync when it's due, and what remote control and listening
    /// together send.
    pub fn cloud_poll(&mut self, now: f64, tx: &mut Tx) {
        self.remote_poll(now, tx);
        self.together_poll(now, tx);
        let on = self.has_feature(cloud::SETTINGS) && self.settings.stats_sync.settings;
        if self.settings_changed.take() && on {
            let at = now + AFTER_CHANGE;
            self.cloud.settings_next = Some(self.cloud.settings_next.map_or(at, |n| n.min(at)));
        }
        if !on || self.cloud.settings_busy {
            return;
        }
        let due = *self.cloud.settings_next.get_or_insert(now + FIRST);
        if now >= due {
            self.sync_settings_now();
        } else {
            tx.wake_at(due);
        }
    }

    /// Sends the settings changed here and takes in those changed elsewhere, off the UI thread.
    pub fn sync_settings_now(&mut self) {
        if self.cloud.settings_busy {
            return;
        }
        self.cloud.settings_busy = true;
        self.cloud.settings_next = Some(self.clock + EVERY);
        let sync = self.settings.stats_sync.clone();
        let local = cloud::extract(&self.settings);
        let file = cloud::state_file(&self.config_dir);
        self.in_background(
            move || {
                let api = cloud::api(&sync)?;
                let mut state = cloud::load_state(&file);
                let take = cloud::sync_settings(&api, &sync.device, &sync.url, &local, &mut state, cloud::now_ms())?;
                cloud::save_state(&file, &state);
                Ok(take)
            },
            |s: &mut App, r: Result<std::collections::BTreeMap<String, serde_json::Value>, String>| {
                s.cloud.settings_busy = false;
                s.quiet = s.route != super::Route::Settings;
                match r {
                    Ok(take) => {
                        s.cloud.settings_error = None;
                        s.take_synced_settings(&take);
                    }
                    Err(e) => s.cloud.settings_error = Some(e),
                }
            },
        );
    }

    /// Settings from your other computers take effect here.
    fn take_synced_settings(&mut self, take: &std::collections::BTreeMap<String, serde_json::Value>) {
        let before = self.settings.clone();
        if !cloud::apply(&mut self.settings, take) {
            return;
        }
        if self.settings.language != before.language {
            crate::i18n::set_language(&self.settings.language);
        }
        if self.settings.crossfade != before.crossfade {
            self.engine.set_crossfade(f64::from(self.settings.crossfade));
        }
        if self.settings.eq != before.eq {
            self.engine.set_eq(self.settings.eq.clone());
        }
        // Saved without counting as a change here, so it doesn't go straight back out.
        self.saver.save(&self.settings);
        self.quiet = false;
    }

    pub fn set_settings_sync(&mut self, on: bool) {
        self.settings.stats_sync.settings = on;
        self.save_settings();
        if on {
            self.cloud.settings_next = Some(self.clock);
        }
    }

    /// Settings or Statistics opened: the recap settings and the recaps, when the account has them.
    pub fn load_recaps(&mut self) {
        if !self.has_feature(cloud::RECAPS) || matches!(self.cloud.recaps, Load::Loading) {
            return;
        }
        if !matches!(self.cloud.recaps, Load::Ready(_)) {
            self.cloud.recaps = Load::Loading;
        }
        let sync = self.settings.stats_sync.clone();
        let library = self.settings.tag();
        self.in_background(
            move || {
                let api = cloud::api(&sync)?;
                Ok((cloud::recap_settings(&api)?, cloud::recaps(&api, &library)?))
            },
            |s: &mut App, r: Result<(RecapSettings, Vec<Recap>), String>| match r {
                Ok((settings, list)) => {
                    s.cloud.recap_email = TextEdit::new(settings.email.as_deref().unwrap_or(""));
                    s.cloud.recap_settings = Load::Ready(settings);
                    s.cloud.recaps = Load::Ready(list);
                }
                Err(e) => {
                    s.cloud.recap_settings = Load::Failed(e.clone());
                    s.cloud.recaps = Load::Failed(e);
                }
            },
        );
    }

    /// Changes which recaps the server writes, and where they're emailed.
    pub fn change_recaps(&mut self, change: impl FnOnce(&mut RecapSettings)) {
        let Load::Ready(current) = &self.cloud.recap_settings else { return };
        let mut next = current.clone();
        change(&mut next);
        // Weeks and months begin at midnight here.
        next.utc_offset_minutes = (crate::history::local_offset() / 60) as i32;
        let email = self.cloud.recap_email.text.trim().to_string();
        next.email = (!email.is_empty()).then_some(email);
        self.cloud.recap_settings = Load::Ready(next.clone());
        let sync = self.settings.stats_sync.clone();
        self.in_background(
            move || cloud::set_recap_settings(&cloud::api(&sync)?, &next),
            |s: &mut App, r: Result<RecapSettings, String>| match r {
                Ok(stored) => s.cloud.recap_settings = Load::Ready(stored),
                Err(e) => s.toast(trf("Couldn't change the recaps: {e}", &[("e", &e)])),
            },
        );
    }

    /// Opens a recap on the web.
    pub fn open_recap(&mut self, id: &str) {
        self.pending_open = Some(format!("{}/recaps/{id}", crate::stats_sync::normalize_url(&self.settings.stats_sync.url)));
    }

    /// Makes a public link to a recap and copies it.
    pub fn share_recap(&mut self, id: &str) {
        let sync = self.settings.stats_sync.clone();
        let id = id.to_string();
        self.in_background(
            move || cloud::share_recap(&cloud::api(&sync)?, &id),
            |s: &mut App, r: Result<String, String>| match r {
                Ok(url) => {
                    s.pending_copy = Some(url);
                    s.toast(tr("Link to the recap copied"));
                }
                Err(e) => s.toast(trf("Couldn't share the recap: {e}", &[("e", &e)])),
            },
        );
    }

    /// Tonearm Sync was turned off: what runs for it stops.
    pub fn cloud_stopped(&mut self) {
        self.stop_remote();
        self.leave_together();
        self.cloud = Cloud::default();
    }
}
