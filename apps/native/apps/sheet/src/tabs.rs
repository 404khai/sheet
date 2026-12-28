//! One tab per open design, in the Mac editor's design picker (`breadcrumb.rs`) and a strip elsewhere.
//! Tabs wait behind the current design with their history, camera and selection.
//! ⌘W closes the current tab. ⌃⇥ and ⌃⇧⇥ (or
//! ⌘⇧] and ⌘⇧[) step through the tabs, and ⌘1 to ⌘9 jump to one. The titlebar's Home button
//! goes back to the files.

use rune::{El, el, text_input};
#[cfg(not(target_os = "macos"))]
use rune::row;

#[cfg(not(target_os = "macos"))]
use crate::widgets::{Felt, label};
use crate::App;
#[cfg(not(target_os = "macos"))]
use crate::icons::icon;
use crate::theme::{Theme, ty};
#[cfg(not(target_os = "macos"))]
use crate::theme::mo;
use crate::widgets::field_input;

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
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
    #[cfg(not(target_arch = "wasm32"))]
    let working = working || app.inactive.get(id).is_some_and(|tab| tab.active(now));
    working.then(|| dither::dots(&format!("{surface}/{id}"), 11., dither::frame(reduced)))
}

#[cfg(not(target_os = "macos"))]
/// One design's tab: its name, and a close button. While an agent works in the
/// design, the working mark leads the name, on tabs in the background as well.
fn design_tab(t: &Theme, app: &App, id: &str, name: &str, on: bool, reduced: bool) -> El {
    let mark = working_mark(app, id, "tab", reduced).map(|mark| mark.mr(2.));
    let open_id = id.to_owned();
    let close_id = id.to_owned();
    let name_el = match app.editor().filter(|_| on).and_then(|e| e.name_edit.as_ref()) {
        Some(edit) => name_field(t, edit),
        None => label(name.to_owned(), ty::SM, if on { t.ink } else { t.muted_fg }).truncate().shrink().min_w(0.0).group_color(t.ink),
    };
    // The close button shows on the tab on screen, and on others while hovered.
    let close = row().key(format!("tab/close/{id}")).size(18.0, 18.0).radius(5.0).center().hover(t.hover).focusable(true).felt().label(tr!("Close tab"))
        .group_opacity(if on { 1.0 } else { 0.0 }, 1.0)
        .child(icon("close", 10.0, t.muted_fg))
        .on_press(move |s: &mut App| s.close_tab(&close_id));
    // Every tab is the same width, as a browser's are, and they narrow together when crowded.
    tab_shell(t, format!("tab/{id}"), on).pl(10.0).pr(5.0).w(180.0).min_w(64.0).shrink()
        .help(if on { tr!("Double-click to rename").to_owned() } else { name.to_owned() })
        .children(mark)
        .child(name_el.grow(1.0))
        .child(close)
        .on_press(move |s: &mut App| s.open(&open_id))
        .on_double_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.name_edit = Some(rune::TextEdit::new(e.design.name.clone()));
            }
        })
}

pub(crate) fn name_field(t: &Theme, edit: &rune::TextEdit) -> El {
    el().w(140.0).child(field_input(
        t,
        text_input(edit, ty::SM)
            .key("design-name")
            .label(tr!("Design name"))
            .w_full()
            .color(t.ink)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(e.name_edit.get_or_insert_with(|| rune::TextEdit::new("")))))
            .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename(db))),
        "design-name",
    ).h(24.0))
}

#[cfg(not(target_os = "macos"))]
fn tab_name<'a>(app: &'a App, id: &str) -> Option<&'a str> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(tab) = app.inactive.get(id) { return Some(&tab.design.name); }
    app.editor().into_iter().chain(app.background.iter().map(|ed| ed.as_ref()))
        .find(|ed| ed.design.id == id).map(|ed| ed.design.name.as_str())
}

#[cfg(not(target_os = "macos"))]
fn tab(t: &Theme, app: &App, id: &str, reduced: bool) -> El {
    let active = app.editor().is_some_and(|e| e.design.id == id);
    let Some(name) = tab_name(app, id) else { return el() };
    design_tab(t, app, id, name, active, reduced)
        .transition(rune::Transition::scale(0.94).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
}

#[cfg(not(target_os = "macos"))]
/// The open designs in strip order, in a row that scrolls sideways once they outgrow the bar.
/// `new`, when given, closes the row right after the last tab.
pub fn strip(t: &Theme, app: &App, new: Option<El>, reduced: bool) -> El {
    let mut strip = row().key("tabs").gap(2.0).py(2.0).items_center().animated_changes();
    if app.tab_order.len() > 32 {
        // Keep the new-design button at the end of the scrollable content.
        // Stable tab keys let Rune reveal a distant tab by shortcut even
        // while it is outside the mounted range.
        let theme = *t;
        strip = strip.child(row().key("tabs/columns").h(28.).gap(2.).animated_changes()
            .virtual_cols(
                app.tab_order.len(), 180.,
                |s: &App, i| s.tab_order.get(i).map_or_else(Default::default, |id| format!("tab/{id}").into()),
                move |s: &App, i| s.tab_order.get(i).map_or_else(el, |id| tab(&theme, s, id, reduced)),
            )
            .virtual_rows_version(app.tab_prefix)
            .virtual_rows_append_only());
    } else {
        for id in &app.tab_order {
            strip = strip.child(tab(t, app, id, reduced));
        }
    }
    el().key("tabs/scroll").grow(1.0).min_w(0.0)
        .scroll_x().scroll_x_wheel(true).scroll_edge_fade(16.0).scroll_margin(16.0)
        .child(match new { Some(new) => strip.child(new.ml(2.0)), None => strip })
}

#[cfg(all(test, not(target_os = "macos")))]
#[test]
fn a_shortcut_reveals_a_distant_tab_and_its_close_button() {
    let mut app = App::init_at(":memory:".into(), true);
    for i in 0..96 {
        app.create_named(&format!("Design {i}"));
    }
    let first = app.tab_order[0].clone();
    let last = app.tab_order.last().expect("last tab").clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.find(&format!("tab/{first}")).is_some());
    assert!(rt.find(&format!("tab/{last}")).is_none());
    for (n, id) in [(1, &first), (9, &last)] {
        rt.update(|app, tx| {
            assert!(app.show_tab(n));
            reveal_active(app, tx);
        });
        rt.frame(1. / 60.);
        rt.settle_all();
        assert_eq!(&rt.state.editor().expect("editor").design.id, id);
        assert!(rt.find(&format!("tab/{id}")).is_some());
    }
    rt.click(&format!("tab/close/{last}"));
    rt.frame(1. / 60.);
    assert!(!rt.state.tab_order.contains(&last));
    assert_eq!(rt.state.tab_order.len(), 95);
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
