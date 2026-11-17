//! The headphone EQ from the app's side: presets from AutoEq (searched online, fetched when
//! picked), built-in ones, and files in AutoEq's ParametricEQ format.

use rune::TextEdit;

use super::{App, Load};
use crate::config::EqSettings;
use crate::i18n::{tr, trf};

const AUTOEQ: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";

/// One headphone measurement in AutoEq's index.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Who measured it ("oratory1990", "crinacle on GRAS 43AG-7").
    pub source: String,
    /// The folder under `results`, URL-encoded as the index has it.
    pub path: String,
}

/// Reads AutoEq's INDEX.md: `- [Name](./source/rig/Name%20Encoded) by source on rig`.
pub fn parse_index(md: &str) -> Vec<Profile> {
    md.lines()
        .filter_map(|l| {
            let l = l.strip_prefix("- [")?;
            let (name, rest) = l.split_once("](./")?;
            // Names hold parentheses too ("(ANC On)"): the link ends at the last one before "by".
            let end = rest.rfind(") by ").or_else(|| rest.rfind(')'))?;
            let (path, rest) = (&rest[..end], &rest[end + 1..]);
            let source = rest.trim().strip_prefix("by ").unwrap_or("").to_string();
            Some(Profile { name: name.to_string(), source, path: path.to_string() })
        })
        .collect()
}

pub struct EqBrowser {
    pub query: TextEdit,
    pub index: Load<Vec<Profile>>,
}

impl App {
    /// Opens the EQ page, fetching AutoEq's list the first time (about 850 KB, kept while the
    /// page shows).
    pub fn open_eq(&mut self) {
        self.navigate(super::Route::Equalizer);
        self.ensure_eq_browser();
    }

    pub fn ensure_eq_browser(&mut self) {
        if self.eq_browser.is_none() {
            self.eq_browser = Some(EqBrowser { query: TextEdit::new(""), index: Load::Loading });
            let bus = self.bus.clone();
            std::thread::spawn(move || {
                let agent = crate::subsonic::agent(std::time::Duration::from_secs(30));
                let r = agent
                    .get(&format!("{AUTOEQ}/INDEX.md"))
                    .call()
                    .map_err(|e| e.to_string())
                    .and_then(|mut resp| resp.body_mut().with_config().limit(8 << 20).read_to_string().map_err(|e| e.to_string()))
                    .map(|md| parse_index(&md));
                bus.send(Box::new(move |s: &mut App| {
                    if let Some(b) = &mut s.eq_browser {
                        b.index = match r {
                            Ok(v) if !v.is_empty() => Load::Ready(v),
                            Ok(_) => Load::Failed(tr("AutoEq's list came back empty").into()),
                            Err(e) => Load::Failed(e),
                        };
                    }
                }));
            });
        }
    }

    /// The measurements matching what's typed, best first.
    pub fn eq_matches(&self) -> Vec<Profile> {
        let Some(b) = &self.eq_browser else { return Vec::new() };
        let Load::Ready(all) = &b.index else { return Vec::new() };
        let words: Vec<String> = b.query.text.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        all.iter().filter(|p| { let n = p.name.to_lowercase(); words.iter().all(|w| n.contains(w.as_str())) }).take(40).cloned().collect()
    }

    pub fn set_eq(&mut self, eq: EqSettings) {
        self.engine.set_eq(eq.clone());
        self.settings.eq = eq;
        self.save_settings();
    }

    pub fn toggle_eq(&mut self) {
        let mut eq = self.settings.eq.clone();
        eq.enabled = !eq.enabled;
        self.set_eq(eq);
    }

    /// Fetches a measurement's parametric preset and turns it on.
    pub fn pick_profile(&mut self, p: Profile) {
        let file = p.path.rsplit('/').next().unwrap_or_default().to_string();
        let url = format!("{AUTOEQ}/{}/{file}%20ParametricEQ.txt", p.path);
        let name = p.name.clone();
        self.toast(trf("Loading the EQ for {name}…", &[("name", &name)]));
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let agent = crate::subsonic::agent(std::time::Duration::from_secs(30));
            let r = agent.get(&url).call().map_err(|e| e.to_string()).and_then(|mut resp| {
                if !resp.status().is_success() {
                    return Err(format!("HTTP {}", resp.status()));
                }
                resp.body_mut().read_to_string().map_err(|e| e.to_string())
            });
            bus.send(Box::new(move |s: &mut App| match r.ok().and_then(|t| crate::audio::eq::parse_parametric(&t, &name)) {
                Some(eq) => {
                    s.set_eq(eq);
                    s.toast(trf("Headphone EQ: {name}", &[("name", &name)]));
                }
                None => s.toast(trf("Couldn't load the EQ for {name}", &[("name", &name)])),
            }));
        });
    }

    /// Reads a ParametricEQ.txt the listener picked.
    pub fn import_eq(&mut self, path: &std::path::Path) {
        let name = path.file_stem().map(|n| n.to_string_lossy().trim_end_matches(" ParametricEQ").to_string()).unwrap_or_default();
        match std::fs::read_to_string(path).ok().and_then(|t| crate::audio::eq::parse_parametric(&t, &name)) {
            Some(eq) => {
                self.set_eq(eq);
                self.toast(trf("Headphone EQ: {name}", &[("name", &name)]));
            }
            None => self.toast(tr("That file has no parametric EQ in it (AutoEq's ParametricEQ.txt format)")),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_index() {
        let md = "# Index\n\n- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990\n- [1MORE Aero (ANC On)](./HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On)) by HypetheSonics on GRAS RA0045\n";
        let v = super::parse_index(md);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].name, "Sennheiser HD 600");
        assert_eq!(v[0].path, "oratory1990/over-ear/Sennheiser%20HD%20600");
        assert_eq!(v[0].source, "oratory1990");
        assert_eq!(v[1].path, "HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On)");
        assert_eq!(v[1].source, "HypetheSonics on GRAS RA0045");
    }
}
