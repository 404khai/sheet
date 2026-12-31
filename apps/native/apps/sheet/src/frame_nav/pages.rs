//! The page in the path, and the picker it opens.

use rune::{Align, El, Key, KeyEvent, ScrollSpec, Side, TextStyle, Tx, canvas, col, el, row};
use sheet_model::PageId;

use super::grid::{PADDING, ringed, tile_shell};
use super::radar::{self, Marks};
use super::{Popover, agent_mark, comment_count, dismiss_popover, preview};
use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
#[cfg(not(target_os = "macos"))]
use crate::widgets::Felt;
use crate::widgets::label;

/// Opens the picker, from the path on macOS and the title bar elsewhere.
pub(crate) const PAGES: &str = "titlebar/pages";
const WIDTH: f32 = 364.;
const GAP: f32 = 4.;
const COLUMNS: usize = 2;
const TILE: f32 = (WIDTH - 2. * PADDING - GAP) / COLUMNS as f32;
pub(super) const ART: [f32; 2] = [TILE - 12., (TILE - 12.) * 9. / 14.];
const ROW: f32 = ART[1] + 48.;
/// A page's name is worth this much of the macOS path.
#[cfg(target_os = "macos")]
const MOST: f32 = 164.;

fn current_name(ed: &Editor) -> String {
    ed.lists().pages.iter().find(|p| p.id == ed.page).map(|p| p.name.clone()).unwrap_or_default()
}

/// The width the page's name wants in the path: padding, a gap and the arrow around it.
#[cfg(target_os = "macos")]
pub(crate) fn segment_width(ed: &Editor) -> f32 {
    (rune::text::measure(&current_name(ed), &[], ty::MEDIUM, None).0.ceil() + 16. + 5. + 10.).min(MOST)
}

fn trigger(trigger: El, ed: &Editor) -> El {
    trigger.label(tr!("Page {{0}}, switch page", current_name(ed))).help(tr!("Switch page"))
        .has_popup(rune::HasPopup::Dialog).expanded(matches!(ed.nav.open, Some(Popover::Pages)))
        .on_press(open)
}

/// The part of the macOS path after the design.
#[cfg(target_os = "macos")]
pub(crate) fn segment(t: &Theme, ed: &Editor, width: f32) -> El {
    trigger(crate::breadcrumb::part(t, PAGES, width, [
        label(current_name(ed), ty::MEDIUM, t.ink).shrink().min_w(0.).truncate(),
    ]), ed)
}

/// The title bar's own control, beside the tabs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn titlebar_button(t: &Theme, ed: &Editor) -> El {
    trigger(row().key(PAGES).h(28.).max_w(170.).min_w(0.).shrink().px(8.).gap(5.).radius(8.).continuous_corners().items_center()
        .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER).hover_group_pointer()
        .child(icon("file", 14., t.muted_fg).group_color(t.ink))
        .child(label(current_name(ed), ty::SM, t.ink).shrink().min_w(0.).truncate())
        .child(icon("chevron-down", 10., t.muted_fg).group_color(t.ink)), ed)
}

pub(super) fn open(s: &mut App, tx: &mut Tx) {
    s.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        ed.nav.open(Popover::Pages);
        focus(&ed.page, tx.by_keys(), tx);
    });
    s.menu = None;
}

fn focus(page: &PageId, ring: bool, tx: &mut Tx) {
    tx.scroll_into_view_in("pages/scroll", tile_key(page));
    tx.focus_when_shown(tile_key(page), ring);
}

fn tile_key(page: &PageId) -> String {
    format!("pages/tile/{}", page.as_deref().unwrap_or("main"))
}

/// Shows another page whole, wherever its camera was left.
fn switch(s: &mut App, page: PageId, tx: &mut Tx) {
    s.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        if ed.canvas_text.is_some() { return; }
        ed.nav.close();
        ed.nav.dismiss();
        ed.switch_page_overview(page, tx);
    });
}

pub(super) fn view(t: &Theme, ed: &Editor) -> El {
    let lists = ed.lists();
    let pages = &lists.pages;
    let theme = *t;
    let busy: Vec<PageId> = ed.working_pages(sheet_db::now_ms()).collect();
    let version = (ed.revision(), ed.canvas_gen, ed.nav.comments_gen, ed.nav.pages.generation(), &ed.page, busy);
    let tiles = col().key("pages/tiles").w_full().gap(GAP)
        .virtual_grid(
            pages.len(), (TILE, ROW),
            |s: &App, i| s.editor().and_then(|ed| ed.lists().pages.get(i).map(|p| tile_key(&p.id))).unwrap_or_default().into(),
            move |s: &App, i| s.editor().map_or_else(el, |ed| tile(&theme, ed, i)),
        )
        .virtual_grid_cols(COLUMNS)
        .virtual_rows_version(version);
    let header = row().w_full().pt(4.).px(5.).pb(9.).gap(7.).items_center()
        .child(label(tr!("Pages"), TextStyle { size: 14., weight: 625., ..ty::SM }, t.ink))
        .child(label(pages.len().to_string(), TextStyle { weight: 450., ..ty::SM }.features("'tnum' 1"), t.muted_fg));
    let panel = col().key("pages/popover").role("dialog").label(tr!("Switch page")).w(WIDTH).padding(PADDING);
    crate::menu::surface(t, panel, 18.).clip_rounded(18.)
        .modal_tx(true, |s: &mut App, tx| { dismiss_popover(s, tx); })
        .child(header)
        .child(col().key("pages/scroll").w_full().shrink().min_h(0.).scroll(ScrollSpec::default()).child(tiles))
        .anchored_fit(PAGES, Side::Bottom, Align::Start, 9.)
        .animated_changes()
        .transition(rune::Transition::offset(0., -4.).combined(rune::Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
}

fn tile(t: &Theme, ed: &Editor, i: usize) -> El {
    let lists = ed.lists();
    let Some(page) = lists.pages.get(i) else { return el() };
    let on = page.id == ed.page;
    let frames = ed.page_map(&page.id);
    let comments = ed.open_threads(&page.id).count();
    let agent = ed.agent_on_page(&page.id, sheet_db::now_ms());
    let counted = match frames.frames.len() {
        0 => tr!("Empty page").to_owned(),
        1 => tr!("1 frame").to_owned(),
        n => tr!("{{0}} frames", n),
    };
    let mut spoken = format!("{}, {counted}", page.name);
    if comments > 0 { spoken = format!("{spoken}, {}", super::comments_text(comments)); }
    if agent { spoken = format!("{spoken}, {}", tr!("Agent active")); }

    let shot = if frames.frames.is_empty() { None } else { ed.page_thumbnail(&page.id, ART) };
    let picture = match shot {
        Some(pixels) => el().size(ART[0], ART[1]).inert().pixels_fit(&pixels, rune::SurfaceFit::Fill),
        None if frames.frames.is_empty() => icon("file", 20., t.muted_fg.alpha(0.45)),
        None => canvas(radar::map(t, &frames.frames, [radar::UNITS[0], radar::UNITS[0] * 9. / 14.], &Marks::default())).size(ART[0], ART[1]),
    };
    let to = page.id.clone();
    tile_shell(t, tile_key(&page.id), TILE, on).label(spoken)
        .child(ringed(t, preview::page_well(t, ed, &page.id, ART), on).child(picture))
        .child(row().w_full().mt(6.).gap(4.).items_center()
            .child(label(page.name.clone(), TextStyle { weight: 560., ..ty::SM }, t.ink).grow(1.).min_w(0.).truncate())
            .children(on.then(|| icon("check", 13., t.selection))))
        .child(row().w_full().mt(1.).gap(5.).items_center()
            .child(label(counted, ty::XS.features("'tnum' 1"), t.muted_fg).grow(1.).min_w(0.).truncate())
            .children((comments > 0).then(|| comment_count(t, comments, 12., t.muted_fg)))
            .children(agent.then(|| agent_mark(t, 12.))))
        .on_key(move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let to = match ev.key {
                Key::Left => i.checked_sub(1),
                Key::Right => Some(i + 1),
                Key::Up => i.checked_sub(COLUMNS),
                Key::Down => Some(i + COLUMNS),
                _ => return false,
            };
            if let Some(page) = to.and_then(|to| s.editor()?.lists().pages.get(to).map(|p| p.id.clone())) { focus(&page, true, tx); }
            true
        })
        .on_press(move |s: &mut App, tx: &mut Tx| switch(s, to.clone(), tx))
}
