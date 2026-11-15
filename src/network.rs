//! Whether the connection is metered (mobile internet, a phone's hotspot, a capped plan), so
//! streams can switch to a smaller format on their own.
//!
//! macOS reports it through Network.framework's path monitor ("expensive" or "constrained");
//! Windows through the connection profile's cost, checked every 20 seconds. Elsewhere the
//! connection counts as unmetered.

/// Calls `on_change` with the current state, then whenever it changes.
pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
    imp::watch(on_change);
}

#[cfg(target_os = "windows")]
mod imp {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};

    fn metered() -> bool {
        let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
        let Ok(cost) = profile.GetConnectionCost() else { return false };
        let kind = cost.NetworkCostType().unwrap_or(NetworkCostType::Unknown);
        kind == NetworkCostType::Fixed || kind == NetworkCostType::Variable || cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false)
    }

    pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
        let _ = std::thread::Builder::new().name("tonearm-network".into()).spawn(move || {
            let mut last = None;
            loop {
                let now = metered();
                if last != Some(now) {
                    last = Some(now);
                    on_change(now);
                }
                std::thread::sleep(std::time::Duration::from_secs(20));
            }
        });
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use block2::RcBlock;

    type NwPathMonitor = *mut c_void;
    type NwPath = *mut c_void;

    #[link(name = "Network", kind = "framework")]
    unsafe extern "C" {
        fn nw_path_monitor_create() -> NwPathMonitor;
        fn nw_path_monitor_set_update_handler(monitor: NwPathMonitor, handler: &block2::Block<dyn Fn(NwPath)>);
        fn nw_path_monitor_set_queue(monitor: NwPathMonitor, queue: *mut c_void);
        fn nw_path_monitor_start(monitor: NwPathMonitor);
        fn nw_path_is_expensive(path: NwPath) -> bool;
        fn nw_path_is_constrained(path: NwPath) -> bool;
    }

    unsafe extern "C" {
        fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
    }

    pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
        let last: Mutex<Option<bool>> = Mutex::new(None);
        let handler = RcBlock::new(move |path: NwPath| {
            if path.is_null() {
                return;
            }
            // SAFETY: the monitor hands its handler a live path for the call's duration.
            let now = unsafe { nw_path_is_expensive(path) || nw_path_is_constrained(path) };
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            if *last != Some(now) {
                *last = Some(now);
                on_change(now);
            }
        });
        // SAFETY: plain C calls on a monitor kept for the life of the app (never cancelled or
        // released); the handler block is copied by the monitor, and the global queue is static.
        unsafe {
            let monitor = nw_path_monitor_create();
            if monitor.is_null() {
                return;
            }
            nw_path_monitor_set_update_handler(monitor, &handler);
            nw_path_monitor_set_queue(monitor, dispatch_get_global_queue(0, 0));
            nw_path_monitor_start(monitor);
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) {
        // Tests and development builds can pretend: TONEARM_METERED=1.
        on_change(std::env::var_os("TONEARM_METERED").is_some());
    }
}
