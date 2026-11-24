//! The sidebar as chosen: which pages it shows and in what order, and the folders the playlists
//! are sorted into. Both live in the settings on this computer (folders per account), since the
//! server has neither.

use super::{App, Route};
use crate::config::PlaylistFolder;
use crate::i18n::tr;
use crate::subsonic::Playlist;

/// The pages the sidebar can show: key and English name, in the default order.
pub const PAGES: [(&str, &str); 9] = [
    ("home", "Home"),
    ("albums", "Albums"),
    ("artists", "Artists"),
    ("songs", "Songs"),
    ("genres", "Genres"),
    ("favorites", "Favorites"),
    ("history", "History"),
    ("downloads", "Downloads"),
    ("stats", "Statistics"),
];

/// The key of the playlists section, which can be hidden like a page.
pub const PLAYLISTS: &str = "playlists";

pub fn route(key: &str) -> Route {
    match key {
        "albums" => Route::Albums,
        "artists" => Route::Artists,
        "songs" => Route::Songs,
        "genres" => Route::Genres,
        "favorites" => Route::Favorites,
        "history" => Route::History,
        "downloads" => Route::Downloads,
        "stats" => Route::Stats,
        _ => Route::Home,
    }
}

/// A page's name, in the language in use.
pub fn label(key: &str) -> &'static str {
    PAGES.iter().find(|p| p.0 == key).map_or("", |p| tr(p.1))
}

/// Every page in the order chosen: the ones `order` names first, then any it doesn't.
pub fn ordered(order: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = order.iter().filter_map(|k| PAGES.iter().find(|p| p.0 == k).map(|p| p.0)).collect();
    out.dedup();
    for (k, _) in PAGES {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// What the sidebar lists under PLAYLISTS: each folder with its playlists that still exist, then
/// the playlists in no folder, in the server's order.
pub fn arrange<'a>(folders: &'a [PlaylistFolder], playlists: &'a [Playlist]) -> (Vec<(&'a PlaylistFolder, Vec<&'a Playlist>)>, Vec<&'a Playlist>) {
    let mut placed = std::collections::HashSet::new();
    let groups = folders
        .iter()
        .map(|f| {
            let inside: Vec<&Playlist> = f.playlists.iter().filter_map(|id| playlists.iter().find(|p| &p.id == id)).filter(|p| placed.insert(p.id.as_str())).collect();
            (f, inside)
        })
        .collect();
    let loose = playlists.iter().filter(|p| !placed.contains(p.id.as_str())).collect();
    (groups, loose)
}

impl App {
    /// The pages the sidebar shows, in order.
    pub fn sidebar_pages(&self) -> Vec<&'static str> {
        ordered(&self.settings.sidebar_order).into_iter().filter(|k| self.sidebar_shows(k)).collect()
    }

    pub fn sidebar_shows(&self, key: &str) -> bool {
        !self.settings.sidebar_hidden.iter().any(|k| k == key)
    }

    pub fn set_sidebar_shown(&mut self, key: &str, on: bool) {
        self.settings.sidebar_hidden.retain(|k| k != key);
        if !on {
            self.settings.sidebar_hidden.push(key.to_string());
        }
        self.save_settings();
    }

    /// Moves a page up (`-1`) or down (`1`) the sidebar.
    pub fn move_sidebar_page(&mut self, key: &str, by: i32) {
        let mut order = ordered(&self.settings.sidebar_order);
        let Some(i) = order.iter().position(|k| *k == key) else { return };
        let j = i as i32 + by;
        if j < 0 || j as usize >= order.len() {
            return;
        }
        order.swap(i, j as usize);
        self.settings.sidebar_order = order.into_iter().map(String::from).collect();
        self.save_settings();
    }

    pub fn reset_sidebar(&mut self) {
        self.settings.sidebar_hidden.clear();
        self.settings.sidebar_order.clear();
        self.save_settings();
    }

    /// This account's playlist folders.
    pub fn folders(&self) -> &[PlaylistFolder] {
        self.settings.playlist_folders.get(&self.settings.tag()).map_or(&[], Vec::as_slice)
    }

    fn folders_mut(&mut self) -> &mut Vec<PlaylistFolder> {
        let tag = self.settings.tag();
        self.settings.playlist_folders.entry(tag).or_default()
    }

    pub fn folder_of(&self, playlist: &str) -> Option<&PlaylistFolder> {
        self.folders().iter().find(|f| f.playlists.iter().any(|p| p == playlist))
    }

    /// Makes a folder (holding `playlist`, when given) and starts naming it in the sidebar.
    pub fn new_folder(&mut self, playlist: Option<&str>) -> String {
        let base = tr("New Folder");
        let name = (1..)
            .map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") })
            .find(|n| !self.folders().iter().any(|f| &f.name == n))
            .unwrap_or_default();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let id = format!("f{nanos:x}");
        if let Some(p) = playlist {
            for f in self.folders_mut() {
                f.playlists.retain(|x| x != p);
            }
        }
        let folder = PlaylistFolder { id: id.clone(), name: name.clone(), playlists: playlist.map(|p| vec![p.to_string()]).unwrap_or_default(), collapsed: false };
        self.folders_mut().push(folder);
        self.save_settings();
        let mut edit = rune::TextEdit::new(&name);
        edit.focused = true;
        edit.set_selection(0, edit.text.len());
        self.folder_edit = Some((id.clone(), edit));
        id
    }

    pub fn start_folder_rename(&mut self, id: &str) {
        let Some(f) = self.folders().iter().find(|f| f.id == id) else { return };
        let mut edit = rune::TextEdit::new(&f.name);
        edit.focused = true;
        edit.set_selection(0, edit.text.len());
        self.folder_edit = Some((id.to_string(), edit));
    }

    pub fn commit_folder_rename(&mut self) {
        let Some((id, edit)) = self.folder_edit.take() else { return };
        let name = edit.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(f) = self.folders_mut().iter_mut().find(|f| f.id == id) {
            f.name = name;
        }
        self.save_settings();
    }

    /// Removes a folder; its playlists stay, out of any folder.
    pub fn delete_folder(&mut self, id: &str) {
        self.folders_mut().retain(|f| f.id != id);
        self.save_settings();
    }

    pub fn toggle_folder(&mut self, id: &str) {
        if let Some(f) = self.folders_mut().iter_mut().find(|f| f.id == id) {
            f.collapsed = !f.collapsed;
        }
        self.save_settings();
    }

    /// Puts a playlist in a folder (at its end), or in none.
    pub fn move_to_folder(&mut self, playlist: &str, folder: Option<&str>) {
        let folders = self.folders_mut();
        for f in folders.iter_mut() {
            f.playlists.retain(|p| p != playlist);
        }
        if let Some(f) = folder.and_then(|id| folders.iter_mut().find(|f| f.id == id)) {
            f.playlists.push(playlist.to_string());
            f.collapsed = false;
        }
        self.save_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(id: &str) -> Playlist {
        Playlist { id: id.into(), name: id.into(), ..Default::default() }
    }

    #[test]
    fn orders_pages_and_keeps_new_ones() {
        let order: Vec<String> = ["stats", "home", "nope", "home"].iter().map(|s| s.to_string()).collect();
        let o = ordered(&order);
        assert_eq!(&o[..3], &["stats", "home", "albums"]);
        assert_eq!(o.len(), PAGES.len());
    }

    #[test]
    fn arranges_folders_then_loose_playlists() {
        let folders = vec![
            PlaylistFolder { id: "f1".into(), name: "Moods".into(), playlists: vec!["b".into(), "gone".into(), "a".into()], collapsed: false },
            PlaylistFolder { id: "f2".into(), name: "Again".into(), playlists: vec!["a".into()], collapsed: true },
        ];
        let pls = [pl("a"), pl("b"), pl("c")];
        let (groups, loose) = arrange(&folders, &pls);
        assert_eq!(groups[0].1.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(groups[1].1.is_empty(), "a playlist shows in one folder only");
        assert_eq!(loose.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["c"]);
    }
}
