//! Home's actions, its options menu and the empty library.

use rune::{El, Tx, col, row};

use super::Home;
use crate::App;
use crate::icons::{icon, solid};
use crate::menu::{FIGMA_FILE, FIGMA_LINK, Item, Menu};
use crate::shortcuts::Command;
use crate::theme::{Theme, ty};
use crate::widgets::{accent_shell, icon_button, label};

/// `compact` leaves only the plus.
pub(super) fn new_design(t: &Theme, s: &App, compact: bool) -> El {
    let button = row().key("home/new").h(30.0).px(if compact { 8.0 } else { 12.0 }).gap(6.0).radius(10.0).continuous_corners().items_center();
    accent_shell(t, button).label(tr!("New design"))
        .help(s.prefs.shortcuts.hint(Command::New, tr!("New design")))
        .child(icon("plus", 14.0, t.accent_fg))
        .children((!compact).then(|| label(tr!("New design"), ty::MEDIUM, t.accent_fg)))
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.create();
            crate::tabs::reveal_active(s, tx);
        })
}

pub(super) fn options(t: &Theme, h: &Home) -> El {
    let (by_name, list) = (h.by_name, h.list_view);
    icon_button(t, "home/options", "more", tr!("Sort, layout and import")).on_press(move |s: &mut App| {
        let keys = &s.prefs.shortcuts;
        let menu = Menu::new("home/options", |s, id, tx| {
            if let Some((_, _, import)) = [FIGMA_LINK, FIGMA_FILE].into_iter().find(|(key, _, _)| *key == id) {
                return import(s, tx);
            }
            s.with_home(|h, _| {
                match id {
                    "recent" | "name" => h.by_name = id == "name",
                    _ => h.list_view = id == "list",
                }
                h.hovered = None;
                h.viewport_changed();
                tx.scroll_to_instant("home/scroll", 0.0, 0.0);
            });
        })
            .item(Item::new("recent", tr!("Last edited")).checked(!by_name))
            .item(Item::new("name", tr!("Name")).checked(by_name))
            .separator()
            .item(Item::new("grid", tr!("Grid")).checked(!list))
            .item(Item::new("list", tr!("List")).checked(list))
            .separator();
        let menu = if crate::LINKED { menu } else { menu.item(Item::new(FIGMA_LINK.0, crate::i18n::text(FIGMA_LINK.1)).icon(&solid::LINK).keys(keys, Command::FigmaLink)) };
        let menu = menu.item(Item::new(FIGMA_FILE.0, crate::i18n::text(FIGMA_FILE.1)).icon(&solid::FILE_IMPORT).keys(keys, Command::FigmaFile));
        s.open_menu(menu);
    })
}

pub(super) fn empty(t: &Theme, h: &Home, compact: bool) -> El {
    let title = match h.projects.iter().find(|p| p.current) {
        Some(project) => tr!("No designs in {{0}} yet", project.name()),
        None => tr!("No designs yet").into(),
    };
    col().w_full().items_center()
        .child(crate::onboarding::library_art(t, if compact { 0.36 } else { 0.60 }))
        .child(label(title, ty::TITLE, t.ink).role("heading").mt(if compact { 8.0 } else { 18.0 }).truncate_fade())
        .children((h.projects.is_empty() && !crate::LINKED).then(|| crate::projects::open_button(t).mt(16.0)))
}
