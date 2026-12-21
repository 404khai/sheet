//! Home actions, sort and layout controls, and the empty library.

use rune::{El, Tx, col, el, row};

use super::{Home, greeting};
use crate::App;
use crate::icons::icon;
use crate::menu::{Item, Menu, import_button};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, Seg, label, primary_icon, segmented};

fn actions(t: &Theme, s: &App) -> El {
    let new = primary_icon(t, "home/new", "plus", "New design")
        .h(36.0).radius(11.0).pl(13.0).pr(16.0).label("New design")
        .help(s.prefs.shortcuts.hint(crate::Command::New, "New design"))
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.create();
            crate::tabs::reveal_active(s, tx);
        });
    row().key("home/actions").items_center().gap(10.0).child(import_button(t)).child(new)
}

fn sort(t: &Theme, by_name: bool) -> El {
    let title = if by_name { "Name" } else { "Last edited" };
    row().key("home/sort").h(30.0).px(8.0).gap(5.0).items_center()
        .radius(9.0).hover(t.hover).hover_group_pointer().felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .focusable(true).label(format!("Sort by {title}"))
        .child(label(title, ty::SM, t.muted_fg).group_color(t.ink))
        .child(icon("chevron-down", 12.0, t.muted_fg).group_color(t.ink))
        .on_press(move |s: &mut App| {
            let menu = Menu::new("home/sort", |s, id, tx| s.with_home(|h, _| {
                let by_name = id == "name";
                if by_name != h.by_name {
                    h.by_name = by_name;
                    h.hovered = None;
                    h.viewport_changed();
                    tx.scroll_to_instant("home/scroll", 0.0, 0.0);
                }
            }))
                .item(Item::new("recent", "Last edited").checked(!by_name))
                .item(Item::new("name", "Name").checked(by_name));
            s.open_menu(menu);
        })
}

fn layout(t: &Theme, list: bool) -> El {
    let choices = [("grid", "Grid view"), ("list", "List view")].map(|(icon, name)| {
        Seg { id: icon.into(), icon: Some(icon), label: String::new(), help: Some(name.into()) }
    });
    segmented(t, "home/layout", choices.into(), if list { "list" } else { "grid" }, |s, id, tx| {
        s.with_home(|h, _| {
            h.list_view = id == "list";
            h.hovered = None;
            h.viewport_changed();
            tx.scroll_to_instant("home/scroll", 0.0, 0.0);
        });
    }).w(74.0).focus_group().focus_follows().label("Design layout")
}

pub(super) fn bar(t: &Theme, s: &App, h: &Home, compact: bool) -> El {
    let count = el().key("home/count").h(19.0).min_w(20.0).px(5.0).radius(6.0).center().fill(t.field)
        .child(label(h.designs.len().to_string(), ty::MONO_CAPS, t.muted_fg));
    let filters = row().w_full().gap(8.0).items_center()
        .child(label("Designs", rune::TextStyle { size: 15.0, ..ty::TITLE }, t.ink).role("heading"))
        .child(count)
        .child(el().grow(1.0))
        .children((h.designs.len() > 1).then(|| sort(t, h.by_name)))
        .child(layout(t, h.list_view));
    let size = if compact { 40.0 } else { 48.0 };
    let heading = row().w_full().items_center().gap(if compact { 8.0 } else { 12.0 })
        .child(el().size(size * 0.82, size).center().child(s.prefs.app_icon.view(size)))
        .child(label(greeting(), if compact { ty::TITLE } else { ty::HEADING }, t.ink)
            .role("heading").grow(1.0).min_w(0.0).truncate_fade())
        .child(actions(t, s));
    col().key("home/header").w_full().pt(if compact { 8.0 } else { 16.0 }).gap(if compact { 12.0 } else { 22.0 })
        .child(heading).child(filters)
}

pub(super) fn welcome(t: &Theme, s: &App, compact: bool) -> El {
    col().w_full().items_center()
        .child(crate::onboarding::library_art(t, if compact { 0.36 } else { 0.60 }))
        .child(label(greeting(), if compact { ty::HEADING } else { ty::DISPLAY }, t.ink)
            .role("heading").mt(if compact { 8.0 } else { 18.0 }).truncate_fade())
        .child(label("Start with a blank canvas or import a design from Figma.", ty::MEDIUM, t.muted_fg).mt(6.0))
        .child(actions(t, s).mt(if compact { 16.0 } else { 24.0 }))
}
