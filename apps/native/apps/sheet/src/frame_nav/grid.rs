//! Every frame of the page in one place, to search and filter.

use std::rc::Rc;
use std::sync::Arc;

use rune::{El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};

use super::index::FrameIndex;
use super::{Canvas, Dock, Filter, Popover, agent_mark, comment_count, dismiss_popover, preview, spoken, visit, visit_overview};
use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label};

pub(super) const PANEL: &str = "nav/grid";
pub(super) const SEARCH: &str = "nav/search";
pub(super) const ALL: &str = "nav/filter/all";
const RESULTS: &str = "nav/results";
pub(super) const PADDING: f32 = 10.;
const GAP: f32 = 6.;
/// Tile padding, artwork inset and the panel's own padding, around each tile's picture.
const TILE_PADDING: f32 = 6.;
/// Below this the header, search and filters would leave the results no room of their own.
const FIXED: f32 = 128.;

/// Three columns once each still shows a readable picture.
pub(super) fn columns(width: f32) -> usize {
    if width >= 405. { 3 } else { 2 }
}

/// Indices of the frames a search and filter leave, in layer order.
pub(super) fn matches(index: &FrameIndex, agents: &[String], query: &str, filter: Filter) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    index.frames.iter().enumerate().filter(|(i, frame)| {
        (match filter {
            Filter::All => true,
            Filter::Comments => frame.comments > 0,
            Filter::Agents => agents.contains(&frame.id),
        }) && (query.is_empty() || frame.name.to_lowercase().contains(&query) || number(*i).contains(&query))
    }).map(|(i, _)| i).collect()
}

fn number(i: usize) -> String {
    format!("{:02}", i + 1)
}

/// What the open grid lists.
fn listed(ed: &Editor) -> Option<(Arc<FrameIndex>, Vec<usize>)> {
    let Some(Popover::Frames { search, filter }) = &ed.nav.open else { return None };
    let index = ed.frame_index();
    let found = matches(&index, &ed.agent_frames(sheet_db::now_ms()), &search.text, *filter);
    Some((index, found))
}

/// Scrolls the active frame into view when it matches, or the first result otherwise.
pub(super) fn reveal(ed: &Editor, tx: &mut Tx) {
    let Some((index, found)) = listed(ed) else { return };
    let target = ed.current_frame()
        .filter(|id| found.iter().any(|&i| index.frames[i].id == *id))
        .or_else(|| found.first().map(|&i| index.frames[i].id.clone()));
    if let Some(id) = target {
        tx.scroll_into_view_in("nav/scroll", tile_key(&id));
    }
}

pub(super) fn view(t: &Theme, ed: &Editor, search: &TextEdit, filter: Filter, canvas: &Canvas, dock: &Dock) -> Option<El> {
    let [left, top, width, height] = canvas.grid(dock, &dock.scrubber?);
    let index = ed.frame_index();
    let agents = ed.agent_frames(sheet_db::now_ms());
    let found = Rc::new(matches(&index, &agents, &search.text, filter));
    let shown = found.len();
    let count = if shown == index.len() { shown.to_string() } else { tr!("{{0}} of {{1}}", shown, index.len()) };

    let page = ed.lists().pages.iter().find(|p| p.id == ed.page).map(|p| p.name.clone()).unwrap_or_default();
    let header = row().w_full().pt(4.).px(5.).pb(11.).gap(7.).items_center()
        .child(label(page, TextStyle { size: 14., weight: 625., ..ty::SM }, t.ink).min_w(0.).shrink().truncate())
        .child(label(count, TextStyle { weight: 450., ..ty::SM }.features("'tnum' 1"), t.muted_fg).key("nav/matches"))
        .child(el().grow(1.))
        .child(row().key("nav/fit-all").role("button").h(24.).px(5.).gap(5.).radius(7.).continuous_corners().items_center()
            .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .child(icon("viewfinder", 14., t.muted_fg))
            .child(label(tr!("Fit all"), TextStyle { weight: 500., ..ty::SM }, t.muted_fg))
            .on_press(visit_overview));

    let field = row().h(30.).mx(3.).mb(9.).px(8.).gap(6.).radius(8.).continuous_corners().items_center()
        .fill(t.hover).focus_within_ring(1.5, 0., t.selection)
        .child(icon("search", 15., t.muted_fg))
        .child(text_input(search, ty::SM).key(SEARCH).label(tr!("Find a frame by name or number")).w_full().color(t.ink)
            .placeholder(tr!("Find a frame by name or number"), t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|ed| match &mut ed.nav.open {
                Some(Popover::Frames { search, .. }) => Some(search),
                _ => None,
            }))
            .on_input_change(|s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor() { reveal(ed, tx); }
            })
            .on_submit(|s: &mut App, tx| {
                let first = s.editor().and_then(listed).and_then(|(index, found)| Some(index.frames[*found.first()?].id.clone()));
                if let Some(id) = first { visit(s, &id, tx); }
            })
            // The field keeps what is typed into it, so Down is caught there and not on the row.
            .on_input_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| ev.key == Key::Down && focus_tile(s, 0, tx)));

    let compact = width < 405.;
    let mut filters = row().mx(2.).mb(10.).gap(3.).items_center().focus_group()
        .on_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| ev.key == Key::Down && focus_tile(s, 0, tx));
    for (kind, key, name, glyph) in [
        (Filter::All, ALL, tr!("All"), None),
        (Filter::Comments, "nav/filter/comments", tr!("Comments"), Some("comment")),
        (Filter::Agents, "nav/filter/agents", tr!("Agent active"), Some("sparkles")),
    ] {
        let on = filter == kind;
        let ink = if on { t.accent_fg } else { t.muted_fg };
        let mut pill = row().key(key).role("button").label(name).checked(on).h(26.).px(if compact { 7. } else { 10. }).gap(4.)
            .radius(14.).continuous_corners().items_center().min_w(0.).shrink().focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .children(glyph.map(|glyph| icon(glyph, 12., ink)))
            .child(label(name, ty::SM, ink).min_w(0.).truncate());
        pill = if on { pill.fill(t.accent_fill) } else { pill.hover(t.hover) };
        filters = filters.child(pill.on_press(move |s: &mut App, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return };
            if let Some(Popover::Frames { filter, .. }) = &mut ed.nav.open {
                *filter = kind;
                reveal(ed, tx);
            }
        }));
    }

    let results = if shown == 0 {
        row().w_full().py(32.).justify_center().child(label(tr!("No matching frames"), ty::SM, t.muted_fg))
    } else {
        tiles(t, ed, &index, found, &agents, width)
    };
    let scroll = |body: El| col().key("nav/scroll").w_full().shrink().min_h(0.).scroll(ScrollSpec::default()).child(body);
    let panel = col().key(PANEL).role("dialog").label(tr!("Browse frames")).w_full().max_h(height).padding(PADDING);
    let panel = crate::menu::surface(t, panel, 18.).clip_rounded(18.)
        .modal_tx(true, |s: &mut App, tx| { dismiss_popover(s, tx); })
        .animated_changes()
        .transition(rune::Transition::offset(0., 6.).combined(rune::Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT);
    // Too short for a row of frames under the controls: then everything scrolls together.
    let panel = if height < FIXED + 110. {
        panel.child(scroll(col().w_full().child(header).child(field).child(filters).child(results)))
    } else {
        panel.child(header).child(field).child(filters).child(scroll(results))
    };
    // The canvas's place in the window, which the panel hangs in from its bottom edge.
    let [x, y, ..] = ed.viewport;
    Some(col().key("nav/grid/area").absolute(x + left, y + top).size(width, height).justify_end().child(panel))
}

fn tiles(t: &Theme, ed: &Editor, index: &Arc<FrameIndex>, found: Rc<Vec<usize>>, agents: &[String], width: f32) -> El {
    let columns = columns(width);
    let cell = ((width - 2. * PADDING - 4. - GAP * (columns - 1) as f32) / columns as f32).floor();
    let art = [cell - 2. * TILE_PADDING, (cell - 2. * TILE_PADDING) * 9. / 14.];
    let theme = *t;
    let (keys, frames) = (found.clone(), index.clone());
    // Tiles are built from the page as it is then, so a stale one never outlives an edit.
    let version = (ed.canvas_gen, ed.nav.comments_gen, found.clone(), agents.to_vec(), cell.to_bits());
    let (rows, current) = (index.clone(), ed.current_frame());
    col().key(RESULTS).w_full().padding(2.).gap(GAP)
        .virtual_grid(
            found.len(), (cell, art[1] + 42.),
            move |_: &App, n| keys.get(n).map_or_else(Default::default, |&i| tile_key(&frames.frames[i].id).into()),
            move |s: &App, n| {
                let (Some(ed), Some(&i)) = (s.editor(), found.get(n)) else { return el() };
                tile(&theme, ed, &rows, i, n, columns, [cell, art[0], art[1]], current.as_deref())
            },
        )
        .virtual_grid_cols(columns)
        .virtual_rows_version(version)
}

fn tile_key(id: &str) -> String {
    format!("nav/tile/{id}")
}

#[allow(clippy::too_many_arguments)]
fn tile(t: &Theme, ed: &Editor, index: &FrameIndex, i: usize, n: usize, columns: usize, [width, aw, ah]: [f32; 3], current: Option<&str>) -> El {
    let Some(frame) = index.frames.get(i) else { return el() };
    let agent = ed.agent_frames(sheet_db::now_ms()).contains(&frame.id);
    let on = current == Some(frame.id.as_str());
    let id = frame.id.clone();
    let shell = tile_shell(t, tile_key(&frame.id), width, on).label(spoken(i + 1, &frame.name, frame.comments, agent))
        .child(ringed(t, preview::well(t, ed, [aw, ah], 7.), on).child(preview::picture(t, ed, frame, [aw, ah], false)))
        .on_key(move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| step(s, n, columns, &ev.key, tx))
        .on_press(move |s: &mut App, tx: &mut Tx| visit(s, &id, tx));
    // `Checkout · Empty cart` is the frame and its state.
    let (name, suffix) = frame.name.split_once(" · ").map_or((frame.name.as_str(), None), |(name, rest)| (name, Some(rest)));
    let style = TextStyle { size: 11.5, ..ty::XS };
    shell
        .child(row().w_full().mt(6.).gap(4.).items_center()
            .child(label(number(i), style.features("'tnum' 1"), t.muted_fg))
            .child(label(name.to_owned(), TextStyle { weight: 560., ..style }, t.ink).grow(1.).min_w(0.).truncate())
            .children((frame.comments > 0).then(|| comment_count(t, frame.comments, 12., t.muted_fg)))
            .children(agent.then(|| agent_mark(t, 12.))))
        .children(suffix.map(|rest| label(rest.to_owned(), ty::XS, t.muted_fg).w_full().truncate()))
}

/// A picture with its name under it, in both popovers.
pub(super) fn tile_shell(t: &Theme, key: String, width: f32, on: bool) -> El {
    let tile = col().key(key).role("button").a11y_selected(on).w(width).padding(TILE_PADDING).radius(11.).continuous_corners()
        .focusable(true).press_on_return().felt().press_scale(mo::PRESS).motion(mo::HOVER);
    if on { tile.fill(t.selection.alpha(0.10)) } else { tile.hover(t.hover) }
}

pub(super) fn ringed(t: &Theme, well: El, on: bool) -> El {
    if on { well.border(1.6, t.selection) } else { well }
}

/// Arrow keys go by one along a row and by a row up and down. Up from the first row returns to
/// the search.
fn step(s: &mut App, at: usize, columns: usize, key: &Key, tx: &mut Tx) -> bool {
    let to = match key {
        Key::Left => at.checked_sub(1),
        Key::Right => Some(at + 1),
        Key::Down => Some(at + columns),
        Key::Up if at < columns => {
            tx.focus(SEARCH, true);
            return true;
        }
        Key::Up => Some(at - columns),
        _ => return false,
    };
    if let Some(to) = to { focus_tile(s, to, tx); }
    true
}

/// Focuses the `at`th result, or the last one, once scrolling has brought it in.
fn focus_tile(s: &mut App, at: usize, tx: &mut Tx) -> bool {
    let Some((index, found)) = s.editor().and_then(listed) else { return false };
    let Some(&i) = found.get(at.min(found.len().saturating_sub(1))) else { return false };
    let key = tile_key(&index.frames[i].id);
    tx.scroll_into_view_in("nav/scroll", key.clone());
    tx.focus_when_shown(key, true);
    true
}
