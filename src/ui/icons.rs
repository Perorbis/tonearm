//! The app's icons, on a 24-point grid, drawn in the element's colour.

use rune::Icon;

macro_rules! icon {
    ($name:ident, $body:expr) => {
        pub static $name: Icon = Icon { name: stringify!($name), view: 24.0, body: $body };
    };
}

icon!(PLAY, r#"<path d="M8 5.6v12.8c0 .8.9 1.3 1.6.9l10.2-6.4a1.06 1.06 0 0 0 0-1.8L9.6 4.7C8.9 4.3 8 4.8 8 5.6Z" fill="currentColor"/>"#);
icon!(PAUSE, r#"<rect x="6.5" y="5" width="3.6" height="14" rx="1.2" fill="currentColor"/><rect x="13.9" y="5" width="3.6" height="14" rx="1.2" fill="currentColor"/>"#);
icon!(NEXT, r#"<path d="M5 6.4v11.2c0 .8.9 1.2 1.5.8l8.3-5.6a1 1 0 0 0 0-1.6L6.5 5.6C5.9 5.2 5 5.6 5 6.4Z" fill="currentColor"/><rect x="16.6" y="5.5" width="2.6" height="13" rx="1.1" fill="currentColor"/>"#);
icon!(PREV, r#"<path d="M19 6.4v11.2c0 .8-.9 1.2-1.5.8l-8.3-5.6a1 1 0 0 1 0-1.6l8.3-5.6c.6-.4 1.5 0 1.5.8Z" fill="currentColor"/><rect x="4.8" y="5.5" width="2.6" height="13" rx="1.1" fill="currentColor"/>"#);

pub static SHUFFLE: Icon = Icon {
    name: "shuffle",
    view: 24.0,
    body: concat!(
        r#"<path d="M3 7h3.2c1.6 0 3.1.8 4 2.1l3.6 5.8c.9 1.3 2.4 2.1 4 2.1H21" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M3 17h3.2c1.4 0 2.6-.6 3.5-1.6M14.3 8.6c.9-1 2.1-1.6 3.5-1.6H21" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M18 4l3 3-3 3M18 14l3 3-3 3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
    ),
};
pub static REPEAT: Icon = Icon {
    name: "repeat",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 11V9.5A3.5 3.5 0 0 1 7.5 6H19M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M16 3l3 3-3 3M8 21l-3-3 3-3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
    ),
};
pub static REPEAT_ONE: Icon = Icon {
    name: "repeat-one",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 11V9.5A3.5 3.5 0 0 1 7.5 6H19M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M16 3l3 3-3 3M8 21l-3-3 3-3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        r#"<path d="M11.2 10.4l1.3-.9v5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
    ),
};
icon!(HEART, r#"<path d="M12 20s-7.5-4.4-7.5-10.1A4.4 4.4 0 0 1 12 7.3a4.4 4.4 0 0 1 7.5 2.6C19.5 15.6 12 20 12 20Z" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" fill="none"/>"#);
icon!(HEART_FILL, r#"<path d="M12 20s-7.5-4.4-7.5-10.1A4.4 4.4 0 0 1 12 7.3a4.4 4.4 0 0 1 7.5 2.6C19.5 15.6 12 20 12 20Z" fill="currentColor" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round"/>"#);

pub static QUEUE: Icon = Icon {
    name: "queue",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 6h12M4 11h12M4 16h7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M15 14.2v5.6c0 .5.6.8 1 .5l4.2-2.8a.6.6 0 0 0 0-1l-4.2-2.8c-.4-.3-1 0-1 .5Z" fill="currentColor"/>"#
    ),
};
pub static LYRICS: Icon = Icon {
    name: "lyrics",
    view: 24.0,
    body: concat!(
        r#"<path d="M5 5.5h14a1.5 1.5 0 0 1 1.5 1.5v8.5a1.5 1.5 0 0 1-1.5 1.5h-6.5L8 20.5V17H5a1.5 1.5 0 0 1-1.5-1.5V7A1.5 1.5 0 0 1 5 5.5Z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" fill="none"/>"#,
        r#"<path d="M8 9.5h8M8 12.8h5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#
    ),
};
pub static VOLUME: Icon = Icon {
    name: "volume",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 9.5v5h3.3l4.7 4V5.5l-4.7 4Z" fill="currentColor" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>"#,
        r#"<path d="M15.5 9a4.2 4.2 0 0 1 0 6M18.3 6.5a8 8 0 0 1 0 11" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#
    ),
};
pub static VOLUME_LOW: Icon = Icon {
    name: "volume-low",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 9.5v5h3.3l4.7 4V5.5l-4.7 4Z" fill="currentColor" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>"#,
        r#"<path d="M15.5 9a4.2 4.2 0 0 1 0 6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#
    ),
};
pub static MUTE: Icon = Icon {
    name: "mute",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 9.5v5h3.3l4.7 4V5.5l-4.7 4Z" fill="currentColor" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>"#,
        r#"<path d="M16 9.5l5 5M21 9.5l-5 5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#
    ),
};
pub static SEARCH: Icon = Icon {
    name: "search",
    view: 24.0,
    body: r#"<circle cx="10.8" cy="10.8" r="6" stroke="currentColor" stroke-width="2" fill="none"/><path d="M15.4 15.4L20 20" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
};
pub static HOME: Icon = Icon {
    name: "home",
    view: 24.0,
    body: r#"<path d="M4.5 10.2L12 4l7.5 6.2V19a1 1 0 0 1-1 1h-4v-5.5h-5V20h-4a1 1 0 0 1-1-1Z" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" fill="none"/>"#,
};
pub static ALBUM: Icon = Icon {
    name: "album",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="8.2" stroke="currentColor" stroke-width="1.9" fill="none"/><circle cx="12" cy="12" r="2.3" stroke="currentColor" stroke-width="1.9" fill="none"/>"#,
};
pub static ARTIST: Icon = Icon {
    name: "artist",
    view: 24.0,
    body: r#"<circle cx="12" cy="8.5" r="3.8" stroke="currentColor" stroke-width="1.9" fill="none"/><path d="M4.8 20c.8-3.6 3.7-5.7 7.2-5.7s6.4 2.1 7.2 5.7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
};
pub static SONGS: Icon = Icon {
    name: "songs",
    view: 24.0,
    body: r#"<path d="M9 17.5V5.8l10-2v11.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="6.6" cy="17.6" r="2.5" stroke="currentColor" stroke-width="1.9" fill="none"/><circle cx="16.6" cy="15.4" r="2.5" stroke="currentColor" stroke-width="1.9" fill="none"/>"#,
};
pub static GENRES: Icon = Icon {
    name: "genres",
    view: 24.0,
    body: r#"<rect x="4" y="4" width="7" height="7" rx="2" stroke="currentColor" stroke-width="1.9" fill="none"/><rect x="13" y="4" width="7" height="7" rx="2" stroke="currentColor" stroke-width="1.9" fill="none"/><rect x="4" y="13" width="7" height="7" rx="2" stroke="currentColor" stroke-width="1.9" fill="none"/><rect x="13" y="13" width="7" height="7" rx="2" stroke="currentColor" stroke-width="1.9" fill="none"/>"#,
};
pub static PLAYLIST: Icon = Icon {
    name: "playlist",
    view: 24.0,
    body: r#"<path d="M4 6.5h11M4 11.5h11M4 16.5h6" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><path d="M18 8v8.6" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><circle cx="16" cy="17" r="2.2" stroke="currentColor" stroke-width="1.9" fill="none"/>"#,
};
icon!(PLUS, r#"<path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"#);
icon!(MORE, r#"<circle cx="5.5" cy="12" r="1.7" fill="currentColor"/><circle cx="12" cy="12" r="1.7" fill="currentColor"/><circle cx="18.5" cy="12" r="1.7" fill="currentColor"/>"#);
icon!(BACK, r#"<path d="M14.5 5.5L8 12l6.5 6.5" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(FORWARD, r#"<path d="M9.5 5.5L16 12l-6.5 6.5" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(CHEVRON_RIGHT, r#"<path d="M9.5 6l6 6-6 6" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(CHEVRON_UP, r#"<path d="M6 14.5l6-6 6 6" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(FOLDER, r#"<path d="M3.5 7.5A2.5 2.5 0 0 1 6 5h3.2c.7 0 1.3.3 1.8.8l1.2 1.4h5.8a2.5 2.5 0 0 1 2.5 2.5v6.8a2.5 2.5 0 0 1-2.5 2.5H6a2.5 2.5 0 0 1-2.5-2.5V7.5Z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" fill="none"/>"#);
icon!(EXTERNAL, r#"<path d="M14 4.5h5.5V10M19.5 4.5L11 13M17 14v3.5a2 2 0 0 1-2 2H6.5a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2H10" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(CHEVRON_DOWN, r#"<path d="M6 9.5l6 6 6-6" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
pub static RADIO: Icon = Icon {
    name: "radio",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="2.2" fill="currentColor"/><path d="M8.2 15.8a5.4 5.4 0 0 1 0-7.6M15.8 8.2a5.4 5.4 0 0 1 0 7.6M5.4 18.6a9.3 9.3 0 0 1 0-13.2M18.6 5.4a9.3 9.3 0 0 1 0 13.2" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
};
pub static SETTINGS: Icon = Icon {
    name: "settings",
    view: 24.0,
    body: r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><circle cx="15" cy="7" r="2.2" stroke="currentColor" stroke-width="1.9" fill="none"/><circle cx="9" cy="17" r="2.2" stroke="currentColor" stroke-width="1.9" fill="none"/>"#,
};
pub static REFRESH: Icon = Icon {
    name: "refresh",
    view: 24.0,
    body: r#"<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><path d="M19.6 4.5v4.3h-4.3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
pub static QUEUE_FIRST: Icon = Icon {
    name: "queue-first",
    view: 24.0,
    body: concat!(
        r#"<path d="M11 6h9M4 12h16M4 18h16" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M4 3.6v4.8c0 .4.5.7.8.4l3.4-2.4a.5.5 0 0 0 0-.8L4.8 3.2c-.3-.3-.8 0-.8.4Z" fill="currentColor"/>"#
    ),
};
pub static QUEUE_LAST: Icon = Icon {
    name: "queue-last",
    view: 24.0,
    body: concat!(
        r#"<path d="M4 6h16M4 12h16M4 18h9" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
        r#"<path d="M15.8 15.6v4.8c0 .4.5.7.8.4l3.4-2.4a.5.5 0 0 0 0-.8l-3.4-2.4c-.3-.3-.8 0-.8.4Z" fill="currentColor"/>"#
    ),
};
pub static SORT: Icon = Icon {
    name: "sort",
    view: 24.0,
    body: r#"<path d="M8 4.5v15M4.5 8 8 4.5 11.5 8M16 19.5v-15M12.5 16l3.5 3.5 3.5-3.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
pub static CHART: Icon = Icon {
    name: "chart",
    view: 24.0,
    body: r#"<path d="M4.5 19.5h15M7 16v-4M12 16V6.5M17 16v-7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#,
};
pub static CLOCK: Icon = Icon {
    name: "clock",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="8" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M12 7.8V12l2.8 1.8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
icon!(MOON, r#"<path d="M19.5 14.6A7.8 7.8 0 0 1 9.4 4.5a7.8 7.8 0 1 0 10.1 10.1Z" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" fill="none"/>"#);
icon!(DOWNLOAD, r#"<path d="M12 4v11M7.5 10.5 12 15l4.5-4.5M5 19.5h14" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(DOWNLOADED, r#"<circle cx="12" cy="12" r="8.5" fill="currentColor"/><path d="M12 7.5v7M9 11.8l3 3 3-3" stroke="black" stroke-opacity="0.75" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(EQ, r#"<path d="M6 4v16M12 4v16M18 4v16" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" fill="none" opacity="0.45"/><rect x="3.5" y="12.5" width="5" height="3" rx="1.5" fill="currentColor"/><rect x="9.5" y="7" width="5" height="3" rx="1.5" fill="currentColor"/><rect x="15.5" y="14.5" width="5" height="3" rx="1.5" fill="currentColor"/>"#);
icon!(GRIP, r#"<circle cx="9" cy="7" r="1.4" fill="currentColor"/><circle cx="15" cy="7" r="1.4" fill="currentColor"/><circle cx="9" cy="12" r="1.4" fill="currentColor"/><circle cx="15" cy="12" r="1.4" fill="currentColor"/><circle cx="9" cy="17" r="1.4" fill="currentColor"/><circle cx="15" cy="17" r="1.4" fill="currentColor"/>"#);
icon!(SERVER, r#"<rect x="4" y="4.5" width="16" height="6" rx="2" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="4" y="13.5" width="16" height="6" rx="2" stroke="currentColor" stroke-width="1.8" fill="none"/><circle cx="8" cy="7.5" r="1.1" fill="currentColor"/><circle cx="8" cy="16.5" r="1.1" fill="currentColor"/>"#);
icon!(CLOSE, r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"#);
icon!(SMART, r#"<path d="M10 3.5l1.6 4.6 4.6 1.6-4.6 1.6L10 15.9l-1.6-4.6-4.6-1.6 4.6-1.6Z" fill="currentColor"/><path d="M17.5 13l.9 2.3 2.3.9-2.3.9-.9 2.3-.9-2.3-2.3-.9 2.3-.9Z" fill="currentColor"/>"#);
icon!(CAST, r#"<path d="M3.5 8V7a2.5 2.5 0 0 1 2.5-2.5h12A2.5 2.5 0 0 1 20.5 7v10a2.5 2.5 0 0 1-2.5 2.5h-4.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/><path d="M3.5 12a7.5 7.5 0 0 1 7.5 7.5M3.5 15.6a3.9 3.9 0 0 1 3.9 3.9" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/><circle cx="4" cy="19" r="1.3" fill="currentColor"/>"#);
icon!(AIRPLAY, r#"<path d="M7 17H5.5A2.5 2.5 0 0 1 3 14.5v-8A2.5 2.5 0 0 1 5.5 4h13A2.5 2.5 0 0 1 21 6.5v8a2.5 2.5 0 0 1-2.5 2.5H17" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/><path d="M12 14l5 6H7Z" fill="currentColor"/>"#);
icon!(SPEAKER, r#"<rect x="6" y="3" width="12" height="18" rx="3" stroke="currentColor" stroke-width="1.8" fill="none"/><circle cx="12" cy="14" r="3.2" stroke="currentColor" stroke-width="1.8" fill="none"/><circle cx="12" cy="7.2" r="1.1" fill="currentColor"/>"#);
icon!(HISTORY, r#"<path d="M4.5 12a7.5 7.5 0 1 0 2.2-5.3" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><path d="M4 4.5v3.6h3.6" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M12 8v4.3l2.8 1.7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
icon!(STAR, r#"<path d="M12 3.8l2.5 5.1 5.6.8-4.1 4 1 5.6-5-2.7-5 2.7 1-5.6-4.1-4 5.6-.8Z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" fill="none"/>"#);
icon!(STAR_FILL, r#"<path d="M12 3.8l2.5 5.1 5.6.8-4.1 4 1 5.6-5-2.7-5 2.7 1-5.6-4.1-4 5.6-.8Z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" fill="currentColor"/>"#);
icon!(CHECK, r#"<path d="M5.5 12.5l4.2 4.2 8.8-9.4" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
