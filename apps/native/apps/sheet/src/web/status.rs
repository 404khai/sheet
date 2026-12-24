//! Whether edits are reaching the owner, and who else is here.

use rune::{El, col, el, row};

use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::remote::{Line, Remote};
use crate::theme::{Theme, ty};
use crate::widgets::{label, primary};

pub fn button(t: &Theme, s: &App, _: &Editor) -> El {
    let Some(page) = &s.page else { return el() };
    let remote = &page.remote;
    let (color, text) = match (&remote.line, remote.unsaved()) {
        (Line::Live, 0) => (t.success, "Saved"),
        (Line::Live, _) => (t.success, "Saving…"),
        (Line::Ended(_), _) => (t.destructive, "Not connected"),
        _ => (t.muted_fg, "Reconnecting…"),
    };
    let others = remote.guests.iter().filter(|g| g.name != remote.you).map(|g| g.name.as_str()).collect::<Vec<_>>();
    let help = match (&remote.line, others.is_empty()) {
        (Line::Live, true) => format!("Edits save to the owner’s library. You are {}.", remote.you),
        (Line::Live, false) => format!("Edits save to the owner’s library. You are {}. Also here: {}.", remote.you, others.join(", ")),
        _ => "Keep this page open. Your edits are sent once the owner’s Sheet is reachable.".into(),
    };
    row().key("remote/status").h(28.).px(8.).gap(6.).items_center().radius(7.).help(help).role("status")
        .child(el().size(7., 7.).radius(4.).fill(color))
        .child(label(text, ty::SM, t.muted_fg))
        .children((!others.is_empty()).then(|| row().items_center().gap(3.)
            .child(icon("users", 13., t.muted_fg)).child(label((others.len() + 1).to_string(), ty::SM, t.muted_fg))))
}

/// Covers the editor before the design arrives and after the link stops.
pub fn cover(t: &Theme, remote: &Remote) -> Option<El> {
    let (title, text, ended) = match &remote.line {
        Line::Ended(reason) => ("Editing has stopped", match remote.unsaved() {
            0 => reason.clone(),
            1 => format!("{reason} Your last edit did not reach the owner."),
            n => format!("{reason} Your last {n} edits did not reach the owner."),
        }, true),
        _ if remote.open() => return None,
        Line::Reconnecting => ("Opening the design…", "The owner’s Sheet isn’t answering. This page keeps trying.".into(), false),
        _ => ("Opening the design…", String::new(), false),
    };
    let card = col().key("remote/card").w(360.).gap(8.).padding(20.).radius(16.).items_center().fill(t.surface).role("status")
        .child(label(title, ty::MEDIUM, t.ink))
        .children((!text.is_empty()).then(|| label(text, ty::SM, t.muted_fg).wrap()))
        .children(ended.then(|| primary(t, "remote/reload", "Reload").on_press(|_: &mut App| sheet_web::reload())));
    Some(el().key("remote/cover").pin(Some(0.), Some(0.), Some(0.), Some(0.)).hit().center()
        .fill(t.background.alpha(if ended { 0.7 } else { 1. })).child(card))
}
