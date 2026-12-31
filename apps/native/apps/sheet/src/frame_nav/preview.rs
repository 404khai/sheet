//! The card over the scrubber: the frame under the pointer, what is going on in it, and where it
//! is on the page.

use rune::{El, Pixels, SurfaceFit, TextStyle, Tx, canvas, col, el, row};

use super::geometry::{PREVIEW_GAP, Preview};
use super::index::{Frame, FrameIndex};
use super::radar::{self, Marks};
use super::{Hold, LINGER, agent_mark, comment_count, sketch, visit};
use crate::App;
use crate::editor::Editor;
use crate::frame_cache::{self, FrameKey};
use crate::icons::library_icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label};

/// Fills the gap down to the scrubber and laps over its edge, so the pointer never falls between.
pub(super) const BRIDGE: f32 = PREVIEW_GAP + 2.;
pub(super) const PIN: &str = "nav/pin";
const PADDING: f32 = 8.;

/// The preview and the clear strip under it that leads back to the scrubber.
pub(super) fn hung(t: &Theme, ed: &Editor, index: &FrameIndex, i: usize, frame: &Frame, agent: bool, size: Preview, scrubber: f32) -> El {
    let inner = size.width - 2. * PADDING;
    let art = size.art > 0.;
    let words = col().grow(1.).min_w(0.)
        .child(label(frame.name.clone(), TextStyle { weight: 610., ..ty::SM }, t.ink).truncate())
        .child(label(detail(i, index.len(), frame), ty::XS.features("'tnum' 1"), t.muted_fg).truncate().mt(3.))
        .children(activity(t, frame, agent));
    let facts = row().w_full().gap(6.).items_start()
        .child(words)
        .child(el().key("nav/radar").size(radar::SIZE[0], radar::SIZE[1])
            .retained(&ed.nav.radar, |s: &App, _| s.editor().map_or_else(el, |ed| locator(&s.view_theme.get(), ed))));
    let card = col().key("nav/preview").role("group").label(tr!("Frame preview")).w(size.width).padding(PADDING)
        .hit().wheel_passes_below();
    let card = crate::menu::surface(t, card, 17.);
    let card = if art {
        card.child(artwork(t, ed, frame, [inner, size.art]))
            .child(facts.pt(9.).pr(2.).pb(1.).pl(5.))
            .child(pin(t, ed).absolute(size.width - 14. - 26., 14.).fill(t.float.alpha(0.94))
                .box_shadow(rune::Shadow { x: 0., y: 1., blur: 3., spread: 0., color: t.shadow, inset: false }))
    } else {
        // With no picture the pin gets a place of its own instead of covering the name or map.
        card.child(facts.child(pin(t, ed)).pl(5.))
    };
    col().key("nav/peek").items_start()
        .hover_delays(std::time::Duration::ZERO, LINGER)
        .on_hover_change(|s: &mut App, inside, _| {
            if let Some(ed) = s.editor_mut() { ed.nav.hold(Hold::Card, inside); }
        })
        .animated_changes().motion(rune::Spring::NONE)
        .transition(rune::Transition::offset(0., 5.).combined(rune::Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .child(card)
        .child(el().key("nav/bridge").size(size.width.max(scrubber), BRIDGE).hit().wheel_passes_below())
}

/// `3 / 12 · 1120 × 720`
fn detail(i: usize, total: usize, frame: &Frame) -> String {
    let [_, _, w, h] = frame.rect.map(f32::round);
    format!("{} / {total}  ·  {w} × {h}", i + 1)
}

fn activity(t: &Theme, frame: &Frame, agent: bool) -> Option<El> {
    if frame.comments == 0 && !agent { return None; }
    let style = TextStyle { size: 10.5, ..ty::XS };
    Some(row().mt(4.).gap(4.).items_center()
        .children((frame.comments > 0).then(|| comment_count(t, frame.comments, 12., t.muted_fg)))
        .children(agent.then(|| agent_mark(t, 12.)))
        .children(agent.then(|| label(tr!("Agent active"), style, t.muted_fg).truncate())))
}

fn pin(t: &Theme, ed: &Editor) -> El {
    let pinned = ed.nav.pinned;
    let name = if pinned { tr!("Unpin preview") } else { tr!("Pin preview") };
    let glyph = library_icon(sheet_icons::Library::Lucide, "Pin", sheet_icons::Variant::Regular, 14., if pinned { t.selection } else { t.muted_fg });
    el().key(PIN).role("button").label(name).checked(pinned).size(26., 26.).radius(13.).center()
        .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER).wheel_passes_below()
        .child(glyph.rotate(std::f32::consts::FRAC_PI_4))
        .on_focus_change(hold_focus)
        .on_press(|s: &mut App| {
            let Some(ed) = s.editor_mut() else { return };
            ed.nav.pinned = !ed.nav.pinned;
            ed.nav.settle();
        })
}

fn hold_focus(s: &mut App, focused: bool, tx: &mut Tx) {
    if let Some(ed) = s.editor_mut() { ed.nav.focus(focused && tx.focus_visible(), tx); }
}

fn locator(t: &Theme, ed: &Editor) -> El {
    let index = ed.frame_index();
    let [_, _, vw, vh] = ed.viewport;
    let viewport = [-ed.pan[0] / ed.zoom, -ed.pan[1] / ed.zoom, vw / ed.zoom, vh / ed.zoom];
    let agents = ed.agent_frames(sheet_db::now_ms());
    let marks = Marks { viewport: Some(viewport), hot: ed.nav.peek.as_deref(), agents: &agents };
    canvas(radar::map(t, &index.frames, radar::UNITS, &marks)).key("nav/radar/map").size(radar::SIZE[0], radar::SIZE[1])
        .radius(7.).fill(t.hover).border(0.7, t.edge).clip_rounded(7.)
        .role("img").label(tr!("Where this frame is on the page"))
}

fn artwork(t: &Theme, ed: &Editor, frame: &Frame, size: [f32; 2]) -> El {
    let id = frame.id.clone();
    well(t, ed, size, 10.).key("nav/preview/art").role("button").label(tr!("Go to {{0}}", frame.name))
        .focusable(true).felt().wheel_passes_below()
        .child(picture(t, ed, frame, size, true))
        .on_focus_change(hold_focus)
        .on_press(move |s: &mut App, tx: &mut Tx| visit(s, &id, tx))
}

/// The page behind a picture of one of its frames.
pub(super) fn well(t: &Theme, ed: &Editor, size: [f32; 2], radius: f32) -> El {
    stage_well(t, ed.stage_fill(t.canvas), size, radius)
}

/// Any page's own stage, behind a picture of all of it.
pub(super) fn page_well(t: &Theme, ed: &Editor, page: &sheet_model::PageId, size: [f32; 2]) -> El {
    let stage = ed.doc.stage_color(page).and_then(sheet_css::color::parse_color)
        .map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)));
    stage_well(t, stage.unwrap_or(t.canvas), size, 7.)
}

fn stage_well(t: &Theme, stage: rune::Color, [w, h]: [f32; 2], radius: f32) -> El {
    el().size(w, h).center().radius(radius).clip_rounded(radius).fill(t.canvas.mix(rune::Color { a: 1., ..stage }, stage.a)).border(0.75, t.edge)
}

/// The frame fitted into `size`: its raster once there is one, and a sketch of it until then.
/// Only the preview asks for a raster. Anything else shows one that happens to be there.
pub(super) fn picture(t: &Theme, ed: &Editor, frame: &Frame, [w, h]: [f32; 2], ask: bool) -> El {
    let [_, _, fw, fh] = frame.rect;
    if !(fw > 0. && fh > 0.) { return el(); }
    let k = (w / fw).min(h / fh).min(1.);
    let picture = el().size(fw * k, fh * k).inert();
    match raster(t, ed, frame, k, ask) {
        Some(pixels) => picture.pixels_fit(&pixels, SurfaceFit::Fill),
        None => picture.child(canvas(sketch::sketch(t, ed, &frame.id, k)).size(fw * k, fh * k)),
    }
}

pub(super) fn peek_key(t: &Theme, ed: &Editor, id: &str) -> FrameKey {
    let stage = ed.stage_fill(t.canvas);
    FrameKey {
        design: ed.design.id.clone(), page: ed.page.clone(), frame: format!("peek/{id}"),
        canvas_gen: ed.canvas_gen, frame_gen: ed.frame_gens.get(id).copied().unwrap_or(0),
        dark: t.dark, stage: rune::Color { a: 1., ..t.canvas.mix(stage, stage.a) },
    }
}

fn raster(t: &Theme, ed: &Editor, frame: &Frame, k: f32, ask: bool) -> Option<Pixels> {
    if !ed.nav.rasters || !ed.nav.peeks.enabled() { return None; }
    let &root = ed.layout.by_node.get(&frame.id)?;
    let key = peek_key(t, ed, &frame.id);
    // Two device pixels a point is sharp on every display, and one size for all of them.
    let scale = k * 2.;
    let ready = ed.nav.peeks.get(&key, scale);
    if !ask { return ready; }
    // One at a time: running along the ticks must not leave a queue of frames nobody looks at.
    if ready.is_none() && ed.nav.peeks.pending() == 0 && frame_cache::raster_size(frame.rect, scale).is_some() {
        ed.nav.peeks.request(key.clone(), scale, root, || frame_cache::Source {
            doc: ed.doc.clone(), styled: ed.styled.clone(), layout: ed.layout.clone(), images: ed.images.clone(),
        });
    }
    ready.or_else(|| ed.nav.peeks.latest(&key))
}
