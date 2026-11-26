//! Updates in the app: when to look, what Settings shows, and the new copy going in as the app
//! quits. Nothing restarts on its own: an update that's ready waits for the quit, or for the
//! Restart the top bar offers.

use rune::Tx;

use super::App;
use crate::i18n::trf;
use crate::update::{self, Blocked, Error, Install, Staged};

/// Seconds after launch before the first look, so it doesn't compete with the library loading.
const FIRST_LOOK: f64 = 10.0;
/// Seconds between looks while the app stays open.
const EVERY: f64 = 6.0 * 3600.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading {
        version: String,
        done: u64,
        total: Option<u64>,
    },
    /// Unpacked beside this copy; it goes in at the quit.
    Ready { version: String },
    /// Newer, but this copy can't replace itself: the release page has it.
    Manual { version: String, page: String, why: Blocked },
    Failed(String),
}

pub struct Updates {
    /// Where to look, in order; none in development builds.
    pub feed: Option<Vec<String>>,
    pub install: Result<Install, Blocked>,
    pub state: UpdateState,
    staged: Option<Staged>,
    /// When the next look is due (app clock); none until the first poll.
    next: Option<f64>,
    busy: bool,
    /// The version last told about, so a later look doesn't say it again.
    told: Option<String>,
}

impl Updates {
    pub fn new() -> Updates {
        let feed = update::feed();
        let install = Install::here();
        if feed.is_some()
            && let Ok(install) = &install
        {
            let install = install.clone();
            let _ = std::thread::Builder::new().name("tonearm-update-clean".into()).spawn(move || install.clean());
        }
        Updates { feed, install, state: UpdateState::Idle, staged: None, next: None, busy: false, told: None }
    }

    pub fn enabled(&self) -> bool {
        self.feed.is_some()
    }

    /// The version waiting for the quit.
    pub fn ready(&self) -> Option<&str> {
        self.staged.as_ref().map(|s| s.version.as_str())
    }
}

/// How a look ended.
enum Found {
    Nothing,
    Manual { version: String, page: String, why: Blocked },
    Staged(Staged),
}

impl App {
    /// From `poll`: looks for an update when one is due.
    pub fn updates_poll(&mut self, now: f64, tx: &mut Tx) {
        let u = &mut self.updates;
        if !u.enabled() || !self.settings.auto_update || u.busy || u.staged.is_some() {
            return;
        }
        let due = *u.next.get_or_insert(now + FIRST_LOOK);
        if now >= due {
            self.check_for_update();
        } else {
            tx.wake_at(due);
        }
    }

    /// Looks for a newer release and, when there is one, downloads it and unpacks it beside this
    /// copy, off the UI thread.
    pub fn check_for_update(&mut self) {
        let Some(feed) = self.updates.feed.clone() else { return };
        if self.updates.busy || self.updates.staged.is_some() {
            return;
        }
        self.updates.busy = true;
        self.updates.next = Some(self.clock + EVERY);
        self.updates.state = UpdateState::Checking;
        let install = self.updates.install.clone();
        let bus = self.bus.clone();
        let work = move || {
            let progress = bus.clone();
            let found = look(&feed, install, move |state| progress.send(Box::new(move |s: &mut App| s.on_update_progress(state))));
            bus.send(Box::new(move |s: &mut App| s.on_update_found(found)));
        };
        if self.sync {
            work();
        } else {
            let _ = std::thread::Builder::new().name("tonearm-update".into()).spawn(work);
        }
    }

    fn on_update_progress(&mut self, state: UpdateState) {
        self.updates.state = state;
        // Only Settings shows the download's progress.
        self.quiet = self.route != super::Route::Settings;
    }

    fn on_update_found(&mut self, found: Result<Found, String>) {
        self.updates.busy = false;
        self.quiet = self.route != super::Route::Settings;
        match found {
            Ok(Found::Nothing) => self.updates.state = UpdateState::UpToDate,
            Ok(Found::Manual { version, page, why }) => {
                if self.updates.told.as_ref() != Some(&version) {
                    self.toast(trf("Tonearm {version} is out", &[("version", &version)]));
                    self.updates.told = Some(version.clone());
                    self.quiet = false;
                }
                self.updates.state = UpdateState::Manual { version, page, why };
            }
            Ok(Found::Staged(staged)) => {
                let version = staged.version.clone();
                self.toast(trf("Tonearm {version} is ready. It installs when you quit.", &[("version", &version)]));
                self.updates.staged = Some(staged);
                self.updates.state = UpdateState::Ready { version };
                self.quiet = false;
            }
            Err(e) => self.updates.state = UpdateState::Failed(e),
        }
    }

    pub fn set_auto_update(&mut self, on: bool) {
        self.settings.auto_update = on;
        self.save_settings();
        // Turned on: look now.
        self.updates.next = on.then_some(self.clock);
    }

    /// Restarts into the update that's ready: the queue is saved first, and the new copy goes in
    /// as the app quits ([`App::install_update`]).
    pub fn restart_to_update(&mut self, tx: &mut Tx) {
        if self.updates.staged.is_some() {
            self.sync_queue_blocking();
            tx.relaunch();
        }
    }

    /// Rune's `on_quit`: puts a downloaded update in place of this copy.
    pub fn install_update(&mut self) {
        if let Some(staged) = self.updates.staged.take()
            && let Err(e) = staged.apply()
        {
            eprintln!("tonearm: couldn't install the update: {e}");
        }
    }
}

/// One look: the newest release, its download, and the new copy unpacked beside this one.
fn look(feed: &[String], install: Result<Install, Blocked>, report: impl Fn(UpdateState)) -> Result<Found, String> {
    let Some(release) = update::check(feed)? else { return Ok(Found::Nothing) };
    // A release without a download for this system.
    let Some(file) = release.file.clone() else { return Ok(Found::Nothing) };
    let manual = |why| Ok(Found::Manual { version: release.version.clone(), page: release.page.clone(), why });
    let install = match install {
        Ok(i) => i,
        Err(why) => return manual(why),
    };
    report(UpdateState::Downloading { version: release.version.clone(), done: 0, total: None });
    let mut step = 0;
    let bytes = update::download(&release, &file, |done, total| {
        // A report every megabyte or so is plenty for a line of text.
        if done >> 20 != step {
            step = done >> 20;
            report(UpdateState::Downloading { version: release.version.clone(), done, total });
        }
    })?;
    match install.stage(&release.version, &bytes) {
        Ok(staged) => Ok(Found::Staged(staged)),
        Err(Error::Blocked(why)) => manual(why),
        Err(Error::Failed(e)) => Err(e),
    }
}
