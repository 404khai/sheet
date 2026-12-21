//! One tab per open design, in a picker in the Mac editor and a strip elsewhere.
//! Tabs wait behind the current design with their history, camera and selection.
//! ⌘W closes the current tab. ⌃⇥ and ⌃⇧⇥ (or
//! ⌘⇧] and ⌘⇧[) step through the tabs, and ⌘1 to ⌘9 jump to one. The titlebar's Home button
//! goes back to the files.

use rune::{El, el, row, text_input};

use crate::widgets::Felt;
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{field_input, label};

/// The tab on screen: clear lens glass with Liquid Glass on (macOS), like the rest of the
/// titlebar chrome. Otherwise a soft tint and hairline in dark mode; in light mode an ink tint
/// vanishes into the pale vibrancy, so the tab is a white chip with a hairline and contact shadow.
/// Call it before adding content: the glass goes in as the first child, under it.
fn raised(t: &Theme, e: El) -> El {
    if t.lens() {
        return e.child(crate::lens::glass_layer(crate::lens::Glass::clear(t.dark), 7.0));
    }
    if t.dark {
        return e.fill(t.ink.alpha(0.13))
            .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: t.ink.alpha(0.14), inset: false });
    }
    e.fill(rune::Color::WHITE.alpha(0.6))
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: rune::Color::BLACK.alpha(0.1), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: rune::Color::BLACK.alpha(0.08), inset: false })
}

fn tab_shell(t: &Theme, key: String, on: bool) -> El {
    let e = row().key(key).h(28.0).gap(4.0).radius(7.0).continuous_corners().items_center()
        .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER).hover_group_pointer();
    // A tab behind the one on screen (every tab, from the files) still reads as an open tab: a
    // faint wash of the vibrancy, deepening on hover.
    if on { raised(t, e) } else { e.fill(crate::theme::wash(t)).hover(t.hover) }
}

/// Read the current activity when painting, including while the picker stays open.
pub(crate) fn working_mark(app: &App, id: &str, surface: &str, reduced: bool) -> Option<El> {
    use crate::agent_motion::dither;
    let now = sheet_db::now_ms();
    let working = app.presence.in_design(id, now).iter().any(|a| dither::working(a, now))
        || app.editor().into_iter().chain(app.background.iter().map(Box::as_ref))
            .any(|ed| ed.design.id == id && ed.recent_tab_activity(now));
    working.then(|| dither::dots(&format!("{surface}/{id}"), 11., dither::frame(reduced)))
}

/// One design's tab: its name, and a close button. While an agent works in the
/// design, the working mark leads the name, on tabs in the background as well.
fn design_tab(t: &Theme, app: &App, id: &str, name: &str, on: bool, reduced: bool) -> El {
    let mark = working_mark(app, id, "tab", reduced).map(|mark| mark.mr(2.));
    let sharing = !on && app.background.iter().any(|e| e.design.id == id && e.sharing.live());
    let open_id = id.to_owned();
    let close_id = id.to_owned();
    let name_el = match app.editor().filter(|_| on).and_then(|e| e.name_edit.as_ref()) {
        Some(edit) => el_name_field(t, edit),
        None => label(name.to_owned(), ty::SM, if on { t.ink } else { t.muted_fg }).truncate().shrink().min_w(0.0).group_color(t.ink),
    };
    // The close button shows on the tab on screen, and on others while hovered.
    let close = row().key(format!("tab/close/{id}")).size(18.0, 18.0).radius(5.0).center().hover(t.hover).focusable(true).felt().label("Close tab")
        .group_opacity(if on { 1.0 } else { 0.0 }, 1.0)
        .child(icon("close", 10.0, t.muted_fg))
        .on_press(move |s: &mut App| s.close_tab(&close_id));
    // Every tab is the same width, as a browser's are, and they narrow together when crowded.
    tab_shell(t, format!("tab/{id}"), on).pl(10.0).pr(5.0).w(180.0).min_w(64.0).shrink()
        .help(if on { "Double-click to rename".to_owned() } else { name.to_owned() })
        .children(mark)
        .children(sharing.then(|| icon("share", 12., t.success).help("Sharing a view-only link")))
        .child(name_el.grow(1.0))
        .child(close)
        .on_press(move |s: &mut App| s.open(&open_id))
        .on_double_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.name_edit = Some(rune::TextEdit::new(e.design.name.clone()));
            }
        })
}

fn el_name_field(t: &Theme, edit: &rune::TextEdit) -> El {
    el().w(140.0).child(field_input(
        t,
        text_input(edit, ty::SM)
            .key("design-name")
            .label("Design name")
            .w_full()
            .color(t.ink)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(e.name_edit.get_or_insert_with(|| rune::TextEdit::new("")))))
            .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename(db))),
        "design-name",
    ).h(24.0))
}

fn tab_name<'a>(app: &'a App, id: &str) -> Option<&'a str> {
    app.editor().into_iter().chain(app.background.iter().map(|ed| ed.as_ref()))
        .find(|ed| ed.design.id == id).map(|ed| ed.design.name.as_str())
}

#[cfg(target_os = "macos")]
const PICKER: &str = "tabs/picker";

#[cfg(target_os = "macos")]
pub fn picking(app: &App) -> bool {
    matches!(app.menu.as_ref().map(|m| &m.anchor), Some(crate::menu::Anchor::Key(key)) if key == PICKER)
}

#[cfg(target_os = "macos")]
fn open_picker(app: &mut App) {
    use crate::icons::solid;
    use crate::menu::{Item, Menu};
    use crate::shortcuts::Command;
    let keys = &app.prefs.shortcuts;

    let Some(active) = app.editor() else { return };
    let mut menu = Menu::new(PICKER, |s, id, tx| match id {
        "new" => s.create(),
        "rename" => {
            if let Some(ed) = s.editor_mut() {
                ed.name_edit = Some(rune::TextEdit::new(ed.design.name.clone()));
                tx.focus("design-name", true);
            }
        }
        "close" => {
            if let Some(id) = s.editor().map(|ed| ed.design.id.clone()) { s.close_tab(&id); }
        }
        _ => {
            if let Some(tab) = id.strip_prefix("switch/") { s.open(tab); }
        }
    }).item(Item::new("new", "New Tab").icon(&solid::PLUS).keys(keys, Command::New));
    if app.tab_order.len() > 1 {
        menu = menu.separator();
        for (n, id) in app.tab_order.iter().enumerate() {
            let Some(name) = tab_name(app, id) else { continue };
            let mut item = Item::new(format!("switch/{id}"), name).tab(id, id == &active.design.id);
            if n < 8 { item = item.keys(keys, Command::TABS[n]); }
            else if n + 1 == app.tab_order.len() { item = item.keys(keys, Command::LastTab); }
            menu = menu.item(item);
        }
    }
    app.open_menu(menu.separator()
        .item(Item::new("rename", "Rename Design…").icon(&solid::PENCIL).keys(keys, Command::Rename))
        .item(Item::new("close", "Close Tab").icon(&solid::X).keys(keys, Command::Close)));
}

#[cfg(target_os = "macos")]
pub fn picker(t: &Theme, app: &App, ed: &crate::editor::Editor, pill: El, max_width: f32) -> El {
    if let Some(edit) = &ed.name_edit {
        return pill.px(6.).child(el_name_field(t, edit));
    }
    let name = &ed.design.name;
    let mark = working_mark(app, &ed.design.id, "tab", ed.agent_motion.reduced.get());
    pill.key(PICKER).max_w(max_width).pl(12.).pr(10.).gap(7.)
        .label(format!("{name}, switch tabs")).help("Switch tabs or open a new tab")
        .focusable(true).felt().hover_brightness(1.12).press_scale(mo::PRESS)
        .children(mark)
        .child(label(name.clone(), ty::MEDIUM, t.ink).shrink().min_w(0.).truncate())
        .child(icon("chevron-down", 12., t.muted_fg))
        .on_press(open_picker)
}

/// The open designs in strip order, in a row that scrolls sideways once they outgrow the bar.
/// `new`, when given, closes the row right after the last tab.
pub fn strip(t: &Theme, app: &App, new: Option<El>, reduced: bool) -> El {
    let mut strip = row().key("tabs").gap(2.0).py(2.0).items_center().animated_changes();
    for id in &app.tab_order {
        let active = app.editor().is_some_and(|e| &e.design.id == id);
        let Some(name) = tab_name(app, id) else { continue };
        strip = strip.child(design_tab(t, app, id, name, active, reduced)
            .transition(rune::Transition::scale(0.94).combined(rune::Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT));
    }
    el().key("tabs/scroll").grow(1.0).min_w(0.0)
        .scroll_x().scroll_x_wheel(true).scroll_edge_fade(16.0).scroll_margin(16.0)
        .child(match new { Some(new) => strip.child(new.ml(2.0)), None => strip })
}

/// Where a step of `step` tabs from `at` lands among `len` tabs, wrapping at the ends. From the
/// file browser (`at` is `None`) a step forward lands on the first tab and back on the last.
fn step_from(len: usize, at: Option<usize>, step: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let len = len as isize;
    let next = match at {
        Some(at) => at as isize + step,
        None if step > 0 => step - 1,
        None => len + step,
    };
    Some(next.rem_euclid(len) as usize)
}

/// Scrolls the strip to the tab on screen, once the next frame has built it.
pub fn reveal_active(app: &App, tx: &mut rune::Tx) {
    if cfg!(target_os = "macos") { return; }
    if let Some(e) = app.editor() {
        tx.scroll_into_view_in("tabs/scroll", format!("tab/{}", e.design.id));
    }
}

impl App {
    /// Shows the tab `step` places along the strip (⌃⇥, ⌃⇧⇥, ⌘⇧] and ⌘⇧[).
    pub fn step_tab(&mut self, step: isize) -> bool {
        let at = self.editor().and_then(|e| self.tab_order.iter().position(|t| *t == e.design.id));
        let Some(next) = step_from(self.tab_order.len(), at, step) else { return false };
        let id = self.tab_order[next].clone();
        self.open(&id);
        true
    }

    /// Shows tab `n` (⌘1 to ⌘8, counting from 1); ⌘9 shows the last, as browsers do.
    pub fn show_tab(&mut self, n: usize) -> bool {
        let at = if n == 9 { self.tab_order.len().checked_sub(1) } else { n.checked_sub(1) };
        let Some(id) = at.and_then(|k| self.tab_order.get(k)).cloned() else { return false };
        self.open(&id);
        true
    }
}
