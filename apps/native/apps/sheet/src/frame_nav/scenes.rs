//! Headless scenes (`--snap out.png --scene frames`), each on a library of its own in memory:
//! what they draw is the same everywhere, and they never write to the one on this computer.

use std::sync::Arc;

use rune::{TextEdit, Tx};
use sheet_server::presence::{Intent, Target};
use sheet_server::{Agent, AgentKind};

use super::{Filter, Popover};
use crate::editor::Editor;
use crate::{App, ThemeChoice};

/// Name, size and markup of each frame on the first page.
const CHECKOUT: [(&str, f32, f32, &str); 12] = [
    ("Bag", 390., 780., BAG),
    ("Bag · Empty", 390., 780., NOTE),
    ("Sign in", 390., 780., FORM),
    ("Delivery", 390., 780., FORM),
    ("Payment", 390., 780., FORM),
    ("Payment · Declined", 390., 780., FORM),
    ("Review order", 390., 780., BAG),
    ("Confirmation", 390., 780., NOTE),
    ("Checkout desktop", 1120., 720., DESKTOP),
    ("Checkout desktop · Signed in", 1120., 720., DESKTOP),
    ("Order status", 390., 780., BAG),
    ("Receipt email", 640., 720., NOTE),
];

const BAG: &str = "<div style='width:100%;height:100%;box-sizing:border-box;padding:56px 24px 24px;display:flex;flex-direction:column;gap:18px;background:#fff;color:#171717;font-family:sans-serif'>
<h1 style='margin:0;font-size:30px'>Your bag</h1>
<div style='display:flex;gap:16px;align-items:center'><div style='width:88px;height:88px;border-radius:16px;background:#f3c9a5'></div><div><b>Canvas tote</b><p style='margin:6px 0 0;color:#777'>Sand · $48</p></div></div>
<div style='display:flex;gap:16px;align-items:center'><div style='width:88px;height:88px;border-radius:16px;background:#a8c5b0'></div><div><b>Travel mug</b><p style='margin:6px 0 0;color:#777'>Sage · $32</p></div></div>
<div style='display:flex;gap:16px;align-items:center'><div style='width:88px;height:88px;border-radius:16px;background:#b6bfe6'></div><div><b>Notebook</b><p style='margin:6px 0 0;color:#777'>Dusk · $18</p></div></div>
<div style='margin-top:auto;height:56px;border-radius:28px;background:#171717;color:#fff;display:flex;align-items:center;justify-content:center;font-size:17px'>Check out · $98</div></div>";

const FORM: &str = "<div style='width:100%;height:100%;box-sizing:border-box;padding:56px 24px 24px;display:flex;flex-direction:column;gap:14px;background:#faf8f5;color:#171717;font-family:sans-serif'>
<h1 style='margin:0 0 10px;font-size:30px'>Delivery details</h1>
<div style='height:54px;border-radius:14px;border:1px solid #ddd6cc;background:#fff;padding:17px;box-sizing:border-box;color:#777'>Full name</div>
<div style='height:54px;border-radius:14px;border:1px solid #ddd6cc;background:#fff;padding:17px;box-sizing:border-box;color:#777'>Street address</div>
<div style='display:flex;gap:14px'><div style='flex:1;height:54px;border-radius:14px;border:1px solid #ddd6cc;background:#fff'></div><div style='flex:1;height:54px;border-radius:14px;border:1px solid #ddd6cc;background:#fff'></div></div>
<div style='height:140px;border-radius:18px;background:#e8dfd1'></div>
<div style='margin-top:auto;height:56px;border-radius:28px;background:#c2552d;color:#fff;display:flex;align-items:center;justify-content:center;font-size:17px'>Continue</div></div>";

const NOTE: &str = "<div style='width:100%;height:100%;box-sizing:border-box;padding:32px;display:flex;flex-direction:column;gap:16px;align-items:center;justify-content:center;background:#eef3ee;color:#1d2b22;font-family:sans-serif;text-align:center'>
<div style='width:112px;height:112px;border-radius:56px;background:#2f6b4a'></div>
<h1 style='margin:0;font-size:28px'>All set</h1><p style='margin:0;color:#5d6d63'>We sent the details to your inbox.</p></div>";

const DESKTOP: &str = "<div style='width:100%;height:100%;box-sizing:border-box;display:flex;background:#fff;color:#171717;font-family:sans-serif'>
<div style='flex:1;padding:64px;display:flex;flex-direction:column;gap:20px'><h1 style='margin:0;font-size:40px'>Check out</h1>
<div style='height:56px;border-radius:14px;background:#f4f1ec'></div><div style='height:56px;border-radius:14px;background:#f4f1ec'></div><div style='height:56px;border-radius:14px;background:#f4f1ec'></div>
<div style='width:220px;height:56px;border-radius:28px;background:#c2552d'></div></div>
<div style='width:400px;background:#1d2b22;padding:64px 40px;box-sizing:border-box;color:#eef3ee'><h2 style='margin:0 0 20px;font-size:24px'>Order summary</h2><p>Canvas tote</p><p>Travel mug</p><p>Notebook</p></div></div>";

/// Frames in rows, wrapped as a page of screens usually is.
fn lay_out(ed: &mut Editor, db: &sheet_db::Db, frames: &[(&str, f32, f32, &str)]) {
    let [mut x, mut y, mut row] = [0_f32; 3];
    for &(name, w, h, html) in frames {
        if x + w > 3000. { (x, y, row) = (0., y + row + 120., 0.); }
        ed.add_frame(db, w, h, name);
        let Some(id) = ed.selected.clone() else { continue };
        ed.paste_html(db, html);
        let at = [("left", x), ("top", y)].map(|(name, v)| (name.into(), Some(format!("{v}px"))));
        ed.transact(db, sheet_model::Transaction::new("Place frame", vec![
            sheet_model::Operation::NodePatch {
                id, patch: sheet_model::ops::NodePatch::Element { tag: None, attributes: Default::default(), styles: at.into_iter().collect() },
            },
        ]));
        x += w + 80.;
        row = row.max(h);
    }
}

fn library(s: &mut App, dark: bool) {
    let path = std::path::PathBuf::from(":memory:");
    let images = App::images(&path);
    *s = App::from_startup(crate::Startup::new(path).open(), true, images);
    s.theme_choice = if dark { ThemeChoice::Dark } else { ThemeChoice::Light };
    s.create();
    let presence = s.presence.clone();
    s.with_editor(|ed, db| {
        ed.name_edit = Some(TextEdit::new("Storefront"));
        ed.rename(db);
        ed.nav.connect(&(Arc::new(|| {}) as Arc<dyn Fn() + Send + Sync>));
        let name = |ed: &mut Editor, name: &str| {
            ed.page_edit = Some((ed.page.clone(), TextEdit::new(name)));
            ed.rename_page(db);
        };
        name(ed, "Checkout");
        lay_out(ed, db, &CHECKOUT);
        for (page, frames) in [("Onboarding", &CHECKOUT[2..7]), ("Product page", &CHECKOUT[8..10]), ("Explorations", &[][..])] {
            ed.add_page(db);
            name(ed, page);
            lay_out(ed, db, frames);
        }
        ed.set_page(None);
        for (frame, body) in [(4, "Can we show the saved card first?"), (4, "Copy is too long in German"), (9, "Align the summary with the form")] {
            let id = ed.frame_index().frames[frame].id.clone();
            if let Err(error) = db.create_comment(&ed.design.id, &id, CHECKOUT[frame].0, body) { eprintln!("{error}"); }
        }
        ed.refresh_comments(db);
        let agent = Agent { chat: None, session: "scene".into(), kind: AgentKind::Claude, name: "Claude".into() };
        let working = ed.frame_index().frames[5].id.clone();
        presence.begin(&ed.design.id, &agent, "writeHtml", &[], Some(Intent { page: None, target: Target::Layers(vec![working]) }));
        ed.select(None);
        ed.right_open = false;
        ed.fitted = false;
    });
}

/// The scrubber on a frame, with the preview pinned on another.
pub(crate) fn frames(s: &mut App, dark: bool) {
    library(s, dark);
    s.with_editor(|ed, _| {
        let index = ed.frame_index();
        ed.nav.hot = Some(index.frames[4].id.clone());
        ed.nav.show(&index.frames[4].id);
        ed.nav.pinned = true;
    });
}

pub(crate) fn frame_grid(s: &mut App, dark: bool) {
    library(s, dark);
    s.with_editor(|ed, _| ed.nav.open(Popover::Frames { search: TextEdit::new(""), filter: Filter::All }));
}

pub(crate) fn pages(s: &mut App, dark: bool) {
    library(s, dark);
    // A live picker draws its pictures one after another. This has a single frame to show them in.
    s.with_editor(|ed, _| for page in &ed.lists().pages {
        ed.page_thumbnail(&page.id, super::pages::ART);
        ed.step_thumbnails(true, &mut Tx::default());
    });
    super::pages::open(s, &mut Tx::default());
}
