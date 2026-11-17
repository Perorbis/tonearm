//! Drag and drop: songs onto a playlist in the sidebar or into the queue, queue entries and a
//! playlist's songs into a new place. A drag starts from a row's grip (or an album's cover),
//! asks the window what's under the pointer as it moves, and acts on release.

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
        }
    }
}

/// Reads where a drop would land from the element under the pointer: its path names its keyed
/// ancestors (`…/sidebar/…/pl-<id>/…`, `…/queue-panel/…/q-<n>/…`, `…/pl-songs/…/row-<i>-…`).
fn target_of(picked: &Picked, playlist_page: Option<&str>) -> Option<Target> {
    let path = picked.path();
    let segs: Vec<&str> = path.split('/').collect();
    if segs.contains(&"sidebar") {
        if let Some(id) = segs.iter().rev().find_map(|s| s.strip_prefix("pl-")) {
            return Some(Target::Playlist(id.to_string()));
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
        let at = d.window_point();
        match d.phase {
            Phase::Down => {
                let mut drag = make(self);
                drag.at = at;
                self.drag = Some(drag);
                tx.instant();
            }
            Phase::Move => {
                if let Some(dr) = &mut self.drag {
                    dr.at = at;
                }
                tx.instant();
                tx.element_at(at[0], at[1], |s: &mut App, picked, _| {
                    let page = match &s.route {
                        super::Route::Playlist(id) if s.playlist_sort(id).is_manual() && s.playlist_editable(id) => Some(id.clone()),
                        _ => None,
                    };
                    let target = picked.as_ref().and_then(|p| target_of(p, page.as_deref())).filter(|t| !matches!(t, Target::Playlist(id) if !s.playlist_editable(id)));
                    if let Some(dr) = &mut s.drag {
                        // A playlist's songs move only within it; other lists' songs don't land there.
                        dr.target = target.filter(|t| !matches!(t, Target::PlaylistRow(_)) || dr.playlist_row.as_ref().is_some_and(|(id, _)| Some(id) == page.as_ref()));
                    }
                });
            }
            Phase::Up => {
                let drag = self.drag.take();
                if let Some(dr) = drag.filter(|_| !d.cancelled()) {
                    self.drop_songs(dr);
                }
            }
        }
    }

    fn drop_songs(&mut self, dr: Dragging) {
        let Some(target) = dr.target else { return };
        match target {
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
