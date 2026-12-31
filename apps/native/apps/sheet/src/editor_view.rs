//! The editor. The canvas, tools and panels share one document. On macOS the
//! canvas fills the window until the user reveals a sidebar.

use rune::{Color, Cursor, Cx, Drag, El, GrowthSpec, MagnifyEvent, Phase, PointerButton, ScrollGlide, ScrollSpec, Tx, WheelEvent, col, el, memo, row, text_input};
use rune::a11y::Action;
use sheet_model::pages::DropZone;
use sheet_model::{Node, NodeId};

use crate::widgets::Felt;
use crate::window_material::GUTTER;
use crate::App;
use crate::shortcuts::{Bindings, Command};
use crate::editor::{Editor, Gesture, IconFilter, LeftTab, RightTab, Tool};
use crate::frame_cache::{self, FrameKey, Source};
use crate::frame_nav;
use crate::guides::{RULER, RULER_SIDE};
use sheet_icons::{Library, Variant};
use crate::icons::{icon, solid};
use crate::menu::{Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Notice, field_input, ghost, icon_button, label, modal, primary, tool, vdivider, toast_with};
#[cfg(not(target_os = "macos"))]
use crate::widgets::{Seg, segmented};
use sheet_render::{Paint, Skip};

pub(crate) mod navigation;
#[cfg(target_os = "macos")]
mod macos;
mod sidebars;
mod preview;
use sidebars::Sidebar;
use crate::files::{DropFiles, extension};

#[cfg(not(target_os = "macos"))]
const BAR: f32 = crate::window_material::HEADER;
pub(crate) const LAYER_ROW: f32 = 28.0;
/// Room before a top-level layer's chevron.
const ROW_PAD: f32 = 8.0;
/// How far each level of the layers tree steps in.
const INDENT: f32 = 14.0;

// ---------------------------------------------------------------------------------------------
// Titlebar

#[cfg(not(target_os = "macos"))]
fn titlebar(t: &Theme, s: &App, ed: &Editor, chrome: rune::ChromeInsets, layers: bool, single_panel: bool) -> El {
    // Flat chrome: plain icon buttons, flat tabs, and two 28pt actions on the right.
    let bar = row()
        .w_full()
        .h(BAR)
        .pl(chrome.leading + 12.)
        .pr(chrome.trailing + 12.)
        .gap(4.0)
        .items_center()
        .window_drag();
    bar.child(crate::menu::file_button(t))
        .child(bar_icon(t, "panel/left", "sidebar", layers, if layers { tr!("Hide layers") } else { tr!("Show layers") }).on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.prefer_layers = single_panel && !layers;
                if !single_panel || !layers {
                    e.left_open = !layers;
                }
            }
        }))
        .child(home_button(t))
        .child(el().w(1.0).h(16.0).mx(6.0).fill(t.line))
        .children((!crate::LINKED).then(|| crate::breadcrumb::project(t, ed.files.as_ref().map(|f| &f.root), 140.0)))
        .children(ed.git.branch.as_deref().map(|name| row().shrink().min_w(0.0).items_center().gap(2.0).child(crate::breadcrumb::slash(t)).child(crate::breadcrumb::branch(t, name, 140.0))))
        .child(crate::tabs::strip(t, s, Some(new_button(t)), ed.agent_motion.reduced.get()))
        .child(el().w(12.0))
        .children((!ed.presenting()).then(|| frame_nav::titlebar_button(t, ed)))
        .children(page_button(t, ed, single_panel && layers))
        .children(connection(t, s, ed))
}

#[cfg(target_arch = "wasm32")]
fn connection(t: &Theme, s: &App, ed: &Editor) -> Option<El> { Some(crate::web::button(t, s, ed)) }

#[cfg(not(any(target_os = "macos", target_arch = "wasm32")))]
fn connection(_: &Theme, _: &App, _: &Editor) -> Option<El> { None }

fn home_button(t: &Theme) -> El {
    bar_icon(t, "titlebar/home", "home", false, tr!("All files")).on_press(|s: &mut App| s.go_home())
}

#[cfg(not(target_os = "macos"))]
fn new_button(t: &Theme) -> El {
    bar_icon(t, "titlebar/new", "plus", false, tr!("New design")).on_press(|s: &mut App, tx: &mut Tx| {
        s.create();
        crate::tabs::reveal_active(s, tx);
    })
}

fn page_button(t: &Theme, ed: &Editor, obscured: bool) -> Option<El> {
    if ed.selected.is_some() || ed.prototype.is_some() { return None; }
    let shown = ed.page_inspector && ed.right_open && !obscured;
    Some(bar_icon(t, "titlebar/page", "file", shown, tr!("Page colour and theme variables"))
        .label(tr!("Page and theme variables")).checked(shown)
        .on_press(move |s: &mut App| {
            if shown {
                if let Some(e) = s.editor_mut() { e.page_inspector = false; }
            } else {
                open_right(s, RightTab::Design);
            }
        }))
}

/// A 28pt titlebar icon: muted at rest, ink on hover or while `on`.
fn bar_icon(t: &Theme, key: &str, glyph: &'static str, on: bool, help: &str) -> El {
    el().key(key.to_owned()).size(28.0, 28.0).radius(7.0).continuous_corners().center()
        .hover(t.hover).press(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .hover_group_pointer()
        .label(help.to_owned()).help(help.to_owned())
        .child(icon(glyph, 15.0, if on { t.ink } else { t.muted_fg }).group_color(t.ink))
}

// ---------------------------------------------------------------------------------------------
// Left: pages, layers, components; assets, icons and shaders

fn drop_zone(frac: f32, can_nest: bool) -> DropZone {
    if !can_nest {
        return if frac < 0.5 { DropZone::Before } else { DropZone::After };
    }
    if frac < 0.25 { DropZone::Before } else if frac > 0.75 { DropZone::After } else { DropZone::Inside }
}

pub(crate) use sheet_render::layer_glyph;

/// The words a layer's own text children say, on one line and cut to 40 characters, or `None`
/// when it holds no text.
pub(crate) fn spoken_text(ed: &Editor, kids: &[NodeId]) -> Option<String> {
    let mut words = String::new();
    for k in kids {
        if let Some(Node::Text(t)) = ed.doc.nodes.get(k) {
            for w in t.text.split_whitespace() {
                if !words.is_empty() {
                    words.push(' ');
                }
                words.push_str(w);
            }
        }
    }
    (!words.is_empty()).then(|| words.chars().take(40).collect())
}

/// Where row `id` sits in the selected layer's group: the selected row itself, a row inside
/// it (with how many levels up the selected layer is), or neither. Walks the parent chain, so
/// it costs the row's depth, not the list's length.
#[derive(Clone, Copy, PartialEq)]
enum Band {
    Head,
    Inside { up: usize },
    Out,
}

fn band(ed: &Editor, id: &str) -> Band {
    let Some(selected) = ed.selected.as_deref() else { return Band::Out };
    // Page wrappers are selected by some imports but don't occupy a row in the layer tree.
    if ed.page.as_deref() == Some(selected) {
        return Band::Out;
    }
    if ed.is_selected(id) {
        return Band::Head;
    }
    let mut up = 0;
    let mut at = ed.doc.nodes.get(id).and_then(|n| n.parent_id());
    while let Some(p) = at {
        up += 1;
        if ed.is_selected(p) {
            return Band::Inside { up };
        }
        at = ed.doc.nodes.get(p).and_then(|n| n.parent_id());
    }
    Band::Out
}

pub(crate) fn layer_title(ed: &Editor, id: &str) -> String {
    if !ed.instance_roots.contains(id) { return ed.doc.layer_name(id) }
    ed.doc.instance_rooted_at(id)
        .and_then(|i| ed.doc.components.get(&i.component_id))
        .map_or_else(|| ed.doc.layer_name(id), |c| c.name.clone())
}

/// One row of the layers tree. Built only while it is in view (the list is virtual).
fn layer_row(t: &Theme, ed: &Editor, row_at: usize) -> El {
    let Some((id, depth)) = ed.rows.get(row_at).cloned() else { return el() };
    let Some(node) = ed.doc.nodes.get(&id) else { return el() };
    let kids = ed.index.children(&id);
    let has_kids = ed.layer_has_children(&id);
    let open = !ed.collapsed.contains(&id);
    let hovered = ed.hovered.as_ref() == Some(&id);
    // The selected layer and everything inside it read as one group: a solid head and a faint
    // band under its children, rounded only where the group starts and ends.
    let here = band(ed, &id);
    let group_tint = ed.selected.as_ref().and_then(|s| ed.in_instance.contains(s).then_some(t.component)).unwrap_or(t.selection);
    let next_inside = ed.rows.get(row_at + 1).is_some_and(|(next, _)| matches!(band(ed, next), Band::Inside { .. }));
    let drop = match ed.layer_drop {
        Some(Some((i, z))) if i == row_at => Some(z),
        _ => None,
    };
    let edge = |z: DropZone| if drop == Some(z) { 2.0 } else { 0.0 };
    let drag_id = id.clone();
    let menu_id = id.clone();
    let hover_id = id.clone();
    // Instances (and everything bound inside one) read in the component colour.
    let instance_root = ed.instance_roots.contains(&id);
    let slot = ed.slots.contains(&id);
    let bound = ed.in_instance.contains(&id) && !instance_root && !slot;
    let tint = if bound { Some(t.muted_fg) } else { (instance_root || slot).then_some(t.component) };
    let glyph = if instance_root { "component" } else if slot { "viewfinder" }
        else if matches!(node, Node::Element(e) if e.tag == "div") && matches!(kids, [only] if matches!(ed.doc.nodes.get(only), Some(Node::Text(_)))) { "type" }
        else { layer_glyph(node, depth) };
    let frame = glyph == "hash";
    // A layer still called by its tag (div, span, a) steps back, so named layers lead.
    let name = if !instance_root && let Some(name) = ed.slot_name(&id) {
        name.to_owned()
    } else {
        let name = layer_title(ed, &id);
        if bound && let Node::Element(e) = node && name == e.tag
            && let Some(class) = e.attributes.get("class").and_then(|classes| classes.split_whitespace().next())
        {
            class.to_owned()
        } else {
            name
        }
    };
    let generic = !instance_root && !slot && matches!(node, Node::Element(e) if e.tag == name);
    // An unnamed layer that holds text is called by its text ("Try Daymark", not "span"); its
    // text node is folded into the row, so this is the only place the words show.
    let spoken = if generic && !kids.iter().any(|k| ed.doc.element(k).is_some()) { spoken_text(ed, kids) } else { None };
    let tag = (generic && glyph != "type").then_some(name.as_str());
    let name = match (tag, spoken) {
        (Some("a"), Some(words)) => format!("Link: {words}"),
        (_, Some(words)) => words,
        (Some("a"), None) => "Link".into(),
        (Some("nav"), None) => "Nav".into(),
        (Some("svg"), None) => ed.doc.element(&id)
            .and_then(|e| e.attributes.get("aria-label").or_else(|| e.attributes.get("data-icon-name")))
            .map_or_else(|| "Icon".into(), |name| format!("Icon: {name}")),
        (Some("img"), None) => "Image".into(),
        (Some("div"), None) => "Container".into(),
        _ => name,
    };
    let strong = if t.dark { 0.19 } else { 0.11 };
    let faint = if t.dark { 0.045 } else { 0.035 };
    let r = 7.0;
    let (fill, corners) = match (drop, here) {
        (Some(DropZone::Inside), _) => (t.selection.alpha(0.18), [r; 4]),
        (_, Band::Head) => (group_tint.alpha(strong), if next_inside { [r, r, 0.0, 0.0] } else { [r; 4] }),
        (_, Band::Inside { .. }) => (group_tint.alpha(faint), if next_inside { [0.0; 4] } else { [0.0, 0.0, r, r] }),
        (_, Band::Out) if hovered => (t.hover, [r; 4]),
        (_, Band::Out) => (Color::TRANSPARENT, [r; 4]),
    };
    let head = here == Band::Head;
    let ink = if head || hovered { t.ink } else if generic && glyph == "app-window" { t.muted_fg }
        else { t.ink.alpha(if frame { 0.94 } else { 0.82 }) };
    let text = label(name.replace(['\r', '\n'], " "), rune::TextStyle { weight: if head { 540. } else if frame { 480. } else { 400. }, ..ty::SM },
        if head && bound { t.ink } else { tint.unwrap_or(ink) });
    let mark_ink = tint.unwrap_or(if head { group_tint } else if frame { t.muted_fg } else { t.muted_fg.alpha(0.78) });
    let mark = el().size(16., 20.).center().child(if has_kids && hovered {
        icon(if open { "chevron-down" } else { "chevron-right" }, 12., t.ink)
    } else {
        icon(if glyph == "app-window" { "viewfinder" } else { glyph }, if frame { 14. } else { 12. }, mark_ink)
    });
    let mark = if has_kids {
        let fold_id = id.clone();
        let action = if open { tr!("Collapse") } else { tr!("Expand") };
        mark.hit()
            .key(format!("layer-toggle/{id}"))
            .role("button")
            .label(format!("{action} {name}")).help(if open { tr!("Collapse layer") } else { tr!("Expand layer · ⌥ click to expand all") })
            .expanded(open)
            .on_press(move |s: &mut App, tx: &mut Tx| s.with_editor(|e, db| e.toggle_collapsed(db, &fold_id, tx.mods().alt)))
    } else {
        mark.key(format!("layer/{id}/mark"))
    };
    // One guide only: under the selected layer's mark, down through what it holds.
    let guide = match here {
        Band::Inside { up } => {
            let x = ROW_PAD + (depth - up).min(7) as f32 * INDENT + 7.5;
            Some(el().key(format!("layer/{id}/guide")).absolute(x, 0.0).size(1.0, LAYER_ROW).fill(group_tint.alpha(0.45)))
        }
        _ => None,
    };
    let item = row()
        .felt()
        .key(format!("layer/{id}"))
        .role("treeitem")
        .label(name.clone())
        .level(depth as u32 + 1)
        .row_index(row_at + 1)
        .a11y_selected(head);
    let item = if has_kids { item.expanded(open) } else { item };
    let item = if slot {
        item.help(tr!("Select to paste here, or drop layers into this slot"))
    } else if bound {
        item.help(tr!("Linked layer · edits override this instance only"))
    } else if let Node::Element(e) = node && generic && e.tag != name {
        item.help(format!("{name} · <{}>", e.tag))
    } else {
        item.help(name)
    };
    item
        .w_full()
        .h(LAYER_ROW)
        .pl(ROW_PAD + (depth.min(7) as f32) * INDENT)
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .corners(corners)
        .continuous_corners()
        .fill(fill)
        .border_sides([edge(DropZone::Before), 0.0, edge(DropZone::After), 0.0], t.selection)
        .hover(if here == Band::Out { t.hover } else { fill })
        .hover_group_pointer()
        .motion(mo::HOVER)
        // The layer under the pointer is outlined on the canvas too, and the other way round.
        .on_hover_change(move |s: &mut App, inside: bool, _tx: &mut Tx| {
            let Some(e) = s.editor_mut() else { return };
            if inside {
                e.hovered = Some(hover_id.clone());
            } else if e.hovered.as_deref() == Some(hover_id.as_str()) {
                e.hovered = None;
            }
        })
        .children(guide)
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            if let Some(e) = s.editor_mut() && !e.is_selected(&menu_id) {
                e.select(Some(menu_id.clone()));
            }
            s.open_layer_menu(p);
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let id = drag_id.clone();
            match d.phase {
                Phase::Down => {
                    if let Some(e) = s.editor_mut() {
                        #[cfg(target_os = "macos")]
                        if !e.inspector_open() { tx.animated(); }
                        e.select_pointer(id, d.press_mods().shift);
                        e.go_to_selection();
                    }
                }
                Phase::Move => {
                    let Some(e) = s.editor_mut() else { return };
                    if d.press_mods().shift || d.dy.abs() < 4.0 || !e.can_move(&id) {
                        e.layer_drop = None;
                        return;
                    }
                    e.agent_motion.cancel_insert();
                    let rows = e.rows.clone();
                    let at = row_at as f32 + (d.y / LAYER_ROW).floor();
                    e.layer_drop = Some(if at < 0.0 {
                        Some((0, DropZone::Before))
                    } else if (at as usize) < rows.len() {
                        let i = at as usize;
                        let frac = d.y / LAYER_ROW - (d.y / LAYER_ROW).floor();
                        let target = &rows[i].0;
                        let zone = if e.slots.contains(target) {
                            DropZone::Inside
                        } else if !e.can_move(target) {
                            e.layer_drop = None;
                            return;
                        } else {
                            drop_zone(frac, !e.in_instance.contains(target) && e.doc.element(target).is_some())
                        };
                        Some((i, zone))
                    } else {
                        None
                    });
                }
                Phase::Up => {
                    let Some(e) = s.editor_mut() else { return };
                    let Some(drop) = e.layer_drop.take() else { return };
                    if d.cancelled() {
                        return;
                    }
                    let rows = e.rows.clone();
                    let target = drop.and_then(|(i, z)| rows.get(i).map(|(t, _)| (t.clone(), z)));
                    crate::widgets::thud(tx);
                    s.with_editor(|e, db| e.move_layer(db, &id, target.as_ref().map(|(t, z)| (t.as_str(), *z))));
                }
            }
        })
        .child(mark)
        .child(text.key(format!("layer/{id}/name")).truncate().grow(1.0).min_w(0.0).opacity(if ed.doc.hidden_by(&id).is_some() { 0.5 } else { 1.0 }))
        .children(slot.then(|| label(if kids.is_empty() { tr!("Drop here") } else { tr!("Slot") }, ty::XS, t.component).key(format!("layer/{id}/slot"))
            .px(5.0).h(17.0).radius(5.0).fill(t.component.alpha(0.1))))
        .children(navigation::layer_controls(t, ed, &id, hovered || head))
}

fn pages(t: &Theme, ed: &Editor, keys: &Bindings, page_control: Option<El>) -> El {
    let lists = ed.lists();
    let expanded = ed.pages_expanded || ed.page_edit.is_some();
    let current = lists.pages.iter().find(|p| p.id == ed.page);
    let name = current.map_or("Page", |p| p.name.as_str());
    let title = if expanded { tr!("Pages") } else { name };
    let switch = row().key("pages/toggle").h(28.).min_w(0.).shrink().px(6.).gap(5.).radius(8.)
        .items_center().hover(t.hover).focusable(true).felt().expanded(expanded)
        .label(tr!("Pages · {{0}}", name)).help(if expanded { tr!("Hide pages") } else { tr!("Switch or add a page") })
        .children((!expanded && ed.agent_on_page(&ed.page, sheet_db::now_ms())).then(|| {
            crate::agent_motion::dither::dots("pages/active", 10., crate::agent_motion::dither::frame(ed.agent_motion.reduced.get()))
        }))
        .child(label(title.to_owned(), ty::MEDIUM, t.ink).min_w(0.).truncate())
        .child(icon(if expanded { "chevron-down" } else { "chevron-right" }, 10., t.muted_fg))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.with_editor(|e, db| {
                e.rename_page(db);
                e.pages_expanded = !expanded;
                if !expanded && let Some(at) = e.lists().pages.iter().position(|p| p.id == e.page) {
                    tx.scroll_to_instant("pages/list", 0., at.saturating_sub(1) as f32 * (LAYER_ROW + 1.));
                }
            });
        });
    let mut header = row().w_full().h(36.).px(8.).items_center()
        .children(page_control).child(switch).child(el().grow(1.));
    if expanded {
        header = header.child(bar_icon(t, "page/new", "plus", false, tr!("Add a page"))
            .on_press(|s: &mut App, tx: &mut Tx| {
                s.with_editor(|e, db| e.add_page(db));
                tx.scroll_to_bottom_instant("pages/list");
            }));
    } else {
        header = header.children(navigation::fold_button(t, ed));
    }
    if ed.layer_find.is_none() {
        header = header.child(bar_icon(t, "layers/find", "search", false, &keys.hint(Command::Find, tr!("Find layers")))
            .label(tr!("Find layers")).on_press(navigation::open_find));
    }
    let section_box = col().key("pages").w_full().min_h(36.).shrink().child(header);
    if !expanded { return section_box; }
    let busy: Vec<_> = ed.working_pages(sheet_db::now_ms()).collect();
    let frame = (!busy.is_empty()).then(|| crate::agent_motion::dither::frame(ed.agent_motion.reduced.get()));
    // Only the rows in view are built: a file of a thousand pages lists as fast as one of five.
    let list = col().key("page-rows").w_full().growth(GrowthSpec::default())
        .virtual_rows(
            lists.pages.len(),
            LAYER_ROW + 1.0,
            |s: &App, i| {
                let id = s.editor().and_then(|e| e.lists().pages.get(i).and_then(|p| p.id.clone()));
                std::borrow::Cow::Owned(format!("page-row/{}", id.as_deref().unwrap_or("main")))
            },
            |s: &App, i| match s.editor() {
                Some(e) => page_row(&s.view_theme.get(), e, i),
                None => el(),
            },
        )
        // A mark can move to another page even with motion disabled.
        .virtual_rows_version((&ed.design.id, ed.revision(), &ed.page, &busy, frame));
    section_box.min_h(36. + LAYER_ROW + 1.)
        .child(col().key("pages/list").w_full().px(8.).max_h((LAYER_ROW + 1.) * 4.)
            .shrink().min_h(LAYER_ROW + 1.).scroll(ScrollSpec::default()).child(list))
}

/// Row `i` of the pages list: the page, or its name field while it is renamed.
fn page_row(t: &Theme, ed: &Editor, i: usize) -> El {
    let lists = ed.lists();
    let deletable = lists.pages.len() > 1;
    let Some(page) = lists.pages.get(i) else { return el() };
    let on = page.id == ed.page;
    let id = page.id.clone();
    let key = format!("page/{}", page.id.as_deref().unwrap_or("main"));
    let row_key = format!("page-row/{}", page.id.as_deref().unwrap_or("main"));
    let mark_key = format!("page/{}", page.id.as_deref().unwrap_or("main"));
    if let Some((editing, edit)) = &ed.page_edit
        && *editing == page.id
    {
        return el().key(row_key).w_full().pb(1.0).child(field_input(
            t,
            text_input(edit, ty::SM)
                .key(format!("{key}/name"))
                .autofocus()
                .label(tr!("Page name"))
                .w_full()
                .color(t.ink)
                .on_edit(|s: &mut App| s.editor_edit(|e| e.page_edit.as_mut().map(|(_, edit)| edit)))
                .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename_page(db)))
                // Clicking away saves the name and closes the field, as Return does.
                .on_focus_lost(|s: &mut App, _tx| s.with_editor(|e, db| e.rename_page(db))),
            &format!("{key}/name"),
        ));
    }
    let rename_id = page.id.clone();
    let menu_page = page.id.clone();
    let name = page.name.clone();
    el().key(row_key).w_full().pb(1.0).child(
            row().felt().key(key).w_full().h(LAYER_ROW).px(8.).gap(8.).items_center().radius(8.)
                .focusable(true).label(page.name.clone()).a11y_selected(on)
                .fill(if on { t.field } else { Color::TRANSPARENT })
                .hover(t.hover)
                .help(tr!("Double-click to rename. Right-click for more."))
                .on_press(move |s: &mut App| {
                    s.with_editor(|e, db| {
                        e.rename_page(db);
                        e.switch_page(id.clone());
                    });
                })
                .on_double_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.page_edit = Some((rename_id.clone(), rune::TextEdit::new(name.clone())));
                    }
                })
                .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
                    s.with_editor(|e, db| e.rename_page(db));
                    s.open_menu(page_menu(&menu_page, deletable, p.into()));
                })
                .child(el().size(16.0, 16.0).center().child(if ed.agent_on_page(&page.id, sheet_db::now_ms()) {
                    // An agent is working on this page.
                    crate::agent_motion::dither::dots(&mark_key, 10.0, crate::agent_motion::dither::frame(ed.agent_motion.reduced.get()))
                } else {
                    icon("file", 12.0, if on { t.ink } else { t.muted_fg.alpha(0.7) })
                }))
                .child(label(page.name.clone(), ty::SM, if on { t.ink } else { t.muted_fg }).truncate().grow(1.0).min_w(0.0))
                .children(on.then(|| icon("check", 13., t.muted_fg))),
    )
}

fn page_menu(page: &sheet_model::PageId, deletable: bool, at: crate::menu::Anchor) -> Menu {
    let page = page.clone();
    Menu::new(at, move |s: &mut App, picked, tx: &mut Tx| match picked {
        "rename" => {
            if let Some(e) = s.editor_mut() {
                let name = e.doc.pages().into_iter().find(|p| p.id == page).map(|p| p.name).unwrap_or_default();
                e.page_edit = Some((page.clone(), rune::TextEdit::new(name)));
            }
            tx.focus(&format!("page/{}/name", page.as_deref().unwrap_or("main")), false);
        }
        "delete" => s.with_editor(|e, db| e.delete_page(db, &page)),
        _ => {}
    })
    .item(Item::new("rename", tr!("Rename")).icon(&solid::PENCIL))
    .separator()
    .item(Item::new("delete", tr!("Delete page")).icon(&solid::TRASH).enabled(deletable).destructive())
}

fn layers(t: &Theme, ed: &Editor, keys: &Bindings, page_control: Option<El>) -> El {
    let tree = if ed.rows.is_empty() {
        row().key("empty/frame").w_full().h(32.).px(8.).gap(8.).items_center().radius(8.).hover(t.hover)
            .focusable(true).felt().label(tr!("Add Desktop frame")).help(keys.hint(Command::Frame, tr!("Desktop · 1440 × 900 · More sizes")))
            .child(icon("plus", 15., t.muted_fg)).child(label(tr!("Add Desktop frame"), ty::SM, t.muted_fg))
            .on_press(|s: &mut App| s.with_editor(|e, db| e.add_frame(db, 1440., 900., "Desktop")))
    } else {
        let top_level = matches!(ed.layer_drop, Some(None));
        col().w_full()
            .child(
                col().key("layer-rows").role("tree").label_static(tr!("Layers")).w_full().growth(GrowthSpec::default())
                    .on_a11y_action(|s: &mut App, key, action, _| {
                        let Some(id) = key.strip_prefix("layer/") else { return false };
                        let Some(ed) = s.editor_mut() else { return false };
                        if action != Action::Click || !ed.doc.nodes.contains_key(id) {
                            return false;
                        }
                        ed.select(Some(id.to_owned()));
                        ed.go_to_selection();
                        true
                    })
                    .virtual_rows(
                        ed.rows.len(),
                        LAYER_ROW,
                        |s: &App, i| s.editor().and_then(|e| e.rows.get(i)).map(|(id, _)| std::borrow::Cow::Owned(format!("layer/{id}"))).unwrap_or(std::borrow::Cow::Borrowed("layer/none")),
                        |s: &App, i| match s.editor() {
                            Some(e) => layer_row(&s.view_theme.get(), e, i),
                            None => el(),
                        },
                    )
                // This versions the keys, not row contents. Changing the
                // selection repaints visible rows without rekeying every layer.
                .virtual_rows_version(ed.rows_gen),
            )
            .child(el().w_full().h(2.0).radius(1.0).fill(if top_level { t.selection } else { Color::TRANSPARENT }))
    };
    // Reserve one page, a search field and a layer above the Components shortcut.
    col().w_full().grow(1.0).min_h(144.)
        .child(pages(t, ed, keys, page_control))
        .children(navigation::find_bar(t, ed))
        .child(crate::widgets::inset_rule(t))
        .child(col().key("layers").w_full().grow(1.0).min_h(LAYER_ROW + 2.).px(8.0).scroll(ScrollSpec::default()).child(tree))
}

fn components_link(t: &Theme) -> El {
    row().key("components/open").w_full().h(34.).items_center().px(12.).gap(8.).hover(t.hover)
        .focusable(true).felt().label(tr!("Show components"))
        .child(icon("component", 14., t.component))
        .child(label(tr!("Components"), ty::SM, t.ink).grow(1.))
        .child(icon("chevron-right", 14., t.muted_fg))
        .on_press(|s: &mut App| {
            s.kits.reset_browser();
            if let Some(e) = s.editor_mut() {
                e.components_collapsed = false;
                e.set_left(LeftTab::Components);
            }
        })
}

pub(crate) fn new_component(t: &Theme, ed: &Editor) -> El {
    let selected = ed.can_define_component();
    bar_icon(t, "component/new", "plus", false, tr!("New component")).on_press(move |s: &mut App| {
        let m = Menu::new("component/new", |s: &mut App, picked, tx| {
            let cmd = match picked {
                "blank" => Command::NewComponent,
                "selection" => Command::Component,
                "paste" => Command::PasteComponent,
                _ => return,
            };
            cmd.run(s, tx);
        })
        .item(Item::new("blank", tr!("New component")).icon(&solid::COMPONENT).keys(&s.prefs.shortcuts, Command::NewComponent))
        .item(Item::new("selection", tr!("From selection")).icon(&solid::LAYERS).keys(&s.prefs.shortcuts, Command::Component).enabled(selected))
        .item(Item::new("paste", tr!("Paste JSX or TSX")).icon(&solid::CODE_XML).keys(&s.prefs.shortcuts, Command::PasteComponent));
        s.open_menu(m);
    })
}

pub(crate) fn local_components(ed: &Editor, query: &str) -> Option<El> {
    let lists = ed.lists();
    let rows: Vec<_> = lists.components.iter().enumerate().filter_map(|(i, id)| {
        (query.is_empty() || ed.doc.components.get(id)?.name.to_lowercase().contains(query)).then_some(i)
    }).collect();
    if rows.is_empty() { return None }
    let indices = rows.clone();
    Some(col().key("component-rows").w_full().growth(GrowthSpec::default())
        .virtual_rows(
            rows.len(), LAYER_ROW + 1.0,
            move |_: &App, i| std::borrow::Cow::Owned(format!("component-row/{}", lists.components[indices[i]])),
            move |s: &App, i| match s.editor() {
                Some(e) => component_row(&s.view_theme.get(), e, rows[i]),
                None => el(),
            },
        ).virtual_rows_version((&ed.design.id, ed.revision(), query, &ed.selected, &ed.component_edit.as_ref().map(|(id, _)| id))))
}

fn insert_destination(ed: &Editor) -> String {
    match ed.place_insert(0., 0.).0 {
        Some(id) if ed.slots.contains(&id) => tr!("{{0}} · slot", ed.slot_name(&id).unwrap_or(tr!("Selected"))),
        Some(id) => tr!("{{0}} · free position", ed.doc.layer_name(&id)),
        None => ed.doc.metadata.page_one_name.clone().unwrap_or_else(|| sheet_model::pages::IMPLICIT_PAGE_NAME.into()),
    }
}

pub(crate) fn component_entry(t: &Theme, name: &str) -> El {
    row().w_full().h(LAYER_ROW).px(6.).gap(7.).items_center().radius(6.).hover(t.component.alpha(0.08)).focusable(true).felt().press_scale(mo::PRESS)
        .child(el().size(14., 14.).center().child(icon("component", 12., t.component)))
        .child(label(name.to_owned(), ty::SM, t.ink).truncate().grow(1.).min_w(0.))
}

/// Row `i` of the components list: the component, or its name field while it is renamed.
fn component_row(t: &Theme, ed: &Editor, i: usize) -> El {
    let lists = ed.lists();
    let Some(c) = lists.components.get(i).and_then(|id| ed.doc.components.get(id)) else { return el() };
    if let Some((editing, edit)) = &ed.component_edit
        && *editing == c.id
    {
        let key = format!("component/{}/name", c.id);
        return el().w_full().pb(1.0).child(field_input(
            t,
            text_input(edit, ty::SM)
                .key(key.clone())
                .autofocus()
                .label(tr!("Component name"))
                .w_full()
                .color(t.ink)
                .on_edit(|s: &mut App| s.editor_edit(|e| e.component_edit.as_mut().map(|(_, edit)| edit)))
                .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename_component(db))),
            &key,
        ));
    }
    let (id, menu_id, insert_id, drag_id) = (c.id.clone(), c.id.clone(), c.id.clone(), c.id.clone());
    let uses = lists.component_uses.get(&c.id).copied().unwrap_or(0);
    let duplicate = lists.duplicate_components.contains(&c.id);
    let generic = matches!(c.name.as_str(), "div" | "span" | "a" | "p" | "svg" | "nav" | "button");
    el().w_full().pb(1.0).child(
        component_entry(t, &c.name).key(format!("component/{}", c.id))
            .help(tr!("Drag to insert · click to find the next use · right-click for more"))
            .children(c.source().map(|source| icon("code-xml", 14.0, t.muted_fg).help(format!("{} · {}", source.path, source.symbol))))
            .children((duplicate || generic).then(|| icon("warning-triangle", 13.0, t.destructive)
                .help(if duplicate { tr!("Another component has this name") } else { tr!("Name this component for what it does") })))
            .child(label(format!("{uses}"), ty::MONO_XS, t.muted_fg).px(5.0).h(16.0).radius(5.0).fill(t.field))
            .child(el().key(format!("component/{id}/insert")).size(22.0, 22.0).radius(6.0).center().hover(t.component.alpha(0.12))
            .focusable(true).label(tr!("Insert {{0}} instance", c.name)).help(tr!("Insert {{0}} into {{1}}", c.name, insert_destination(ed)))
                .child(icon("plus", 14.0, t.component))
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_instance(db, &insert_id))))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.go_to_component(db, &id)))
            .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
                let Some(ed) = s.editor_mut() else { return };
                let [x, y] = d.window_point();
                let [vx, vy, w, h] = ed.viewport;
                let at = (x >= vx && x < vx + w && y >= vy && y < vy + h).then(|| ed.to_page([x - vx, y - vy]));
                match d.phase {
                    Phase::Down => ed.component_drag = None,
                    Phase::Move => ed.component_drag = at.map(|p| (drag_id.clone(), p)),
                    Phase::Up => {
                        if ed.component_drag.is_some() && !d.cancelled()
                            && let Some(point) = at
                        {
                            crate::widgets::thud(tx);
                            s.with_editor(|e, db| e.drop_instance(db, &drag_id, point));
                        }
                        if let Some(ed) = s.editor_mut() {
                            ed.component_drag = None;
                        }
                    }
                }
            })
            .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| s.open_menu(component_menu(&s.kits, &menu_id, p.into()))),
    )
}

/// A component's menu: place it, copy its code, or delete it.
fn component_menu(_kits: &crate::kits::Kits, id: &str, at: crate::menu::Anchor) -> Menu {
    let id = id.to_owned();
    let menu = Menu::new(at, move |s: &mut App, picked, tx: &mut Tx| match picked {
        #[cfg(not(target_arch = "wasm32"))]
        key if key.starts_with("library/") => crate::kits::library_action(s, &id, key),
        "insert" => s.with_editor(|e, db| e.insert_instance(db, &id)),
        "tsx" => {
            let Some(e) = s.editor_mut() else { return };
            match e.doc.component_jsx(&id, sheet_model::code::Lang::Tsx) {
                Ok(code) => {
                    e.copy_now(tx, rune::ClipboardContent::new(code));
                    e.status = Some("Copied the component definition as TSX.".into());
                }
                Err(reason) => e.status = Some(reason),
            }
        }
        "effect-ui" => {
            let Some(e) = s.editor_mut() else { return };
            match e.doc.component_effect_ui(&id) {
                Ok(code) => {
                    e.copy_now(tx, rune::ClipboardContent::new(code));
                    e.status = Some("Copied the component definition as Effect UI.".into());
                }
                Err(reason) => e.status = Some(reason),
            }
        }
        "code" => {
            let Some(e) = s.editor_mut() else { return };
            match e.component_code(&id) {
                Some(html) => {
                    e.copy_now(tx, rune::ClipboardContent::new(html));
                    e.status = Some("Copied the component's HTML.".into());
                }
                None => e.status = Some("This component has no template to copy.".into()),
            }
        }
        "rename" => {
            if let Some(e) = s.editor_mut() {
                let name = e.doc.components.get(&id).map(|c| c.name.clone()).unwrap_or_default();
                e.component_edit = Some((id.clone(), rune::TextEdit::new(name)));
            }
            tx.focus(&format!("component/{id}/name"), false);
        }
        "delete" => s.with_editor(|e, db| e.delete_component(db, &id)),
        _ => {}
    })
    .item(Item::new("insert", tr!("Insert instance")).icon(&solid::PLUS));
    #[cfg(not(target_arch = "wasm32"))]
    let menu = menu.item(crate::kits::library_item(_kits));
    menu.item(Item::new("rename", tr!("Rename")).icon(&solid::PENCIL))
    .item(Item::new("tsx", tr!("Copy as TSX")).icon(&solid::CODE_XML))
    .item(Item::new("effect-ui", tr!("Copy as Effect UI")).icon(&solid::CODE_XML))
    .item(Item::new("code", tr!("Copy as HTML")).icon(&solid::CODE_XML))
    .separator()
    .item(Item::new("delete", tr!("Delete component")).icon(&solid::TRASH).destructive())
}

fn left_panel(t: &Theme, s: &App, ed: &Editor, width: f32, page_control: Option<El>, blur_allowed: bool) -> El {
    let mut tabs = sidebars::tabs("left-tabs", tr!("Navigator")).w_full().px(10.);
    for (tab, key, glyph, name) in [
        #[cfg(not(target_arch = "wasm32"))]
        (LeftTab::Chat, "left-tabs/chat", "bot", tr!("Chat")),
        (LeftTab::Layers, "left-tabs/layers", "layers", tr!("Layers")),
        (LeftTab::Assets, "left-tabs/assets", "images", tr!("Assets")),
        (LeftTab::Icons, "left-tabs/icons", "shapes", tr!("Icons")),
        (LeftTab::Components, "left-tabs/components", "component", tr!("Components")),
        (LeftTab::Shaders, "left-tabs/shaders", "sparkles", tr!("Shaders")),
    ] {
        #[cfg(not(target_arch = "wasm32"))]
        if tab == LeftTab::Chat && !s.prefs.agent_chat { continue; }
        let button = if s.prefs.agent_chat && width < 318. {
            el().key(key).role("tab").label(name).a11y_selected(ed.left == tab).focusable(true)
                .grow(1.).h(30.).center().radius(15.).help(name).hover(t.hover)
                .fill(if ed.left == tab { t.secondary } else { Color::TRANSPARENT })
                .child(icon(glyph, 16., if ed.left == tab { t.ink } else { t.muted_fg }))
        } else {
            sidebars::tab(t, "left-tabs/pill", key, glyph, name, ed.left == tab)
        };
        #[cfg(not(target_arch = "wasm32"))]
        let button = button.children((tab == LeftTab::Chat && ed.left != tab && ed.chat.attention())
            .then(|| el().absolute(3., 2.).size(6., 6.).radius(3.).fill(t.selection)));
        tabs = tabs.child(button
            .on_press(move |s: &mut App| s.with_editor(|e, db| {
                if e.left == tab { return; }
                if tab == LeftTab::Assets { e.refresh_assets(db); }
                e.set_left(tab);
            })));
    }
    let (key, body) = match ed.left {
        #[cfg(not(target_arch = "wasm32"))]
        LeftTab::Chat => ("navigator/chat", crate::chat::view(t, s, ed, width)),
        LeftTab::Layers => ("navigator/layers", col().child(layers(t, ed, &s.prefs.shortcuts, page_control)).child(components_link(t))),
        LeftTab::Assets => ("navigator/assets", assets(t, ed, width)),
        LeftTab::Icons => ("navigator/icons", icons(t, ed)),
        LeftTab::Components => ("navigator/components", crate::kits::panel(t, ed, &s.kits, width, blur_allowed)),
        LeftTab::Shaders => ("navigator/shaders", shaders(t, ed)),
    };
    col().w(width).h_full().min_h(0.).child(tabs.mt(8.).mb(8.)).child(sidebars::tab_content(key, body).grow(1.))
}

// ---------------------------------------------------------------------------------------------
// Right: the inspector (`inspector.rs`), comments, history and export

fn right_content(t: &Theme, ed: &Editor, keys: &Bindings) -> El {
    let (key, body) = match ed.right {
        RightTab::Design => ("panel/design", col().key("inspector").scroll(ScrollSpec::default()).scroll_edge_fade(10.).child(crate::inspector::view(t, ed, keys))),
        RightTab::Comments => ("panel/threads", crate::comments::panel(t, ed)),
        RightTab::History => ("panel/history", crate::panels::history(t, ed)),
        RightTab::Export => ("panel/export", crate::panels::export(t, ed)),
    };
    sidebars::tab_content(key, body)
}

fn right_panel(t: &Theme, ed: &Editor, keys: &Bindings, width: f32) -> El {
    let content = right_content(t, ed, keys).grow(1.);
    #[cfg(target_os = "macos")]
    return macos::inspector(t, ed, width, content);

    // Window controls can occupy either end of the header. Keep the tabs
    // inside the inspector, level with the Layers tabs.
    #[cfg(not(target_os = "macos"))]
    crate::theme::island(t, col().key("right-island").w(width).h_full().min_h(0.)
        .child(row().w_full().px(8.).py(8.).child(right_tabs(t, ed)))
        .child(content))
}

fn comments_label(ed: &Editor) -> (String, bool) {
    let open = ed.comments.iter().filter(|c| c.resolved_at.is_none()).count();
    let unanswered = ed.comments.iter().any(|c| c.author != "user" && c.resolved_at.is_none()
        && c.messages.last().is_some_and(|m| m.author != "user"));
    let comments_label = if unanswered { tr!("Comments {{0}} ·", open) } else if open > 0 { tr!("Comments {{0}}", open) } else { tr!("Comments").into() };
    (comments_label, unanswered)
}

#[cfg(not(target_os = "macos"))]
fn right_tabs(t: &Theme, ed: &Editor) -> El {
    let (comments_label, unanswered) = comments_label(ed);
    let mut segs = vec![
        Seg { id: "design".into(), icon: None, label: tr!("Design").into(), help: None },
        Seg { id: "comments".into(), icon: None, label: comments_label, help: unanswered.then_some(tr!("Agent feedback is waiting for your reply.").into()) },
        Seg { id: "history".into(), icon: None, label: tr!("History").into(), help: None },
    ];
    if ed.can_export_selection() {
        segs.push(Seg { id: "export".into(), icon: None, label: tr!("Export").into(), help: None });
    }
    let chosen = match ed.right {
        RightTab::Design => "design",
        RightTab::Comments => "comments",
        RightTab::History => "history",
        RightTab::Export => "export",
    };
    segmented(t, "right-tabs", segs, chosen, |s: &mut App, id, _| {
        let tab = match id {
            "comments" => RightTab::Comments,
            "history" => RightTab::History,
            "export" => RightTab::Export,
            _ => RightTab::Design,
        };
        open_right(s, tab);
    })
}

/// On Mac, the header browses threads. C or the toolbar explicitly activates the pin tool.
pub(crate) fn open_right(s: &mut App, tab: RightTab) {
    s.with_editor(|e, db| match tab {
        RightTab::Export if !e.can_export_selection() => {}
        RightTab::Comments if !cfg!(target_os = "macos") => e.begin_comment_mode(db),
        _ => {
            if e.tool == crate::editor::Tool::Comment {
                e.set_tool(db, crate::editor::Tool::Select);
            }
            e.set_right(db, tab);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// The canvas card: toolbar, zoom, notices

fn toolbar(t: &Theme, ed: &Editor, keys: &Bindings, frames_open: bool) -> El {
    let active = ed.tool;
    let accent_key = (
        t.accent_fill.r.to_bits(),
        t.accent_fill.g.to_bits(),
        t.accent_fill.b.to_bits(),
        t.accent_fill.a.to_bits(),
        t.accent_fg.r.to_bits(),
        t.accent_fg.g.to_bits(),
        t.accent_fg.b.to_bits(),
        t.accent_fg.a.to_bits(),
    );
    memo("toolbar", (active, frames_open, t.dark, t.vibrant_window(), accent_key, keys, crate::i18n::current()), || {
        let pick = |kind: Tool| {
            move |s: &mut App, _tx: &mut Tx| {
                s.with_editor(|e, db| e.set_tool(db, kind));
            }
        };
        let bar = row().key("toolbar").h(48.0).px(6.0).gap(2.0).radius(24.0).continuous_corners().items_center();
        #[cfg(target_os = "macos")]
        let bar = crate::theme::control(t, bar, 24.).frame_motion(macos::SLIDE);
        #[cfg(not(target_os = "macos"))]
        let bar = crate::theme::glass(t, bar, 24.0, crate::lens::Glass::chrome(t.dark));
        bar
            .child(tool(t, "tool/select", "pointer", active == Tool::Select).help(keys.hint(Command::Select, tr!("Select"))).on_press(pick(Tool::Select)))
            .child(tool(t, "tool/hand", "hand", active == Tool::Hand).help(keys.hint(Command::Hand, tr!("Hand"))).on_press(pick(Tool::Hand)))
            .child(el().w(4.0))
            .child(vdivider(t))
            .child(el().w(4.0))
            .child(tool(t, "tool/frame", "frame-tool", false)
                .label(tr!("Frame")).help(keys.hint(Command::Frame, tr!("Frame")))
                .has_popup(rune::HasPopup::Menu).expanded(frames_open)
                .fill(if frames_open { t.field } else { Color::TRANSPARENT })
                .on_press(|s: &mut App| s.open_frame_menu()))
            .child(tool(t, "tool/rect", "square", active == Tool::Rect).help(keys.hint(Command::Rectangle, tr!("Rectangle"))).on_press(pick(Tool::Rect)))
            .child(tool(t, "tool/pen", "pen-tool", active == Tool::Pen).help(keys.hint(Command::Pen, tr!("Pen"))).on_press(pick(Tool::Pen)))
            .child(tool(t, "tool/text", "type", active == Tool::Text).help(keys.hint(Command::Text, tr!("Text"))).on_press(pick(Tool::Text)))
            .child(el().w(4.0))
            .child(vdivider(t))
            .child(el().w(4.0))
            .child(tool(t, "tool/comment", "comment", active == Tool::Comment).help(keys.hint(Command::Comment, tr!("Comment"))).on_press(|s: &mut App| s.with_editor(|e, db| e.begin_comment_mode(db))))
    })
}

fn zoom_pill(t: &Theme, ed: &Editor, keys: &Bindings) -> El {
    let stepper = |key, glyph, help| {
        if cfg!(target_os = "macos") { bar_icon(t, key, glyph, false, help) } else { icon_button(t, key, glyph, help) }
    };
    let pill = row().key("zoom").items_center();
    #[cfg(target_os = "macos")]
    let pill = crate::theme::control(t, pill.h(macos::CONTROL).px(4.0), 10.0);
    #[cfg(not(target_os = "macos"))]
    let pill = crate::theme::glass(t, pill.h(40.0).px(6.0).radius(20.0).continuous_corners(), 20.0, crate::lens::Glass::chrome(t.dark));
    pill
        .child(stepper("zoom/out", "minus", &keys.hint(Command::ZoomOut, tr!("Zoom out"))).on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                e.zoom_about(c, 1.0 / crate::editor::ZOOM_STEP);
            }
        }))
        .child(
            row().key("zoom/menu").h(28.0).w(52.0).radius(6.0).center().hover(t.hover).focusable(true).felt().motion(mo::HOVER)
                .label(tr!("Zoom"))
                .child(label("100%", if cfg!(target_os = "macos") { ty::MEDIUM } else { ty::MONO_SM }, t.ink)
                    .w(52.).align(rune::Align::Center).live_text(&ed.zoom_label))
                .on_press(|s: &mut App| {
                    let Some(ed) = s.editor() else { return };
                    let percent = (ed.zoom * 100.0).round() as i32;
                    let selection = ed.selection_area().is_some();
                    let center = [ed.viewport[2] * 0.5, ed.viewport[3] * 0.5];
                    let limit = ed.zoom_limit_at(ed.to_page(center));
                    let menu = Menu::new("zoom/menu", |s: &mut App, picked, tx| {
                        let Some(e) = s.editor_mut() else { return };
                        e.agent_motion.camera_input(tx);
                        if picked == "fit" {
                            e.fit();
                        } else if picked == "selection" {
                            e.zoom_to_selection();
                        } else if let Ok(z) = picked.parse::<f32>() {
                            let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                            e.zoom_about(c, z / e.zoom);
                        }
                    })
                    .item(Item::new("fit", tr!("Zoom to fit")).keys(&s.prefs.shortcuts, Command::Fit))
                    .item(Item::new("selection", tr!("Zoom to selection")).keys(&s.prefs.shortcuts, Command::ZoomSelection).enabled(selection))
                    .separator()
                    .item(Item::new("0.5", "50%").checked(percent == 50))
                    .item(Item::new("1", "100%").keys(&s.prefs.shortcuts, Command::ActualSize).checked(percent == 100))
                    .item(Item::new("2", "200%").checked(percent == 200).enabled(limit >= 2. || ed.zoom > 2.));
                    s.open_menu(menu);
                }),
        )
        .child(stepper("zoom/in", "plus", &keys.hint(Command::ZoomIn, tr!("Zoom in"))).on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                e.zoom_about(c, crate::editor::ZOOM_STEP);
            }
        }))
}

/// Shared by the canvas and the layer list.
fn layer_menu(ed: &Editor, keys: &Bindings, at: rune::PointerPress) -> Menu {
    let any = ed.selected.is_some();
    let movable = any && ed.selection().all(|id| ed.can_move(id));
    let item = |cmd: Command, title: &str| Item::new(cmd.id(), title).keys(keys, cmd);
    Menu::new(at, |s: &mut App, id, tx| s.layer_action(id, tx))
        .item(item(Command::Copy, tr!("Copy")).icon(&solid::COPY).enabled(any))
        .item(item(Command::CopySvg, tr!("Copy as SVG")).icon(&solid::CODE_XML))
        .item(item(Command::Paste, tr!("Paste")).icon(&solid::PASTE))
        .item(item(Command::PasteLocal, tr!("Paste HTML with local CSS")).icon(&solid::CODE_XML))
        .item(item(Command::Duplicate, tr!("Duplicate")).icon(&solid::COPY_PLUS).enabled(movable))
        .separator()
        .item(item(Command::Group, tr!("Group")).icon(&solid::GROUP).enabled(movable))
        .item(item(Command::Wrap, tr!("Wrap in auto layout")).icon(&solid::FRAME).enabled(movable))
        .item(item(Command::Ungroup, tr!("Ungroup")).icon(&solid::UNGROUP).enabled(movable && ed.selected_instance().is_none()))
        .item(item(Command::Forward, tr!("Bring forward")).icon(&solid::BRING_FRONT).enabled(movable))
        .item(item(Command::Backward, tr!("Send backward")).icon(&solid::SEND_BACK).enabled(movable))
        .separator()
        .item(item(Command::Component, tr!("Create component")).icon(&solid::COMPONENT).enabled(ed.can_define_component()))
        .item(item(Command::Detach, tr!("Detach instance")).icon(&solid::INSTANCE_DETACH).enabled(ed.selected_instance().is_some_and(|(i, _)| ed.can_move(&i.root_id))))
        .item(item(Command::CommentSelection, tr!("Comment")).icon(&solid::MESSAGE_SQUARE).enabled(any))
        .item(item(Command::ExportPng, tr!("Export as PNG…")).icon(&solid::IMAGE).enabled(any && ed.additional_selection.is_empty()))
        .separator()
        .item(item(Command::Delete, tr!("Delete")).icon(&solid::TRASH).enabled(movable).destructive())
}

impl App {
    pub fn open_layer_menu(&mut self, at: rune::PointerPress) {
        let Some(e) = self.editor() else { return };
        let m = layer_menu(e, &self.prefs.shortcuts, at);
        self.open_menu(m);
    }

    /// The layers under the pointer, deepest first; picking one selects it.
    pub fn open_layer_picker(&mut self, at: rune::PointerPress) {
        let Some(e) = self.editor() else { return };
        let hits = e.hits_at(e.to_page([at.x - e.viewport[0], at.y - e.viewport[1]]));
        if hits.is_empty() {
            return;
        }
        let mut m = Menu::new(at, |s: &mut App, id, _| {
            let id = id.to_owned();
            if let Some(e) = s.editor_mut() {
                e.select(Some(id));
            }
        });
        for id in &hits {
            let glyph = match e.doc.nodes.get(id).map(|n| layer_glyph(n, 1)) {
                Some("type") => &solid::TYPE,
                Some("shapes") => &solid::SHAPES,
                Some("image") => &solid::IMAGE,
                Some("link") => &solid::LINK,
                Some("toggle") => &solid::TOGGLE_LEFT,
                _ => &solid::WINDOW,
            };
            m = m.item(Item::new(id, layer_title(e, id)).icon(glyph).checked(e.selected.as_deref() == Some(id.as_str())));
        }
        self.open_menu(m);
    }

    pub fn layer_action(&mut self, id: &str, tx: &mut Tx) {
        if let Some(cmd) = Command::ALL.iter().find(|cmd| cmd.id() == id) {
            cmd.run(self, tx);
        }
    }
}

fn blur_allowed(cx: &Cx<App>) -> bool {
    cx.blur_allowed() && !cx.system_reduced_transparency()
}

pub fn view(s: &App, ed: &Editor, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    #[cfg(target_os = "macos")]
    let t = &macos::editor_theme(*t);
    ed.agent_motion.reduced.set(cx.is_reduced_motion());
    s.view_theme.set(*t);
    let playing = ed.presenting();
    let layout = sidebars::Layout::new(cx.window_width(), &s.prefs, ed);
    // The device is drawn once before on_layout reports the new canvas origin.
    // Project that very first sample into the new column as well.
    ed.project_focus(GUTTER + layout.layers.map_or(0., |w| w + GUTTER));
    let bounds = canvas_bounds(s, ed, cx, &layout);
    let bottom = frame_nav::dock(ed, &bounds);
    let zoom_controls = || row().gap(8.).items_center()
        .children(crate::agent_motion::badges(t, ed, bottom.tray)).child(zoom_pill(t, ed, &s.prefs.shortcuts));
    let surface = el().key("canvas-surface").w_full().h_full();
    #[cfg(target_os = "macos")]
    let surface = surface.frame_motion(macos::canvas_slide(ed));
    let zoom_held = s.zoom_key.is_some();
    let zoom_out = s.zoom_alt;
    let surface = if matches!(ed.gesture, Gesture::Resizing { .. }) {
        surface.retained(&ed.resize_region, |s: &App, cx| {
            s.editor().map_or_else(el, |e| {
                let raster_allowed = cx.blur_allowed() && !cx.system_reduced_transparency();
                canvas(&s.view_theme.get(), e, cx.env().scale, s.zoom_key.is_some(), s.zoom_alt, raster_allowed, cx.window_size())
            })
        })
    } else {
        surface.child(canvas(t, ed, cx.env().scale, zoom_held, zoom_out, blur_allowed(cx), cx.window_size()))
    };
    let mut center = el().key("canvas-card").grow(1.0).h_full().min_w(0.0).child(surface);
    if !playing {
        let dock = col().pin(Some(0.0), None, Some(0.0), Some(16.0)).px(8.0).items_center().gap(10.0);
        let dock = if ed.focus_motion.is_some() {
            dock.animated_changes().motion(rune::Spring::NONE).enter_delay(0.09)
                .transition(rune::Transition::offset(0., 6.).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, rune::Anim::INSTANT)
        } else { dock };
        #[cfg(target_os = "macos")]
        let dock = macos::dock(dock, &layout);
        center = center
        .child(guides(t, ed))
        .children(crate::inspector::text_range_bar(t, ed))
        .child(dock
            .child(match &ed.status {
                Some(msg) => toast_with(t, "status", ed.status_text(msg), Notice::of(msg), ed.files.as_ref()
                    .filter(|f| f.conflicted() && msg.starts_with("Files not synced"))
                    .map(|_| ghost(t, "status/resolve", tr!("Resolve…")).on_press(crate::repository::resolve)), |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.set_notice(None);
                    }
                }),
                None => el(),
            })
            // The scrubber takes these rows, and a message goes above them.
            .children((usize::from(bottom.stack_zoom)..bottom.rows()).map(|_| el().h(frame_nav::HEIGHT)))
            .children(bottom.stack_zoom.then(|| row().w_full().pr(8.0).justify_end().child(zoom_controls())))
            .child(toolbar(t, ed, &s.prefs.shortcuts, crate::frame_picker::menu_open(s))));
        center = center.children(bottom.scrubber.map(|place| frame_nav::corner(t, s, ed, &bounds, &place)));
        #[cfg(target_os = "macos")]
        { center = macos::canvas_controls(t, s, ed, &layout, center); }
        #[cfg(not(target_os = "macos"))]
        {
            let top = 14. + if ed.rulers { RULER } else { 0. };
            center = center.children(preview::mode_switch(t, ed).map(|switch| switch.pin(None, Some(top), Some(16.), None)));
            if !bottom.stack_zoom {
                center = center.child(zoom_controls().pin(None, None, Some(16.0), Some(20.0)));
            }
        }
    } else {
        center = center.child(crate::prototype::play_bar(t, ed));
    }
    // Keep a growing pin composer above the floating toolbar and zoom controls.
    if ed.comment_ui.pending.is_some() {
        center = center.overlay_target("comment-composer");
    }
    #[cfg(target_os = "macos")]
    let mut root = macos::workspace(t, s, ed, cx, &layout, center);
    #[cfg(not(target_os = "macos"))]
    let mut root = workspace(t, s, ed, cx, &layout, center);
    if !playing { root = root.children(frame_nav::popover(t, ed, &bounds, &bottom)); }
    if cx.is_reduced_motion() { root = root.instant_entrances(); }
    if let Some(picker) = &ed.frame_picker {
        root = root.child(crate::frame_picker::dialog(t, picker, s.prefs.device_frames, cx.window_size()));
    }
    if let Some(preview) = &ed.layout_preview {
        root = root.child(crate::editor::preview_dialog(t, preview));
    }
    if let Some(preview) = &ed.reset_preview {
        root = root.child(crate::component_props::reset_dialog(t, preview));
    }
    if let Some(deletion) = &ed.asset_deletion {
        root = root.child(delete_asset_dialog(t, deletion));
    }
    if let Some(d) = &ed.svg_draft {
        // No dismiss on the backdrop: a stray click must not throw away pasted markup.
        root = root.child(modal(t, "svg", crate::inspector::svg_dialog(t, d), |_: &mut App| {}));
    }
    if let Some(dialog) = crate::kits::add_dialog(t, &s.kits) {
        root = root.child(dialog);
    }
    if let Some(review) = &ed.visual_review {
        root = root.child(crate::repository::dialog(t, review, cx.window_size()));
    }
    if ed.comment_picture_open() && let Some(picture) = crate::comments::pictures::preview(t, ed, cx.window_size()) {
        root = root.child(picture);
    }
    root
}

/// The canvas and what is on it, for the frame navigator to find its place in.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn canvas_bounds(s: &App, ed: &Editor, cx: &Cx<App>, layout: &sidebars::Layout) -> frame_nav::Canvas {
    let side = |width: Option<f32>| width.map_or(0., |w| w + GUTTER);
    let top = if cfg!(target_os = "macos") { GUTTER } else { crate::window_material::HEADER };
    frame_nav::Canvas {
        flat: !cfg!(target_os = "macos"),
        width: layout.canvas,
        height: cx.window_size().1 - top - GUTTER,
        layers: side(layout.layers),
        inspector: side(layout.inspector),
        #[cfg(target_os = "macos")]
        floating: layout.floating,
        #[cfg(not(target_os = "macos"))]
        floating: None,
        rulers: ed.rulers,
        agents: crate::agent_motion::badges_width(ed),
        #[cfg(target_os = "macos")]
        top: macos::controls_bottom(ed, cx, layout, s.prefs.ui_scale),
        #[cfg(not(target_os = "macos"))]
        top: 46. + if ed.rulers { RULER } else { 0. },
    }
}

#[cfg(not(target_os = "macos"))]
fn workspace(t: &Theme, s: &App, ed: &Editor, cx: &Cx<App>, layout: &sidebars::Layout, center: El) -> El {
    let center = crate::widgets::card(t, center).key("canvas-island");
    let mut panels = row().w_full().grow(1.0).min_h(0.0).px(GUTTER).pb(GUTTER);
    if let Some(width) = layout.layers {
        panels = panels
            .child(crate::theme::island(t, left_panel(t, s, ed, width, None, blur_allowed(cx))).key("left-island"))
            .child(Sidebar::Layers.divider(t, width, layout.canvas));
    }
    panels = panels.child(center);
    if let Some(width) = layout.inspector {
        panels = panels.child(Sidebar::Inspector.divider(t, width, layout.canvas))
            .child(right_panel(t, ed, &s.prefs.shortcuts, width));
    }
    col().key("editor-main").w_full().h_full()
        .child(titlebar(t, s, ed, cx.chrome_insets(), layout.layers.is_some(), layout.single_panel))
        .child(panels.key("editor-panels"))
}

/// The Icons tab: search every library (or one) in one variant, press an icon to insert it.
fn icons(t: &Theme, ed: &Editor) -> El {
    let search = field_input(
        t,
        text_input(&ed.icon_query, ty::SM)
            .key("icon-search")
            .w_full()
            .color(t.ink)
            .placeholder(tr!("Search icons"), t.muted_fg)
            .label(tr!("Search icons"))
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.icon_query))),
        "icon-search",
    );
    let library = match ed.icon_filter {
        IconFilter::Library(l) => Some(l),
        IconFilter::All | IconFilter::Svg => None,
    };
    let filter = ed.icon_filter;
    let title = match filter {
        IconFilter::All => tr!("All libraries"),
        IconFilter::Library(l) => l.label(),
        IconFilter::Svg => "SVG",
    };
    let libraries = crate::inspector::dropdown(t, "icon-library", title.to_owned(), tr!("Library"), move |s| {
        let mut menu = Menu::new("icon-library", |s, id, _| {
            if let Some(e) = s.editor_mut() {
                e.icon_filter = match id {
                    "all" => IconFilter::All,
                    "svg" => IconFilter::Svg,
                    _ => {
                        let Some(l) = Library::parse(id) else { return };
                        if !l.has(e.icon_variant) {
                            e.icon_variant = Variant::Regular;
                        }
                        IconFilter::Library(l)
                    }
                };
            }
        }).item(Item::new("all", tr!("All libraries")).checked(filter == IconFilter::All));
        for l in Library::ALL {
            menu = menu.item(Item::new(l.id(), l.label()).checked(library == Some(l)));
        }
        s.open_menu(menu.separator().item(Item::new("svg", "SVG").checked(filter == IconFilter::Svg)));
    }).has_popup(rune::HasPopup::Menu);
    let mut filters = row().w_full().gap(6.0).child(col().grow(1.0).min_w(0.0).child(libraries));
    let variant = ed.icon_variant;
    if filter != IconFilter::Svg && library.is_none_or(|l| l.variants().len() > 1) {
        filters = filters.child(col().w(106.0).child(crate::inspector::icon_variant_menu(t, "icon-variant", variant, library, "Heart".into(), |s, v| {
            if let Some(e) = s.editor_mut() {
                e.icon_variant = v;
            }
        })));
    }
    let top = col().w_full().gap(6.0).px(12.0).pt(8.0).pb(8.0).child(search).child(filters);
    if ed.icon_filter == IconFilter::Svg {
        return col().w_full().grow(1.0).min_h(0.0).child(top).child(col().key("icons").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(crate::inspector::svg_icons(t, ed)));
    }
    let query = &ed.icon_query.text;
    let ink = t.ink;
    let hover = t.hover;
    let failed = sheet_icons::failed(library, variant);
    let top = if failed {
        top.child(label(tr!("Couldn’t load icons. Try again"), ty::SM, ink).wrap().key("icons/retry")
            .role("button").focusable(true).on_press(|_: &mut App| sheet_icons::retry()))
    } else { top };
    let grid = memo("icon-grid", (query, library, variant, t.dark, crate::i18n::current(), sheet_icons::loading(), sheet_icons::arrived(), failed), || {
        let found = std::rc::Rc::new(sheet_icons::search_variant(query, library, variant, usize::MAX));
        if found.is_empty() {
            if failed && !sheet_icons::loading() { return el(); }
            return label(if sheet_icons::loading() { tr!("Loading icons…") } else { tr!("No icons match.") }, ty::SM, ink.alpha(0.5)).px(12.0);
        }
        let keys = found.clone();
        col().w_full().gap(2.0).px(8.0).pb(12.0)
            .virtual_grid(
                found.len(),
                (36.0, 36.0),
                move |_: &App, i| format!("icon/{}/{}", keys[i].library.id(), keys[i].name).into(),
                move |_: &App, i| {
                    let (lib, name) = (found[i].library, found[i].name.clone());
                    el().size(36.0, 36.0).radius(8.0).center().hover(hover).press(hover).focusable(true)
                        .help(format!("{name} · {}", lib.label()))
                        .child(crate::icons::library_icon(lib, &name, variant, 20.0, ink))
                        .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_icon(db, lib, &name)))
                },
            )
            .virtual_rows_version((query, library, variant, sheet_icons::arrived()))
    });
    let scroll_key = format!("icons/{}/{query}", library.map_or("all", |l| l.id()));
    col().key("icons-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(top)
        .child(col().key(scroll_key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid))
}

pub(crate) fn upload_assets(_: &mut App, tx: &mut Tx) {
    let options = rune::FileDialogOptions { title: tr!("Upload assets").into(), ..Default::default() }.filter("Images", &["png", "jpg", "jpeg", "gif", "webp"]);
    crate::files::pick(tx, options, |s: &mut App, result, _| match result {
        Ok(Some(files)) => s.with_editor(|e, db| e.import_images(db, &files, None)),
        Ok(None) => {}
        Err(err) => {
            if let Some(e) = s.editor_mut() {
                e.status = Some(format!("The file dialog could not open ({err}). Nothing was uploaded."));
            }
        }
    });
}

/// The Assets tab: upload files or insert a file already in the library.
fn assets(t: &Theme, ed: &Editor, width: f32) -> El {
    let upload = primary(t, "assets/upload", tr!("Upload assets")).on_press(upload_assets);
    let grid = if ed.assets.is_empty() {
        col().w_full().px(12.0).child(label(tr!("Upload an image."), ty::XS, t.muted_fg).wrap().w_full())
    } else {
        // Only the rows in view are built, so a library of thousands opens as fast as one of ten.
        let ids = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ed.assets.iter().for_each(|a| a.id.hash(&mut h));
            h.finish()
        };
        let columns = ((width - 24.0 + 8.0) / (crate::editor::GALLERY_TILE.0 + 8.0)).floor().max(1.0) as usize;
        col().key("asset-rows").w_full().px(12.0).growth(GrowthSpec::default())
            .virtual_rows(
                ed.assets.len().div_ceil(columns),
                ASSET_ROW,
                move |s: &App, i| std::borrow::Cow::Owned(format!("asset-row/{}", s.editor().and_then(|e| e.assets.get(i * columns)).map_or("none", |a| a.id.as_str()))),
                move |s: &App, i| match s.editor() {
                    Some(e) => asset_row(&s.view_theme.get(), e, i, columns),
                    None => el(),
                },
            )
            .virtual_rows_version((&ed.design.id, ids, columns))
    };
    col().w_full().grow(1.0).min_h(0.0)
        .child(col().w_full().px(12.0).py(10.0).child(upload))
        .child(col().key("assets").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid))
}

fn delete_asset_dialog(t: &Theme, deletion: &crate::editor::AssetDeletion) -> El {
    let dismiss = |s: &mut App| {
        if let Some(e) = s.editor_mut() { e.asset_deletion = None; }
    };
    let title = tr!("Delete {{0}}?", deletion.name);
    let description = if deletion.designs.is_empty() {
        tr!("You can’t undo this.")
    } else {
        tr!("These designs use this image and will lose it. You can’t undo this.")
    };
    let mut designs = col().key("asset-delete/designs").w_full().max_h(160.0).gap(6.0).scroll(ScrollSpec::default());
    for (_, name) in &deletion.designs {
        designs = designs.child(label(name.clone(), ty::MEDIUM, t.ink).truncate().w_full());
    }
    let body = col().key("asset-delete/content").role("dialog").label(title.clone()).modal(true, dismiss)
        .w(396.0).padding(18.0).gap(10.0)
        .child(label(title, ty::TITLE, t.ink).w_full().truncate())
        .child(label(description, ty::SM, t.muted_fg).wrap().w_full())
        .children((!deletion.designs.is_empty()).then_some(designs))
        .child(row().w_full().items_center().gap(8.0).child(el().grow(1.0))
            .child(crate::widgets::ghost(t, "asset-delete/cancel", tr!("Cancel")).autofocus().on_press(dismiss))
            .child(crate::widgets::filled_shell(t, t.destructive_fill, row().key("asset-delete/ok").h(32.0).px(14.0).radius(9.0).continuous_corners().items_center())
                .child(label(tr!("Delete"), ty::MEDIUM, Color::WHITE))
                .on_press(|s: &mut App| s.with_editor(|e, db| e.delete_asset(db)))));
    modal(t, "asset-delete", body, dismiss)
}

/// A tile, the name under it and the gap to the next row.
const ASSET_ROW: f32 = crate::editor::GALLERY_TILE.1 + 4.0 + 16.0 + 8.0;

/// Row `i` of the Assets tab. Tiles show a preview decoded at twice their size, not the image.
fn asset_row(t: &Theme, ed: &Editor, i: usize, columns: usize) -> El {
    let (w, h) = crate::editor::GALLERY_TILE;
    let mut cells = row().w_full().h(ASSET_ROW).gap(8.0).pb(8.0);
    for a in ed.assets.iter().skip(i * columns).take(columns) {
        let mut tile = el().size(w, h).radius(8.0).clip_rounded(8.0).fill(t.well);
        if let Some(px) = ed.images.thumb(&a.src(), (w.max(h) * 2.0) as u32) {
            tile = tile.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fit));
        }
        let (item, del) = (a.clone(), a.clone());
        cells = cells.child(
            col().key(format!("asset/{}", a.id)).gap(4.0)
                .child(tile.focusable(true).help(tr!("{{0}} · {{1}} KB", a.name, a.size / 1024)).on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_asset(db, &item))))
                .child(row().w(w).h(16.0).items_center().gap(4.0)
                    .child(label(a.name.clone(), ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
                    .child(el().child(crate::icons::icon("trash", 14.0, t.muted_fg)).key(format!("asset-delete/{}", a.id)).help(tr!("Delete this asset")).on_press(move |s: &mut App| s.with_editor(|e, db| e.ask_delete_asset(db, &del))))),
        );
    }
    cells
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shader_tile(frame: &rune::Pixels, w: f32, h: f32) -> El {
    el().size(w, h).pixels_fit(frame, rune::SurfaceFit::Fill)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn shader_tile(frame: &rune::ElementShader, w: f32, h: f32) -> El {
    el().size(w, h).shader(frame.clone())
}

/// Keep the gallery usable when the CPU painter can't show live shaders.
fn shaders(t: &Theme, ed: &Editor) -> El {
    let (w, h) = crate::editor::GALLERY_TILE;
    let mut grid = row().w_full().flex_wrap().gap(8.0).px(12.0).py(12.0);
    if ed.shader_frames.gallery.is_empty() {
        grid = grid.child(label(tr!("Shader previews need a compatible GPU. You can still add and edit shaders."), ty::SM, t.muted_fg).wrap().w_full());
    }
    for shader in sheet_shaders::all() {
        let name = shader.name.clone();
        let item = if let Some(px) = ed.shader_frames.gallery.get(shader.name.as_str()) {
            col().gap(4.0)
                .child(el().size(w, h).radius(8.0).clip_rounded(8.0).fill(t.well)
                    .child(shader_tile(px, w, h)))
                .child(label(shader.label.clone(), ty::XS, t.muted_fg).w(w).truncate())
        } else {
            row().w_full().h(28.).items_center().px(8.).radius(8.).hover(t.hover).felt()
                .child(label(shader.label.clone(), ty::SM, t.ink).grow(1.).truncate())
                .child(icon("plus", 14., t.muted_fg))
        };
        grid = grid.child(item.key(format!("shader/{}", shader.name)).focusable(true).help(shader.description.clone())
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_shader(db, &name))));
    }
    col().key("shaders").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid)
}

/// The boxes of the text being edited in place: its paragraphs', or its element's when it is empty.
fn edited_text(ed: &Editor) -> Vec<usize> {
    let Some(ct) = &ed.canvas_text else { return Vec::new() };
    let Some(&owner) = ed.styled.by_id.get(&ct.owner) else { return Vec::new() };
    let mut boxes: Vec<_> = ed.layout.boxes.iter().enumerate()
        .filter(|(_, b)| b.anonymous && b.styled == owner && matches!(b.content, sheet_layout::Content::Text(_)))
        .map(|(i, _)| i).collect();
    // Beside other elements the field holds one text of several.
    if !ct.holds_paragraph() && ed.text_target(&ct.owner).is_none() {
        boxes.truncate(1);
    }
    if boxes.is_empty() {
        boxes.extend(ed.layout.by_node.get(&ct.owner));
    }
    boxes
}

/// The colour behind a page's frames, for fields drawn over the canvas.
fn layer_background(t: &Theme, ed: &Editor, id: &str) -> Color {
    let mut at = ed.styled.by_id.get(id).copied();
    while let Some(i) = at {
        let node = &ed.styled.nodes[i];
        let color = node.style.background_color;
        if color.a > 0.95 {
            return sheet_render::color(color);
        }
        at = node.parent;
    }
    ed.stage_fill(if cfg!(target_os = "macos") { t.canvas } else { t.surface })
}

/// Whether a frame `w` points wide on screen has room for the working ribbon beside its name.
fn ribboned(w: f32) -> bool {
    w >= 96.0
}


/// Prefer a complete screen name over a row of identical "Mobile - …" prefixes.
fn overview_title(name: &str, width: f32) -> Option<String> {
    if let Some((_, screen)) = name.rsplit_once(" / ").or_else(|| name.rsplit_once(" - ")) {
        let short = format!("… {screen}");
        if rune::text::measure(&short, &[], ty::XS, None).0 <= width {
            return Some(short);
        }
    }
    (width >= 80.).then(|| name.to_owned())
}

const MIN_TITLE_WIDTH: f32 = 44.;

fn pan_changed(ed: &Editor, tx: &mut Tx) {
    if ed.rulers || (ed.pixel_grid && ed.zoom >= PIXEL_GRID_ZOOM) || !ed.pan_is_covered() || ed.left_overview() { return; }
    let radar = ed.nav.redraw_radar(tx);
    // An expand button can reach a viewport edge during an otherwise live-only pan.
    if ed.prototype.is_some() || ed.play_frame().is_some() {
        if let Some(overlay) = ed.overlay_region.mount_token() { tx.retained_only(overlay); }
    } else if !radar {
        tx.live_only();
    }
}

/// Selection and hover outlines, drawn in screen space over the canvas.
fn overlay(t: &Theme, ed: &Editor, scale: f32) -> El {
    // Laid out in zoomed page points and shifted by the live pan, so panning moves it
    // without building the view again.
    let mut layer = el().key("overlay").absolute(0.0, 0.0).w_full().h_full().live_offset(&ed.live_pan);
    if ed.focus_motion.is_some() { return layer; }
    if ed.presenting() {
        return crate::prototype::outline(t, ed, layer);
    }
    if ed.gesture.is_idle() {
        layer = ed.agent_motion.overlay(t, ed, layer);
    }
    let rect_of = |id: &str| {
        let [x, y, w, h] = ed.displayed_rect(id)?;
        Some([x * ed.zoom, y * ed.zoom, w * ed.zoom, h * ed.zoom])
    };
    let device_outsets = |id: &str, w, h| {
        ed.doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of)
            .map_or([0.; 3], |d| d.outsets(w, h).map(|v| v as f32))
    };
    let resizing = matches!(ed.gesture, Gesture::Resizing { .. });
    // Each top-level frame's name above it, as the editor labels frames.
    // During an active corner resize drag, skip shaping unrelated frame titles so every
    // pointer move stays strictly inside the sub-frame budget.
    // Keep titles mounted over the same area as the artwork. If no frames
    // were culled, live panning can reveal any title without rebuilding.
    let view = ed.paint_bounds.get();
    let busy = ed.agent_frames(sheet_db::now_ms());
    let dither_frame = (!busy.is_empty()).then(|| crate::agent_motion::dither::frame(ed.agent_motion.reduced.get()));
    let view_key = view.map(|v| v.map(f32::to_bits));
    let overview = ed.zoom < sheet_render::DETAIL_ZOOM;
    // A page can override the stage independently of the app's light or dark theme.
    let stage = ed.stage_fill(t.canvas);
    let bg = t.canvas.mix(stage, stage.a).luminance();
    let title_ink = |ink: Color| {
        let fg = ink.luminance();
        if (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05) >= 4.5 { ink }
        else if bg < 0.179 { Color::WHITE } else { Color::BLACK }
    };
    let labels_frame_gens = ed.frame_gens.values().copied().fold(0u64, u64::wrapping_add);
    let selection = ed.selected.as_ref().filter(|_| !ed.live_canvas);
    let playable = if ed.live_canvas { ed.prototype.as_ref().map(|p| p.current.clone()) } else { ed.play_frame() };
    let labels_version = (
        (&ed.design.id, &ed.page, ed.canvas_gen, labels_frame_gens),
        (ed.zoom.to_bits(), selection, ed.tool == Tool::Select, resizing, ed.live_canvas, &playable),
        (t.dark, bg.to_bits(), view_key, dither_frame, &busy),
    );
    layer = layer.child(memo("overlay/frame-labels", labels_version, || {
        let mut group = el().key("overlay/frame-labels").absolute(0.0, 0.0).w_full().h_full();
        if resizing || ed.widest_frame.get() * ed.zoom < MIN_TITLE_WIDTH {
            return group;
        }
        // Check the layout geometry first. On a flat page most frames are
        // outside the viewport and need no ID, style or device lookup.
        let parent = ed.page.as_ref().and_then(|p| ed.layout.by_node.get(p)).copied().unwrap_or(0);
        let frames = &ed.layout.boxes[parent];
        let zoom = ed.zoom.max(0.001);
        let near = view.and_then(|[l, t, r, b]| ed.frame_candidates(parent, [l - 160. / zoom, t - 4. / zoom, r, b + 20. / zoom]));
        let titles = near.as_deref().unwrap_or(&frames.children);
        let mut candidates: Vec<(NodeId, f32, f32, f32)> = titles.iter().rev().filter_map(|&i| {
            let b = &ed.layout.boxes[i];
            if b.anonymous { return None; }
            let frame = &ed.styled.nodes[b.styled];
            let raw = if ed.motion_frame.is_some() { ed.displayed_rect(frame.node_id()?)? } else { b.rect };
            let [x, y, w, h] = raw.map(|v| v * ed.zoom);
            if w < MIN_TITLE_WIDTH || h < 20.0 {
                return None;
            }
            if let Some([vl, vt, vr, vb]) = view {
                let title_bottom = raw[1] + 4.0 / zoom;
                let title_right = raw[0] + raw[2].max(160.0 / zoom);
                if title_right < vl || raw[0] > vr || title_bottom < vt
                    || (raw[1].min(b.paint_bounds[1]) > vb + 20.0 / zoom && frame.style.transforms().is_empty())
                {
                    return None;
                }
            }
            // A display:contents wrapper can put a grandchild here. Titles
            // still belong only to the page's own children.
            if frame.parent != Some(frames.styled) || frame.tag().is_none() { return None; }
            let id = frame.node_id()?;
            let [_, outset, _] = device_outsets(id, w.into(), h.into());
            if view.is_some_and(|[_, _, _, vb]| raw[1] - (20.0 + outset) / zoom > vb) { return None; }
            Some((id.to_owned(), x, y - 17.0 - outset, w))
        }).collect();
        if !busy.is_empty() && let Some(frame) = dither_frame {
            for (id, x, y, w) in candidates.iter().filter(|(id, ..)| busy.contains(id)) {
                use crate::agent_motion::dither;
                let key = format!("frame/{id}");
                group = group.child(if ribboned(*w) {
                    let [rw, rh] = dither::RIBBON_SIZE;
                    dither::ribbon(&key, frame).absolute(x + w - rw, y + (15.0 - rh) / 2.0)
                } else {
                    dither::dots(&key, 9.0, frame).absolute(x + (w - 10.0).max(0.0), y + 3.0)
                });
            }
        }
        // Sort by x ascending so each candidate only checks nearby labels in the same 17pt band.
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut titles: Vec<[f32; 3]> = Vec::with_capacity(candidates.len().min(64) + 1);
        if let Some(sel) = selection
            && let Some([x, y, w, h]) = rect_of(sel)
        {
            let [_, outset, lower] = device_outsets(sel, w.into(), h.into());
            titles.push([x, y - 17.0 - outset, w.max(80.0)]);
            if !(outset > 0.0 && w >= 150.0) {
                titles.push([x + w / 2.0 - 40.0, y + h + 6.0 + lower, 80.0]);
            }
        }
        for (idx, (id, x, y, w)) in candidates.iter().enumerate() {
            if selection == Some(id) {
                continue;
            }
            // The name stops short of the working mark at the frame's right edge.
            let room = if playable.as_ref() == Some(id) {
                w - preview::BUTTON - 6.
            } else if ribboned(*w) && busy.contains(id) {
                w - crate::agent_motion::dither::RIBBON_SIZE[0] - 8.0
            } else if busy.contains(id) {
                w - 14.0
            } else if overview {
                *w
            } else {
                w.max(160.0)
            };
            // Candidates are ordered by x, so these labels cannot overlap any later title.
            titles.retain(|[left, _, used]| left + used + 4.0 > *x);
            let mut width = titles.iter().filter(|[_, top, _]| (y - top).abs() < 17.0)
                .fold(room, |available, &[left, _, used]| {
                    if left <= *x && *x < left + used + 4.0 { 0.0 }
                    else if left > *x { available.min(left - *x - 4.0) }
                    else { available }
                });
            if width >= 24.0 {
                // Candidates are sorted by x; stop scanning once left >= x + width + 4.
                for (_, left, top, _) in &candidates[idx + 1..] {
                    if *left >= *x + width + 4.0 {
                        break;
                    }
                    if (*left > *x) && (y - *top).abs() < 17.0 {
                        width = width.min(*left - *x - 4.0);
                    }
                }
            }
            if width < 24.0 {
                continue;
            }
            let name = layer_title(ed, id).replace(['\r', '\n'], " ");
            let measured = rune::text::measure(&name, &[], ty::XS, None).0;
            let shown = if overview && measured > width {
                let Some(short) = overview_title(&name, width) else { continue };
                short
            } else {
                name.clone()
            };
            titles.push([*x, *y, width.min(measured)]);
            let id = id.clone();
            let ink = if ed.live_canvas && playable.as_ref() == Some(&id) { t.selection } else { t.muted_fg };
            let title = label(shown, ty::XS, title_ink(ink)).label(name)
                .truncate().max_w(width).absolute(*x, *y).key(format!("frame-label/{id}"));
            group = group.child(if ed.tool == Tool::Select {
                title.hit().on_press(move |s: &mut App, tx: &mut Tx| {
                    if let Some(e) = s.editor_mut() {
                        e.agent_motion.cancel_insert();
                        if e.live_canvas {
                            if e.playable_root(&id) { e.activate_inline(id.clone(), tx); }
                            return;
                        }
                        let shift = tx.mods().shift;
                        e.select_pointer(id.clone(), shift);
                        if !shift { e.approach_click(); }
                    }
                })
            } else {
                title
            });
        }
        group
    }));
    if ed.live_canvas {
        let current = ed.prototype.as_ref().map(|p| &p.current);
        for id in ed.hovered.as_ref().filter(|id| Some(*id) != current).into_iter().chain(current) {
            let Some(rect) = rect_of(id) else { continue };
            layer = layer.child(preview::outline(t, ed, id, rect, current == Some(id)));
        }
        return layer.children(current.and_then(|id| preview::maximize(t, ed, id)));
    }
    // The in-place text field, over the text's own box, at its size and zoom.
    if let Some(ct) = &ed.canvas_text
        && let Some(&owner) = ed.styled.by_id.get(&ct.owner)
    {
        let boxes = edited_text(ed);
        if let Some(b) = boxes.first().map(|&i| &ed.layout.boxes[i]) {
            let [x, y, w, _] = b.rect;
            let h = boxes.iter().map(|&i| ed.layout.boxes[i].rect).map(|[_, top, _, h]| top + h - y).fold(0.0, f32::max);
            let mut font = rune::TextStyle::new(14.0 * ed.zoom, 400.0);
            let mut ink = t.ink;
            if let sheet_layout::Content::Text(run) = &b.content {
                let s = sheet_render::text_host::style(run);
                font = rune::TextStyle { size: s.size * ed.zoom, line_height: s.line_px() * ed.zoom, tracking: s.tracking * ed.zoom, ..s };
                ink = if run.base.color.is_visible() {
                    sheet_render::color(run.base.color)
                } else if layer_background(t, ed, &ct.owner).luminance() < 0.179 {
                    // Letters filled by their box's background have no colour of their own.
                    Color::WHITE
                } else {
                    Color::BLACK
                };
            }
            let (mut sx, sy) = (x * ed.zoom, y * ed.zoom);
            let (spans, span_styles) = (ct.spans(ed), ct.span_styles(ed));
            let measure = |width| rune::text::measure_styled(&ct.edit.text, &spans, &span_styles, font, width, Default::default());
            let wrap = matches!(&b.content, sheet_layout::Content::Text(run) if run.wrap);
            let style = &ed.styled.nodes[owner].style;
            let grow = ct.changed() && style.width.is_auto() && style.max_width.is_auto()
                && matches!(style.position, sheet_css::style::Position::Absolute | sheet_css::style::Position::Fixed)
                && (style.inset.left.is_auto() || style.inset.right.is_auto());
            let (fw, typed_height) = if wrap && !grow && w > 0.0 {
                let fw = sheet_render::text_host::paint_width(w, scale * ed.zoom) * ed.zoom;
                let height = if ct.changed() { measure(Some(fw)).1 } else { 0.0 };
                (fw, height)
            } else {
                let (width, height) = measure(None);
                let line = if grow { width } else { width.max(w * ed.zoom) };
                let fw = (w * ed.zoom).max(width + 4.0).max(60.0);
                // Room for the caret must not move centred or right-aligned text.
                if let sheet_layout::Content::Text(run) = &b.content {
                    use sheet_css::style::TextAlign;
                    sx -= match run.logical_align() {
                        TextAlign::Center => (fw - line) / 2.0,
                        align if (align == TextAlign::End) != run.direction.is_rtl() => fw - line,
                        _ => 0.0,
                    };
                }
                (fw, height)
            };
            let height = (h * ed.zoom).max(font.line_px()).max(typed_height);
            let input = text_input(&ct.edit, font).spans(spans).span_styles(span_styles);
            let input = if let sheet_layout::Content::Text(run) = &b.content { sheet_render::text_host::paragraph(input, run, w, ed.zoom) } else { input };
            let input = if wrap { input } else { input.nowrap() };
            layer = layer.child(
                el().key("canvas-text-editor").absolute(sx - 4.0, sy - 2.0).size(fw + 8.0, height + 4.0).radius(6.0).border(1.5, t.selection)
                    .child(
                        input
                            .key("canvas-text")
                            .autofocus()
                            .label(tr!("Text"))
                            .absolute(4.0, 2.0)
                            .w(fw)
                            .color(ink)
                            .on_edit(|s: &mut App| s.editor_edit(|e| e.canvas_text.as_mut().map(|c| &mut c.edit)))
                            .on_input_change(|s: &mut App, _| {
                                if let Some(ct) = s.editor_mut().and_then(|e| e.canvas_text.as_mut()) { ct.update_runs(); }
                            })
                            .on_input_key(|s: &mut App, ev, tx| {
                                if !crate::shortcuts::field_chord(ev) { return false; }
                                let Some(command) = s.prefs.shortcuts.command(ev, tx) else { return false };
                                let mut handled = false;
                                s.with_editor(|ed, db| handled = ed.canvas_text_key(db, command));
                                handled
                            })
                            .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_canvas_text(db)))
                            .on_focus_change(|s: &mut App, focused, _| {
                                if !focused && !crate::inspector::range_popup_open(s) {
                                    s.with_editor(|e, db| e.commit_canvas_text(db));
                                }
                            }),
                    ),
            );
        }
    }
    if ed.prototype.is_none() && !resizing { layer = crate::comments::overlay(t, ed, layer); }
    if ed.tool == Tool::Select && ed.canvas_text.is_none() && ed.playing.is_none() && !resizing {
        let active = ed.component_drag.as_ref().or(ed.kit_drag.as_ref()).and_then(|(_, p)| ed.slot_at(*p, &Default::default()));
        let active = active.as_ref().or(ed.slot_drop.as_ref()).or_else(|| match &ed.gesture {
            Gesture::Reordering { drop: Some(drop), .. } => drop.parent.as_ref(),
            _ => None,
        });
        for id in ed.slots.iter() {
            let over = active == Some(id);
            let empty = ed.visible_empty_slot(id);
            if !over && !empty { continue; }
            let Some([x, y, w, h]) = ed.slot_rect(id) else { continue };
            let z = ed.zoom;
            let tint = Theme::of(layer_background(t, ed, id).luminance() < 0.179).component;
            let mut target = el().key(format!("slot/{id}")).absolute(x * z, y * z).size(w * z, h * z)
                .radius(6.0).fill(tint.alpha(if over { 0.16 } else { 0.065 }))
                .border(1.0, tint.alpha(if over { 0.9 } else { 0.4 })).center();
            if empty {
                let slot = id.clone();
                target = target.hit().label(tr!("Empty {{0}} slot", ed.slot_name(id).unwrap_or("content")))
                    .help(tr!("Select the slot to paste layers here")).hover(tint.alpha(0.14))
                    .on_press(move |s: &mut App| {
                        if let Some(ed) = s.editor_mut() {
                            ed.select(Some(slot.clone()));
                            ed.expand_to(&slot);
                        }
                    })
                    .child(row().items_center().gap(5.0)
                        .child(icon("plus", 12.0, tint))
                        .child(label(tr!("Drop here"), ty::XS, tint)));
            }
            layer = layer.child(target);
        }
        let dragged = ed.component_drag.as_ref().and_then(|(id, at)| Some((&ed.doc.components.get(id)?.name, at)))
            .or(ed.kit_drag.as_ref().map(|(name, at)| (name, at)));
        if let Some((name, [x, y])) = dragged {
            layer = layer.child(row().key("component/preview").absolute(x * ed.zoom + 10.0, y * ed.zoom + 10.0).h(26.0)
                .px(9.0).gap(6.0).items_center().radius(7.0).fill(t.component)
                .child(icon("component", 13.0, Color::WHITE))
                .child(label(name.clone(), ty::SM, Color::WHITE).truncate().max_w(180.0)));
        }
    }
    // Where a dragged flow layer will land: a line in the gap it will take.
    if let Gesture::Reordering { drop: Some(drop), .. } = &ed.gesture {
        let [x, y, w, h] = drop.line;
        let z = ed.zoom;
        layer = layer.child(el().absolute(x * z, y * z).size((w * z).max(2.0), (h * z).max(2.0)).radius(1.0).fill(t.selection));
    }
    let dragged = ed.dragged();
    let follow = |id: &NodeId, outline: El| if dragged.contains(id) { outline.live_offset(&ed.drag_screen) } else { outline };
    for id in &ed.additional_selection {
        if let Some([x, y, w, h]) = rect_of(id) {
            let tint = if ed.in_instance.contains(id) { t.component } else { t.selection };
            layer = layer.child(follow(id, el().absolute(x, y).size(w.max(1.0), h.max(1.0)).border(1.5, tint)));
        }
    }
    if let Some(h) = &ed.hovered
        && !ed.is_selected(h)
        && let Some([x, y, w, hh]) = ed.displayed_rect(h)
    {
        let tint = if ed.in_instance.contains(h) { t.component } else { t.selection };
        layer = layer.child(el().absolute(0., 0.).w_full().h_full().origin(0., 0.)
            .live_scale(&ed.live_zoom).non_scaling_strokes(true)
            .child(el().absolute(x, y).size(w.max(1.), hh.max(1.)).border(1., tint.alpha(0.6))));
    }
    if let Some(sel) = &ed.selected
        && ed.canvas_text.is_none()
        && let Some([x, y, w, h]) = rect_of(sel)
    {
        // A selected instance (or part of one) is outlined in the component colour.
        let tint = if ed.in_instance.contains(sel) { t.component } else { t.selection };
        let name = layer_title(ed, sel);
        let size = ed.displayed_rect(sel).map(|r| format!("{} × {}", r[2].round(), r[3].round())).unwrap_or_default();
        let outline = follow(sel, el().absolute(x, y).size(w.max(1.0), h.max(1.0)).border(1.5, tint));
        layer = layer.child(outline);
        if ed.playing.is_none() && ed.tool != Tool::Comment && ed.additional_selection.is_empty() && ed.can_move(sel) {
            // Edges first (thin strips), corners over them (the squares people grab).
            let edges: [([i8; 2], [f32; 4], Cursor); 4] = [
                ([0, -1], [x, y - 4.0, w, 8.0], Cursor::ResizeNs),
                ([0, 1], [x, y + h - 4.0, w, 8.0], Cursor::ResizeNs),
                ([-1, 0], [x - 4.0, y, 8.0, h], Cursor::ResizeEw),
                ([1, 0], [x + w - 4.0, y, 8.0, h], Cursor::ResizeEw),
            ];
            for (handle, [hx, hy, hw, hh], cursor) in edges {
                layer = layer.child(
                    el().key(format!("resize:{}{}", handle[0], handle[1])).absolute(hx, hy).size(hw.max(1.0), hh.max(1.0)).cursor(cursor).live_offset(&ed.drag_screen)
                        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| s.resize_drag(handle, d, tx)),
                );
            }
            // Padding and gap pills on an auto-layout frame, under the corner squares.
            if matches!(ed.gesture, Gesture::Idle) || ed.spacing_start.is_some() {
                layer = spacing_handles(t, ed, layer, [x, y, w, h]);
            }
            for (hx, hy) in [(-1i8, -1i8), (1, -1), (-1, 1), (1, 1)] {
                let cursor = if hx == hy { Cursor::ResizeNwse } else { Cursor::ResizeNesw };
                let cx = if hx < 0 { x } else { x + w };
                let cy = if hy < 0 { y } else { y + h };
                layer = layer.child(
                    el().key(format!("resize:{hx}{hy}")).absolute(cx - 4.0, cy - 4.0).size(8.0, 8.0).radius(2.0).fill(Color::WHITE).border(1.5, tint).cursor(cursor).live_offset(&ed.drag_screen)
                        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| s.resize_drag([hx, hy], d, tx)),
                );
            }
        }
        let [_, outset, lower] = device_outsets(sel, w.into(), h.into());
        let title_y = y - 17.0 - outset;
        let expanded_space = if playable.as_ref() == Some(sel) { preview::BUTTON + 6. } else { 0. };
        let size_above = outset > 0.0 && w >= 150.0 + expanded_space;
        let (size_x, size_y, title_w) = if size_above {
            (x + w - 80.0 - expanded_space, title_y, w - 80.0 - expanded_space)
        } else {
            (x + w / 2.0 - 40.0, y + h + 6.0 + lower, (w - expanded_space).max(0.))
        };
        layer = layer
            // Above the box, as frame titles sit: these are page coordinates before the pan, so
            // clamping to the layer's top would push a frame at y = 0's label inside it.
            .child(follow(sel, label(name.replace(['\r', '\n'], " "), ty::XS, if overview { title_ink(tint) } else { tint })
                .truncate().max_w(title_w).absolute(x, title_y)))
            .child(follow(sel, el().absolute(size_x, size_y).w(80.0).center().child(
                el().px(6.0).py(2.0).radius(6.0).fill(tint).child(label(size, ty::MONO_XS, Color::WHITE)),
            )));
    }
    // Keep measurements above the selection outline and its size label.
    if let Gesture::Moving { snap, .. } | Gesture::Resizing { snap, .. } = &ed.gesture {
        layer = snap_overlay(layer, snap, ed.zoom);
    }
    if let Gesture::Drawing { start, now } = &ed.gesture {
        let [x, y, w, h] = drag_rect(*start, *now);
        let z = ed.zoom;
        let placement = if ed.slot_at([x, y], &Default::default()).is_some() { tr!("Flow") } else { tr!("Free") };
        layer = layer
            .child(el().absolute(x * z, y * z).size((w * z).max(1.0), (h * z).max(1.0)).fill(t.selection.alpha(0.08)).border(1.0, t.selection))
            .child(el().absolute(x * z + w * z / 2.0 - 72.0, (y + h) * z + 6.0).w(144.0).center().child(
                el().px(6.0).py(2.0).radius(6.0).fill(t.selection).child(label(format!("{placement} · {} × {}", w.round(), h.round()), ty::MONO_XS, Color::WHITE)),
            ));
    }
    if let Gesture::ZoomMarquee { start, now } | Gesture::Selecting { start, now: Some(now), .. } = &ed.gesture {
        let [x, y, w, h] = drag_rect(*start, *now);
        let z = ed.zoom;
        // Escape is an animated key event on the macOS canvas. The drag preview
        // must disappear immediately even while the inspector is sliding.
        layer = layer.child(
            el().key("canvas/marquee").transition(rune::Transition::none())
                .absolute(x * z, y * z).size((w * z).max(1.0), (h * z).max(1.0))
                .fill(t.selection.alpha(0.08)).border(1.0, t.selection),
        );
    }
    if !ed.pen.is_empty() {
        layer = layer.child(pen_preview(t, ed));
    }
    layer.children(playable.as_deref().and_then(|id| preview::maximize(t, ed, id)))
}

/// Positions zoom with the canvas, but the strokes, end ticks and distance pills
/// stay the same size on screen.
fn snap_overlay(mut layer: El, snap: &crate::snapping::Snapping, zoom: f32) -> El {
    let pink = Color::srgb(crate::snapping::PINK);
    let line = |vertical, at: f32, from: f32, to: f32| {
        let length = ((to - from) * zoom).max(1.0);
        let stroke = el().fill(pink);
        if vertical {
            stroke.absolute(at * zoom - 0.5, from * zoom).size(1.0, length)
        } else {
            stroke.absolute(from * zoom, at * zoom - 0.5).size(length, 1.0)
        }
    };
    for (i, g) in snap.guides.iter().enumerate() {
        layer = layer.child(line(g.vertical, g.at, g.from, g.to).key(format!("snap-guide/{i}")));
    }
    let mut previous = None;
    for (i, g) in snap.gaps.iter().enumerate() {
        layer = layer.child(line(g.vertical, g.at, g.from, g.to).key(format!("snap-gap/{i}")));
        let tick = 3.0 / zoom;
        for end in [g.from, g.to] {
            layer = layer.child(line(!g.vertical, end, g.at - tick, g.at + tick));
        }
        let text = g.distance().to_string();
        let width = rune::text::measure(&text, &[], ty::MONO_XS, None).0.ceil() + 10.0;
        let mid = (g.from + g.to) * zoom / 2.0;
        // Centre along the gap. If the pills would overlap when zoomed out, put
        // the second one on the opposite side of the measure.
        let extent = if g.vertical { 18.0 } else { width };
        let flip = previous.is_some_and(|(vertical, last)| vertical == g.vertical && mid - last < extent + 2.0);
        previous = Some((g.vertical, mid));
        let (x, y) = if g.vertical {
            (g.at * zoom + if flip { -width - 5.0 } else { 5.0 }, mid - 9.0)
        } else {
            (mid - width / 2.0, g.at * zoom + if flip { 5.0 } else { -23.0 })
        };
        layer = layer.child(el().absolute(x, y).size(width, 18.0).center().radius(9.0).fill(pink)
            .child(label(text, ty::MONO_XS, Color::WHITE).key(format!("snap-distance/{i}"))));
    }
    layer
}

/// The selected auto-layout frame's padding and gap handles: a pill in each band (kept a
/// little inside the edge so it never sits on the resize strip). Drag it to change the value,
/// ⌥ to change the opposite side too.
fn spacing_handles(t: &Theme, ed: &Editor, mut layer: El, bounds: [f32; 4]) -> El {
    use crate::spacing::Spacing;
    for handle in ed.spacing_handles(bounds) {
        let [x, y, w, h] = handle.hit;
        let (pill, cursor) = if handle.along_x { ([4.0, (h - 4.0).min(16.0)], Cursor::ResizeEw) } else { ([(w - 4.0).min(16.0), 4.0], Cursor::ResizeNs) };
        let (kind, along_x) = (handle.kind, handle.along_x);
        let name = match kind {
            Spacing::Gap if along_x => tr!("Column gap"),
            Spacing::Gap => tr!("Row gap"),
            Spacing::Pad(side) => [tr!("Top padding"), tr!("Right padding"), tr!("Bottom padding"), tr!("Left padding")][side],
        };
        let value = crate::editor::fmt_px(handle.value);
        let help = if kind == Spacing::Gap { format!("{name} · {value}") } else { tr!("{{0}} · {{1}} · Alt-drag for both sides", name, value) };
        layer = layer.child(
            el().key(format!("spacing:{}", handle.key)).absolute(x, y).size(w, h).center().cursor(cursor).label(name).help(help)
                .child(el().size(pill[0], pill[1]).radius(2.0).fill(t.selection).border(1.0, Color::WHITE))
                .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
                    let alt = tx.mods().alt;
                    s.with_editor(|e, db| {
                        let delta = if along_x { d.dx } else { d.dy } / e.zoom;
                        match d.phase {
                            Phase::Down => e.begin_spacing(),
                            Phase::Move => e.drag_spacing(kind, delta, alt),
                            Phase::Up => e.end_spacing(db, d.cancelled()),
                        }
                    });
                }),
        );
    }
    layer
}

/// The pen path so far in screen points: its segments, the one the pointer would add, the
/// dragged handle, and a square on each point (the first one larger: a click there closes).
fn pen_preview(t: &Theme, ed: &Editor) -> El {
    let z = ed.zoom;
    let mut pts: Vec<crate::props::PenPoint> = ed.pen.iter().map(|p| crate::props::PenPoint { at: [p.at[0] * z, p.at[1] * z], out: p.out.map(|o| [o[0] * z, o[1] * z]) }).collect();
    let hover = ed.pen_hover.map(|h| [h[0] * z, h[1] * z]);
    let mut all = pts.clone();
    if let Some(h) = hover {
        all.push(crate::props::PenPoint { at: h, out: None });
    }
    // One shape over the path's box (plus room for the point squares).
    let [bx, by, bw, bh] = crate::props::pen_bounds(&all);
    let pad = 8.0;
    let origin = [bx - pad, by - pad];
    let (w, h) = (bw + 2.0 * pad, bh + 2.0 * pad);
    let mut shape = rune::Shape::new().view_box(w.max(1.0), h.max(1.0)).stroke_svg(&crate::props::pen_d(&pts, origin, false), 1.5, rune::LineCap::Round, t.selection);
    if let (Some(h), Some(last)) = (hover, pts.last().copied()) {
        let next = [last, crate::props::PenPoint { at: h, out: None }];
        shape = shape.stroke_svg(&crate::props::pen_d(&next, origin, false), 1.0, rune::LineCap::Round, t.selection.alpha(0.5));
    }
    let mut out = el().absolute(origin[0], origin[1]).size(w.max(1.0), h.max(1.0)).shape(shape);
    if let Some(last) = pts.last_mut()
        && let Some(o) = last.out
    {
        let handle = format!("M{} {}L{} {}", 2.0 * last.at[0] - o[0] - origin[0], 2.0 * last.at[1] - o[1] - origin[1], o[0] - origin[0], o[1] - origin[1]);
        out = out.child(el().absolute(0.0, 0.0).size(w.max(1.0), h.max(1.0)).shape(rune::Shape::new().view_box(w.max(1.0), h.max(1.0)).stroke_svg(&handle, 1.0, rune::LineCap::Round, t.selection.alpha(0.7))));
        out = out.child(el().absolute(o[0] - origin[0] - 3.0, o[1] - origin[1] - 3.0).size(6.0, 6.0).radius(3.0).fill(t.selection));
    }
    for (k, p) in pts.iter().enumerate() {
        let s = if k == 0 { 9.0 } else { 7.0 };
        out = out.child(el().absolute(p.at[0] - origin[0] - s / 2.0, p.at[1] - origin[1] - s / 2.0).size(s, s).radius(2.0).fill(Color::WHITE).border(1.5, t.selection));
    }
    out
}

/// The zoom at which the pixel grid appears: one page pixel is 8 screen points.
pub const PIXEL_GRID_ZOOM: f32 = 8.0;

/// The page pixels between ruler ticks: the first step at least 50 points apart on screen.
pub fn ruler_step(zoom: f32) -> f32 {
    [1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0, 25000.0, 50000.0]
        .into_iter().find(|s| s * zoom >= 50.0).unwrap_or(50000.0)
}

/// The pixel grid and the rulers, drawn over the canvas and under the toolbar.
fn guides(t: &Theme, ed: &Editor) -> El {
    let [_, _, vw, vh] = ed.viewport;
    let (zoom, [px, py]) = (ed.zoom, ed.pan);
    let mut layer = el().key("guides").absolute(0.0, 0.0).w_full().h_full();
    if ed.pixel_grid && zoom >= PIXEL_GRID_ZOOM && vw > 0.0 && vh > 0.0 {
        // In zoomed page points and shifted by the live pan, like the overlay; a margin of
        // one screen each way keeps lines under a pan until the view is rebuilt.
        let mut grid = el().key("pixel-grid").absolute(0.0, 0.0).w_full().h_full().live_offset(&ed.live_pan);
        let line = t.ink.alpha(0.08);
        let span = |pan: f32, len: f32| ((-pan - len) / zoom).floor() as i64..=((2.0 * len - pan) / zoom).ceil() as i64;
        let (xs, ys) = (span(px, vw), span(py, vh));
        let (top, height) = (*ys.start() as f32 * zoom, (ys.end() - ys.start()) as f32 * zoom);
        let (left, width) = (*xs.start() as f32 * zoom, (xs.end() - xs.start()) as f32 * zoom);
        for x in xs {
            grid = grid.child(el().absolute(x as f32 * zoom, top).size(1.0, height).fill(line));
        }
        for y in ys {
            grid = grid.child(el().absolute(left, y as f32 * zoom).size(width, 1.0).fill(line));
        }
        layer = layer.child(grid);
    }
    if !ed.rulers || vw <= 0.0 || vh <= 0.0 {
        return layer;
    }
    layer = crate::guides::paint(t, ed, layer);
    let step = ruler_step(zoom);
    let edge = t.line;
    let tick = t.muted_fg.alpha(0.6);
    let selected = ed.selected.as_deref().and_then(|id| ed.displayed_rect(id));
    // The top ruler starts right of the left one, which is wide enough for `-2.5k`.
    let (side, high) = (RULER_SIDE, RULER);
    let mut top = el().key("ruler/top").pin(Some(side), Some(0.0), Some(0.0), None).h(high).fill(t.card).border_sides([0.0, 0.0, 1.0, 0.0], edge).clip_rounded(0.0).label(tr!("Horizontal ruler"))
        .wheel_passes_below().cursor(Cursor::ResizeNs)
        .on_drag(|s: &mut App, d: &mut Drag, _: &mut Tx| s.with_editor(|ed, db| ed.ruler_drag(db, false, d)));
    let mut left = el().key("ruler/left").pin(Some(0.0), Some(high), None, Some(0.0)).w(side).fill(t.card).border_sides([0.0, 1.0, 0.0, 0.0], edge).clip_rounded(0.0).label(tr!("Vertical ruler"))
        .wheel_passes_below().cursor(Cursor::ResizeEw)
        .on_drag(|s: &mut App, d: &mut Drag, _: &mut Tx| s.with_editor(|ed, db| ed.ruler_drag(db, true, d)));
    if let Some([x, y, w, h]) = selected {
        top = top.child(el().absolute(x * zoom + px - side, 0.0).size((w * zoom).max(1.0), high).fill(t.selection.alpha(0.18)));
        left = left.child(el().absolute(0.0, y * zoom + py - high).size(side, (h * zoom).max(1.0)).fill(t.selection.alpha(0.18)));
    }
    let ticks = |pan: f32, len: f32, start: f32| {
        let first = ((start - pan) / zoom / step).floor() as i64;
        let last = ((len - pan) / zoom / step).ceil() as i64;
        (first..=last).map(move |i| (ruler_label(i as f32 * step), i as f32 * step * zoom + pan - start))
    };
    for (v, at) in ticks(px, vw, side) {
        top = top.child(el().absolute(at, high - 6.0).size(1.0, 6.0).fill(tick))
            .child(label(v, ty::MONO_XS, t.muted_fg).absolute(at + 3.0, 2.0));
    }
    for (v, at) in ticks(py, vh, high) {
        left = left.child(el().absolute(side - 6.0, at).size(6.0, 1.0).fill(tick))
            .child(label(v, ty::MONO_XS, t.muted_fg).absolute(2.0, at + 2.0));
    }
    let corner = el().key("ruler/corner").pin(Some(0.0), Some(0.0), None, None).size(side, high).fill(t.card)
        .border_sides([0.0, 1.0, 1.0, 0.0], edge);
    layer.child(top).child(left).child(corner)
}

/// A ruler value short enough for the vertical ruler: `500`, `1.5k`, `-10k`.
pub fn ruler_label(v: f32) -> String {
    if v.abs() < 1000.0 {
        return format!("{v}");
    }
    let k = v / 1000.0;
    if (k - k.round()).abs() < 0.05 { format!("{:.0}k", k) } else { format!("{:.1}k", k) }
}

/// Within a mounted area and detail tier the artwork moves via live values.
/// The zoom percentage, dots and hover stroke also follow the live camera.
fn zoom_changed(ed: &Editor, prev_zoom: f32, tx: &mut Tx) {
    if ed.zoom == prev_zoom { return tx.live_only(); }
    if !ed.gesture.is_idle() || ed.rulers || ed.canvas_text.is_some()
        || (ed.pixel_grid && (ed.zoom >= PIXEL_GRID_ZOOM || prev_zoom >= PIXEL_GRID_ZOOM))
        || ed.prototype.is_some() || ed.motion_frame.is_some() || !ed.pan_is_covered()
        || (ed.layout_grids && !ed.frame_grids.is_empty()) || ed.left_overview()
    {
        return;
    }
    if sheet_render::canvas_lod(prev_zoom, 999) != sheet_render::canvas_lod(ed.zoom, 999)
        || (ed.frame_cache.enabled() && frame_cache::zoom_tier(prev_zoom) != frame_cache::zoom_tier(ed.zoom))
    {
        return;
    }
    if ed.widest_frame.get() * prev_zoom.max(ed.zoom) < MIN_TITLE_WIDTH
        && ed.selected.is_none() && ed.comments.is_empty() && ed.comment_ui.pending.is_none()
        && ed.slots.is_empty() && ed.pen.is_empty() && ed.component_drag.is_none() && ed.kit_drag.is_none()
    {
        if !ed.nav.redraw_radar(tx) { tx.live_only(); }
    } else if let Some(overlay) = ed.overlay_region.mount_token() {
        ed.nav.redraw_radar(tx);
        tx.retained_only(overlay);
    }
}

fn canvas(t: &Theme, ed: &Editor, scale: f32, zoom_held: bool, zoom_out: bool, raster_allowed: bool, window: (f32, f32)) -> El {
    ed.frame_grids.sync_tiles(ed, scale);
    // Live frames paint over the committed page. A frame that cannot run alone
    // brings the whole page with it.
    let play = ed.prototype.as_deref();
    let whole = play.and_then(crate::prototype::Prototype::whole_page);
    let (doc, styled, layout) = whole.cloned()
        .or_else(|| ed.motion_frame.clone()).unwrap_or_else(|| (ed.doc.clone(), ed.styled.clone(), ed.layout.clone()));
    let selected = if ed.live_canvas || ed.presenting() { None } else { ed.selected.clone() };
    let drag_live = ed.drag_live.clone();
    // A page's stage colour is the colour behind its frames: the whole canvas, not a box.
    let stage = ed.stage_fill(t.canvas);
    let lifted = match &ed.gesture {
        Gesture::Moving { id, .. } | Gesture::Reordering { id, .. } if ed.nested_instance(id) => Some(id.as_str()),
        _ => None,
    };
    let dragged = if ed.prototype.is_some() { Vec::new() } else { ed.dragged() };
    // The text being edited is drawn by its field, over whatever is behind it.
    let edited = if ed.prototype.is_some() || ed.motion_frame.is_some() { Vec::new() } else { edited_text(ed) };
    let skip = lifted.map(Skip::Layer).or((!edited.is_empty()).then_some(Skip::Text(&edited)));
    let paint = Paint { blur_allowed: raster_allowed, layout: &layout, styled: &styled, doc: &doc, media: ed, images: &ed.images, skip, scale };
    let playing = ed.prototype.as_ref().filter(|_| ed.presenting()).map(|play| &play.current);
    // Page 1's frames are layout roots. Keep any surrounding page and
    // section boxes while mounting their visible frames independently.
    let mut containers = Vec::new();
    let mut parent = 0;
    let mut origin = [0.; 2];
    let preview = playing.is_some() || ed.focus_motion.is_some() || ed.motion_frame.is_some();
    while let Some(i) = paint.canvas_container(parent) {
        let id = styled.nodes[layout.boxes[i].styled].node_id();
        if (preview || play.is_some()) && (parent != 0 || ed.page.is_none() || id != ed.page.as_deref()) { break; }
        if id.is_some_and(|id| dragged.iter().any(|d| d == id) || Some(id) == lifted) {
            break; // The whole group must move with the pointer.
        }
        containers.push((i, origin));
        parent = i;
        let [x, y, ..] = layout.boxes[i].rect;
        origin = [x, y];
    }
    let outer = containers.first().and_then(|&(i, _)| styled.nodes[layout.boxes[i].styled].node_id());
    let frame_of = |id: &str| ed.root_in(&layout, parent, id).map(|(i, _)| i);
    let isolated = playing.filter(|_| ed.focus_motion.is_none()).map(|id| frame_of(id));
    let moving = ed.focus_motion.as_ref().and_then(|motion| Some((frame_of(&motion.frame)?, &motion.neighbours)));
    let mut live_frames: Vec<(usize, u64, &crate::prototype::Frame)> = play.into_iter().flat_map(|play| play.overlays())
        .filter_map(|(id, generation, frame)| Some((frame_of(id)?, generation, frame))).collect();
    live_frames.sort_unstable_by_key(|(i, ..)| *i);
    let overlay_of = |i: usize| live_frames.binary_search_by_key(&i, |(i, ..)| *i).ok().map(|k| &live_frames[k]);
    let live_gens: Vec<(usize, u64)> = live_frames.iter().map(|&(i, generation, _)| (i, generation)).collect();
    let edited_root = ed.canvas_text.as_ref().filter(|_| !edited.is_empty()).and_then(|ct| frame_of(&ct.owner));
    let mut dragged_roots: Vec<usize> = dragged.iter().filter_map(|id| frame_of(id)).collect();
    dragged_roots.sort_unstable();
    dragged_roots.dedup();
    let lifted_root = lifted.and_then(frame_of);
    // Keep selected and lifted subtrees mounted throughout live drags. Prototype and
    // animation previews have their own transforms and may move without another view.
    // The first layout has no measured canvas yet. The whole window is
    // a conservative bound for this pass. on_layout runs the view again
    // with the actual viewport and restored or fitted camera.
    let view = if preview { ed.focus_bounds() } else { ed.padded_view().or_else(|| ed.padded_view_in(window)) };
    // The spatial index uses the committed box indices, which a page that runs
    // whole does not have.
    let mut near = view.filter(|_| whole.is_none()).and_then(|bounds| ed.frame_candidates(parent, bounds));
    if let Some(near) = &mut near && (!dragged_roots.is_empty() || lifted_root.is_some() || !live_frames.is_empty()) {
        // Pin a distant selection without scanning the entire page. Layout
        // indices restore sibling order before the stable z-index sort.
        near.extend_from_slice(&dragged_roots);
        near.extend(lifted_root);
        near.extend(live_frames.iter().map(|(i, ..)| *i));
        near.sort_unstable();
        near.dedup();
    }
    let roots = near.as_deref().unwrap_or(&layout.boxes[parent].children);
    let mut culled = near.is_some();
    let mut visible = Vec::with_capacity(roots.len().min(64));
    let mut widest: f32 = 0.;
    let mut visible_hash: u64 = 0xcbf29ce484222325;
    for &r in roots {
        widest = widest.max(layout.boxes[r].rect[2]);
        if isolated.is_some_and(|root| root != Some(r)) { continue; }
        let outside = |bounds| match overlay_of(r) {
            // An open menu can reach into view from a frame that is not.
            Some((.., (_, live_styles, live))) => match styled.nodes[layout.boxes[r].styled].node_id().and_then(|id| live.by_node.get(id)) {
                Some(&i) => Paint { layout: live, styled: live_styles, ..paint }.clipped_outside(i, bounds),
                None => false,
            },
            None => paint.clipped_outside(r, bounds),
        };
        if view.is_some_and(outside) {
            let pinned = dragged_roots.binary_search(&r).is_ok() || Some(r) == lifted_root;
            if !pinned {
                culled = true;
                continue;
            }
        }
        visible.push(r);
        visible_hash = (visible_hash ^ (r as u64)).wrapping_mul(0x100000001b3);
    }
    ed.paint_bounds.set(if culled { view } else { None });
    // Titles belong to the page's direct children, even when a large
    // section is split into smaller paint units.
    let title_parent = ed.page.as_ref().and_then(|id| layout.by_node.get(id)).copied().unwrap_or(0);
    ed.widest_frame.set(if parent != title_parent { f32::INFINITY }
        else if near.is_some() { ed.indexed_width(parent).unwrap_or(widest) }
        else { widest });
    let effective_zoom = if !ed.fitted && ed.viewport[2] <= 0.0 && visible.len() > 24 {
        let bounds = sheet_render::paint::content_bounds_in(&layout, parent).unwrap_or([0.0, 0.0, layout.size.0, layout.size.1]);
        ((1280.0 / bounds[2].max(1.0)).min(760.0 / bounds[3].max(1.0))).clamp(crate::editor::MIN_ZOOM, 1.0)
    } else {
        ed.zoom
    };
    let lod = if preview {
        None
    } else {
        sheet_render::canvas_lod(effective_zoom, visible.len())
    };
    // Only cache frames into offscreen textures when the visible set fits inside Rune's
    // layer cache budget; caching hundreds of zoomed-out frames thrashes GPU memory.
    let allow_cache = lod.is_none() && visible.len() <= 24;
    let raster_tier = frame_cache::zoom_tier(effective_zoom).filter(|_| raster_allowed && ed.frame_cache.enabled()
        && allow_cache && parent == 0 && !preview && whole.is_none());
    let allow_raster = raster_tier.is_some();
    let raster_scale = raster_tier.unwrap_or(1.0) * scale;
    let raster_gen = ed.frame_cache.generation();
    let raster_stage = rune::Color { a: 1.0, ..t.canvas.mix(stage, stage.a) };
    let stage_bits = [raster_stage.r, raster_stage.g, raster_stage.b].map(f32::to_bits);
    let frame_gens_sum = ed.frame_gens.values().copied().fold(0u64, u64::wrapping_add);
    let world_version = (
        (&ed.design.id, &ed.page, ed.canvas_gen, frame_gens_sum, ed.layout_grids, parent),
        (ed.live_root.as_deref(), ed.live_gen, ed.motion_root.as_deref(), ed.motion_gen, &live_gens),
        (selected.as_deref(), &dragged, lifted, &edited, playing, moving.map(|(r, _)| r)),
        (lod.map(f32::to_bits), raster_allowed, allow_cache, visible_hash, visible.len(), t.dark, scale.to_bits(), ed.agent_motion.has_reveal()),
        allow_raster.then_some((raster_scale.to_bits(), raster_gen, stage_bits)),
    );
    let world = memo("canvas/world", world_version, || {
        let mut lists = ed.take_display_lists(&paint);
        let pressed = play.and_then(|play| play.mobile_press(ed));
        let pressed = pressed.as_deref();
        let live = |id: &str| -> Option<El> {
            let dragging = dragged.iter().any(|layer| layer == id);
            let reveal = ed.agent_motion.reveal(id);
            if !dragging && reveal.is_none() { return None; }
            let mut wrapper = el().absolute(0., 0.);
            if dragging { wrapper = wrapper.live_offset(&drag_live); }
            if let Some(alpha) = reveal { wrapper = wrapper.live_opacity(alpha); }
            Some(wrapper)
        };
        let wrap = |id: &str, rect: [f32; 4], clips, content| {
            let content = crate::prototype::mobile::press_feedback(pressed, id, rect, content);
            let content = ed.frame_grids.paint(ed, id, rect, content);
            paint.with_device(id, rect, clips, content, (selected.as_deref() == Some(id)).then_some(t.selection))
        };
        let mut world = el().key("canvas/world").size(layout.size.0, layout.size.1);
        let mut mounted = Vec::new();
        let mut raster_budget = frame_cache::PIXEL_BUDGET;
        // Only sort the mounted subset. Filtering preserves sibling order
        // among equal z-indices.
        let order = sheet_render::paint::in_paint_order(&layout, &styled, &visible);
        let mut remaining = order.as_ref();
        let batch = lod.filter(|_| visible.len() >= 1024 && !ed.agent_motion.has_reveal()
            && (!ed.layout_grids || ed.frame_grids.is_empty()));
        while let Some((&r, rest)) = remaining.split_first() {
            if let Some(lod) = batch
                && let Some((count, shape)) = paint.overview_batch(remaining, origin, lod, visible.len(), |i| {
                    dragged_roots.binary_search(&i).is_ok() || Some(i) == lifted_root || Some(i) == edited_root
                })
            {
                if parent == 0 { world = world.child(shape); } else { mounted.push((r, shape)); }
                remaining = &remaining[count..];
                continue;
            }
            remaining = rest;
            let id = styled.nodes[layout.boxes[r].styled].node_id().filter(|_| !layout.boxes[r].anonymous);
            // Layout splices, frame grids and agent reveals are still keyed
            // by the outer layout root, including the page box.
            let root = outer.or(id);
            let holds_selection = dragged_roots.binary_search(&r).is_ok();
            let editing = (Some(r) == edited_root).then_some(&edited);
            let lifting = if Some(r) == lifted_root { lifted } else { None };
            let live_gen = if root.is_some() && root == ed.live_root.as_deref() { ed.live_gen } else { 0 };
            let motion_gen = if root.is_some() && root == ed.motion_root.as_deref() { ed.motion_gen } else { 0 };
            let over = overlay_of(r);
            let play_gen = over.map(|&(_, generation, _)| generation);
            let holds_selection = holds_selection.then_some((selected.as_deref(), &dragged));
            let key = match id {
                Some(id) => format!("root/{id}"),
                None => format!("root/anonymous/{r}"),
            };
            let (paint, live, wrap) = (&paint, &live, &wrap);
            // Duplicated designs share node IDs, and Rune keeps these memos across tabs. A commit
            // inside one frame bumps that frame's generation only, so the rest keep their memo.
            let frame_gen = root.and_then(|id| ed.frame_gens.get(id)).copied().unwrap_or(0);
            // A cached texture would freeze its children's live reveal opacity.
            let cache_frame = allow_cache && !root.is_some_and(|id| ed.agent_motion.revealing_frame(id))
                && !play.is_some_and(|p| id == Some(&p.current) && p.tracking_range());
            let rect = layout.boxes[r].rect;
            let use_raster = allow_raster && cache_frame && over.is_none() && live_gen == 0 && motion_gen == 0
                && lifting.is_none() && editing.is_none()
                && holds_selection.is_none_or(|(_, dragged)| dragged.len() == 1 && id == dragged.first().map(String::as_str))
                && layout.boxes[r].paints_inside()
                && frame_cache::raster_size(rect, raster_scale).is_some_and(|area| {
                    if area > raster_budget || !frame_cache::eligible(paint, r) { return false; }
                    raster_budget -= area;
                    true
                });
            let version = (
                (&ed.design.id, &ed.page, ed.canvas_gen, frame_gen, live_gen, motion_gen, holds_selection, t.dark, (lifting, editing)),
                (scale.to_bits(), lod.map(f32::to_bits), raster_allowed, cache_frame, ed.layout_grids, play_gen),
                use_raster.then_some((raster_scale.to_bits(), raster_gen, stage_bits)),
            );
            let paint_awaits = &ed.paint_awaits;
            let lists = &mut lists;
            let raster_key = use_raster.then(|| FrameKey {
                design: ed.design.id.clone(), page: ed.page.clone(), frame: key.clone(),
                canvas_gen: ed.canvas_gen, frame_gen, dark: t.dark, stage: raster_stage,
            });
            let source = || Source {
                doc: doc.clone(), styled: styled.clone(), layout: layout.clone(), images: ed.images.clone(),
            };
            let frame = memo(key.clone(), version, move || {
                if let Some((.., (live_doc, live_styles, live_layout))) = over {
                    // A dialog that is the whole frame leaves nothing while it is closed.
                    let Some(&i) = id.and_then(|id| live_layout.by_node.get(id)) else { return el().key(key) };
                    let paint = Paint { doc: live_doc, styled: live_styles, layout: live_layout, ..*paint };
                    // The status bar takes its contrast from the frame as it looks now.
                    let wrap = &|id: &str, rect: [f32; 4], clips, content| {
                        let content = crate::prototype::mobile::press_feedback(pressed, id, rect, content);
                        paint.with_device(id, rect, clips, ed.frame_grids.paint(ed, id, rect, content), None)
                    };
                    let (painted, awaits) = sheet_render::Images::awaiting(|| match lod {
                        Some(lod) => paint.boxed_lod(i, origin, lod, live, wrap),
                        None => paint.boxed_with(i, origin, live, wrap),
                    });
                    if awaits { paint_awaits.set(true); }
                    let painted = painted.unwrap_or_else(el).key(key);
                    return if cache_frame && live_layout.boxes[i].paints_inside() && !frame_cache::holds_live_shader(&paint, i) {
                        frame_cache::cache_if_independent(painted)
                    } else { painted };
                }
                if let Some(frame) = &raster_key
                    && let Some(px) = ed.frame_cache.get(frame, raster_scale)
                {
                    ed.frame_cache.request(frame.clone(), raster_scale, r, source);
                    let [x, y, w, h] = rect;
                    let mut raster = el().absolute(x, y).size(w, h).pixels(&px);
                    let text = frame_cache::frame_text(paint.styled, paint.layout, r);
                    if !text.is_empty() { raster = raster.label(text); }
                    if let Some(id) = id {
                        let style = &paint.styled.nodes[paint.layout.boxes[r].styled].style;
                        raster = wrap(id, rect, frame_cache::clips(style), raster);
                        if let Some(wrapper) = live(id) { raster = wrapper.child(raster); }
                    }
                    return raster.key(key);
                }
                let ((painted, awaits), failed) = sheet_render::Images::failing(|| sheet_render::Images::awaiting(|| match lod {
                    Some(lod) => paint.boxed_lod(r, origin, lod, live, wrap),
                    None => lists.paint(paint, r, origin, live, wrap),
                }));
                if awaits {
                    paint_awaits.set(true);
                }
                if !awaits && !failed && painted.is_some()
                    && let Some(frame) = raster_key
                {
                    ed.frame_cache.request(frame, raster_scale, r, source);
                }
                let painted = painted.unwrap_or_else(el).key(key);
                // Settled frames rasterize once and composite as a texture while the camera pans,
                // zooms or another frame resizes; the frame being dragged draws live.
                if cache_frame && live_gen == 0 && motion_gen == 0 && paint.layout.boxes[r].paints_inside()
                    && !frame_cache::holds_live_shader(paint, r)
                {
                    frame_cache::cache_if_independent(painted)
                } else {
                    painted
                }
            });
            let frame = if let Some((focus, alpha)) = moving && focus != r {
                el().absolute(0., 0.).live_opacity(alpha).inert().child(frame)
            } else { frame };
            if parent != 0 {
                mounted.push((r, frame));
            } else {
                world = world.child(frame);
            }
        }
        for &(i, offset) in containers.iter().rev() {
            let (shell, awaits) = sheet_render::Images::awaiting(|| paint.boxed_container(i, offset, mounted, &live, &wrap));
            if awaits { ed.paint_awaits.set(true); }
            mounted = shell.into_iter().map(|el| (i, el)).collect();
        }
        world = world.children(mounted.into_iter().map(|(_, el)| el));
        if let Some(i) = lifted.and_then(|id| layout.by_node.get(id))
            && let Some(preview) = (Paint { skip: None, ..paint }).boxed_with(*i, [0.0, 0.0], &|_| None, &wrap)
        {
            world = world.child(el().key("instance-drag-preview").absolute(0.0, 0.0).live_offset(&drag_live).child(preview));
        }
        world
    });
    let world = el().key("camera").absolute(0.0, 0.0).size(layout.size.0, layout.size.1).live_offset(&ed.live_pan).live_scale(&ed.live_zoom).origin(0.0, 0.0).child(world);

    // Nothing on the canvas springs: the outlines, handles and labels are rebuilt at each
    // zoom step and must land with the content, not glide after it.
    let surface = el()
        .key("canvas")
        .motion(rune::Spring::NONE)
        .cursor(if zoom_held || matches!(ed.gesture, Gesture::ZoomMarquee { .. }) {
            if zoom_out { Cursor::ZoomOut } else { Cursor::ZoomIn }
        } else if ed.live_canvas {
            ed.live_cursor()
        } else {
            match ed.tool {
                Tool::Hand if matches!(ed.gesture, Gesture::Panning { .. }) => Cursor::Grabbing,
                Tool::Hand => Cursor::Grab,
                Tool::Rect | Tool::Pen | Tool::Comment => Cursor::Crosshair,
                Tool::Text => Cursor::Text,
                Tool::Select => Cursor::Default,
            }
        })
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(stage)
        .clip_soft(0.0)
        // A canvas drop puts the image on the design as well as in Assets.
        .on_files(|s: &mut App, _, at, _| s.editor().map(|e| (at.map(|at| e.landing(at)), e.paste_parent())), |s: &mut App, begun, files, _| {
            let Some((landing, parent)) = begun else { return };
            let (figma, other): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| extension(f) == "fig");
            let (code, images): (Vec<_>, Vec<_>) = other.into_iter().partition(|f| matches!(extension(f).as_str(), "html" | "htm"));
            s.with_editor(|e, db| {
                if !images.is_empty() {
                    e.drop_images(db, &images, landing.as_ref());
                }
                if !code.is_empty() {
                    e.open_html(db, &code, parent.as_deref());
                }
            });
            s.open_figma_files(figma);
        })
        .accepts_extensions(&["fig", "html", "htm", "png", "jpg", "jpeg", "gif", "webp"])
        .on_drop_text(|s: &mut App, text, tx| {
            if sheet_figma::is_clipboard(text) {
                s.paste_figma(text.to_owned());
            } else if let Some(p) = tx.drop_point() {
                s.with_editor(|ed, db| ed.drop_text(db, ed.to_page([p.x, p.y]), text));
            }
        })
        .on_layout(|s: &mut App, r| {
            if r[2] > 0.0 && r[3] > 0.0 {
                s.last_canvas_size = [r[2], r[3]];
            }
            if let Some(e) = s.editor_mut() {
                let resized = e.viewport[2..] != r[2..];
                // The inspector exposes a narrower slice of the same drawing.
                // Re-fitting here would move the artwork under the pointer.
                #[cfg(target_os = "macos")]
                let inspector_changed = {
                    let open = e.inspector_open() && e.docked_inspector();
                    std::mem::replace(&mut e.viewport_had_inspector, open) != open
                };
                #[cfg(not(target_os = "macos"))]
                let inspector_changed = false;
                let keep_fit = cfg!(target_os = "macos") && resized && !inspector_changed && e.fitted
                    && !e.presenting() && matches!(e.gesture, Gesture::Idle) && !e.agent_motion.moving_camera()
                    && e.fit_camera() == Some((e.pan, e.zoom));
                e.viewport = r;
                let comment = e.comment_reveal.take();
                if e.presenting() && resized {
                    e.fit_prototype();
                } else if e.focus_motion.is_some() {
                    e.project_focus(r[0]);
                } else if !e.fitted && !e.presenting() {
                    e.fit_or_restore();
                } else if resized && let Some([x, y]) = comment {
                    e.set_camera([r[2] * 0.5 - e.zoom * x, r[3] * 0.5 - e.zoom * y], e.zoom);
                } else if keep_fit {
                    e.fit();
                } else if resized && inspector_changed && e.inspector_open() {
                    #[cfg(target_os = "macos")]
                    e.uncover_selection();
                } else if resized && !inspector_changed {
                    e.reveal_selection();
                }
                e.sync_shaders();
            }
        })
        .on_wheel(|s: &mut App, e: WheelEvent, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return false };
            ed.finish_focus();
            // Whatever the wheel does here, scrolling a live frame included, the hand is on it.
            ed.agent_motion.cancel_insert();
            if e.mods.cmd || e.mods.ctrl {
                let redraw = ed.agent_motion.camera_input(tx);
                let prev_zoom = ed.zoom;
                ed.zoom_about([e.x, e.y], crate::editor::wheel_zoom_factor(&e));
                if !redraw { zoom_changed(ed, prev_zoom, tx); }
            } else if ed.presenting() {
                if !ed.prototype_wheel(ed.to_page([e.x, e.y]), [-e.dx / ed.zoom, -e.dy / ed.zoom], tx.clock()) {
                    tx.live_only();
                }
            } else if ed.live_canvas && ed.inline_wheel(ed.to_page([e.x, e.y]), [-e.dx / ed.zoom, -e.dy / ed.zoom], tx) {
                return true;
            } else {
                // Rune's wheel deltas already say which way the content moves (with the
                // fingers under natural scrolling), and the pan is the content's offset, so
                // they add. Guides need fresh geometry as the viewport crosses ticks.
                ed.set_camera([ed.pan[0] + e.dx, ed.pan[1] + e.dy], ed.zoom);
                let redraw = ed.agent_motion.camera_input(tx);
                if !redraw { pan_changed(ed, tx); }
            }
            true
        })
        // A secondary press opens its menu on release, and the camera stops as soon as it is down.
        .on_press_within(|s: &mut App, tx: &mut Tx| {
            if tx.button() == PointerButton::Secondary && let Some(ed) = s.editor_mut() { ed.agent_motion.cancel_insert(); }
        })
        .on_secondary_press(|s: &mut App, p: rune::PointerPress, tx: &mut Tx| {
            if let Some(ed) = s.editor_mut() { ed.agent_motion.cancel_insert(); }
            if s.editor().is_some_and(|ed| ed.live_canvas || ed.presenting()) { return; }
            // ⌘ right-click lists every layer under the pointer, to reach a buried one.
            if tx.mods().cmd || tx.mods().ctrl {
                s.open_layer_picker(p);
                return;
            }
            if let Some(ed) = s.editor_mut()
                && let Some(raw) = ed.hit(ed.to_page([p.x - ed.viewport[0], p.y - ed.viewport[1]]))
            {
                let in_multi = !ed.additional_selection.is_empty()
                    && std::iter::successors(Some(raw.as_str()), |id| ed.doc.nodes.get(*id).and_then(|n| n.parent_id()))
                        .any(|id| ed.is_selected(id));
                if !in_multi {
                    let hit = ed.pick(&raw);
                    if !ed.is_selected(&hit) {
                        ed.select(Some(hit));
                    }
                }
            }
            s.open_layer_menu(p);
        })
        .on_magnify(|s: &mut App, e: MagnifyEvent, tx| {
            let Some(ed) = s.editor_mut() else { return false };
            ed.finish_focus();
            let redraw = ed.agent_motion.camera_input(tx);
            let prev_zoom = ed.zoom;
            ed.zoom_about([e.x, e.y], 1.0 + e.delta);
            if !redraw { zoom_changed(ed, prev_zoom, tx); }
            true
        })
        .on_hover_change(|s: &mut App, inside, tx| {
            if !inside && let Some(ed) = s.editor_mut() {
                if ed.presenting() { ed.prototype_hover(None, tx); }
                else if ed.live_canvas { ed.inline_hover(None, tx); }
            }
        })
        .on_pointer_move_local(|s: &mut App, p, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return };
            if ed.presenting() {
                ed.prototype_hover(Some(ed.to_page([p.x, p.y])), tx);
                return;
            }
            // During a drag the drag handler owns the frame; this event changes nothing, and
            // without `live_only` every pointer move would rebuild the whole view.
            if !ed.gesture.is_idle() {
                tx.live_only();
                return;
            }
            if ed.live_canvas {
                ed.inline_hover(Some(ed.to_page([p.x, p.y])), tx);
                return;
            }
            // The pen shows the segment it would add next, following the pointer.
            if ed.tool == Tool::Pen {
                let hover = (!ed.pen.is_empty()).then(|| ed.to_page([p.x, p.y]));
                if hover == ed.pen_hover {
                    tx.live_only();
                }
                ed.pen_hover = hover;
                return;
            }
            let hit = ed.hit(ed.to_page([p.x, p.y])).map(|h| pointer_target(ed, &h, tx.mods(), 1));
            if hit == ed.hovered {
                tx.live_only();
            } else {
                ed.hovered = hit;
            }
        })
        .pointer_buttons([PointerButton::Primary, PointerButton::Middle])
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| s.canvas_drag(d, tx));
    #[cfg(target_os = "macos")]
    let surface = surface.frame_motion(macos::canvas_slide(ed)).children(macos::dots(t, ed));
    #[cfg(target_os = "macos")]
    let world = world.instant_changes();
    // Resizing already retains the canvas. Keep the same element path so
    // resize handles retain pointer capture without nesting retained regions.
    let outlines = el().key("canvas/overlay").absolute(0., 0.).w_full().h_full();
    let outlines = if matches!(ed.gesture, Gesture::Resizing { .. }) {
        outlines.child(overlay(t, ed, scale))
    } else {
        outlines.retained(&ed.overlay_region, |s: &App, cx| {
            s.editor().map_or_else(el, |ed| overlay(&s.view_theme.get(), ed, cx.env().scale))
        })
    };
    surface.child(world).child(outlines)
}

/// Shift toggles at the selection's level, even over a child of the primary
/// selection or when repeated presses would normally drill into a layer.
fn pointer_target(ed: &Editor, deepest: &str, mods: rune::Mods, clicks: u32) -> NodeId {
    if mods.cmd || mods.ctrl || (!mods.shift && clicks >= 2) {
        return deepest.to_owned();
    }
    if mods.shift && let Some(selected) = ed.selected.as_ref().and_then(|id| ed.doc.nodes.get(id)) {
        let mut at = ed.doc.nodes.get(deepest);
        while let Some(node) = at {
            if node.parent_id() == selected.parent_id() {
                return node.id().to_owned();
            }
            at = node.parent_id().and_then(|id| ed.doc.nodes.get(id));
        }
    }
    ed.pick(deepest)
}

/// What a canvas drag does, by phase.
pub fn canvas_drag(ed: &mut Editor, db: &sheet_db::Db, d: &Drag, tx: &mut Tx, space_held: bool, zoom_held: bool) {
    if d.phase == Phase::Down {
        ed.finish_focus();
        ed.agent_motion.cancel_insert();
    }
    let at = ed.to_page([d.x, d.y]);
    if ed.presenting() {
        if tx.button() == PointerButton::Primary {
            ed.prototype_drag(at, d, tx);
        } else {
            tx.live_only();
        }
        return;
    }
    // A Z marquee owns its press until release, whatever the tool (Comment included).
    if matches!(ed.gesture, Gesture::ZoomMarquee { .. }) && d.phase != Phase::Down {
        if d.phase == Phase::Move {
            if let Gesture::ZoomMarquee { now, .. } = &mut ed.gesture {
                *now = at;
            }
            tx.live_only();
            return;
        }
        let gesture = std::mem::replace(&mut ed.gesture, Gesture::Idle);
        if d.cancelled() {
            return;
        }
        let Gesture::ZoomMarquee { start, now } = gesture else { return };
        let click = d.dx.abs() <= crate::editor::ZOOM_MARQUEE_SLOP && d.dy.abs() <= crate::editor::ZOOM_MARQUEE_SLOP;
        ed.agent_motion.camera_input(tx);
        if click {
            let factor = if d.press_mods().alt { 1.0 / crate::editor::ZOOM_STEP } else { crate::editor::ZOOM_STEP };
            ed.zoom_about([d.start_x, d.start_y], factor);
        } else {
            let rect = drag_rect(start, now);
            if rect[2] > 0.0 && rect[3] > 0.0 {
                ed.zoom_to_rect(rect);
            }
        }
        return;
    }
    // Hold Z (without ⌘/Ctrl): click zooms, drag marquees, over any tool. `mod+z` stays Undo.
    if d.phase == Phase::Down && zoom_held && !space_held && tx.button() == PointerButton::Primary {
        let mods = d.press_mods();
        if !(mods.cmd || mods.ctrl) {
            ed.gesture = Gesture::ZoomMarquee { start: at, now: at };
            return;
        }
    }
    if d.phase == Phase::Down && (tx.button() == PointerButton::Middle || space_held || ed.tool == Tool::Hand) {
        ed.agent_motion.camera_input(tx);
        ed.gesture = Gesture::Panning { pan_at_press: ed.pan };
        return;
    }
    if ed.live_canvas && ed.gesture.is_idle() {
        ed.inline_drag(at, d, tx);
        return;
    }
    if d.phase != Phase::Down && matches!(ed.gesture, Gesture::Guide { .. }) {
        ed.guide_drag(db, d, [d.x, d.y]);
        return;
    }
    if crate::comments::drag(ed, db, d, tx, at) {
        return;
    }
    match d.phase {
        Phase::Down => {
            let p = ed.to_page([d.x, d.y]);
            ed.commit_canvas_text(db);
            if ed.canvas_text.is_some() {
                ed.gesture = Gesture::Inert;
                tx.focus("canvas-text", false);
                return;
            }
            match ed.tool {
                Tool::Rect => {
                    ed.gesture = Gesture::Drawing { start: p, now: p };
                    return;
                }
                Tool::Pen => {
                    // Within 8 screen points of the first point closes the shape.
                    ed.pen_press(db, p, 8.0 / ed.zoom);
                    ed.gesture = Gesture::Pen;
                    return;
                }
                Tool::Text => {
                    if ed.add_text(db, p) {
                        tx.focus("canvas-text", false);
                    }
                    ed.gesture = Gesture::Inert;
                    return;
                }
                Tool::Select | Tool::Hand | Tool::Comment => {}
            }
            if ed.tool == Tool::Select && tx.button() == PointerButton::Primary && ed.grab_guide([d.x, d.y]) {
                return;
            }
            let deepest = ed.hit(p).filter(|id| Some(id) != ed.page.as_ref());
            ed.stop_motion();
            let mods = d.press_mods();
            // Text editing takes precedence even when a rich-text container
            // also has child boxes that could start a marquee.
            if !mods.shift && d.clicks >= 2
                && let Some(id) = &deepest
                && ed.begin_canvas_text(id)
            {
                let owner = ed.canvas_text.as_ref().map(|c| c.owner.clone());
                if let Some(id) = &owner { navigation::reveal_row(ed, id, tx); }
                ed.select(owner);
                ed.gesture = Gesture::Inert;
                tx.focus("canvas-text", false);
                return;
            }
            // Defer a background click so a drag can select siblings without first
            // clearing the selection or moving their frame. Cmd/Ctrl still grabs it.
            if ed.tool == Tool::Select && !(mods.cmd || mods.ctrl)
                && deepest.as_deref().is_none_or(|id| ed.frame_background(id))
            {
                ed.hovered = None;
                ed.gesture = Gesture::Selecting { start: p, now: None, frame: deepest };
                return;
            }
            let hit = deepest.as_ref().map(|h| pointer_target(ed, h, mods, d.clicks));
            if mods.shift {
                if let Some(id) = hit {
                    ed.select_pointer(id, true);
                } else {
                    ed.select(None);
                }
                ed.gesture = Gesture::Inert;
                return;
            }
            // Pressing one of several selected layers keeps them all, to drag them together.
            // Released without a drag, it selects that layer alone.
            if !(mods.cmd || mods.ctrl)
                && let Some(id) = deepest.as_deref().and_then(|id| ed.held_layer(id))
            {
                let gesture = ed.begin_move(&id, p);
                if gesture != Gesture::Inert {
                    ed.gesture = gesture;
                    return;
                }
            }
            ed.select(hit.clone());
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(id) = &hit { ed.reference(id); }
            // The layers panel follows: unfold down to the layer and bring its row into view.
            if (!cfg!(target_os = "macos") || ed.left_open) && let Some(id) = hit.as_deref() {
                navigation::reveal_row(ed, id, tx);
            }
            ed.gesture = hit.as_deref().map_or(Gesture::Inert, |id| ed.begin_move(id, p));
        }
        Phase::Move if matches!(ed.gesture, Gesture::Reordering { .. }) => {
            let moved = [d.dx / ed.zoom, d.dy / ed.zoom];
            let free = tx.mods().alt;
            let (id, rest, before) = match &ed.gesture {
                Gesture::Reordering { id, rest, drop, .. } => (id.clone(), rest.clone(), drop.as_ref().map(|d| (d.parent.clone(), d.order))),
                _ => return,
            };
            let plan = if free {
                None
            } else {
                ed.plan_flow_drops(&ed.dragged(), at).filter(|drop| drop.parent != ed.page || !ed.instance_leaves_frame(&id, at))
            };
            // Each new slot the layer would land in ticks, like a detent.
            if plan.as_ref().map(|d| (d.parent.clone(), d.order)) != before && plan.is_some() {
                crate::widgets::tick(tx);
            }
            ed.gesture = Gesture::Reordering { id, rest, moved, drop: plan };
            ed.drag_live.set(moved);
            ed.drag_screen.set([d.dx, d.dy]);
        }
        Phase::Move => match &mut ed.gesture {
            Gesture::Drawing { now, .. } => *now = at,
            Gesture::Selecting { now, .. } => {
                if now.is_some() || d.dx.hypot(d.dy) > crate::snapping::SLOP {
                    *now = Some(at);
                    if let Some(token) = ed.overlay_region.mount_token() { tx.retained_only(token); }
                } else {
                    tx.live_only();
                }
            }
            Gesture::Panning { pan_at_press } => {
                let p = *pan_at_press;
                ed.set_camera([p[0] + d.dx, p[1] + d.dy], ed.zoom);
                pan_changed(ed, tx);
            }
            Gesture::Moving { .. } => {
                let (_, redraw) = ed.preview_move(d, at, tx.mods());
                if !redraw {
                    tx.live_only();
                }
            }
            Gesture::Pen => ed.pen_bend(at),
            _ => {}
        },
        Phase::Up => {
            // Hit-test the release while empty slots are still visible to the drag.
            let at = if !d.cancelled() && matches!(ed.gesture, Gesture::Moving { moved, .. } if moved != [0., 0.]) {
                ed.preview_move(d, at, tx.mods()).0
            } else { at };
            let layers = ed.dragged();
            let gesture = std::mem::replace(&mut ed.gesture, Gesture::Idle);
            let slot_drop = ed.slot_drop.take();
            ed.drag_live.set([0.0, 0.0]);
            ed.drag_screen.set([0.0, 0.0]);
            let clicked = matches!(gesture, Gesture::Moving { .. } | Gesture::Reordering { .. } | Gesture::Inert)
                && !d.cancelled() && !d.press_mods().shift && d.dx.hypot(d.dy) <= crate::snapping::SLOP;
            match gesture {
                Gesture::Selecting { start, now, frame } if !d.cancelled() => {
                    let shift = d.press_mods().shift;
                    if now.is_some() || d.dx.hypot(d.dy) > crate::snapping::SLOP {
                        ed.select_marquee(frame.as_deref(), drag_rect(start, at), shift);
                        #[cfg(not(target_arch = "wasm32"))]
                        ed.reference_selection();
                    } else if let Some(frame) = frame {
                        // The drag belongs to the innermost frame, but a click
                        // still drills down or Shift-toggles at the current depth.
                        let id = pointer_target(ed, &frame, d.press_mods(), d.clicks);
                        ed.select_pointer(id, shift);
                        if !shift { ed.approach_click(); }
                    } else {
                        ed.select(None);
                    }
                    if (!cfg!(target_os = "macos") || ed.left_open) && let Some(id) = ed.selected.clone() {
                        navigation::reveal_row(ed, &id, tx);
                    }
                }
                Gesture::Moving { id, left, top, rest, moved, snap } if !d.cancelled() && (moved[0].abs() > 0.01 || moved[1].abs() > 0.01) => {
                    crate::widgets::thud(tx);
                    if let Some(slot) = slot_drop {
                        ed.move_to_slot(db, &id, &slot);
                    } else if rest.is_empty() && ed.instance_leaves_frame(&id, at) {
                        ed.commit_instance_canvas_drop(db, &id, moved);
                    } else {
                        // A snapped group already moved by whole points. Rounding the held
                        // layer's fractional CSS offset again can shift the far edge a pixel.
                        let by = [0, 1].map(|axis| {
                            let start = [left, top][axis];
                            if moved[axis] == 0.0 || !rest.is_empty() && snap.caught(axis) {
                                moved[axis]
                            } else {
                                (start + moved[axis]).round() - start
                            }
                        });
                        let layers: Vec<_> = std::iter::once((id, left, top)).chain(rest).collect();
                        ed.commit_move(db, &layers, by);
                    }
                }
                Gesture::Reordering { id, moved, drop, .. } if !d.cancelled() && (moved[0].abs() > 2.0 || moved[1].abs() > 2.0) => {
                    let free = tx.mods().alt;
                    crate::widgets::thud(tx);
                    if layers.len() == 1 && (free || drop.as_ref().is_none_or(|drop| drop.parent == ed.page)) && ed.instance_leaves_frame(&id, at) {
                        ed.commit_instance_canvas_drop(db, &id, moved);
                    } else if free {
                        ed.commit_free_drops(db, &layers, moved);
                    } else if let Some(drop) = drop {
                        ed.commit_flow_drops(db, &layers, drop);
                    }
                }
                Gesture::Moving { id, .. } | Gesture::Reordering { id, .. }
                    if !d.cancelled() && !ed.additional_selection.is_empty() && d.dx.hypot(d.dy) <= crate::snapping::SLOP =>
                {
                    ed.select(Some(id));
                }
                Gesture::Drawing { start, now } if !d.cancelled() => {
                    crate::widgets::thud(tx);
                    ed.add_rect(db, drag_rect(start, now));
                }
                _ => {}
            }
            if clicked {
                ed.approach_click();
            }
        }
    }
}

/// The box between two corners of a drag, in either direction: `[x, y, w, h]`.
fn drag_rect(a: [f32; 2], b: [f32; 2]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), (a[0] - b[0]).abs(), (a[1] - b[1]).abs()]
}

#[cfg(test)]
mod tests {
    fn has_fill(rt: &rune::Runtime<crate::App>, expected: [f32; 4]) -> bool {
        rt.instances().iter().any(|p| p.fill.iter().zip(expected).all(|(&a, b)| (a - b).abs() < 0.01))
    }

    #[test]
    fn zoomed_out_titles_fit_their_frames_and_follow_the_stage_colour() {
        use super::Tool;
        use sheet_css::Rgba;

        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut keys = Vec::new();
        app.with_editor(|ed, db| {
            for (width, name) in [(800., "Desktop - Project preferences and permissions"), (390., "Mobile - Inbox"), (390., "Mobile - Notifications")] {
                ed.add_frame(db, width, 840., name);
                keys.push(format!("frame-label/{}", ed.selected.as_deref().expect("frame")));
            }
            ed.select(None);
            ed.fitted = true;
            ed.set_camera([80., 100.], 0.15);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        let cases = [(Rgba::BLACK, Tool::Select), (Rgba::WHITE, Tool::Select), (Rgba::WHITE, Tool::Hand)];
        for (i, (stage, tool)) in cases.into_iter().enumerate() {
            rt.update(|app, _| app.with_editor(|ed, db| {
                ed.set_tool(db, tool);
                ed.preview_stage(stage);
            }));
            rt.frame(i as f64);
            let elements = rt.elements();
            let title = elements.iter().find(|e| e.key.as_ref() == Some(&keys[0])).expect("desktop title");
            assert!(title.rect[2] <= 800. * 0.15 && !title.wrap);
            let ink = title.text_color.expect("title colour").luminance();
            let bg = sheet_render::color(stage).luminance();
            assert!((ink.max(bg) + 0.05) / (ink.min(bg) + 0.05) >= 4.5);
            let phone = elements.iter().find(|e| e.key.as_ref() == Some(&keys[1])).expect("phone title");
            assert_eq!(phone.text.as_deref(), Some("… Inbox"));
            assert_eq!(phone.accessible_name.as_deref(), Some("Mobile - Inbox"), "{tool:?}");
            assert_eq!(phone.label.as_deref(), Some("Mobile - Inbox"));
            assert!(title.rect[0] + title.rect[2] < phone.rect[0]);
            assert!(rt.presented(&keys[2]).is_none(), "hide a sliver of a long name");
        }
    }

    #[test]
    fn overview_zoom_moves_the_artwork_without_rebuilding_until_titles_appear() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut key = String::new();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let html: String = (0..12).map(|i| format!(
                "<main style='position:absolute;left:{}px;top:800px;width:400px;height:320px;background:#ff00ff'></main>", i * 440
            )).collect();
            let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("frames");
            key = plan.roots[1].clone();
            ed.transact(db, sheet_model::Transaction::new("Overview", plan.operations));
            ed.fitted = true;
            ed.set_camera([0., 0.], 0.1);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.check_live_only(false);
        rt.frame(0.);
        rt.frame(0.016);
        let frame = format!("root/{key}");
        let title = format!("frame-label/{key}");
        let [x, y, ..] = rt.presented(&frame).expect("frame").0;
        rt.pointer_move(x + 10., y + 10.);
        rt.frame(0.016);
        assert!(rt.state.editor().expect("editor").hovered.is_some());
        let pinch = |rt: &mut rune::Runtime<crate::App>, delta| {
            rt.magnify_event(rune::MagnifyEvent::new(delta).at(x + 10., y + 10.));
            rt.frame(0.016);
        };
        pinch(&mut rt, -0.02);
        let commits = rt.stats.commits;
        pinch(&mut rt, 0.08);
        assert_eq!(rt.stats.commits, commits, "the live camera should be enough");
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("11%")));
        assert!(rt.presented(&frame).expect("zoomed frame").0[2] > 41.);
        assert!(rt.presented(&title).is_none());
        pinch(&mut rt, 0.2);
        assert!(rt.presented(&title).is_some(), "crossing the label threshold must refresh the overlay");
    }

    #[test]
    fn command_wheel_zooms_in_on_a_forward_turn_with_either_scroll_direction() {
        use rune::{Mods, WheelEvent};

        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        let initial = rt.state.editor().expect("editor").zoom;
        let cmd = Mods { cmd: true, ..Mods::default() };
        for (inverted, forward) in [(false, 1.), (true, -1.)] {
            for (ticks, expected) in [(forward, initial * crate::editor::ZOOM_STEP), (-forward, initial)] {
                rt.wheel_event(WheelEvent::new(0., ticks * 20.).at(600., 400.)
                    .mods(cmd).ticks(Some(ticks)).notch(true).inverted(Some(inverted)));
                rt.frame(0.016);
                let zoom = rt.state.editor().expect("editor").zoom;
                assert!((zoom - expected).abs() < 1e-5, "inverted={inverted}, ticks={ticks}, zoom={zoom}");
            }
        }
    }

    #[test]
    fn pinch_updates_the_zoom_percentage_and_frame_title_together() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            ed.add_rect(db, [100., 100., 300., 200.]);
            ed.select(None);
            ed.fitted = true;
            ed.set_camera([0., 0.], 1.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        let frame = &ed.index.children(ed.page.as_deref().expect("page"))[0];
        let key = format!("frame-label/{frame}");
        let before = rt.presented(&key).expect("title").0;
        rt.pointer_move(620., 350.);
        rt.frame(0.016);
        rt.magnify_event(rune::MagnifyEvent::new(-0.2).at(620., 350.));
        rt.frame(0.016);
        let after = rt.presented(&key).expect("title after zoom").0;
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("80%")));
        assert!((after[0] - (620. + (before[0] - 620.) * 0.8)).abs() < 1.);
        assert_eq!(after[3], before[3], "title text stays at its screen size");
        rt.magnify_event(rune::MagnifyEvent::new(0.25).at(620., 350.));
        rt.frame(0.016);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("100%")));
        assert!((rt.presented(&key).expect("title").0[0] - before[0]).abs() < 1.);
        assert!(rt.retained_stats().splices > 0, "{:?}", rt.retained_stats());
    }

    #[test]
    fn added_page_mounts_visible_frames_and_pins_the_selected_subtree() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut roots = Vec::new();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let html = "<main style='position:absolute;left:100px;top:100px;width:180px;height:120px;background:#00ffff'></main>
                <main style='position:absolute;left:100px;top:4100px;width:180px;height:120px;background:#ff00ff'>
                    <div style='width:32px;height:32px'></div>
                </main>";
            let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("frames");
            roots = plan.roots;
            ed.transact(db, sheet_model::Transaction::new("Frames", plan.operations));
            ed.fitted = true;
            ed.set_camera([0., 0.], 1.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        for (i, dy) in [0., -4000., 4000.].into_iter().enumerate() {
            rt.wheel_event(rune::WheelEvent::new(0., dy).at(600., 400.));
            rt.frame(0.016);
            let visible = i % 2;
            let ed = rt.state.editor().expect("editor");
            assert!(ed.paint_bounds.get().is_some() && ed.pan_is_covered());
            assert_eq!(ed.hit(ed.to_page([200., 180.])).as_ref(), Some(&roots[visible]));
            let mounted = |id: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(id));
            assert!(mounted(&format!("root/{}", roots[visible])));
            assert!(!mounted(&format!("root/{}", roots[1 - visible])));
            assert!(mounted(&format!("frame-label/{}", roots[visible])));
            let color = if visible == 0 { [0., 1., 1., 1.] } else { [1., 0., 1., 1.] };
            assert!(has_fill(&rt, color), "missing artwork after panning on step {i}");
        }
        rt.update(|app, _| {
            let ed = app.editor_mut().expect("editor");
            let child = ed.index.children(&roots[1])[0].clone();
            ed.select(Some(child));
        });
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        assert!(ed.paint_bounds.get().is_none(), "a selected descendant keeps its offscreen frame mounted");
    }

    #[test]
    fn dense_overview_batches_fills_but_keeps_effects_and_selected_layers_live() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut roots = Vec::new();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let html: String = (0..1100).map(|i| {
                let effect = if i == 10 { "backdrop-filter:blur(12px);-sheet-material:liquid-glass" } else { "" };
                format!("<main style='position:absolute;left:{}px;top:{}px;width:128px;height:128px;background:#d62c24;{effect}'></main>",
                    (i % 40) * 192, (i / 40) * 192)
            }).collect();
            let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("layers");
            roots = plan.roots;
            ed.transact(db, sheet_model::Transaction::new("Tiles", plan.operations));
            ed.fitted = true;
            ed.set_camera([40., 80.], 0.008);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        let mounted = |rt: &rune::Runtime<crate::App>, i: usize| rt.find(&format!("root/{}", roots[i])).is_some();
        assert!(mounted(&rt, 10));
        assert!(!mounted(&rt, 0) && !mounted(&rt, 1099));
        assert_eq!(rt.state.editor().expect("editor").hit([50., 50.]).as_ref(), Some(&roots[0]));
        rt.update(|app, _| app.with_editor(|ed, _| ed.select(Some(roots[0].clone()))));
        rt.frame(0.016);
        assert!(mounted(&rt, 0) && !mounted(&rt, 1));
        rt.update(|app, _| app.with_editor(|ed, _| ed.set_camera([0., 0.], 1.)));
        rt.frame(0.016);
        assert!(mounted(&rt, 0) && mounted(&rt, 1));
        assert!(!mounted(&rt, 1099));
    }

    #[test]
    fn backdrop_panels_follow_the_camera_and_regain_detail_after_zooming_in() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut panels = Vec::new();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let html: String = (0..12).map(|i| format!(
                "<aside style='position:absolute;left:100px;top:{}px;width:240px;height:120px;\
                 background:#ffffff55;backdrop-filter:blur(12px);-sheet-material:liquid-glass'></aside>",
                100 + i * 400,
            )).collect();
            let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("panels");
            panels = plan.roots.into_iter().map(|id| format!("root/{id}")).collect();
            ed.transact(db, sheet_model::Transaction::new("Panels", plan.operations));
            ed.fitted = true;
            ed.set_camera([0., 0.], 1.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        let blur = |rt: &rune::Runtime<crate::App>, i: usize| {
            rt.elements().iter().find(|e| e.key.as_ref() == Some(&panels[i])).map(|e| e.backdrop_blur)
        };
        // Native glass adds a backdrop pass in addition to the CSS blur. The
        // CSS fallback has no lens, and the overview must never issue one.
        let lenses = |rt: &rune::Runtime<crate::App>| rt.effect_backdrops().iter().filter(|e| e.coalesce).count();
        let detailed = lenses(&rt);
        assert!(detailed <= 4, "distant panels requested backdrop passes");
        assert_eq!(blur(&rt, 0), Some(12.));
        assert_eq!(blur(&rt, 10), None);
        rt.wheel_event(rune::WheelEvent::new(0., -4000.).at(600., 400.));
        rt.frame(0.016);
        assert_eq!(blur(&rt, 0), None);
        assert_eq!(blur(&rt, 10), Some(12.));
        assert!(lenses(&rt) <= 4);
        assert_eq!(lenses(&rt) > 0, detailed > 0);
        for (zoom, expected) in [(0.1, 0.), (1., 12.)] {
            rt.update(|app, _| app.with_editor(|ed, _| ed.set_camera([0., 0.], zoom)));
            rt.frame(0.016);
            assert_eq!(blur(&rt, 0), Some(expected));
            assert_eq!(lenses(&rt), if zoom == 0.1 { 0 } else { detailed });
        }
    }

    #[test]
    fn grouped_section_culls_individual_screens_and_keeps_the_parent_offset() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut section = String::new();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let screens: String = (0..32).map(|i| format!(
                "<main style='position:absolute;left:70px;top:{}px;width:180px;height:120px;background:#ff00ff'></main>",
                i * 320 + 30
            )).collect();
            let html = format!("<section style='position:absolute;left:110px;top:80px;width:400px;height:10240px'>{screens}</section>");
            let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("section");
            section = plan.roots[0].clone();
            ed.transact(db, sheet_model::Transaction::new("Group", plan.operations));
            ed.fitted = true;
            ed.set_camera([0., 0.], 1.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        for i in [0, 31] {
            if i != 0 {
                rt.wheel_event(rune::WheelEvent::new(0., -9920.).at(600., 400.));
                rt.frame(0.016);
            }
            let ed = rt.state.editor().expect("editor");
            let children = ed.index.children(&section);
            assert!(ed.paint_bounds.get().is_some() && ed.pan_is_covered());
            let [x, y, ..] = rt.presented(&format!("root/{}", children[i])).expect("visible screen").0;
            let [left, top, ..] = rt.presented("canvas").expect("canvas").0;
            assert!((x - left - 180.).abs() < 1. && (y - top - 110.).abs() < 1., "{x} {y} {left} {top}");
            assert!(rt.find(&format!("root/{}", children[31 - i])).is_none());
            assert!(has_fill(&rt, [1., 0., 1., 1.]));
        }
        rt.update(|app, _| app.editor_mut().expect("editor").select(Some(section.clone())));
        rt.frame(0.016);
        assert!(rt.find(&format!("root/{section}")).is_some(), "keep the entire section together for dragging");
    }

    #[test]
    fn added_page_culling_preserves_overflow_and_page_transforms() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let html = "<div style='position:absolute;left:4000px;top:100px;width:80px;height:80px;background:#00ffff'>
                <div style='position:absolute;left:-3900px;width:50px;height:50px;background:#ff00ff'></div>
                </div><div style='position:absolute;top:8000px;width:20px;height:20px'></div>";
            let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("overflow");
            ed.transact(db, sheet_model::Transaction::new("Artwork", plan.operations));
            ed.fitted = true;
            ed.set_camera([0., 0.], 1.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        assert!(rt.state.editor().expect("editor").paint_bounds.get().is_some());
        assert!(has_fill(&rt, [1., 0., 1., 1.]), "visible child outside an offscreen frame");
        rt.update(|app, _| app.with_editor(|ed, db| {
            let page = ed.page.clone().expect("page");
            ed.patch_styles(db, &page, [("transform".into(), Some("translateX(-3900px)".into()))].into(), "Move page");
        }));
        rt.frame(0.016);
        assert!(has_fill(&rt, [0., 1., 1., 1.]), "the page brings the distant box into view");
    }

    #[test]
    fn open_page_keeps_distant_artwork_visible_across_zoom_levels() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            ed.add_rect(db, [5120., 5120., 100., 100.]);
            ed.set_style(db, "background", Some("#ff00ff".into()));
            ed.select(None);
            ed.fitted = true;
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
        // The page origin is offscreen throughout. Check paint, since hit targets
        // and layer outlines can still work when a cached page disappears.
        for (i, zoom) in [3.36, 0.70, 0.19].into_iter().enumerate() {
            rt.update(|app, _| {
                let ed = app.editor_mut().expect("editor");
                ed.set_camera([320. - 5170. * zoom, 240. - 5170. * zoom], zoom);
            });
            rt.frame(i as f64);
            assert!(has_fill(&rt, [1., 0., 1., 1.]), "missing artwork at {zoom}×");
        }
    }

    #[test]
    fn page_picker_previews_cancels_and_applies_one_edit() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (640., 413.), rune::Env::default());
        rt.frame(0.);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("titlebar/page");
        rt.frame(0.016);
        let revision = rt.state.editor().expect("editor").revision();
        for apply in [false, true] {
            rt.click("page/stage-swatch");
            rt.frame(0.032);
            assert!(rt.find("paint-picker").is_some());
            rt.click("square");
            rt.frame(0.048);
            let ed = rt.state.editor().expect("editor");
            let preview = ed.stage_rgba().expect("colour preview");
            assert_eq!(ed.stage_fill(rune::Color::BLACK), sheet_render::color(preview));
            assert!(ed.doc.stage_color(&ed.page).is_none());
            rt.click(if apply { "paint-picker/apply" } else { "paint-picker/cancel" });
            rt.frame(0.064);
            let ed = rt.state.editor().expect("editor");
            assert!(ed.gesture.is_idle());
            assert_eq!(ed.revision(), revision + i64::from(apply));
            assert_eq!(ed.stage_rgba().map(|c| c.to_hex()), apply.then(|| preview.to_hex()));
        }
        rt.update(|app, _| app.with_editor(|ed, db| {
            ed.undo(db);
            assert!(ed.stage_edit.text.is_empty());
            ed.redo(db);
            assert!(!ed.stage_edit.text.is_empty());
        }));
    }

    #[test]
    fn page_opacity_scrubs_from_the_press_and_cancels_on_escape() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("titlebar/page");
        rt.frame(0.016);
        let revision = rt.state.editor().expect("editor").revision();
        for cancel in [true, false] {
            let (x, y) = rt.find("page/stage-alpha/scrub").expect("Opacity label");
            rt.pointer_down(x, y);
            for (dx, expected) in [(-120., "0"), (5., "100"), (-35., "65")] {
                rt.pointer_move(x + dx, y);
                rt.frame(0.032);
                let ed = rt.state.editor().expect("editor");
                assert_eq!(ed.stage_alpha_edit.text, expected);
                assert_eq!(ed.revision(), revision);
            }
            if cancel {
                rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
            }
            rt.pointer_up(x - 35., y);
            rt.frame(0.048);
            let ed = rt.state.editor().expect("editor");
            assert_eq!(ed.revision(), revision + i64::from(!cancel));
            assert_eq!(ed.stage_alpha_edit.text, if cancel { "100" } else { "65" });
            assert_eq!(ed.doc.stage_color(&ed.page).is_none(), cancel);
        }
        rt.click("canvas");
        rt.frame(0.064);
        assert!(rt.find("right-island").is_none());
        assert!(rt.find("canvas/focus").is_none());
    }

    #[test]
    fn icon_grid_reaches_the_last_result_and_inserts_it_after_scrolling() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        let id = app.db.as_ref().unwrap().create("Icons").unwrap().id;
        app.open(&id);
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("left-tabs/icons");
        rt.frame(0.016);
        let results = sheet_icons::search("", None, usize::MAX);
        let key = |m: &sheet_icons::Match| format!("icon/{}/{}", m.library.id(), m.name);
        let last = results.last().unwrap();
        assert!(rt.find(&key(&results[0])).is_some());
        assert!(rt.find(&key(last)).is_none());
        rt.update(|_, tx| tx.scroll_to_bottom_instant("icons/all/"));
        rt.frame(0.032);
        rt.frame(0.048);
        let (x, y) = rt.find(&key(last)).expect("last icon in the library");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.064);
        let ed = rt.state.editor().unwrap();
        let icon = ed.selected.as_ref().and_then(|id| ed.doc.nodes.get(id));
        assert_eq!(sheet_icons::info(icon), Some((last.library, last.name.clone())));
    }

    #[test]
    fn the_icon_style_menu_changes_the_grid_and_a_placed_icon() {
        use sheet_icons::{Library, Variant};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.editor_mut().expect("editor").icon_query = rune::TextEdit::new("heart");
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("left-tabs/icons");
        rt.frame(0.016);
        rt.click("icon-library");
        rt.frame(0.032);
        rt.click("menu/item/2/lucide");
        rt.frame(0.048);
        assert!(rt.find("icon-variant").is_none(), "one style needs no menu");
        rt.click("icon-library");
        rt.frame(0.064);
        rt.click("menu/item/3/phosphor");
        rt.frame(0.080);
        assert!(rt.find("icon-variant").is_some());
        rt.click("icon-variant");
        rt.frame(0.096);
        rt.click("menu/item/4/fill");
        rt.frame(0.112);
        assert_eq!(rt.state.editor().expect("editor").icon_variant, Variant::Fill);
        rt.click("icon/phosphor/Heart");
        rt.frame(0.128);
        let ed = rt.state.editor().expect("editor");
        let id = ed.selected.clone().expect("placed icon");
        assert_eq!(sheet_icons::variant(ed.doc.nodes.get(&id)), Variant::Fill);
        rt.update(|s, _| s.with_editor(|e, db| {
            e.set_svg_paint(db, sheet_render::SvgPaintKind::Fill, None, "#ff4400");
        }));
        rt.frame(0.144);
        rt.click("selection/icon-variant");
        rt.frame(0.160);
        rt.click("menu/item/5/duotone");
        rt.frame(0.176);
        rt.update(|s, _| s.with_editor(|e, db| {
            assert_eq!(e.selected.as_ref(), Some(&id), "the icon keeps its layer");
            assert_eq!(sheet_icons::variant(e.doc.nodes.get(&id)), Variant::Duotone);
            for path in e.doc.index().children(&id) {
                assert_eq!(e.doc.element(path).expect("path").styles.get("fill").map(String::as_str), Some("#ff4400"));
            }
            e.undo(db);
            assert_eq!(sheet_icons::variant(e.doc.nodes.get(&id)), Variant::Fill);
            e.insert_icon(db, Library::Lucide, "Heart");
            assert_eq!(sheet_icons::variant(e.selected.as_ref().and_then(|id| e.doc.nodes.get(id))), Variant::Regular, "Lucide has no fill");
        }));
    }

    /// Times what a person waits for in a large design: opening it, the left tabs, each page
    /// (twice, to show what a second visit costs) and the first components. Run on a copy:
    /// `SHEET_BENCH_DIR=<data dir> SHEET_BENCH_DESIGN=<id> cargo test --release -p sheet bench_switches -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark on a real database; needs SHEET_BENCH_DIR and SHEET_BENCH_DESIGN"]
    fn bench_switches() {
        let (Ok(dir), Ok(design)) = (std::env::var("SHEET_BENCH_DIR"), std::env::var("SHEET_BENCH_DESIGN")) else { return };
        let mut app = crate::App::init_at(std::path::Path::new(&dir).join("sheet.db"), true);
        let t = rune::time::Instant::now();
        app.open(&design);
        eprintln!("open design\t{:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        let Some(ed) = app.editor() else { panic!("design {design} did not open") };
        let pages: Vec<sheet_model::PageId> = ed.doc.pages().into_iter().map(|p| p.id).collect();
        let components: Vec<String> = ed.doc.components.keys().take(6).cloned().collect();
        let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
        let mut now = 0.0;
        // What a press does, then the frame that shows it (view, layout, paint).
        let mut step = |rt: &mut rune::Runtime<crate::App>, label: &str, act: &dyn Fn(&mut crate::App)| {
            let t = rune::time::Instant::now();
            rt.update(|app, _| act(app));
            now += 0.5;
            rt.frame(now);
            eprintln!("{label}\t{:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        };
        let tab = |tab: crate::editor::LeftTab| move |app: &mut crate::App| app.with_editor(|e, db| {
            e.left_open = true;
            if tab == crate::editor::LeftTab::Assets {
                e.refresh_assets(db);
            }
            e.set_left(tab);
        });
        step(&mut rt, "first editor frame", &|_| {});
        step(&mut rt, "Layers → Assets", &tab(crate::editor::LeftTab::Assets));
        step(&mut rt, "Assets → Layers", &tab(crate::editor::LeftTab::Layers));
        step(&mut rt, "Layers → Assets again", &tab(crate::editor::LeftTab::Assets));
        step(&mut rt, "Assets → Layers again", &tab(crate::editor::LeftTab::Layers));
        // The first pages, the last and back to the first: a long file's far end costs no more.
        let visits: Vec<(usize, &sheet_model::PageId)> = pages.iter().enumerate().skip(1).take(5).chain(pages.iter().enumerate().skip(6).last()).chain(pages.first().map(|p| (0, p))).collect();
        for round in ["", " again"] {
            for &(n, p) in &visits {
                step(&mut rt, &format!("page {}{round}", n + 1), &|app| app.with_editor(|e, db| {
                    e.rename_page(db);
                    e.set_page(p.clone());
                }));
            }
        }
        for c in &components {
            step(&mut rt, &format!("component {c}"), &|app| app.with_editor(|e, db| e.go_to_component(db, c)));
        }
    }
}
