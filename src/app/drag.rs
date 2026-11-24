//! Drag and drop: songs onto a playlist in the sidebar or into the queue, queue entries and a
//! playlist's songs into a new place, and the sidebar's playlists and folders into a folder. A
//! drag starts from a row's grip (or an album's cover, or a sidebar row once it has moved a
//! little), asks the window what's under the pointer as it moves, and acts on release.

use rune::{Drag, Phase, Picked, Tx};

use super::{App, Load};
use crate::i18n::{tr, trf};
use crate::subsonic::Song;

/// What's being dragged.
#[derive(Clone, Debug)]
pub struct Dragging {
    pub songs: Vec<Song>,
    /// What the ghost under the pointer says.
    pub label: String,
    /// A queue entry being moved.
    pub queue_id: Option<u64>,
    /// A playlist's song being moved: the playlist, and its place in the playlist's own order.
    pub playlist_row: Option<(String, usize)>,
    /// The pointer, in window points.
    pub at: [f32; 2],
    pub target: Option<Target>,
    /// A playlist or folder of the sidebar being moved (`songs` is then empty).
    pub item: Option<SidebarItem>,
}

/// A sidebar entry being dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum SidebarItem {
    Playlist(String),
    Folder(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A playlist in the sidebar: add the songs to it.
    Playlist(String),
    /// Before this queue entry.
    QueueRow(u64),
    /// The queue panel anywhere else: add to its end.
    Queue,
    /// Before this row of the playlist page shown (in the playlist's own order).
    PlaylistRow(usize),
    /// A folder in the sidebar: move the dragged playlist or folder into it.
    Folder(String),
    /// The sidebar's playlists outside any folder: move the dragged playlist or folder there.
    TopLevel,
}

impl Target {
    /// What a drop there does, for the ghost.
    pub fn verb(&self, s: &App) -> String {
        match self {
            Target::Playlist(id) => {
                let name = s.playlists.ready().and_then(|l| l.iter().find(|p| p.id == *id)).map_or("playlist".to_string(), |p| p.name.clone());
                trf("Add to {name}", &[("name", &name)])
            }
            Target::QueueRow(_) | Target::PlaylistRow(_) => tr("Move here").to_string(),
            Target::Queue => tr("Add to queue").to_string(),
            Target::Folder(id) => trf("Move into {name}", &[("name", &s.folders().iter().find(|f| f.id == *id).map_or(String::new(), |f| f.name.clone()))]),
            Target::TopLevel => tr("Move out of its folder").to_string(),
        }
    }
}

/// Reads where a drop would land from the element under the pointer: its path names its keyed
/// ancestors (`…/sidebar/…/pl-<id>/…`, `…/queue-panel/…/q-<n>/…`, `…/pl-songs/…/row-<i>-…`).
fn target_of(picked: &Picked, playlist_page: Option<&str>) -> Option<Target> {
    let path = picked.path();
    let segs: Vec<&str> = path.split('/').collect();
    if segs.contains(&"sidebar") {
        for seg in segs.iter().rev() {
            if let Some(id) = seg.strip_prefix("pl-") {
                return Some(Target::Playlist(id.to_string()));
            }
            if let Some(id) = seg.strip_prefix("folder-") {
                return Some(Target::Folder(id.to_string()));
            }
            if matches!(*seg, "sidebar-playlists" | "playlists-header") {
                return Some(Target::TopLevel);
            }
        }
        if segs.contains(&"rail-playlists") {
            return None;
        }
    }
    if segs.contains(&"queue-panel") {
        if let Some(n) = segs.iter().rev().find_map(|s| s.strip_prefix("q-")).and_then(|n| n.parse().ok()) {
            return Some(Target::QueueRow(n));
        }
        return Some(Target::Queue);
    }
    if playlist_page.is_some() && segs.contains(&"pl-songs") {
        if let Some(i) = segs.iter().rev().find_map(|s| s.strip_prefix("row-")).and_then(|r| r.split('-').next()).and_then(|n| n.parse().ok()) {
            return Some(Target::PlaylistRow(i));
        }
    }
    None
}

impl App {
    /// A grip's drag handler: starts, follows and drops `what`.
    pub fn on_drag_songs(&mut self, d: &mut Drag, tx: &mut Tx, make: impl FnOnce(&App) -> Dragging) {
        self.drag_songs(d, tx, 0.0, make);
    }

    /// A whole row's drag handler: like [`App::on_drag_songs`], but the drag starts only once
    /// the pointer has moved `slop` points, so a click on the row stays a click.
    pub fn drag_songs(&mut self, d: &mut Drag, tx: &mut Tx, slop: f32, make: impl FnOnce(&App) -> Dragging) {
        let at = d.window_point();
        let start = |s: &mut App, tx: &mut Tx| {
            let mut drag = make(s);
            drag.at = at;
            s.drag = Some(drag);
            tx.instant();
        };
        match d.phase {
            Phase::Down => {
                if slop <= 0.0 {
                    start(self, tx);
                }
            }
            Phase::Move => {
                match &mut self.drag {
                    Some(dr) => dr.at = at,
                    None if d.dx.hypot(d.dy) >= slop => start(self, tx),
                    None => return,
                }
                tx.instant();
                tx.element_at(at[0], at[1], |s: &mut App, picked, _| {
                    let page = match &s.route {
                        super::Route::Playlist(id) if s.playlist_sort(id).is_manual() && s.playlist_editable(id) => Some(id.clone()),
                        _ => None,
                    };
                    let target = picked
                        .as_ref()
                        .and_then(|p| target_of(p, page.as_deref()))
                        .filter(|t| !matches!(t, Target::Folder(_) | Target::TopLevel))
                        .filter(|t| !matches!(t, Target::Playlist(id) if !s.playlist_editable(id)));
                    if let Some(dr) = &mut s.drag {
                        // A playlist's songs move only within it; other lists' songs don't land there.
                        dr.target = target.filter(|t| !matches!(t, Target::PlaylistRow(_)) || dr.playlist_row.as_ref().is_some_and(|(id, _)| Some(id) == page.as_ref()));
                    }
                });
            }
            Phase::Up => {
                if self.drag.as_ref().is_some_and(|dr| dr.item.is_none()) {
                    let drag = self.drag.take();
                    if let Some(dr) = drag.filter(|_| !d.cancelled()) {
                        self.drop_songs(dr);
                    }
                }
            }
        }
    }

    /// A sidebar row's drag handler: once the pointer has moved a little (a click still opens
    /// the row), moves `item` into the folder under the pointer, or out of any folder.
    pub fn on_drag_sidebar(&mut self, d: &mut Drag, tx: &mut Tx, item: SidebarItem, label: String) {
        let at = d.window_point();
        match d.phase {
            Phase::Down => {}
            Phase::Move => {
                match &mut self.drag {
                    Some(dr) => dr.at = at,
                    None if d.dx.hypot(d.dy) >= 4.0 => {
                        self.drag = Some(Dragging { songs: Vec::new(), label, queue_id: None, playlist_row: None, at, target: None, item: Some(item.clone()) });
                    }
                    None => return,
                }
                tx.instant();
                tx.element_at(at[0], at[1], move |s: &mut App, picked, _| {
                    let target = picked.as_ref().and_then(|p| target_of(p, None)).and_then(|t| s.sidebar_target(&item, t));
                    if let Some(dr) = &mut s.drag {
                        dr.target = target;
                    }
                });
            }
            Phase::Up => {
                if self.drag.as_ref().is_some_and(|dr| dr.item.is_some()) {
                    let drag = self.drag.take();
                    if let Some(dr) = drag.filter(|_| !d.cancelled()) {
                        self.drop_sidebar(dr);
                    }
                }
            }
        }
    }

    /// Where `item` lands when dropped on `target`: a playlist row stands for the folder it's in.
    /// `None` when it can't go there or is there already.
    fn sidebar_target(&self, item: &SidebarItem, target: Target) -> Option<Target> {
        let target = match target {
            Target::Playlist(id) => self.folder_of(&id).map_or(Target::TopLevel, |f| Target::Folder(f.id.clone())),
            Target::Folder(id) if self.folders().iter().any(|f| f.id == id) => Target::Folder(id),
            Target::TopLevel => Target::TopLevel,
            _ => return None,
        };
        let into = match &target {
            Target::Folder(id) => Some(id.as_str()),
            _ => None,
        };
        let now = match item {
            SidebarItem::Playlist(id) => self.folder_of(id).map(|f| f.id.as_str()),
            SidebarItem::Folder(id) => {
                if into.is_some_and(|to| super::sidebar::is_within(self.folders(), to, id)) {
                    return None;
                }
                self.folder_parent(id)
            }
        };
        (now != into).then_some(target)
    }

    fn drop_sidebar(&mut self, dr: Dragging) {
        let (Some(item), Some(target)) = (dr.item, dr.target) else { return };
        let into = match &target {
            Target::Folder(id) => Some(id.as_str()),
            Target::TopLevel => None,
            _ => return,
        };
        match item {
            SidebarItem::Playlist(id) => self.move_to_folder(&id, into),
            SidebarItem::Folder(id) => drop(self.move_folder(&id, into)),
        }
    }

    fn drop_songs(&mut self, dr: Dragging) {
        let Some(target) = dr.target else { return };
        match target {
            Target::Folder(_) | Target::TopLevel => {}
            Target::Playlist(id) => self.add_to_playlist(&id, dr.songs),
            Target::Queue => match dr.queue_id {
                Some(q) => self.move_to_end(q),
                None => self.add_to_queue(dr.songs),
            },
            Target::QueueRow(before) => {
                let Some(to) = self.queue.index_of(before) else { return };
                match dr.queue_id {
                    Some(q) if q == before => {}
                    Some(q) => {
                        let from = self.queue.index_of(q).unwrap_or(to);
                        self.queue.move_to(q, if from < to { to - 1 } else { to });
                        self.queue.revision += 1;
                        self.preload_next();
                        self.queue_changed();
                    }
                    None => {
                        self.queue.insert(to, dr.songs);
                        self.preload_next();
                        self.queue_changed();
                    }
                }
            }
            Target::PlaylistRow(shown_to) => {
                let Some((id, from)) = dr.playlist_row else { return };
                self.move_in_playlist(&id, from, shown_to);
            }
        }
    }

    /// Moves a playlist's song from `from` to before `to` (both in its own order) and saves the
    /// new order on the server.
    pub fn move_in_playlist(&mut self, id: &str, from: usize, to: usize) {
        let Some(Load::Ready(p)) = self.playlist_pages.get_mut(id) else { return };
        if from >= p.songs.len() || from == to || from + 1 == to {
            return;
        }
        let song = p.songs.remove(from);
        let to = if from < to { to - 1 } else { to };
        p.songs.insert(to.min(p.songs.len()), song);
        let ids: Vec<String> = p.songs.iter().map(|s| s.id.clone()).collect();
        let key = id.to_string();
        let pid = id.to_string();
        self.fetch(move |c| c.set_playlist_songs(&pid, &ids), move |s, r| {
            if let Err(e) = r {
                s.toast(trf("Couldn't reorder: {e}", &[("e", &e)]));
                s.load_playlist(&key, true);
            }
        });
    }
}
