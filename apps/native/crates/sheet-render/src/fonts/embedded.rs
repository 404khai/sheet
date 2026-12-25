//! The font files themselves.

#[cfg(any(not(target_arch = "wasm32"), test))]
pub(crate) const INTER: &[u8] = include_bytes!("../../fonts/sheet-canvas-sans.ttf");

pub static WEB_FONT_LICENSE: &str = include_str!("../../fonts/OFL.txt");

pub struct WebFace {
    pub family: &'static str,
    pub weight: (u16, u16),
    pub data: &'static [u8],
}

static WEB_INTER: WebFace = WebFace { family: "Inter", weight: (100, 900), data: include_bytes!("../../fonts/inter-latin.ttf") };
static PLEX_REGULAR: WebFace = WebFace { family: "IBM Plex Mono", weight: (400, 400), data: include_bytes!("../../fonts/IBMPlexMono-Regular.ttf") };
static PLEX_MEDIUM: WebFace = WebFace { family: "IBM Plex Mono", weight: (500, 500), data: include_bytes!("../../fonts/IBMPlexMono-Medium.ttf") };
static PLEX_BOLD: WebFace = WebFace { family: "IBM Plex Mono", weight: (700, 700), data: include_bytes!("../../fonts/ibm-plex-mono-latin.ttf") };
static SPACE_REGULAR: WebFace = WebFace { family: "Space Mono", weight: (400, 400), data: include_bytes!("../../fonts/SpaceMono-Regular.ttf") };
static SPACE_BOLD: WebFace = WebFace { family: "Space Mono", weight: (700, 700), data: include_bytes!("../../fonts/space-mono-latin.ttf") };

/// Only bundled faces covered by the copyright notices in `WEB_FONT_LICENSE`.
pub static WEB_FACES: &[&WebFace] = &[&WEB_INTER, &PLEX_REGULAR, &PLEX_MEDIUM, &PLEX_BOLD, &SPACE_REGULAR, &SPACE_BOLD];

#[cfg(not(target_arch = "wasm32"))]
pub(super) static FACES: &[&[u8]] = &[
    include_bytes!("../../fonts/allo-variable.ttf"),
    include_bytes!("../../fonts/archivo-latin.ttf"),
    include_bytes!("../../fonts/dm-sans-latin.ttf"),
    include_bytes!("../../fonts/fira-code-latin.ttf"),
    include_bytes!("../../fonts/geist-mono-latin.ttf"),
    include_bytes!("../../fonts/geist-latin.ttf"),
    PLEX_BOLD.data,
    PLEX_REGULAR.data,
    PLEX_MEDIUM.data,
    include_bytes!("../../fonts/ibm-plex-sans-latin.ttf"),
    WEB_INTER.data,
    INTER,
    include_bytes!("../../fonts/jetbrains-mono-latin.ttf"),
    include_bytes!("../../fonts/lora-latin.ttf"),
    include_bytes!("../../fonts/manrope-latin.ttf"),
    include_bytes!("../../fonts/outfit-latin.ttf"),
    include_bytes!("../../fonts/paper-mono.ttf"),
    include_bytes!("../../fonts/playfair-display-latin.ttf"),
    include_bytes!("../../fonts/roboto-mono-latin.ttf"),
    include_bytes!("../../fonts/space-grotesk-latin.ttf"),
    SPACE_BOLD.data,
    SPACE_REGULAR.data,
    include_bytes!("../../fonts/spline-sans-mono-latin.ttf"),
];

/// A face's bytes by its [`super::FaceFile::file`].
#[cfg(not(target_arch = "wasm32"))]
pub fn file(name: &str) -> Option<&'static [u8]> {
    super::FACE_FILES.iter().zip(FACES).find(|(face, _)| face.file == name).map(|(_, data)| *data)
}
