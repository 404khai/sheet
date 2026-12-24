//! The desktop app's Glyphwork symbols, tinted as they are drawn.
use rune::{Color, El, Icon};

macro_rules! icons {
    ($($id:ident => $name:literal),* $(,)?) => {
        $(static $id: Icon = Icon::svg(concat!("glyphwork/solid/", $name), include_str!(concat!("../../sheet/icons/glyphwork/solid/", $name, ".svg")));)*

        pub fn icon(name: &str, size: f32, ink: Color) -> El {
            let glyph = match name {
                "toggle" => &TOGGLE_LEFT,
                $($name => &$id,)*
                _ => return rune::el().size(size, size),
            };
            rune::icon(glyph, size).color(ink)
        }
    };
}

icons! {
    SIDEBAR => "sidebar",
    GIT_BRANCH => "git-branch",
    HISTORY => "history",
    LAYERS => "layers",
    FILE => "file",
    EYE => "eye",
    HASH => "hash",
    TYPE => "type",
    SHAPES => "shapes",
    IMAGE => "image",
    TOGGLE_LEFT => "toggle-left",
    COMPONENT => "component",
    MINUS => "minus",
    PLUS => "plus",
    VIEWFINDER => "viewfinder",
    HAND => "hand",
    MOON => "moon",
    SUN => "sun",
    LINK => "link",
    ALERT_CIRCLE => "alert-circle",
    USERS => "users",
    CHECK => "check",
    CHEVRON_DOWN => "chevron-down",
    CHEVRON_RIGHT => "chevron-right",
    LOADER_RING => "loader-ring",
}
