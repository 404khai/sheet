//! Sheet's own menus: a floating panel in the app's look, anchored to the control that opened
//! it or to the pointer, in place of the system's popup menus. One is open at a time
//! (`App::menu`); a press outside it, Escape, or a pick closes it.

use std::rc::Rc;
use std::time::Duration;

use rune::{Align, Color, El, Key, Side, Transition, Tx, col, el, row};

use crate::App;
use crate::shortcuts::{Bindings, Command};
use crate::icons::{agent_logo, solid};
use crate::theme::{Theme, elevation, mo, ty};
use crate::widgets::{Felt, label};

/// What the menu hangs from.
#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    /// Below the element with this key (a button, a chip).
    Key(String),
    /// A dropdown aligned to the trailing edge of a toolbar button.
    BelowEnd(String),
    /// Centred above a button in the floating toolbar.
    Above(String),
    /// At a point in window points (a right-click).
    Point([f32; 2]),
}

impl From<rune::PointerPress> for Anchor {
    fn from(p: rune::PointerPress) -> Self {
        Anchor::Point([p.x, p.y])
    }
}

impl From<&str> for Anchor {
    fn from(k: &str) -> Self {
        Anchor::Key(k.to_owned())
    }
}

/// A command, a choice in a list, or a destructive action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Choice(bool),
    #[cfg(target_os = "macos")]
    Highlight(bool),
    Destructive,
}

/// Commands and layers use solid symbols. Agent names keep their own logos.
#[derive(Clone, Debug)]
enum Mark {
    Glyph(&'static rune::Icon),
    Logo(&'static rune::Icon),
    Library(sheet_icons::Library, String, sheet_icons::Variant),
    Agent(sheet_setup::Agent),
    #[cfg(target_os = "macos")]
    Tab(String),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    mark: Option<Mark>,
    detail: Option<String>,
    uncommitted: bool,
    pub enabled: bool,
    pub tone: Tone,
    children: Vec<Item>,
}

impl Item {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Item {
        Item { id: id.into(), label: label.into(), mark: None, detail: None, uncommitted: false, enabled: true, tone: Tone::Plain, children: Vec::new() }
    }
    pub fn submenu(mut self, children: impl Into<Vec<Item>>) -> Item {
        self.children = children.into();
        self
    }
    fn key(&self, n: usize) -> String {
        format!("menu/item/{n}/{}", self.id)
    }
    pub fn icon(mut self, glyph: &'static rune::Icon) -> Item {
        self.mark = Some(Mark::Glyph(glyph));
        self
    }
    pub fn logo(mut self, logo: &'static rune::Icon) -> Item {
        self.mark = Some(Mark::Logo(logo));
        self
    }
    pub fn library_icon(mut self, library: sheet_icons::Library, name: &str, variant: sheet_icons::Variant) -> Item {
        self.mark = Some(Mark::Library(library, name.to_owned(), variant));
        self
    }
    pub fn agent(id: &'static str, agent: sheet_setup::Agent) -> Item {
        let mut item = Item::new(id, agent.label());
        item.mark = Some(Mark::Agent(agent));
        item
    }
    pub fn detail(mut self, text: impl Into<String>) -> Item {
        self.detail = Some(text.into());
        self
    }
    #[cfg(target_os = "macos")]
    pub fn uncommitted(mut self, on: bool) -> Item {
        self.uncommitted = on;
        self
    }
    pub fn keys(self, bindings: &Bindings, command: Command) -> Item {
        if bindings.keys(command).is_empty() { self } else { self.detail(bindings.display(command)) }
    }
    pub fn enabled(mut self, on: bool) -> Item {
        self.enabled = on;
        self
    }
    pub fn checked(mut self, on: bool) -> Item {
        self.tone = Tone::Choice(on);
        self
    }
    /// Keep the trailing shortcut column aligned across all choices.
    #[cfg(target_os = "macos")]
    pub fn tab(mut self, design: &str, on: bool) -> Item {
        self.mark = Some(Mark::Tab(design.to_owned()));
        self.tone = Tone::Highlight(on);
        self
    }
    pub fn destructive(mut self) -> Item {
        self.tone = Tone::Destructive;
        self
    }
}

#[derive(Clone, Debug)]
pub enum Entry {
    Item(Item),
    Separator,
    /// A small caption over the items that follow.
    Heading(String),
}

/// Runs with the picked item's id.
pub type Pick = Rc<dyn Fn(&mut App, &str, &mut Tx)>;

type FileAction = (&'static str, &'static str, fn(&mut App, &mut Tx));

pub(crate) const NEW_DESIGN: FileAction = ("file/new-design", "New Design", |app, tx| {
    app.create();
    crate::tabs::reveal_active(app, tx);
});
pub(crate) const FIGMA_LINK: FileAction = ("file/import-figma-link", "Import Figma Link…", App::show_figma_link_dialog);
pub(crate) const PAPER_LINK: FileAction = ("file/import-paper-link", "Import Paper Link…", App::show_paper_link_dialog);
pub(crate) const FIGMA_FILE: FileAction = ("file/import-figma-file", "Import Figma File…", App::choose_figma_files);
pub(crate) const SKETCH_FILE: FileAction = ("file/import-sketch-file", "Import Sketch File…", App::choose_sketch_files);
const PENPOT_FILE: FileAction = ("file/import-penpot-file", "Import Penpot File…", App::choose_penpot_files);
const RELINK: FileAction = ("file/relink", "Review Component Links…", crate::relink::open);
#[cfg(target_os = "macos")]
const PROJECT: FileAction = ("file/open-project", "Open Folder…", crate::projects::open);

pub(crate) const HTML: FileAction = ("file/import-html", "Import HTML…", |_, tx| {
    crate::files::pick_into(tx, rune::FileDialogOptions { title: tr!("Import HTML").into(), ..Default::default() }.filter("HTML", &["html", "htm"]),
        |s: &mut App, picked, tx| {
            if let Err(error) = picked {
                match &mut s.screen {
                    crate::Screen::Home(h) => h.error = Some(error.to_string()),
                    crate::Screen::Editor(e) => e.status = Some(error.to_string()),
                }
                return None;
            }
            if s.editor().is_none() {
                NEW_DESIGN.2(s, tx);
            }
            s.editor().map(crate::editor::Editor::paste_parent)
        },
        |s: &mut App, parent, files, _| { s.with_editor(|e, db| e.open_html(db, &files, parent.as_deref())); });
});
#[cfg(not(target_os = "macos"))]
const IMPORTS: [FileAction; 7] = [FIGMA_LINK, FIGMA_FILE, PAPER_LINK, SKETCH_FILE, PENPOT_FILE, RELINK, HTML];

#[cfg(target_os = "macos")]
pub fn install_file_menu(app: rune::App<App>) -> rune::App<App> {
    menu_bar().into_iter().fold(app, rune::App::menu_item)
}

/// Sheet's menu bar items, in the current language. Menus keep their English names here: Rune
/// matches its standard menus by them and shows the ones `i18n` gives.
#[cfg(target_os = "macos")]
pub fn menu_bar() -> Vec<rune::MenuItem<App>> {
    let named = |(id, title, action): FileAction| rune::MenuItem::new(crate::i18n::text(title), action).id(id);
    let item = |action: FileAction| named(action).menu("File");
    vec![
        rune::MenuItem::new(tr!("Check for Updates…"), |s: &mut App, tx| {
        s.check_for_updates();
        tx.animated();
    }).id("app/updates").after("orderFrontStandardAboutPanel:"),
        item(NEW_DESIGN),
        item(PROJECT),
        rune::MenuItem::separator().menu("File"),
        item(FIGMA_LINK),
        item(FIGMA_FILE),
        item(PAPER_LINK),
        item(SKETCH_FILE),
        item(PENPOT_FILE),
        item(RELINK),
        item(HTML),
        item(("file/close-tab", "Close Tab", |s, _| {
            if let Some(id) = s.editor().map(|e| e.design.id.clone()) {
                s.close_tab(&id);
            }
        })),
        item(("file/save", "Save", |s, _| crate::projects::save(s))),
        item(("file/export", "Export…", |s, _| {
            s.with_editor(|e, db| e.set_right(db, crate::editor::RightTab::Export));
        })),
        rune::MenuItem::new(tr!("Zoom to Fit"), |s: &mut App, _| {
            if let Some(e) = s.editor_mut() {
                e.agent_motion.pause_follow();
                e.fit();
            }
        }).id("view/fit").menu("View"),
        rune::MenuItem::new(tr!("Zoom to Selection"), |s: &mut App, _| {
            if let Some(e) = s.editor_mut() { e.zoom_to_selection(); }
        }).id("view/selection").menu("View"),
        rune::MenuItem::new(tr!("Actual Size"), |s: &mut App, _| {
            if let Some(e) = s.editor_mut() {
                e.zoom_about([e.viewport[2] * 0.5, e.viewport[3] * 0.5], 1.0 / e.zoom);
            }
        }).id("view/actual-size").menu("View"),
        rune::MenuItem::separator().menu("View"),
        named(RULERS).menu("View"),
        named(LAYOUT_GRIDS).menu("View"),
        named(PIXEL_GRID).menu("View"),
        named(TOGGLE_UI).menu("View"),
        rune::MenuItem::separator().menu("View"),
        rune::MenuItem::new(tr!("Maximize or restore frame"), App::toggle_play).id("view/play").menu("View"),
        rune::MenuItem::new(tr!("Group"), |s: &mut App, _| {
            s.with_editor(|e, db| e.group(db));
        }).id("object/group").menu("Object"),
        named(FRAME_SELECTION).menu("Object"),
        named(WRAP_LAYOUT).menu("Object"),
        rune::MenuItem::new(tr!("Bring Forward"), |s: &mut App, _| {
            s.with_editor(|e, db| e.restack(db, true));
        }).id("object/forward").menu("Object"),
        rune::MenuItem::new(tr!("Ungroup"), |s: &mut App, _| {
            s.with_editor(|e, db| e.ungroup(db));
        }).id("object/ungroup").menu("Object"),
        rune::MenuItem::new(tr!("Align Left"), |s: &mut App, _| {
            s.with_editor(|e, db| e.align_in_parent(db, true, 0.0));
        }).id("object/align-left").menu("Object"),
        rune::MenuItem::new(tr!("Keyboard Shortcuts"), |s: &mut App, _| {
            s.open_settings();
            if let Some(settings) = &mut s.settings {
                settings.section = crate::settings::Section::Shortcuts;
            }
        }).id("help/shortcuts").menu("Help"),
        named(DOCS).menu("Help"),
        named(REPORT_BUG).menu("Help"),
    ]
}

// View, Object and Help commands shared by the macOS menu bar and the File button elsewhere.
pub(crate) const RULERS: FileAction = ("view/rulers", "Rulers", |s, tx| {
    if let Some(e) = s.editor_mut() {
        e.rulers = !e.rulers;
        e.refresh_snap_lines(tx.mods());
    }
});
pub(crate) const LAYOUT_GRIDS: FileAction = ("view/layout-grids", "Design grids", |s, tx| {
    if let Some(e) = s.editor_mut() {
        e.layout_grids = !e.layout_grids;
        e.refresh_snap_lines(tx.mods());
    }
});
pub(crate) const PIXEL_GRID: FileAction = ("view/pixel-grid", "Pixel Grid", |s, _| {
    if let Some(e) = s.editor_mut() {
        e.pixel_grid = !e.pixel_grid;
        if e.pixel_grid && e.zoom < crate::editor_view::PIXEL_GRID_ZOOM {
            e.status = Some(format!("The pixel grid shows from {:.0}% zoom. Zoom in to see it.", crate::editor_view::PIXEL_GRID_ZOOM * 100.0));
        }
    }
});
pub(crate) const TOGGLE_UI: FileAction = ("view/toggle-ui", "Show/Hide UI", |s, _| {
    if let Some(e) = s.editor_mut() { e.toggle_ui(); }
});
pub(crate) const FRAME_SELECTION: FileAction = ("object/frame", "Frame Selection", |s, _| s.with_editor(|e, db| e.frame_selection(db)));
pub(crate) const WRAP_LAYOUT: FileAction = ("object/wrap-layout", "Wrap in Auto Layout…", |s, _| s.with_editor(|e, _| e.preview_wrap()));
const DOCS: FileAction = ("help/docs", "Sheet Documentation", |s, tx| open_link(s, tx, "https://github.com/DeepanshuMishraa/sheet#readme"));
const REPORT_BUG: FileAction = ("help/bug", "Report a Bug…", |s, tx| open_link(s, tx, "https://github.com/DeepanshuMishraa/sheet/issues/new"));
#[cfg(not(target_os = "macos"))]
const MORE: [FileAction; 8] = [RULERS, LAYOUT_GRIDS, PIXEL_GRID, TOGGLE_UI, FRAME_SELECTION, WRAP_LAYOUT, DOCS, REPORT_BUG];

fn open_link(s: &mut App, tx: &mut Tx, url: &str) {
    if let Err(err) = tx.open_url(url) {
        let message = format!("Could not open {url} ({err}). Open it in your browser.");
        match s.editor_mut() {
            Some(e) => e.status = Some(message),
            None => eprintln!("{message}"),
        }
    }
}

// Rune's native menu bar is unavailable with Sheet's custom titlebar off macOS.
#[cfg(not(target_os = "macos"))]
pub fn file_button(t: &Theme) -> El {
    crate::widgets::ghost(t, "file/menu", tr!("File")).on_press(|app: &mut App| {
        app.open_menu(file_menu(&app.prefs.shortcuts, app.editor().is_some(), crate::LINKED));
    })
}

#[cfg(not(target_os = "macos"))]
fn file_menu(keys: &Bindings, editing: bool, linked: bool) -> Menu {
    use crate::icons::imports;
    let item = |(id, title, _): FileAction| Item::new(id, crate::i18n::text(title));
    let mut menu = Menu::new("file/menu", |app, picked, tx| {
        #[cfg(target_arch = "wasm32")]
        if picked == "log-out" { return crate::web::ask_log_out(app); }
        if let Some((_, _, action)) = std::iter::once(NEW_DESIGN).chain(IMPORTS).chain(MORE)
            .find(|(id, _, _)| *id == picked)
        {
            action(app, tx);
        }
    })
    .item(item(NEW_DESIGN).icon(&solid::FILE_PLUS).keys(keys, Command::New))
    .separator();
    if !linked {
        menu = menu.item(item(FIGMA_LINK).logo(&imports::FIGMA).keys(keys, Command::FigmaLink));
    }
    menu = menu.item(item(FIGMA_FILE).logo(&imports::FIGMA).keys(keys, Command::FigmaFile));
    if !linked {
        menu = menu.item(item(PAPER_LINK).logo(&imports::PAPER).keys(keys, Command::PaperLink));
    }
    menu = menu.item(item(SKETCH_FILE).logo(&imports::SKETCH))
        .item(item(PENPOT_FILE).logo(&imports::PENPOT))
        .item(item(HTML).icon(&solid::CODE_XML).keys(keys, Command::Html));
    if editing {
        if !linked { menu = menu.item(item(RELINK).icon(&solid::LINK)); }
        menu = menu.separator()
            .item(item(RULERS).icon(&solid::RULER).keys(keys, Command::Rulers))
            .item(item(LAYOUT_GRIDS).icon(&solid::GRID_3X3).keys(keys, Command::LayoutGrids))
            .item(item(PIXEL_GRID).icon(&solid::GRID_3X3).keys(keys, Command::PixelGrid))
            .item(item(TOGGLE_UI).icon(&solid::SIDEBAR_BOTH).keys(keys, Command::ToggleUi))
            .item(item(FRAME_SELECTION).icon(&solid::FRAME).keys(keys, Command::FrameSelection))
            .item(item(WRAP_LAYOUT).icon(&solid::FRAME).keys(keys, Command::Wrap));
    }
    menu = menu.separator()
        .item(item(DOCS).icon(&solid::BOOK_OPEN))
        .item(item(REPORT_BUG).icon(&solid::BUG));
    if linked {
        menu = menu.separator().item(Item::new("log-out", tr!("Log out…")).icon(&solid::LINK));
    }
    menu
}

pub struct Menu {
    pub anchor: Anchor,
    pub entries: Vec<Entry>,
    pub pick: Pick,
    pub expanded: Option<String>,
    /// A preference the user can change without closing the menu.
    pub footer: Option<fn(&Theme, &App) -> El>,
    /// Long pickers keep their exact dimensions and key order while open.
    long: Option<(f32, u64)>,
}

impl Menu {
    pub fn new(anchor: impl Into<Anchor>, pick: impl Fn(&mut App, &str, &mut Tx) + 'static) -> Menu {
        Menu { anchor: anchor.into(), entries: Vec::new(), pick: Rc::new(pick), expanded: None, footer: None, long: None }
    }
    pub fn item(mut self, item: Item) -> Menu {
        self.entries.push(Entry::Item(item));
        self
    }
    pub fn separator(mut self) -> Menu {
        self.entries.push(Entry::Separator);
        self
    }
    pub fn heading(mut self, title: impl Into<String>) -> Menu {
        self.entries.push(Entry::Heading(title.into()));
        self
    }

    /// The ids of every item, in order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Item(i) => Some(i.id.as_str()),
            _ => None,
        })
    }
}

const POINT_KEY: &str = "menu/point";
const SUBMENU: &str = "menu/submenu";
const RADIUS: f32 = 15.0;
const INSET: f32 = 6.0;
const ROW_PAD: f32 = 9.0;
const MAX_WIDTH: f32 = 320.0;
/// Fits the longest right-click menu at the smallest window height.
const MAX_HEIGHT: f32 = 540.0;
const MIN_WIDTH: f32 = 178.0;
const GAP: f32 = 6.0;
const LABEL: rune::TextStyle = rune::TextStyle { weight: 475.0, ..ty::MEDIUM };

fn item_width(item: &Item) -> f32 {
    let mut width = rune::text::measure(&item.label, &[], LABEL, None).0 + 2.0 * (INSET + ROW_PAD) + 4.0;
    // A glyph and the check each take 16 points and a gap of 9.
    if item.mark.is_some() { width += 25.0; }
    if matches!(item.tone, Tone::Choice(_)) || !item.children.is_empty() { width += 25.0; }
    if item.uncommitted { width += 15.0; }
    if let Some(detail) = &item.detail {
        width += rune::text::measure(detail, &[], ty::SM, None).0 + 24.0;
    }
    width.ceil().min(MAX_WIDTH)
}

impl Entry {
    fn height(&self) -> f32 {
        match self {
            Self::Item(_) => 30.,
            Self::Heading(_) => 24.,
            Self::Separator => 9.,
        }
    }

    fn row(&self, theme: &Theme, n: usize, menu: &Menu, app: &App) -> El {
        match self {
            Self::Separator => el().w_full().py(4.0).px(ROW_PAD).child(el().w_full().h(1.0).fill(theme.edge)),
            Self::Heading(title) => row().w_full().h(24.0).px(ROW_PAD).items_center()
                .child(label(title.clone(), ty::LABEL, theme.muted_fg)),
            Self::Item(item) => item_row(theme, item, n, menu, app),
        }
    }
}

fn long_picker(menu: &Menu) -> Option<(f32, u64)> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if menu.entries.len() <= 64 || !matches!(menu.anchor, Anchor::Key(_)) || menu.footer.is_some() {
        return None;
    }
    let mut hash = DefaultHasher::new();
    let mut width = MIN_WIDTH;
    for entry in &menu.entries {
        std::mem::discriminant(entry).hash(&mut hash);
        if let Entry::Item(item) = entry {
            if !item.children.is_empty() { return None; }
            item.id.hash(&mut hash);
            if width < MAX_WIDTH { width = width.max(item_width(item)); }
        }
    }
    Some((width, hash.finish()))
}

/// The Mac design picker can have a row for every open design. Build just
/// the visible rows, retaining the same item keys, labels and separators.
fn picker_rows(theme: Theme, count: usize, version: u64) -> El {
    fn entry(s: &App, n: usize) -> Option<&Entry> { s.menu.as_ref()?.entries.get(n) }
    col().key("menu/rows").w_full().growth(rune::GrowthSpec::default())
        .virtual_rows(count, 30.,
            move |s: &App, n| match entry(s, n) {
                Some(Entry::Item(item)) => item.key(n).into(),
                _ => format!("menu/divider/{n}").into(),
            },
            move |s: &App, n| {
                let Some(menu) = &s.menu else { return el() };
                menu.entries.get(n).map_or_else(el, |e| e.row(&theme, n, menu, s))
            })
        .virtual_rows_version(version)
        .virtual_row_heights(move |s: &App, n| entry(s, n).map(Entry::height))
        .virtual_row_heights_version(version)
        .virtual_row_labels(move |s: &App, n| match entry(s, n) {
            Some(Entry::Item(item)) => item.label.as_str().into(),
            _ => "".into(),
        })
}

/// Menus can sit over detailed artwork. Blur the canvas under the panel once,
/// keeping the type and glyphs fully opaque even on a vibrant window.
pub(crate) fn surface(t: &Theme, panel: El, radius: f32) -> El {
    let [highlight, contact, ambient] = elevation(t);
    let panel = panel.radius(radius).continuous_corners()
        .border(0.5, if t.dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.11) })
        .box_shadow(highlight).box_shadow(contact).box_shadow(ambient);
    if t.vibrancy {
        panel.fill(t.float.alpha(if t.dark { 0.86 } else { 0.80 })).backdrop_blur(36.0)
    } else {
        panel.fill(t.float)
    }
}

/// The open menu, drawn over everything: a clear layer that closes it on a press, the point it
/// hangs from (for a right-click), and the panel.
pub fn view(t: &Theme, menu: &Menu, app: &App, window: f32) -> El {
    let (anchor_key, point) = match &menu.anchor {
        Anchor::Key(k) | Anchor::Above(k) | Anchor::BelowEnd(k) => (k.clone(), None),
        Anchor::Point([x, y]) => {
            // Near the bottom a right-click menu moves up instead of shrinking to a scroll.
            let height = 2.0 * INSET + menu.entries.iter().map(Entry::height).sum::<f32>();
            let lowest = (window - height.min(MAX_HEIGHT) - GAP - 14.0).max(0.0);
            (POINT_KEY.to_owned(), Some(el().key(POINT_KEY).absolute(*x, y.min(lowest)).size(1.0, 1.0)))
        }
    };
    let branches = menu.long.is_none() && menu.entries.iter().any(|e| matches!(e, Entry::Item(i) if !i.children.is_empty()));
    let mut flyout = None;
    let mut list = col().w_full().padding(INSET);
    let mut min_width = MIN_WIDTH;
    if let Some((width, version)) = menu.long {
        min_width = width;
        list = list.child(picker_rows(*t, menu.entries.len(), version));
    } else {
        for (n, entry) in menu.entries.iter().enumerate() {
            let mut r = entry.row(t, n, menu, app);
            if let Entry::Item(item) = entry {
                if min_width < MAX_WIDTH { min_width = min_width.max(item_width(item)); }
                if branches {
                    let expand = (item.enabled && !item.children.is_empty()).then(|| item.id.clone());
                    let key = item.key(n);
                    if expand.is_some() && menu.expanded == expand {
                        flyout = Some(submenu(t, item, key.clone(), menu, app));
                    }
                    let delay = if expand.is_some() { 70 } else { 180 };
                    r = r.hover_delays(Duration::from_millis(delay), Duration::ZERO)
                        .on_hover_change(move |s: &mut App, inside, tx| {
                            if inside && let Some(m) = &mut s.menu && m.expanded != expand {
                                m.expanded = expand.clone();
                                tx.focus(key.clone(), false);
                            }
                        });
                }
            }
            list = list.child(r);
        }
    }
    if let Some(footer) = menu.footer {
        list = list.child(footer(t, app));
    }
    let mut panel = col().key("menu/panel").role("menu").min_w(min_width).max_w(MAX_WIDTH);
    let dropdown = matches!(menu.anchor, Anchor::BelowEnd(_));
    if !dropdown { panel = panel.clip_rounded(RADIUS); }
    if branches || dropdown {
        panel = panel.focus_group().on_focus_group_move(|s: &mut App, _, _| {
            if let Some(m) = &mut s.menu { m.expanded = None; }
        }).on_escape(|s: &mut App, tx| {
            if let Some(Menu { anchor: Anchor::Key(key) | Anchor::BelowEnd(key), .. }) = s.menu.take() { tx.focus(key, true); }
        });
    }
    let (side, align, gap) = if matches!(menu.anchor, Anchor::Above(_)) {
        panel = panel.focus_group().focus_return(anchor_key.clone()).modal(true, |s: &mut App| s.menu = None);
        // The toolbar extends six points beyond its buttons.
        (Side::Top, Align::Center, 6.0 + 8.0)
    } else if dropdown {
        (Side::Bottom, Align::End, GAP)
    } else {
        (Side::Bottom, Align::Start, GAP)
    };
    let panel = surface(t, panel, RADIUS)
        .child(col().key("menu/scroll").w_full().shrink().min_h(0.0).max_h(MAX_HEIGHT).scroll(rune::ScrollSpec::default()).child(list))
        .anchored_fit(anchor_key, side, align, gap)
        .animated_changes()
        .transition(Transition::scale(0.98).combined(Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .enter_in_instant()
        .on_press(|_: &mut App| {});
    let mut layer = el().key("menu/layer").absolute(0.0, 0.0).w_full().h_full().on_press(|s: &mut App| s.menu = None).on_secondary_press(
        |s: &mut App, _p: rune::PointerPress, _tx: &mut Tx| s.menu = None,
    );
    if let Some(p) = point {
        layer = layer.child(p);
    }
    layer.child(panel).children(flyout)
}

fn submenu(t: &Theme, parent: &Item, key: String, menu: &Menu, app: &App) -> El {
    let items = parent.children.iter().enumerate().map(|(n, item)| item_row(t, item, n, menu, app));
    let panel = surface(t, col().clip_rounded(RADIUS).key(SUBMENU).role("menu").label(parent.label.clone()).focus_group()
        .w(154.0).padding(INSET).children(items), RADIUS)
        .anchored(key.clone(), Side::Right, Align::Center, INSET + 3.0);
    let close = move |s: &mut App, tx: &mut Tx| {
        if let Some(m) = &mut s.menu { m.expanded = None; }
        tx.focus(key.clone(), true);
    };
    let back = close.clone();
    panel.on_escape(close)
        .on_key(move |s: &mut App, ev, tx| {
            if ev.key != Key::Left { return false; }
            back(s, tx);
            true
        })
        .on_press(|_: &mut App| {})
}

fn item_row(t: &Theme, item: &Item, n: usize, menu: &Menu, _app: &App) -> El {
    let danger = item.enabled && item.tone == Tone::Destructive;
    let ink = if danger { t.destructive } else { t.ink };
    let mut r = row().key(item.key(n)).w_full().h(30.0)
        .px(ROW_PAD).gap(9.0).radius(RADIUS - INSET).continuous_corners().items_center();
    r = match item.tone {
        Tone::Choice(on) => r.role("menuitemradio").checked(on),
        #[cfg(target_os = "macos")]
        Tone::Highlight(on) => {
            let row = r.role("menuitemradio").checked(on);
            if on { row.fill(t.selection.alpha(if t.dark { 0.23 } else { 0.13 })) } else { row }
        }
        _ => r.role("menuitem"),
    };
    if let Some(mark) = &item.mark {
        let glyph = match mark {
            Mark::Glyph(symbol) | Mark::Logo(symbol) => rune::icon(symbol, 16.0).color(ink),
            Mark::Library(lib, name, variant) => crate::icons::library_icon(*lib, name, *variant, 16.0, ink),
            Mark::Agent(agent) => agent_logo(*agent, 16.0, ink),
            #[cfg(target_os = "macos")]
            Mark::Tab(id) => el().size(16., 16.).center().children(crate::tabs::working_mark(
                _app, id, "picker", _app.editor().is_some_and(|ed| ed.agent_motion.reduced.get()),
            )),
        };
        r = r.child(glyph.opacity(if danger || matches!(mark, Mark::Logo(_)) { 1.0 } else { 0.76 }));
    }
    r = r.child(label(item.label.clone(), LABEL, ink)
        .truncate().help_when_truncated(item.label.clone()).grow(1.0).min_w(0.0));
    if item.uncommitted {
        r = r.child(crate::widgets::uncommitted_dot(t));
    }
    r = if let Some(detail) = &item.detail {
        let style = match item.tone {
            #[cfg(target_os = "macos")]
            Tone::Highlight(_) => ty::SM.features("'tnum' 1"),
            _ => ty::SM,
        };
        r.label(format!("{}, {detail}", item.label)).child(label(detail.clone(), style, t.ink.alpha(0.64)))
    } else {
        r.label(item.label.clone())
    };
    if item.tone == Tone::Choice(true) {
        r = r.child(rune::icon(&solid::CHECK, 16.0).color(t.ink));
    }
    if !item.enabled {
        return r.disabled(true).opacity(0.4);
    }
    let hover = ink.alpha(if danger { 0.11 } else if t.dark { 0.09 } else { 0.06 });
    let id = item.id.clone();
    r = r.felt().hover(hover).press(ink.alpha(0.15)).focusable(true).motion(mo::HOVER);
    if !item.children.is_empty() {
        let open = menu.expanded.as_ref() == Some(&id);
        let expand = move |s: &mut App, tx: &mut Tx| {
            if let Some(m) = &mut s.menu { m.expanded = Some(id.clone()); }
            tx.focus_when_shown(SUBMENU, tx.by_keys());
        };
        if open { r = r.fill(hover).controls(SUBMENU); }
        return r.has_popup(rune::HasPopup::Menu).expanded(open)
            .child(rune::icon(&solid::CHEVRON_RIGHT, 14.0).color(t.muted_fg).a11y_hidden())
            .on_press(expand.clone())
            .on_key(move |s: &mut App, ev, tx| {
                if ev.key != Key::Right { return false; }
                expand(s, tx);
                true
            });
    }
    let pick = menu.pick.clone();
    r.on_press(move |s: &mut App, tx: &mut Tx| {
        s.menu = None;
        pick(s, &id, tx);
    })
}

impl App {
    /// Opens `menu`, closing any other.
    pub fn open_menu(&mut self, mut menu: Menu) {
        menu.long = long_picker(&menu);
        if let Some(ed) = self.editor_mut() { ed.nav.close(); }
        self.menu = Some(menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_picker_reveals_and_activates_a_distant_item_across_sections() {
        let mut app = App::init_at(":memory:".into(), true);
        let mut menu = Menu::new("picker", |s, id, _| s.clipboard_html = id.to_owned());
        for i in 0..1000 {
            if i == 500 { menu = menu.separator().heading("More designs"); }
            menu = menu.item(Item::new(format!("switch/{i}"), format!("Design {i}")).checked(i == 999));
        }
        app.open_menu(menu);
        let mut rt = rune::Runtime::new(app, |s, _| {
            el().w_full().h_full().child(el().key("picker").size(90., 32.))
                .children(s.menu.as_ref().map(|m| view(&Theme::dark(), m, s, 800.)))
        }, (1240., 800.), rune::Env::default());
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.25);
        let last = "menu/item/1001/switch/999";
        assert!(rt.find("menu/item/0/switch/0").is_some());
        assert!(rt.find(last).is_none());
        rt.update(|_, tx| tx.scroll_into_view_in("menu/scroll", last));
        rt.frame(1. / 60.);
        rt.settle_all();
        rt.frame(0.25);
        let ([_, top, _, h], _) = rt.presented("menu/scroll").expect("viewport");
        let ([_, y, _, item], _) = rt.presented(last).expect("last choice");
        assert!(y >= top && y + item <= top + h + 0.5);
        rt.click(last);
        assert!(rt.state.menu.is_none());
        assert_eq!(rt.state.clipboard_html, "switch/999");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn file_menu_only_offers_commands_for_the_current_screen_and_platform() {
        let keys = Bindings::default();
        for linked in [false, true] {
            for editing in [false, true] {
                let menu = file_menu(&keys, editing, linked);
                let mut expected = vec![NEW_DESIGN.0];
                if !linked { expected.push(FIGMA_LINK.0); }
                expected.push(FIGMA_FILE.0);
                if !linked { expected.push(PAPER_LINK.0); }
                expected.extend([SKETCH_FILE.0, PENPOT_FILE.0, HTML.0]);
                if editing && !linked { expected.push(RELINK.0); }
                if editing {
                    expected.extend([RULERS.0, LAYOUT_GRIDS.0, PIXEL_GRID.0, TOGGLE_UI.0, FRAME_SELECTION.0, WRAP_LAYOUT.0]);
                }
                expected.extend([DOCS.0, REPORT_BUG.0]);
                if linked { expected.push("log-out"); }
                assert_eq!(menu.ids().collect::<Vec<_>>(), expected);
                assert!(!menu.entries.windows(2).any(|pair| matches!(pair, [Entry::Separator, Entry::Separator])));
            }
        }
    }

    #[test]
    fn a_right_click_near_the_bottom_shows_the_whole_menu() {
        for (window, y) in [(800., 420.), (800., 780.), (620., 600.), (900., 20.)] {
            let mut app = App::init_at(":memory:".into(), true);
            let mut menu = Menu::new(Anchor::Point([640., y]), |_, _, _| {});
            for i in 0..16 {
                if i % 5 == 4 { menu = menu.separator(); }
                menu = menu.item(Item::new(format!("i{i}"), format!("Item {i}")));
            }
            app.open_menu(menu);
            let mut rt = rune::Runtime::new(app, crate::view, (1280., window), rune::Env::default());
            rt.frame(0.);
            rt.settle_all();
            rt.frame(0.5);
            let ([_, top, _, height], _) = rt.presented("menu/scroll").expect("menu");
            let ([_, last, _, row], _) = rt.presented("menu/item/18/i15").expect("last item");
            assert!(top >= 0. && last + row <= top + height && top + height <= window, "{window} {y}: {top} {height} {last}");
        }
    }
}
