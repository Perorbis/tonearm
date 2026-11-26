//! Integrations: Last.fm and ListenBrainz scrobbling (connected through Navidrome, which sends
//! them every play Tonearm reports), and lyrics from LRCLIB.

use rune::TextEdit;

use super::{App, Load};
use crate::i18n::{tr, trf};
use crate::navidrome::{LastfmLink, ListenBrainzLink, Native};

/// How long to wait for Last.fm's page to send the browser back to the server.
const LASTFM_WAIT_SECS: u64 = 180;

pub struct Integrations {
    /// Signed in to Navidrome's own API, for this run only.
    pub native: Option<Native>,
    pub password: TextEdit,
    pub signing_in: bool,
    pub error: Option<String>,
    pub lastfm: Load<LastfmLink>,
    /// Last.fm's page is open in the browser; the server is asked until the link holds.
    pub lastfm_waiting: bool,
    pub listenbrainz: Load<ListenBrainzLink>,
    /// Entering a ListenBrainz token.
    pub lb_token: Option<TextEdit>,
    pub busy: bool,
}

impl Default for Integrations {
    fn default() -> Self {
        Integrations {
            native: None,
            password: TextEdit::new("").secure(),
            signing_in: false,
            error: None,
            lastfm: Load::Idle,
            lastfm_waiting: false,
            listenbrainz: Load::Idle,
            lb_token: None,
            busy: false,
        }
    }
}

/// Asks the server every two seconds until the Last.fm connection holds, or time runs out.
fn wait_for_lastfm(n: &Native) -> Option<LastfmLink> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(LASTFM_WAIT_SECS);
    while std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if let Ok(l) = n.lastfm()
            && l.linked
        {
            return Some(l);
        }
    }
    None
}

impl App {
    /// Runs `work` on a thread of its own (it needs no Subsonic client), then `done` here.
    pub(super) fn in_background<T: Send + 'static>(&mut self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        if self.sync {
            let r = work();
            done(self, r);
            return;
        }
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new().name("tonearm-integrations".into()).spawn(move || {
            let r = work();
            bus.send(Box::new(move |s: &mut App| done(s, r)));
        });
    }

    /// Forgets the Navidrome sign-in (another account, or signing out).
    pub fn reset_integrations(&mut self) {
        self.integrations = Integrations::default();
    }

    /// Signs in to Navidrome with the password typed, then asks what's connected.
    pub fn integrations_sign_in(&mut self) {
        let password = self.integrations.password.text.clone();
        // The field forgets it at once (a secure edit wipes its text when dropped).
        self.integrations.password = TextEdit::new("").secure();
        if password.is_empty() || self.integrations.signing_in {
            return;
        }
        let Some((server, user)) = self.client.as_ref().map(|c| c.account()) else {
            self.integrations.error = Some(tr("Can't reach the server").into());
            return;
        };
        self.integrations.signing_in = true;
        self.integrations.error = None;
        self.in_background(move || Native::sign_in(&server, &user, &password), |s, r| {
            s.integrations.signing_in = false;
            match r {
                Ok(n) => {
                    s.integrations.native = Some(n);
                    s.refresh_links();
                }
                Err(e) => s.integrations.error = Some(e),
            }
        });
    }

    /// Asks the server whether Last.fm and ListenBrainz are connected.
    pub fn refresh_links(&mut self) {
        let Some(n) = self.integrations.native.clone() else { return };
        self.integrations.lastfm = Load::Loading;
        self.integrations.listenbrainz = Load::Loading;
        self.in_background(move || (n.lastfm(), n.listenbrainz()), |s, (lf, lb)| {
            s.integrations.lastfm = lf.map_or_else(Load::Failed, Load::Ready);
            s.integrations.listenbrainz = lb.map_or_else(Load::Failed, Load::Ready);
        });
    }

    /// Opens Last.fm's page, where the person lets the server scrobble for them, then waits for
    /// the server to have the connection.
    pub fn connect_lastfm(&mut self) {
        let Some(n) = self.integrations.native.clone() else { return };
        self.integrations.lastfm_waiting = true;
        self.integrations.error = None;
        let wait = n.clone();
        // A fresh link token (they last minutes), then the browser.
        self.in_background(move || n.lastfm().map(|l| n.lastfm_auth_url(&l)), move |s, r| match r {
            Ok(url) => {
                s.pending_open = Some(url);
                // Always a thread of its own: it waits minutes, even in synchronous test runs.
                let bus = s.bus.clone();
                let _ = std::thread::Builder::new().name("tonearm-lastfm-wait".into()).spawn(move || {
                    let found = wait_for_lastfm(&wait);
                    bus.send(Box::new(move |s: &mut App| {
                        s.integrations.lastfm_waiting = false;
                        match found {
                            Some(l) => {
                                s.integrations.lastfm = Load::Ready(l);
                                s.toast(tr("Last.fm connected: your server scrobbles what you play"));
                            }
                            None => s.integrations.error = Some(tr("Last.fm wasn't connected. Try again, and allow access on Last.fm's page.").into()),
                        }
                    }));
                });
            }
            Err(e) => {
                s.integrations.lastfm_waiting = false;
                s.integrations.error = Some(e);
            }
        });
    }

    pub fn disconnect_lastfm(&mut self) {
        let Some(n) = self.integrations.native.clone() else { return };
        self.integrations.busy = true;
        self.in_background(move || n.lastfm_unlink(), |s, r| {
            s.integrations.busy = false;
            match r {
                Ok(()) => {
                    if let Load::Ready(l) = &mut s.integrations.lastfm {
                        l.linked = false;
                    }
                    s.toast(tr("Last.fm disconnected"));
                }
                Err(e) => s.integrations.error = Some(e),
            }
        });
    }

    pub fn start_listenbrainz_token(&mut self) {
        let mut e = TextEdit::new("").secure();
        e.focused = true;
        self.integrations.lb_token = Some(e);
    }

    pub fn connect_listenbrainz(&mut self) {
        let Some(n) = self.integrations.native.clone() else { return };
        let Some(token) = self.integrations.lb_token.as_ref().map(|e| e.text.trim().to_string()).filter(|t| !t.is_empty()) else { return };
        self.integrations.busy = true;
        self.integrations.error = None;
        self.in_background(move || n.listenbrainz_link(&token), |s, r| {
            s.integrations.busy = false;
            match r {
                Ok(user) => {
                    s.integrations.lb_token = None;
                    s.integrations.listenbrainz = Load::Ready(Some(true));
                    s.toast(if user.is_empty() { tr("ListenBrainz connected").to_string() } else { trf("ListenBrainz connected as {user}", &[("user", &user)]) });
                }
                Err(e) => s.integrations.error = Some(e),
            }
        });
    }

    pub fn disconnect_listenbrainz(&mut self) {
        let Some(n) = self.integrations.native.clone() else { return };
        self.integrations.busy = true;
        self.in_background(move || n.listenbrainz_unlink(), |s, r| {
            s.integrations.busy = false;
            match r {
                Ok(()) => {
                    s.integrations.listenbrainz = Load::Ready(Some(false));
                    s.toast(tr("ListenBrainz disconnected"));
                }
                Err(e) => s.integrations.error = Some(e),
            }
        });
    }

    pub fn set_lrclib(&mut self, on: bool) {
        self.settings.lrclib = on;
        self.save_settings();
        if on {
            // Songs the server had no lyrics for get another look.
            self.lyrics.retain(|_, l| matches!(l, Load::Ready(Some(_))));
            self.lyrics_for_current();
        }
    }
}
