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
/// The add-ons' group in the sidebar, as `sidebar_hidden` names it; one add-on is
/// [`addon_key`].
pub const ADDONS: &str = "addons";

/// One add-on's entry in the sidebar, as `sidebar_hidden` names it.
pub fn addon_key(id: &str) -> String {
    format!("addon:{id}")
}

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

/// A folder in the sidebar with what's in it: its folders first, then its playlists.
pub struct Node<'a> {
    pub folder: &'a PlaylistFolder,
    pub folders: Vec<Node<'a>>,
    pub playlists: Vec<&'a Playlist>,
}

impl Node<'_> {
    /// The playlists in it and in its folders.
    pub fn count(&self) -> usize {
        self.playlists.len() + self.folders.iter().map(Node::count).sum::<usize>()
    }
}

/// The folder `f` is in, when that folder exists and no loop of parents leads back past it
/// (settings edited by hand); otherwise `f` is at the top level.
pub fn parent_of<'a>(folders: &'a [PlaylistFolder], f: &PlaylistFolder) -> Option<&'a str> {
    let first = folders.iter().find(|x| Some(x.id.as_str()) == f.parent.as_deref())?;
    let mut seen = vec![f.id.as_str()];
    let mut at = Some(first.id.as_str());
    while let Some(cur) = at {
        if seen.contains(&cur) {
            return None;
        }
        seen.push(cur);
        at = folders.iter().find(|x| x.id == cur).and_then(|x| x.parent.as_deref());
    }
    Some(&first.id)
}

/// Whether folder `id` is `ancestor` or inside it, at any depth.
pub fn is_within(folders: &[PlaylistFolder], id: &str, ancestor: &str) -> bool {
    let mut at = Some(id);
    while let Some(cur) = at {
        if cur == ancestor {
            return true;
        }
        at = folders.iter().find(|f| f.id == cur).and_then(|f| parent_of(folders, f));
    }
    false
}

/// What the sidebar lists under PLAYLISTS: the top-level folders, each with its folders and
/// playlists that still exist, then the playlists in no folder, in the server's order. A
/// playlist shows in one folder only (the first that has it).
pub fn arrange<'a>(folders: &'a [PlaylistFolder], playlists: &'a [Playlist]) -> (Vec<Node<'a>>, Vec<&'a Playlist>) {
    let mut placed = std::collections::HashSet::new();
    let mut inside: Vec<Vec<&Playlist>> = folders
        .iter()
        .map(|f| f.playlists.iter().filter_map(|id| playlists.iter().find(|p| &p.id == id)).filter(|p| placed.insert(p.id.as_str())).collect())
        .collect();
    let parents: Vec<Option<&str>> = folders.iter().map(|f| parent_of(folders, f)).collect();
    fn build<'a>(i: usize, folders: &'a [PlaylistFolder], parents: &[Option<&str>], inside: &mut Vec<Vec<&'a Playlist>>) -> Node<'a> {
        let id = folders[i].id.as_str();
        let kids = (0..folders.len()).filter(|&j| parents[j] == Some(id)).collect::<Vec<_>>();
        Node { folder: &folders[i], folders: kids.into_iter().map(|j| build(j, folders, parents, inside)).collect(), playlists: std::mem::take(&mut inside[i]) }
    }
    let roots = (0..folders.len()).filter(|&i| parents[i].is_none()).collect::<Vec<_>>();
    let tree = roots.into_iter().map(|i| build(i, folders, &parents, &mut inside)).collect();
    let loose = playlists.iter().filter(|p| !placed.contains(p.id.as_str())).collect();
    (tree, loose)
}

/// Every folder in sidebar order with its depth, for menus.
pub fn flatten<'a>(nodes: &[Node<'a>], depth: usize, out: &mut Vec<(&'a PlaylistFolder, usize)>) {
    for n in nodes {
        out.push((n.folder, depth));
        flatten(&n.folders, depth + 1, out);
    }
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

    /// The folder a folder is in.
    pub fn folder_parent(&self, id: &str) -> Option<&str> {
        let folders = self.folders();
        folders.iter().find(|f| f.id == id).and_then(|f| parent_of(folders, f))
    }

    /// A folder's name with the folders it's in ("Moods › Calm"), for menus.
    pub fn folder_path(&self, id: &str) -> String {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(cur) = at {
            let Some(f) = self.folders().iter().find(|f| f.id == cur) else { break };
            names.push(f.name.as_str());
            at = self.folder_parent(cur);
        }
        names.reverse();
        names.join(" › ")
    }

    /// Every folder in sidebar order, as `(id, path)`, leaving out `except` and what's in it.
    pub fn folder_choices(&self, except: Option<&str>) -> Vec<(String, String)> {
        let (tree, _) = arrange(self.folders(), &[]);
        let mut flat = Vec::new();
        flatten(&tree, 0, &mut flat);
        flat.into_iter()
            .filter(|(f, _)| except.is_none_or(|x| !is_within(self.folders(), &f.id, x)))
            .map(|(f, _)| (f.id.clone(), self.folder_path(&f.id)))
            .collect()
    }

    /// Makes a folder (holding `playlist`, when given, and then where that playlist was;
    /// otherwise in `parent`) and starts naming it in the sidebar.
    pub fn new_folder(&mut self, playlist: Option<&str>, parent: Option<&str>) -> String {
        let parent = match playlist {
            Some(p) => self.folder_of(p).map(|f| f.id.clone()),
            None => parent.map(str::to_string),
        };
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
        if let Some(f) = parent.as_deref().and_then(|pid| self.folders_mut().iter_mut().find(|f| f.id == pid)) {
            f.collapsed = false;
        }
        let folder = PlaylistFolder { id: id.clone(), name: name.clone(), playlists: playlist.map(|p| vec![p.to_string()]).unwrap_or_default(), collapsed: false, parent };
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

    /// Removes a folder; its playlists and folders move up to the folder it was in (or out of
    /// any folder).
    pub fn delete_folder(&mut self, id: &str) {
        let parent = self.folder_parent(id).map(str::to_string);
        let folders = self.folders_mut();
        let Some(i) = folders.iter().position(|f| f.id == id) else { return };
        let gone = folders.remove(i);
        for f in folders.iter_mut() {
            if f.parent.as_deref() == Some(id) {
                f.parent = parent.clone();
            }
        }
        if let Some(up) = parent.and_then(|pid| folders.iter_mut().find(|f| f.id == pid)) {
            for p in gone.playlists {
                if !up.playlists.contains(&p) {
                    up.playlists.push(p);
                }
            }
        }
        self.save_settings();
    }

    /// Puts a folder in another (after the folders already there), or at the top level. Not
    /// into itself or a folder inside it.
    pub fn move_folder(&mut self, id: &str, into: Option<&str>) -> bool {
        if into.is_some_and(|to| is_within(self.folders(), to, id)) {
            return false;
        }
        let folders = self.folders_mut();
        let Some(i) = folders.iter().position(|f| f.id == id) else { return false };
        let mut f = folders.remove(i);
        f.parent = into.map(str::to_string);
        folders.push(f);
        if let Some(to) = into.and_then(|to| folders.iter_mut().find(|f| f.id == to)) {
            to.collapsed = false;
        }
        self.save_settings();
        true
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

    fn folder(id: &str, parent: Option<&str>, playlists: &[&str]) -> PlaylistFolder {
        PlaylistFolder { id: id.into(), name: id.into(), playlists: playlists.iter().map(|p| p.to_string()).collect(), collapsed: false, parent: parent.map(String::from) }
    }

    fn ids(pls: &[&Playlist]) -> Vec<String> {
        pls.iter().map(|p| p.id.clone()).collect()
    }

    #[test]
    fn arranges_folders_then_loose_playlists() {
        let folders = vec![folder("f1", None, &["b", "gone", "a"]), folder("f2", None, &["a"])];
        let pls = [pl("a"), pl("b"), pl("c")];
        let (tree, loose) = arrange(&folders, &pls);
        assert_eq!(ids(&tree[0].playlists), ["b", "a"]);
        assert!(tree[1].playlists.is_empty(), "a playlist shows in one folder only");
        assert_eq!(ids(&loose), ["c"]);
    }

    #[test]
    fn nests_folders_in_folders() {
        let folders = vec![folder("inner", Some("outer"), &["a"]), folder("outer", None, &["b"]), folder("deep", Some("inner"), &["c"])];
        let pls = [pl("a"), pl("b"), pl("c"), pl("d")];
        let (tree, loose) = arrange(&folders, &pls);
        assert_eq!(tree.len(), 1);
        let outer = &tree[0];
        assert_eq!(outer.folder.id, "outer");
        assert_eq!(outer.folders[0].folder.id, "inner");
        assert_eq!(outer.folders[0].folders[0].folder.id, "deep");
        assert_eq!(outer.count(), 3);
        assert_eq!(ids(&loose), ["d"]);
        assert!(is_within(&folders, "deep", "outer"));
        assert!(!is_within(&folders, "outer", "deep"));
    }

    #[test]
    fn a_missing_or_looping_parent_puts_a_folder_at_the_top() {
        let folders = vec![folder("a", Some("b"), &[]), folder("b", Some("a"), &[]), folder("c", Some("nowhere"), &[]), folder("d", Some("c"), &[])];
        let (tree, _) = arrange(&folders, &[]);
        let top: Vec<&str> = tree.iter().map(|n| n.folder.id.as_str()).collect();
        assert_eq!(top, ["a", "b", "c"]);
        assert_eq!(tree[2].folders[0].folder.id, "d");
        let mut flat = Vec::new();
        flatten(&tree, 0, &mut flat);
        assert_eq!(flat.len(), folders.len(), "every folder shows once");
    }

    #[test]
    fn folders_written_before_nesting_still_load() {
        let f: PlaylistFolder = serde_json::from_str(r#"{"id":"f1","name":"Moods","playlists":["a"],"collapsed":true}"#).unwrap();
        assert_eq!(f.parent, None);
        assert!(!serde_json::to_string(&f).unwrap().contains("parent"));
    }
}
