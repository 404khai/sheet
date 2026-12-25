//! Whether edits are reaching the desktop, and what covers the page while they can't.

use rune::{El, LoopSpec, col, el, row};

use super::Page;
use crate::{App, Screen};
use crate::editor::Editor;
use crate::home::Preview;
use crate::icons::icon;
use crate::remote::Line;
use crate::theme::{Theme, ty};
use crate::widgets::{ghost, label, primary};

fn pill(t: &Theme, color: rune::Color, text: &'static str, help: String) -> El {
    row().key("remote/status").h(28.).px(8.).gap(6.).items_center().radius(7.).help(help).role("status")
        .child(el().size(7., 7.).radius(4.).fill(color))
        .child(label(text, ty::SM, t.muted_fg))
}

const AWAY: &str = "Sheet on your computer isn’t answering. Keep this page open: your edits are sent once it is back.";

fn cloud_help() -> &'static str { tr!("Sheet on your computer is offline. Cloud edits sync when it reconnects.") }

pub fn button(t: &Theme, s: &App, ed: &Editor) -> El {
    let Some(session) = s.page.as_ref().and_then(|p| p.sessions.get(&ed.design.id)) else { return el() };
    let remote = &session.remote;
    if remote.conflict {
        let id = ed.design.id.clone();
        return ghost(t, "remote/recover", tr!("Recover edits"))
            .help(tr!("Your computer couldn’t apply some cloud edits. Click to download them as JSON."))
            .on_press(move |s: &mut App| super::recover(s, &id));
    }
    let mut others: Vec<_> = remote.guests.iter().filter(|g| g.name != remote.you).map(|g| g.name.as_str()).collect();
    others.sort_unstable();
    others.dedup();
    let (color, text, help) = match (&remote.line, remote.unsaved()) {
        (_, _) if remote.full => (t.destructive, tr!("Not saved"), tr!("Cloud storage is full or this edit is too large. Keep this page open and reconnect your computer.").into()),
        (Line::Live, n) if remote.cloud => (t.success, if n == 0 { tr!("Saved to cloud") } else { tr!("Saving…") }, cloud_help().into()),
        (Line::Live, n) => (t.success, if n == 0 { tr!("Saved") } else { tr!("Saving…") }, if others.is_empty() { tr!("Edits save to Sheet on your computer.").into() }
            else { format!("Edits save to Sheet on your computer. Also open in {}.", others.join(", ")) }),
        (Line::Opening, 0) => (t.muted_fg, tr!("Connecting to Sheet…"), String::new()),
        (Line::Opening, _) => (t.muted_fg, tr!("Saving…"), tr!("Edits save to Sheet on your computer.").into()),
        (Line::Reconnecting, _) => (t.destructive, tr!("Offline"), AWAY.into()),
    };
    pill(t, color, text, help)
        .children((!others.is_empty()).then(|| row().items_center().gap(3.)
            .child(icon("users", 13., t.muted_fg)).child(label((others.len() + 1).to_string(), ty::SM, t.muted_fg))))
}

/// On the home screen, only while the desktop is away.
pub fn connection(t: &Theme, s: &App) -> Option<El> {
    let page = s.page.as_ref()?;
    if page.cloud && page.line == Line::Live { return Some(pill(t, t.success, tr!("Cloud"), cloud_help().into())); }
    if page.line != Line::Reconnecting { return None; }
    let help = if page.unsaved() > 0 { AWAY } else { "Sheet on your computer isn’t answering. Check that it is open; this page reconnects by itself." };
    Some(pill(t, t.destructive, tr!("Offline"), help.into()))
}

/// Covers the app until it has something to show, and once this browser may not go on.
pub fn cover(t: &Theme, s: &App, page: &Page) -> Option<El> {
    let shell = || el().key("remote/cover").pin(Some(0.), Some(0.), Some(0.), Some(0.)).hit().center();
    if page.removed {
        let lost = match page.unsaved() { 1 => "Your last edit".to_owned(), n => format!("Your last {n} edits") };
        let card = col().key("remote/card").w(360.).gap(10.).padding(20.).radius(16.).items_center().fill(t.surface).role("status")
            .child(label("This browser was removed", ty::MEDIUM, t.ink))
            .child(label(format!("{lost} did not reach your computer. Pair again to go on."), ty::SM, t.muted_fg).wrap())
            .child(primary(t, "remote/pair", "Pair again").on_press(|_: &mut App| sheet_web::unpair()));
        return Some(shell().fill(t.background.alpha(0.7)).child(card));
    }
    let Some((id, session)) = page.opening.as_ref().and_then(|id| Some((id, page.sessions.get(id)?))) else {
        // The list is on its way for the first time. Without the desktop, the home screen says so.
        return (!page.listed && page.line != Line::Reconnecting).then(|| shell().fill(t.background).child(waiting(t, tr!("Opening your designs…"))));
    };
    // A design that is here in a moment opens with nothing in between.
    if !page.slow && page.listed { return None; }
    let away = session.remote.line == Line::Reconnecting;
    let notice = if !away { "" }
        else if page.cloud { tr!("This design isn’t available in the cloud yet. Open Sheet on your computer to sync it.") }
        else { tr!("Sheet on your computer isn’t answering. This page keeps trying.") };
    let picture = match &s.screen { Screen::Home(home) => home.preview(id), Screen::Editor(_) => None }
        .and_then(|p| match p { Preview::Image(pixels) => Some(pixels), Preview::Empty => None });
    let name = s.db.as_ref().ok().and_then(|db| db.listed(id)).map(|d| d.name);
    let card = col().key("remote/card").w(320.).gap(16.).items_center().role("status")
        .children(picture.map(|pixels| el().w(288.).h(162.).radius(12.).continuous_corners().clip_rounded(12.)
            .fill(t.canvas).border(1., t.edge).child(el().w_full().h_full().pixels(pixels))))
        .children(name.map(|name| label(name, ty::TITLE, t.ink).truncate().max_w(320.)))
        .child(waiting(t, tr!("Opening the design…")))
        .children((!notice.is_empty()).then(|| label(notice, ty::SM, t.muted_fg).wrap().align(rune::Align::Center)))
        .child(ghost(t, "remote/cancel", tr!("Cancel")).on_press(|s: &mut App| if let Some(page) = &mut s.page { page.opening = None; }));
    Some(shell().fill(t.background).child(card))
}

/// The accent turning beside what is being waited for.
fn waiting(t: &Theme, text: &'static str) -> El {
    row().gap(8.).items_center()
        .child(icon("loader-ring", 16., t.accent).looping(LoopSpec::rotation(0.85).essential(true)))
        .child(label(text, ty::MEDIUM, t.muted_fg))
}
