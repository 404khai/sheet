//! Sheet uses Glyphwork solid for interface symbols and color for Settings navigation.

use rune::{Color, El, Icon};

/// A white keyline keeps the pointer distinct over artwork in the same accent.
pub fn cursor_mark(size: f32, color: Color) -> El {
    static POINTER: Icon = Icon::svg("sheet-pointer", include_str!("onboarding/cursor.svg"));
    let inset = size * 0.075;
    rune::el().size(size, size).inert().a11y_hidden()
        .child(rune::icon(&POINTER, size).absolute(0., 1.).color(Color::BLACK.alpha(0.24)))
        .child(rune::icon(&POINTER, size).absolute(0., 0.).color(Color::WHITE))
        .child(rune::icon(&POINTER, size * 0.82).absolute(inset, inset).color(color))
}

// Keep the optical masters intact. Rune tints currentColor paths at draw time
// and renders the color set with its own gradients.
macro_rules! glyphwork {
    ($style:ident, $($id:ident => $name:literal),* $(,)?) => {
        pub mod $style {
            $(pub static $id: rune::Icon = rune::Icon::svg(
                concat!("glyphwork/", stringify!($style), "/", $name),
                include_str!(concat!("../icons/glyphwork/", stringify!($style), "/", $name, ".svg")),
            );)*
        }
    };
}

// Widgets use action names (e.g. "reset"), while menus take static icons directly.
// Both paths share the same SVG and inherit Rune's tint, including hover and opacity.
macro_rules! solid_icons {
    ($($id:ident => $name:literal $(| $alias:literal)*),* $(,)?) => {
        glyphwork!(solid, $($id => $name),*);

        pub fn icon(name: &'static str, size: f32, ink: Color) -> El {
            let glyph = match name {
                $($name $(| $alias)* => &solid::$id,)*
                _ => return rune::el().size(size, size),
            };
            rune::icon(glyph, size).color(ink)
        }
    };
}

solid_icons! {
    ALERT_CIRCLE => "alert-circle",
    ALIGN_BOTTOM => "align-bottom" | "align-b",
    ALIGN_CENTER => "align-center" | "text-center",
    ALIGN_END => "align-end" | "align-r",
    ALIGN_HORIZONTAL_CENTER => "align-horizontal-center" | "align-ch",
    ALIGN_LEFT => "align-left" | "text-left",
    ALIGN_RIGHT => "align-right" | "text-right",
    ALIGN_START => "align-start" | "align-l",
    ALIGN_TOP => "align-top" | "align-t",
    ALIGN_VERTICAL_CENTER => "align-vertical-center" | "align-cv",
    ARCHIVE => "archive",
    ARROW_DOWN => "arrow-down",
    ARROW_RIGHT => "arrow-right",
    ARROW_UP_RIGHT => "arrow-up-right",
    ATOM => "atom",
    BOOK_OPEN => "book-open",
    BOT => "bot",
    BRING_FRONT => "bring-front",
    BUG => "bug",
    CHECK => "check",
    CHEVRON_DOWN => "chevron-down",
    CHEVRON_RIGHT => "chevron-right",
    CODE_XML => "code-xml",
    COMPONENT => "component",
    COPY => "copy",
    COPY_PLUS => "copy-plus",
    CORNER_DOWN_LEFT => "corner-down-left",
    CORNER_RADIUS => "corner-radius" | "corners",
    CURSOR => "cursor" | "pointer",
    DOTS_HORIZONTAL => "dots-horizontal" | "more",
    DROPLET => "droplet",
    EXTERNAL_LINK => "external-link",
    EYE => "eye",
    EYE_OFF => "eye-off",
    FILE => "file",
    FILE_IMPORT => "file-import",
    FILE_PLUS => "file-plus",
    FOLDER => "folder",
    FOLDER_OPEN => "folder-open",
    FRAME => "frame",
    GEAR => "gear" | "settings",
    GIT_BRANCH => "git-branch" | "branch",
    GRID_3X3 => "grid-3x3",
    GROUP => "group",
    HAND => "hand",
    HASH => "hash",
    HIGHLIGHTER => "highlighter",
    HISTORY => "history",
    HOUSE => "house" | "home",
    IMAGE => "image",
    IMAGES => "images",
    INFO_CIRCLE => "info-circle" | "info",
    INSTANCE_DETACH => "instance-detach",
    LAYERS => "layers",
    LINK => "link",
    MAGNIFIER => "magnifier" | "search",
    MAP_PIN => "map-pin",
    MESSAGE_SQUARE => "message-square" | "comment",
    MINUS => "minus",
    MOON => "moon",
    PAPER_PLANE => "paper-plane" | "send",
    PASTE => "paste",
    PEN_LINE => "pen-line",
    PEN_NIB => "pen-nib" | "pen-tool",
    PENCIL => "pencil",
    PENCIL_LINE => "pencil-line",
    PLAY => "play",
    PLUS => "plus",
    REDO => "redo",
    ROTATE_CCW => "rotate-ccw" | "reset",
    ROTATE_CW => "rotate-cw" | "rotate",
    RULER => "ruler",
    SEND_BACK => "send-back",
    SHAPES => "shapes",
    SIDEBAR => "sidebar",
    SIDEBAR_BOTH => "sidebar-both",
    SLIDERS_HORIZONTAL => "sliders-horizontal" | "sliders",
    SPARKLES => "sparkles",
    SPLIT_VIEW => "split-view",
    SQUARE => "square",
    STOP => "stop",
    SUN => "sun",
    TOGGLE_LEFT => "toggle-left" | "toggle",
    TRASH => "trash",
    TYPE => "type",
    UNDO => "undo",
    UNGROUP => "ungroup",
    VIEWFINDER => "viewfinder",
    WARNING_TRIANGLE => "warning-triangle",
    WIND => "wind",
    WINDOW => "window" | "app-window",
    X => "x" | "close",
}

glyphwork!(color,
    GEAR => "gear",
    BOT => "bot",
    KEYBOARD => "keyboard",
    INFO_CIRCLE => "info-circle",
);

thread_local! {
    /// The app icon (`icons/icon.png`), decoded once and scaled for onboarding and Settings.
    static APP_ICON: Option<rune::Pixels> = image::load_from_memory(include_bytes!("../icons/icon.png"))
        .map(|img| {
            let rgba = img.thumbnail(512, 512).into_rgba8();
            rune::Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
        })
        .inspect_err(|e| eprintln!("Could not decode the bundled app icon ({e}); the icon will be blank."))
        .ok();
}

/// Sheet's app icon, `size` points square. The artwork keeps the macOS icon grid's margin:
/// the tile itself fills about 80% of the image.
pub fn app_icon(size: f32) -> El {
    let e = rune::el().size(size, size);
    APP_ICON.with(|px| match px {
        Some(px) => e.pixels_fit(px, rune::SurfaceFit::Fit),
        None => e,
    })
}

/// Figma's mark in its own colours.
pub fn figma_logo(size: f32) -> El {
    static FIGMA: Icon = Icon::svg("figma", include_str!("../icons/figma.svg"));
    rune::icon(&FIGMA, size)
}

pub fn agent_logo(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code", include_str!("../icons/agents/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex", include_str!("../icons/agents/codex.svg"));
    static CURSOR: Icon = Icon::svg("cursor", include_str!("../icons/agents/cursor.svg"));
    static VS_CODE: Icon = Icon::svg("vscode", include_str!("../icons/agents/vscode.svg"));
    static GITHUB_COPILOT: Icon = Icon::svg("github-copilot", include_str!("../icons/agents/github-copilot.svg"));
    static OPEN_CODE: Icon = Icon::svg("opencode", include_str!("../icons/agents/opencode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity", include_str!("../icons/agents/antigravity.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::Cursor => &CURSOR,
        Agent::VsCode => &VS_CODE,
        Agent::GithubCopilot => &GITHUB_COPILOT,
        Agent::OpenCode => &OPEN_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
    };
    rune::icon(logo, size).color(ink)
}

/// An agent's logo on a glossy app-icon tile in its brand colours, as on the website's hero
/// (`apps/site/src/styles.css`, `.agent-tile`): a diagonal gradient, a lit top edge, a shaded
/// bottom, a hairline ring and a soft drop. `size` is the tile's side.
pub fn agent_tile(agent: sheet_setup::Agent, size: f32, dark: bool) -> El {
    use sheet_setup::Agent;

    let rgb = |s: &str| rune::color::hex(s).unwrap_or(Color::BLACK);
    let white = Color::WHITE;
    // (gradient top-left, bottom-right, mark ink)
    let (a, b, fg) = match agent {
        Agent::ClaudeCode => (rgb("#f0845f"), rgb("#c8502b"), white),
        Agent::Codex => (white, rgb("#d6d6d6"), rgb("#111111")),
        Agent::Cursor => (rgb("#3a3930"), rgb("#14130e"), rgb("#f2f1ea")),
        Agent::VsCode => (rgb("#3ba7f2"), rgb("#0a66b8"), white),
        Agent::GithubCopilot => (rgb("#3d434b"), rgb("#121519"), white),
        Agent::OpenCode => (rgb("#4a4a48"), rgb("#1a1a19"), rgb("#f4f4f2")),
        Agent::Antigravity => (white, rgb("#dfe3ea"), rgb("#111111")),
    };
    // Antigravity's mark is its colour arch; the rest are one-ink marks on the brand tile.
    let mark = if agent == Agent::Antigravity { agent_logo_color(agent, size * 0.56, fg) } else { agent_logo(agent, size * 0.54, fg) };
    let k = size / 28.0;
    rune::el().size(size, size).radius(size * 0.2857).continuous_corners().center()
        .fill(b).linear_gradient(160.0, [(0.0, a), (1.0, b)])
        .box_shadow(rune::Shadow { x: 0.0, y: k, blur: 0.0, spread: 0.0, color: white.alpha(0.45), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: -2.0 * k, blur: 4.0 * k, spread: 0.0, color: Color::BLACK.alpha(0.18), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: Color::BLACK.alpha(if dark { 0.55 } else { 0.12 }), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 6.0 * k, blur: 14.0 * k, spread: -4.0 * k, color: Color::BLACK.alpha(if dark { 0.45 } else { 0.25 }), inset: false })
        .child(mark)
}

/// An agent's logo in its own brand colours where it has them (Claude Code, Codex, VS Code,
/// Antigravity). Cursor, GitHub Copilot and OpenCode are single-colour marks and draw in `ink`.
pub fn agent_logo_color(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code-color", include_str!("../icons/agents/color/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex-color", include_str!("../icons/agents/color/codex.svg"));
    static VS_CODE: Icon = Icon::svg("vscode-color", include_str!("../icons/agents/color/vscode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity-color", include_str!("../icons/agents/color/antigravity.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::VsCode => &VS_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
        Agent::Cursor | Agent::GithubCopilot | Agent::OpenCode => return agent_logo(agent, size, ink),
    };
    // Codex's blossom fills only the middle of its box (its tile is dropped); match the others.
    let size = if agent == Agent::Codex { size * 1.3 } else { size };
    rune::icon(logo, size)
}
