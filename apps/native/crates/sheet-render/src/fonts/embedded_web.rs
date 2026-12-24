//! Which bundled faces an export can carry. A page holds none of the files, so the owner's
//! desktop writes the exports that embed them.

pub static WEB_FONT_LICENSE: &str = "";

pub struct WebFace {
    pub family: &'static str,
    pub weight: (u16, u16),
    pub data: &'static [u8],
}

const fn face(family: &'static str, from: u16, to: u16) -> WebFace {
    WebFace { family, weight: (from, to), data: &[] }
}

pub static WEB_FACES: &[&WebFace] = &[
    &face("Inter", 100, 900), &face("IBM Plex Mono", 400, 400), &face("IBM Plex Mono", 500, 500),
    &face("IBM Plex Mono", 700, 700), &face("Space Mono", 400, 400), &face("Space Mono", 700, 700),
];
