//! Tonearm: a native Navidrome player for macOS and Windows, built on Rune.
//!
//! Songs stream in their original quality (no transcoding), decode losslessly and reach the
//! sound card untouched where the device allows. The window is Rune's own GPU-drawn UI: no
//! web view, a small footprint, and nothing drawn while idle.

// No console window behind the app on Windows (debug builds keep it, for logs).
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
// Rune's views build trees of small closures; a few builders read better with many arguments.
#![allow(clippy::too_many_arguments)]

mod app;
mod art;
mod audio;
mod cast;
mod config;
mod media;
mod network;
mod history;
mod listens;
mod lrclib;
mod navidrome;
mod lyric_index;
mod i18n;
mod offline;
mod queue;
mod subsonic;
mod ui;
mod cloud;
mod stats_sync;
mod update;
mod addons;

use app::App;
use rune::AppSpec;

fn main() {
    rune::prewarm_gpu();
    #[cfg(target_os = "windows")]
    if !rune::single_instance(config::APP_ID) {
        return;
    }
    let spec = AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(ui::on_key),
        min_size: Some((900.0, 600.0)),
        ..AppSpec::new("Tonearm", (1320.0, 860.0), App::new, ui::view)
    };
    let app = rune::App::new(spec).titlebar(rune::Titlebar::new(ui::theme::TOPBAR_H).traffic_lights(18.0, 19.0));
    let handle = app.handle();
    let devices = app.handle();
    app.on_window(move |w: &rune::WindowHandle| {
        // Windows' media overlay belongs to a window: hand the controls its handle.
        let hwnd = w
            .with_raw_handle(|h| match h.as_raw() {
                rune::raw_window_handle::RawWindowHandle::Win32(h) => Some(h.hwnd.get() as usize),
                _ => None,
            })
            .ok()
            .flatten();
        handle.update(move |s: &mut App, _| s.start_media(hwnd.map(|h| h as *mut std::ffi::c_void)));
    })
    .on_ready(move |_| {
        // Device names take a moment to read on some systems: after the first frame, off the UI thread.
        let devices = devices.clone();
        std::thread::spawn(move || {
            let list = audio::output::devices();
            devices.update(move |s: &mut App, _| s.devices = list);
        });
    })
    .on_close(|s: &mut App, _| {
        s.finish_listen();
        s.sync_queue_blocking();
    })
    .on_quit(|s: &mut App, _| s.install_update())
    .run();
}
