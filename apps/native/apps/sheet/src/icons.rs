//! Sheet uses Glyphwork solid for interface symbols and color for Settings navigation.

use rune::{Color, El, Icon};

pub fn library_icon(lib: sheet_icons::Library, name: &str, variant: sheet_icons::Variant, size: f32, ink: Color) -> El {
    let Some(icon) = sheet_icons::icon(lib, name, variant) else { return rune::el() };
    let side = lib.view_box();
    sheet_render::icon_el_in(&icon.shapes, (side, side), size, lib.stroke().unwrap_or_default() as f32, ink)
}

static SHARE: Icon = Icon::svg("sheet/share", r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.35" stroke-linecap="round" stroke-linejoin="round"><path d="M12 14.5V2.2m-4.2 4.2L12 2.2l4.2 4.2M7 9.7H6a2.5 2.5 0 0 0-2.5 2.5v7A2.5 2.5 0 0 0 6 21.7h12a2.5 2.5 0 0 0 2.5-2.5v-7A2.5 2.5 0 0 0 18 9.7h-1"/></svg>"#);

// Optical pair for the library's two views.
static GRID: Icon = Icon::svg("sheet/grid", r#"<svg viewBox="0 0 16 16" fill="currentColor"><rect x="1" y="1" width="6" height="6" rx="1.5"/><rect x="9" y="1" width="6" height="6" rx="1.5"/><rect x="1" y="9" width="6" height="6" rx="1.5"/><rect x="9" y="9" width="6" height="6" rx="1.5"/></svg>"#);
static LIST: Icon = Icon::svg("sheet/list", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M2 3h1m4 0h7M2 8h1m4 0h7M2 13h1m4 0h7"/></svg>"#);

// An upright grid with round terminals and a softly squared opening. Draw at
// toolbar size so the two-point rails land on whole pixels.
pub static FRAME_TOOL: Icon = Icon::svg("sheet/frame-tool", r#"<svg viewBox="0 0 18 18" fill="currentColor">
    <path fill-rule="evenodd" d="M5 2a1 1 0 0 1 2 0v2.25Q7 5 7.75 5h2.5Q11 5 11 4.25V2a1 1 0 0 1 2 0v2.25Q13 5 13.75 5H16a1 1 0 0 1 0 2h-2.25Q13 7 13 7.75v2.5Q13 11 13.75 11H16a1 1 0 0 1 0 2h-2.25Q13 13 13 13.75V16a1 1 0 0 1-2 0v-2.25Q11 13 10.25 13h-2.5Q7 13 7 13.75V16a1 1 0 0 1-2 0v-2.25Q5 13 4.25 13H2a1 1 0 0 1 0-2h2.25Q5 11 5 10.25v-2.5Q5 7 4.25 7H2a1 1 0 0 1 0-2h2.25Q5 5 5 4.25ZM8 7Q7 7 7 8v2q0 1 1 1h2q1 0 1-1V8q0-1-1-1Z"/>
</svg>"#);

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
                "share" => &SHARE,
                "frame-tool" | "hash" => &FRAME_TOOL,
                "grid" => &GRID,
                "list" => &LIST,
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
    ARROWS_COLLAPSE => "arrows-collapse",
    ARROWS_EXPAND => "arrows-expand",
    BOOK_OPEN => "book-open",
    BOT => "bot",
    BRING_FRONT => "bring-front",
    BUG => "bug",
    CHECK => "check",
    CHEVRON_DOWN => "chevron-down",
    CHEVRON_LEFT => "chevron-left",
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
    FOLDER_BRANCH => "folder-branch",
    FOLDER_OPEN => "folder-open",
    FRAME => "frame",
    GEAR => "gear" | "settings",
    GIT_BRANCH => "git-branch" | "branch",
    GLOBE => "globe",
    GRID_3X3 => "grid-3x3",
    GROUP => "group",
    HAND => "hand",
    HIGHLIGHTER => "highlighter",
    HISTORY => "history",
    HOUSE => "house" | "home",
    IMAGE => "image",
    IMAGES => "images",
    INFO_CIRCLE => "info-circle" | "info",
    INSTANCE_DETACH => "instance-detach",
    LAYERS => "layers",
    LINK => "link",
    LOADER_RING => "loader-ring",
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
    SHARE_NODES => "share-nodes",
    SIDEBAR => "sidebar",
    SIDEBAR_BOTH => "sidebar-both",
    SLIDERS_HORIZONTAL => "sliders-horizontal" | "sliders",
    SPARKLES => "sparkles",
    SPLIT_DIFF => "split-diff",
    SPLIT_VIEW => "split-view",
    SQUARE => "square",
    STOP => "stop",
    SUN => "sun",
    TOGGLE_LEFT => "toggle-left" | "toggle",
    TRASH => "trash",
    TYPE => "type",
    UNDO => "undo",
    UNGROUP => "ungroup",
    USERS => "users",
    VIEWFINDER => "viewfinder",
    WARNING_TRIANGLE => "warning-triangle",
    WINDOW => "window" | "app-window",
    X => "x" | "close",
}

glyphwork!(color,
    GEAR => "gear",
    BOT => "bot",
    KEYBOARD => "keyboard",
    INFO_CIRCLE => "info-circle",
);

pub fn agent_logo(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code", include_str!("../icons/agents/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex", include_str!("../icons/agents/codex.svg"));
    static GROK_BUILD: Icon = Icon::svg("grok-build", include_str!("../icons/agents/grok-build.svg"));
    static VS_CODE: Icon = Icon::svg("vscode", include_str!("../icons/agents/vscode.svg"));
    static GITHUB_COPILOT: Icon = Icon::svg("github-copilot", include_str!("../icons/agents/github-copilot.svg"));
    static OPEN_CODE: Icon = Icon::svg("opencode", include_str!("../icons/agents/opencode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity", include_str!("../icons/agents/antigravity.svg"));
    static PI: Icon = Icon::svg("pi", include_str!("../icons/agents/pi.svg"));
    static PRIME_AGENT: Icon = Icon::svg("prime-agent", include_str!("../icons/agents/prime-agent.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::GrokBuild => &GROK_BUILD,
        Agent::VsCode => &VS_CODE,
        Agent::GithubCopilot => &GITHUB_COPILOT,
        Agent::OpenCode => &OPEN_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
        Agent::Pi => &PI,
        Agent::PrimeAgent => &PRIME_AGENT,
    };
    rune::icon(logo, size).color(ink)
}

/// Titlebar presence uses the same artwork as onboarding. Give single-ink marks
/// a distinct tint so they also read against translucent window material.
pub fn presence_mark(kind: sheet_server::AgentKind, size: f32, ink: Color) -> El {
    use sheet_server::AgentKind;
    use sheet_setup::Agent;

    let tint = |hex: &str| rune::color::hex(hex).unwrap_or(ink);
    let (agent, color) = match kind {
        AgentKind::Claude => (Agent::ClaudeCode, ink),
        AgentKind::Codex => (Agent::Codex, ink),
        AgentKind::Grok => (Agent::GrokBuild, tint("#398de8")),
        AgentKind::VsCode => (Agent::VsCode, ink),
        AgentKind::Copilot => (Agent::GithubCopilot, tint("#8e74ee")),
        AgentKind::Opencode => (Agent::OpenCode, tint("#19a399")),
        AgentKind::Antigravity => (Agent::Antigravity, ink),
        AgentKind::Pi => (Agent::Pi, ink),
        AgentKind::Prime => (Agent::PrimeAgent, tint("#d9822b")),
        AgentKind::Other => return icon("bot", size, tint("#608cf6")),
    };
    agent_logo_color(agent, size, color)
}

/// An agent's logo in its own brand colours where it has them (Claude Code, Codex, VS Code,
/// Antigravity, Pi). The others are single-colour marks and draw in `ink`.
pub fn agent_logo_color(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code-color", include_str!("../icons/agents/color/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex-color", include_str!("../icons/agents/color/codex.svg"));
    static VS_CODE: Icon = Icon::svg("vscode-color", include_str!("../icons/agents/color/vscode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity-color", include_str!("../icons/agents/color/antigravity.svg"));
    static PI: Icon = Icon::svg("pi-color", include_str!("../icons/agents/color/pi.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::VsCode => &VS_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
        Agent::Pi => &PI,
        Agent::GrokBuild | Agent::GithubCopilot | Agent::OpenCode | Agent::PrimeAgent => return agent_logo(agent, size, ink),
    };
    // Codex's blossom fills only the middle of its box (its tile is dropped); match the others.
    let size = if agent == Agent::Codex { size * 1.3 } else { size };
    rune::icon(logo, size)
}

/// Publisher marks used next to the import source. Sketch and Penpot ship black
/// and white versions of the same symbol, so they follow the theme's ink.
pub mod imports {
    use rune::Icon;

    pub static FIGMA: Icon = Icon::svg("import/figma", include_str!("../icons/figma.svg"));
    // https://paper.design/ (symbol from the header wordmark)
    pub static PAPER: Icon = Icon::svg("import/paper", include_str!("../icons/paper.svg"));
    // https://www.sketch.com/about-us/ (Sketch Media Kit, transparent symbol)
    pub static SKETCH: Icon = Icon::svg("import/sketch", include_str!("../icons/sketch.svg"));
    // https://design.penpot.app/images/favicon.svg
    pub static PENPOT: Icon = Icon::svg("import/penpot", include_str!("../icons/penpot.svg"));
}
