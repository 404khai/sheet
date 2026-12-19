use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_server::share::Guest;

use super::{Choices, Phase, Session, Sharing};
use crate::editor::Editor;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, field_input, ghost, icon_button, label, modal, primary, primary_icon};
use crate::App;

fn avatar(guest: &Guest) -> El {
    let colors = ["#2563bf", "#9a417c", "#117561", "#af511e", "#734cc2", "#a03c49", "#367277", "#69652e"];
    let color = rune::color::hex(colors[guest.color % colors.len()]).unwrap_or(Color::BLACK);
    let initials = guest.name.split_whitespace().filter_map(|s| s.chars().next()).collect::<String>();
    el().size(24., 24.).radius(12.).center().fill(color).help(guest.name.clone())
        .child(label(initials, ty::LABEL, Color::WHITE))
}

pub fn button(t: &Theme, ed: &Editor, compact: bool) -> El {
    let live = ed.sharing.live();
    let ink = if live { t.success } else { t.ink };
    let mut badges = row().items_center().gap(3.);
    if let Phase::Live(session) = &ed.sharing.phase {
        let limit = if compact { 1 } else { 3 };
        for guest in session.guests.iter().take(limit) { badges = badges.child(avatar(guest)); }
        if session.guests.len() > limit {
            badges = badges.child(label(format!("+{}", session.guests.len() - limit), ty::XS, t.muted_fg));
        }
    }
    badges.child(row().key("share/open").h(28.).px(9.).gap(5.).radius(7.).continuous_corners().items_center()
        .fill(if live { ink.alpha(0.1) } else { Color::TRANSPARENT }).hover(t.hover)
        .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .help(if live { "Manage live link" } else { "Share a view-only link" })
        .child(icon("share", 16., ink))
        .child(label(if live { "Sharing" } else { "Share" }, ty::SM, ink))
        .on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() && ed.sharing.live() { ed.sharing.open = true; }
            else { Sharing::begin(s, true); }
        }))
}

fn dismiss(app: &mut App) {
    if let Some(ed) = app.editor_mut() { ed.sharing.dismiss(); }
}

fn copy(app: &mut App, tx: &mut Tx) {
    let Some(ed) = app.editor() else { return };
    let Phase::Live(session) = &ed.sharing.phase else { return };
    let url = session.link.url();
    tx.copy_then(url.clone(), move |s: &mut App, result, _| {
        if let Some(ed) = s.editor_mut() && let Phase::Live(session) = &mut ed.sharing.phase
            && session.link.url() == url {
            session.copy = Some(result.map_err(|_| ()));
        }
    });
}

fn live(t: &Theme, session: &Session) -> El {
    let copied = session.copy == Some(Ok(()));
    let mut panel = col().w_full().gap(12.)
        .child(row().w_full().gap(8.).items_center()
            .child(row().grow(1.).min_w(0.).h(32.).radius(8.).fill(t.field).items_center().px(9.).gap(7.)
                .child(icon("link", 14., t.muted_fg))
                .child(label(format!("{}/design/…", session.connection.viewer.host()), ty::SM, t.ink).truncate().grow(1.).min_w(0.)))
            .child(primary_icon(t, "share/copy", if copied { "check" } else { "copy" }, if copied { "Copied" } else { "Copy link" }).on_press(copy)));
    if session.copy == Some(Err(())) {
        panel = panel.child(label("Could not copy. Check clipboard access and try again.", ty::SM, t.destructive));
    }
    if session.guests.is_empty() {
        panel = panel.child(row().items_center().gap(7.).child(icon("users", 14., t.muted_fg))
            .child(label("No guests yet", ty::SM, t.muted_fg)));
    } else {
        let mut list = col().key("share/guests").w_full().max_h(144.).scroll(ScrollSpec::default());
        for guest in &session.guests {
            list = list.child(row().w_full().h(34.).items_center().gap(9.)
                .child(avatar(guest)).child(label(guest.name.clone(), ty::SM, t.ink)));
        }
        panel = panel.child(col().w_full().gap(4.)
            .child(label(format!("Viewing now · {}", session.guests.len()), ty::LABEL, t.muted_fg)).child(list));
    }
    panel.child(row().w_full().items_center()
        .child(row().key("share/stop").h(30.).px(8.).radius(7.).items_center().gap(6.).focusable(true).felt()
            .hover(t.destructive.alpha(0.08)).child(icon("stop", 12., t.destructive))
            .child(label("Stop sharing", ty::SM, t.destructive))
            .on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.sharing = Sharing::default();
                    ed.status = Some("Sharing stopped. The link is no longer active.".into());
                }
            }))
        .child(el().grow(1.)).child(ghost(t, "share/done", "Done").on_press(dismiss)))
}

fn confirm(t: &Theme, host: &str, can_change: bool) -> El {
    col().key("share/confirm").w_full().gap(14.)
        .child(row().w_full().items_center().gap(8.)
            .child(icon("globe", 16., t.muted_fg))
            .child(label(host.to_owned(), ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
            .children(can_change.then(|| ghost(t, "share/change", "Change").on_press(|s: &mut App| Sharing::begin(s, false)))))
        .child(row().w_full().gap(8.).child(el().grow(1.))
            .child(ghost(t, "share/cancel", "Cancel").on_press(dismiss))
            .child(primary_icon(t, "share/create", "link", "Start").on_press(Sharing::submit)))
}

fn choose(t: &Theme, choices: &Choices, selected: Option<usize>, subdomain: &TextEdit) -> El {
    let (heading, action, count) = match choices {
        Choices::Accounts(items) => ("Cloudflare account".to_owned(), "Continue", items.len()),
        Choices::Domains(account, items) => (format!("Subdomain · {}", account.name), "Set up & share", items.len()),
    };
    let mut panel = col().key("share/choose").w_full().gap(8.)
        .child(label(heading, ty::LABEL, t.muted_fg).truncate().w_full());
    let mut enabled = selected.is_some();
    if let Choices::Domains(_, sites) = choices {
        let input = text_input(subdomain, ty::SM).key("share/subdomain").label("Subdomain")
            .single_line().w_full().color(t.ink).placeholder("Subdomain", t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|ed| Some(&mut ed.sharing.subdomain)));
        panel = panel.child(field_input(t, input, "share/subdomain").h(34.));
        if let Some(zone) = selected.and_then(|i| sites.get(i)).or_else(|| sites.first())
            && let Err(reason) = zone.address(&subdomain.text) {
            enabled = false;
            panel = panel.child(label(reason, ty::SM, t.destructive).key("share/invalid").wrap().w_full());
        } else {
            let hint = if sites.len() == 1 { "Your sharing address" } else { "Choose an address for your share links" };
            panel = panel.child(label(hint, ty::SM, t.muted_fg));
        }
    }
    let mut rows = col().w_full().gap(2.);
    for i in 0..count {
        let on = selected == Some(i);
        let name = match choices {
            Choices::Accounts(items) => items[i].name.clone(),
            Choices::Domains(_, items) => items[i].address(&subdomain.text)
                .map(|d| d.host).unwrap_or_else(|_| items[i].name.clone()),
        };
        let option = row().key(format!("share/option/{i}")).w_full().h(36.).px(10.).items_center().gap(8.)
            .focusable(true).felt().checked(on).label(name.clone()).radius(8.);
        let option = if name.len() > 42 { option.help(name.clone()) } else { option };
        rows = rows.child(option
            .fill(if on { t.selection.alpha(0.11) } else { Color::TRANSPARENT }).hover(t.hover)
            .child(icon("globe", 16., if on { t.selection } else { t.muted_fg }))
            .child(label(name, ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
            .children(on.then(|| icon("check", 14., t.selection)))
            .on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() && let Phase::Choose(_, selection) = &mut ed.sharing.phase {
                    *selection = Some(i);
                }
            }));
    }
    panel.child(col().key("share/options").w_full().max_h(144.).scroll(ScrollSpec::default()).child(rows))
        .children(matches!(choices, Choices::Domains(..)).then(|| {
            label("Sheet creates a DNS record and a Cloudflare Tunnel for this address. Both stay in your account after sharing stops.", ty::SM, t.muted_fg).wrap().w_full()
        }))
        .child(row().w_full().gap(8.).pt(6.).child(el().grow(1.))
            .child(ghost(t, "share/cancel", "Cancel").on_press(dismiss))
            .child(primary(t, "share/create", action).disabled(!enabled)
                .opacity(if enabled { 1. } else { 0.45 }).on_press(Sharing::submit)))
}

pub fn dialog(t: &Theme, ed: &Editor) -> Option<El> {
    let share = &ed.sharing;
    if !share.open { return None; }
    let body = match &share.phase {
        Phase::Idle => return None,
        Phase::Choose(choices, index) => choose(t, choices, *index, &share.subdomain),
        Phase::Saved(saved) => confirm(t, &saved.host, true),
        Phase::Reuse(connection) => confirm(t, connection.viewer.host(), false),
        Phase::Live(session) => live(t, session),
        Phase::Failed(reason) => col().key("share/error").w_full().gap(14.)
            .child(row().w_full().padding(12.).radius(10.).fill(t.destructive.alpha(0.065)).gap(8.)
                .child(icon("alert-circle", 16., t.destructive))
                .child(label(reason.clone(), ty::SM, t.ink).grow(1.).min_w(0.).wrap()))
            .child(row().w_full().gap(8.).items_center()
                .child(ghost(t, "share/help", "Cloudflare setup").on_press(|s: &mut App, tx: &mut Tx| {
                    if tx.open_url("https://developers.cloudflare.com/tunnel/get-started/").is_err()
                        && let Some(ed) = s.editor_mut() {
                        ed.sharing.phase = Phase::Failed("Open developers.cloudflare.com/tunnel/get-started/ in your browser.".into());
                    }
                }))
                .child(el().grow(1.))
                .child(ghost(t, "share/change", "Edit address").on_press(|s: &mut App| Sharing::begin(s, false)))
                .child(primary(t, "share/retry", "Try again").on_press(Sharing::retry))),
        phase => {
            let message = match phase {
                Phase::Discovering(_) => "Checking Cloudflare access…",
                Phase::SettingUp(_) => "Setting up your sharing address…",
                _ => "Starting your link…",
            };
            row().key("share/loading").w_full().h(42.).gap(8.).items_center()
                .child(icon("loader-ring", 16., t.muted_fg).rotate(share.angle)).child(label(message, ty::SM, t.muted_fg))
                .child(el().grow(1.)).child(ghost(t, "share/cancel", if matches!(phase, Phase::SettingUp(_)) { "Close" } else { "Cancel" }).on_press(dismiss))
        }
    };
    let panel = col().w(438.).padding(18.).gap(14.).role("dialog").label("Share design").modal(true, dismiss)
        .child(row().w_full().items_center().gap(6.)
            .child(label("Share design", ty::TITLE, t.ink))
            .child(el().grow(1.))
            .child(icon_button(t, "share/close", "close", "Close").on_press(dismiss)))
        .child(col().w_full().gap(6.)
            .child(row().w_full().items_center().gap(7.)
                .child(icon("branch", 14., t.muted_fg))
                .child(label(format!("{} · {}", ed.design.name, share.title), ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
                .child(icon("eye", 14., t.muted_fg)).child(label("View only", ty::SM, t.muted_fg)))
            .child(label("Anyone with the link can see every page and saved change on this branch. Keep this tab open to stay live.", ty::SM, t.muted_fg).w_full().wrap()))
        .child(el().w_full().h(1.).fill(t.line))
        .child(body);
    Some(modal(t, "share", panel, dismiss))
}
