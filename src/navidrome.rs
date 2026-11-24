//! Navidrome's own API (beside Subsonic), for what only it does: connecting the account to
//! Last.fm and ListenBrainz, which the server then scrobbles to with every play Tonearm reports.
//!
//! It signs in with the password (`POST /auth/login`) for a session token. The password is used
//! for that one request and never kept; the token lives in memory until Tonearm quits, and the
//! server refreshes it with each answer.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::subsonic::{agent, encode};

#[derive(Clone)]
pub struct Native {
    server: String,
    token: Arc<Mutex<String>>,
    agent: ureq::Agent,
}

/// The account's Last.fm connection, as the server sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LastfmLink {
    pub linked: bool,
    /// The server's Last.fm API key; empty when the server isn't set up for Last.fm.
    pub api_key: String,
    /// Proves to the server, when Last.fm sends the browser back, which account to connect.
    pub link_token: String,
}

/// The account's ListenBrainz connection; `None` when the server has ListenBrainz turned off.
pub type ListenBrainzLink = Option<bool>;

/// The answer's JSON, or `null`.
fn read_json(resp: &mut ureq::http::Response<ureq::Body>) -> Value {
    resp.body_mut().with_config().limit(1 << 20).read_to_string().ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Native {
    /// Signs in to the server at `server` (as Tonearm stores it: no trailing slash).
    pub fn sign_in(server: &str, user: &str, password: &str) -> Result<Native, String> {
        let agent = agent(Duration::from_secs(20));
        let login = json!({ "username": user, "password": password }).to_string();
        let mut resp = agent.post(&format!("{server}/auth/login")).header("Content-Type", "application/json").send(login).map_err(err)?;
        let status = resp.status();
        let body = read_json(&mut resp);
        if status == 401 {
            return Err(crate::i18n::tr("Wrong password").into());
        }
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        let token = body.get("token").and_then(Value::as_str).ok_or("The server didn't sign in (is it Navidrome?)")?;
        Ok(Native { server: server.to_string(), token: Arc::new(Mutex::new(token.to_string())), agent })
    }

    fn token(&self) -> String {
        self.token.lock().map(|t| t.clone()).unwrap_or_default()
    }

    /// Sends a request to `/api/…`; the answer's status and JSON (if any).
    fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
        let url = format!("{}/api/{path}", self.server);
        let auth = format!("Bearer {}", self.token());
        let result = match (method, body) {
            ("GET", _) => self.agent.get(&url).header("X-ND-Authorization", &auth).call(),
            ("DELETE", _) => self.agent.delete(&url).header("X-ND-Authorization", &auth).call(),
            (_, Some(b)) => self.agent.put(&url).header("X-ND-Authorization", &auth).header("Content-Type", "application/json").send(b.to_string()),
            (_, None) => self.agent.put(&url).header("X-ND-Authorization", &auth).send_empty(),
        };
        let mut resp = result.map_err(err)?;
        if let Some(fresh) = resp.headers().get("x-nd-authorization").and_then(|v| v.to_str().ok())
            && let Ok(mut t) = self.token.lock()
        {
            *t = fresh.trim_start_matches("Bearer ").to_string();
        }
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(crate::i18n::tr("The server signed Tonearm out: enter your password again.").into());
        }
        Ok((status, read_json(&mut resp)))
    }

    pub fn lastfm(&self) -> Result<LastfmLink, String> {
        let (status, v) = self.request("GET", "lastfm/link", None)?;
        if status == 404 {
            return Ok(LastfmLink::default());
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Ok(LastfmLink { linked: v.get("status").and_then(Value::as_bool).unwrap_or(false), api_key: s("apiKey"), link_token: s("linkToken") })
    }

    /// Where the browser goes to let the server scrobble to Last.fm: Last.fm asks the person,
    /// then sends the browser back to the server with a key for their account.
    pub fn lastfm_auth_url(&self, link: &LastfmLink) -> String {
        let callback = format!("{}/api/lastfm/link/callback?uid={}", self.server, encode(&link.link_token));
        format!("https://www.last.fm/api/auth/?api_key={}&cb={}", encode(&link.api_key), encode(&callback))
    }

    pub fn lastfm_unlink(&self) -> Result<(), String> {
        self.request("DELETE", "lastfm/link", None).map(drop)
    }

    pub fn listenbrainz(&self) -> Result<ListenBrainzLink, String> {
        let (status, v) = self.request("GET", "listenbrainz/link", None)?;
        if status == 404 {
            return Ok(None);
        }
        Ok(Some(v.get("status").and_then(Value::as_bool).unwrap_or(false)))
    }

    /// Connects ListenBrainz with the person's user token; their ListenBrainz name.
    pub fn listenbrainz_link(&self, user_token: &str) -> Result<String, String> {
        let (status, v) = self.request("PUT", "listenbrainz/link", Some(json!({ "token": user_token.trim() })))?;
        if status == 400 {
            return Err(crate::i18n::tr("ListenBrainz didn't accept that token").into());
        }
        if !(200..300).contains(&status) {
            let msg = v.get("error").and_then(Value::as_str).map_or_else(|| format!("HTTP {status}"), str::to_string);
            return Err(msg);
        }
        Ok(v.get("user").and_then(Value::as_str).unwrap_or("").to_string())
    }

    pub fn listenbrainz_unlink(&self) -> Result<(), String> {
        self.request("DELETE", "listenbrainz/link", None).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_lastfm_address() {
        let n = Native { server: "https://music.example.com".into(), token: Arc::default(), agent: agent(Duration::from_secs(1)) };
        let link = LastfmLink { linked: false, api_key: "k1".into(), link_token: "a.b+c".into() };
        assert_eq!(
            n.lastfm_auth_url(&link),
            "https://www.last.fm/api/auth/?api_key=k1&cb=https%3A%2F%2Fmusic.example.com%2Fapi%2Flastfm%2Flink%2Fcallback%3Fuid%3Da.b%252Bc"
        );
    }
}
