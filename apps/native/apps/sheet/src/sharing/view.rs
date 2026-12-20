use rune::{Anim, Color, El, ScrollSpec, TextEdit, TextStyle, Transition, Tx, col, el, row, text_input};
use sheet_server::share::Guest;

use super::{Choices, Phase, Session, Sharing};
use crate::editor::Editor;
use crate::icons::icon;
use crate::theme::{Theme, control, mo, rim, ty};
use crate::widgets::{Felt, ghost, icon_button, label, modal, primary, primary_icon};
use crate::App;

fn avatar(guest: &Guest) -> El {
    let colors = ["#2563bf", "#9a417c", "#117561", "#af511e", "#734cc2", "#a03c49", "#367277", "#69652e"];
    let color = rune::color::hex(colors[guest.color % colors.len()]).unwrap_or(Color::BLACK);
    let initials = guest.name.split_whitespace().filter_map(|s| s.chars().next()).collect::<String>();
    el().size(22., 22.).radius(11.).center().fill(color).help(guest.name.clone())
        .child(label(initials, ty::LABEL, Color::WHITE))
}

pub fn button(t: &Theme, ed: &Editor, compact: bool) -> El {
    let live = ed.sharing.live();
    let mut badges = row().items_center().gap(5.);
    if let Phase::Live(session) = &ed.sharing.phase {
        let limit = if compact { 1 } else { 3 };
        for guest in session.guests.iter().take(limit) {
            badges = badges.child(avatar(guest).key(format!("share/badge/{}", guest.name)));
        }
        if session.guests.len() > limit {
            badges = badges.child(label(format!("+{}", session.guests.len() - limit), ty::XS, t.muted_fg).key("share/more"));
        }
    }
    let title = if live { "Live" } else { "Share" };
    let help = if live { "Manage live link" } else { "Share a view-only link" };
    badges.child(control(t, row().key("share/open").h(28.).px(10.).gap(6.).items_center(), 9.)
        .label(help).help(help).hover_brightness(if t.dark { 1.14 } else { 0.97 })
        .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .child(if live { live_dot(t) } else { icon("share", 15., t.ink) })
        .child(label(title, TextStyle { weight: 500., ..ty::SM }, t.ink))
        .on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() && ed.sharing.live() { ed.sharing.open = true; }
            else { Sharing::begin(s, true); }
        }))
}

fn live_dot(t: &Theme) -> El {
    el().size(12., 12.).radius(6.).center().fill(t.success.alpha(0.14))
        .child(el().size(6., 6.).radius(3.).fill(t.success))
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

fn actions(t: &Theme, submit: El) -> El {
    row().key("share/actions").w_full().gap(8.).justify_end().items_center()
        .child(ghost(t, "share/cancel", "Cancel").on_press(dismiss))
        .child(submit)
}

fn access(t: &Theme) -> El {
    label("Anyone with the link can view all pages and saved changes on this branch while this tab is open.", ty::SM, t.muted_fg)
        .key("share/access").w_full().wrap()
}

fn address(t: &Theme, host: &str, live: bool) -> El {
    let text = if live { format!("{host}/design/…") } else { host.to_owned() };
    row().grow(1.).min_w(0.).h(34.).radius(10.).continuous_corners().fill(t.field).items_center().px(10.).gap(8.)
        .child(icon(if live { "link" } else { "globe" }, 15., t.muted_fg))
        .child(label(text, ty::SM, t.ink).help(host.to_owned()).truncate().grow(1.).min_w(0.))
}

fn live(t: &Theme, session: &Session, compact: bool) -> El {
    let copied = session.copy == Some(Ok(()));
    let copy_button = primary_icon(t, "share/copy", if copied { "check" } else { "copy" }, if copied { "Copied" } else { "Copy link" })
        .w(104.).on_press(copy);
    let mut panel = col().w_full().shrink().min_h(0.).gap(12.)
        .child(row().w_full().gap(8.).items_center()
            .child(address(t, session.connection.viewer.host(), true)).child(copy_button))
        .children((session.copy == Some(Err(()))).then(|| {
            label("Couldn’t copy the link. Check clipboard access and try again.", ty::SM, t.destructive)
                .key("share/copy-error").w_full().wrap()
        }))
        .child(access(t));
    if session.guests.is_empty() {
        panel = panel.child(row().key("share/no-viewers").h(22.).items_center().gap(7.)
            .child(icon("users", 15., t.muted_fg)).child(label("No viewers yet", ty::SM, t.muted_fg)));
    } else {
        let mut list = col().key("share/guests").w_full().max_h(if compact { 96. } else { 128. }).min_h(32.)
            .shrink().scroll(ScrollSpec::default()).scroll_edge_fade(6.);
        for guest in &session.guests {
            list = list.child(row().key(format!("viewer/{}", guest.name)).w_full().h(32.).items_center().gap(9.)
                .child(avatar(guest)).child(label(guest.name.clone(), ty::SM, t.ink).truncate().grow(1.).min_w(0.)));
        }
        panel = panel.child(col().key("share/viewers").w_full().shrink().min_h(50.).gap(4.)
            .child(label(format!("Viewing now · {}", session.guests.len()), ty::LABEL, t.muted_fg)).child(list));
    }
    let stop = row().key("share/stop").h(28.).px(9.).radius(9.).items_center().gap(6.).focusable(true).felt()
        .fill(t.destructive.alpha(0.07)).hover(t.destructive.alpha(0.13)).label("Stop sharing")
        .press_scale(mo::PRESS).motion(mo::HOVER)
        .child(icon("stop", 12., t.destructive)).child(label("Stop sharing", ty::SM, t.destructive))
        .on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                ed.sharing = Sharing::default();
                ed.status = Some("Sharing stopped. The link is no longer active.".into());
            }
        });
    panel.child(row().w_full().items_center().justify_between()
        .child(stop).child(ghost(t, "share/done", "Done").help("Keep sharing and close").on_press(dismiss)))
}

fn change(t: &Theme, title: &'static str) -> El {
    ghost(t, "share/change", title).on_press(|s: &mut App| Sharing::begin(s, false))
}

fn confirm(t: &Theme, host: &str, can_change: bool) -> El {
    col().key("share/confirm").w_full().gap(13.)
        .child(row().w_full().items_center().gap(8.)
            .child(address(t, host, false)).children(can_change.then(|| change(t, "Change"))))
        .child(access(t))
        .child(actions(t, primary_icon(t, "share/create", "link", "Start sharing").on_press(Sharing::submit)))
}

fn options(t: &Theme, names: impl Iterator<Item = String>, selected: Option<usize>, glyph: &'static str, rows: usize) -> El {
    let mut list = col().key("share/options").w_full().max_h(rows as f32 * 36. - 2.).min_h(34.)
        .shrink().gap(2.).scroll(ScrollSpec::default()).scroll_edge_fade(6.);
    for (i, name) in names.enumerate() {
        let on = selected == Some(i);
        let ink = if on { t.selection } else { t.muted_fg };
        let option = row().key(format!("share/option/{i}")).w_full().h(34.).px(10.).items_center().gap(8.)
            .focusable(true).felt().checked(on).label(name.clone()).radius(9.).continuous_corners()
            .press_scale(mo::PRESS).motion(mo::HOVER);
        let option = if name.len() > 38 { option.help(name.clone()) } else { option };
        list = list.child(option
            .fill(if on { t.selection.alpha(0.10) } else { Color::TRANSPARENT }).hover(t.hover)
            .child(icon(glyph, 15., ink))
            .child(label(name, ty::SM, t.ink).grow(1.).min_w(0.).truncate())
            .children(on.then(|| icon("check", 14., ink)))
            .on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() && let Phase::Choose(_, selection) = &mut ed.sharing.phase {
                    *selection = Some(i);
                }
            }));
    }
    list
}

fn choose(t: &Theme, choices: &Choices, selected: Option<usize>, subdomain: &TextEdit, compact: bool) -> El {
    let mut panel = col().key("share/choose").w_full().shrink().min_h(0.).gap(8.);
    let (action, enabled) = match choices {
        Choices::Accounts(items) => {
            panel = panel.child(label("Choose a Cloudflare account", ty::MEDIUM, t.ink))
                .child(options(t, items.iter().map(|item| item.name.clone()), selected, "users", 4));
            ("Continue", selected.is_some())
        }
        Choices::Domains(account, sites) => {
            let zone = selected.and_then(|i| sites.get(i));
            let error = zone.or_else(|| sites.first()).and_then(|site| site.address(&subdomain.text).err());
            let input = text_input(subdomain, ty::MEDIUM).key("share/subdomain").label("Subdomain")
                .single_line().grow(1.).min_w(0.).color(t.ink).placeholder("Subdomain", t.muted_fg)
                .on_edit(|s: &mut App| s.editor_edit(|ed| Some(&mut ed.sharing.subdomain)));
            let mut well = row().key("share/subdomain/well").w_full().h(34.).px(10.).gap(8.).items_center()
                .radius(10.).continuous_corners().fill(t.field)
                .border(1., if error.is_some() { t.destructive.alpha(0.7) } else { t.field_edge })
                .child(icon("globe", 15., t.muted_fg)).child(input);
            if let Some(site) = zone {
                well = well.child(label(format!(".{}", site.name), ty::SM, t.muted_fg).key("share/suffix")
                    .help(site.name.clone()).max_w(208.).truncate());
            } else {
                well = well.child(label("Choose a domain", ty::SM, t.muted_fg).key("share/prompt"));
            }
            panel = panel.child(row().w_full().items_center().gap(12.).justify_between()
                    .child(label("Sharing address", ty::MEDIUM, t.ink))
                    .child(label(account.name.clone(), ty::SM, t.muted_fg).help(account.name.clone()).shrink().min_w(0.).truncate()))
                .child(well)
                .children(error.map(|reason| label(reason, ty::SM, t.destructive).key("share/invalid").wrap().w_full()));
            if sites.len() > 1 {
                let rows = if !compact { 4 } else if error.is_some() { 2 } else { 3 };
                panel = panel.child(options(t, sites.iter().map(|site| site.name.clone()), selected, "link", rows));
            }
            panel = panel.child(label("Sheet creates a DNS record and a Cloudflare Tunnel. Both stay in your account after sharing stops.", ty::SM, t.muted_fg)
                    .key("share/dns").wrap().w_full())
                .child(access(t));
            ("Set up & share", zone.is_some() && error.is_none())
        }
    };
    panel.child(actions(t, primary(t, "share/create", action).disabled(!enabled)
        .opacity(if enabled { 1. } else { 0.45 }).on_press(Sharing::submit)).pt(4.))
}

fn failed(t: &Theme, reason: &str) -> El {
    col().key("share/error").w_full().shrink().min_h(0.).gap(14.)
        .child(row().w_full().gap(9.).padding(11.).radius(11.).continuous_corners().fill(t.destructive.alpha(0.065))
            .child(icon("alert-circle", 16., t.destructive))
            .child(label(reason.to_owned(), ty::SM, t.ink).grow(1.).min_w(0.).wrap()))
        .child(row().w_full().gap(8.).items_center()
            .child(row().key("share/help").h(28.).px(5.).radius(7.).gap(5.).items_center()
                .label("Open Cloudflare setup guide").focusable(true).felt().hover(t.hover)
                .child(label("Setup guide", ty::SM, t.muted_fg)).child(icon("external-link", 12., t.muted_fg))
                .on_press(|s: &mut App, tx: &mut Tx| {
                    if tx.open_url("https://developers.cloudflare.com/tunnel/get-started/").is_err()
                        && let Some(ed) = s.editor_mut() {
                        ed.sharing.phase = Phase::Failed("Open developers.cloudflare.com/tunnel/get-started/ in your browser.".into());
                    }
                }))
            .child(el().grow(1.))
            .child(change(t, "Edit address"))
            .child(primary(t, "share/retry", "Try again").on_press(Sharing::retry)))
}

fn progress(t: &Theme, share: &Sharing, message: &'static str) -> El {
    let cancel = if matches!(share.phase, Phase::SettingUp(_)) { "Close" } else { "Cancel" };
    row().key("share/loading").w_full().h(32.).gap(9.).items_center()
        .child(icon("loader-ring", 16., t.muted_fg).rotate(share.angle))
        .child(label(message, ty::SM, t.muted_fg).grow(1.).min_w(0.))
        .child(ghost(t, "share/cancel", cancel).on_press(dismiss))
}

pub fn dialog(t: &Theme, ed: &Editor, height: f32) -> Option<El> {
    let share = &ed.sharing;
    if !share.open { return None; }
    let compact = height < 500.;
    let (step, body) = match &share.phase {
        Phase::Idle => return None,
        Phase::Discovering(_) => ("discover", progress(t, share, "Checking Cloudflare access…")),
        Phase::Choose(choices, index) => {
            let step = if matches!(choices, Choices::Accounts(_)) { "accounts" } else { "domains" };
            (step, choose(t, choices, *index, &share.subdomain, compact))
        }
        Phase::Saved(saved) => ("saved", confirm(t, &saved.host, true)),
        Phase::Reuse(connection) => ("reuse", confirm(t, connection.viewer.host(), false)),
        Phase::Preparing(_) => ("prepare", progress(t, share, "Preparing your link…")),
        Phase::SettingUp(_) => ("setup", progress(t, share, "Setting up your sharing address…")),
        Phase::Connecting(..) => ("connect", progress(t, share, "Verifying the connection…")),
        Phase::Live(session) => ("live", live(t, session, compact)),
        Phase::Failed(reason) => ("failed", failed(t, reason)),
    };
    let title = if share.live() { "Sharing live" } else { "Share design" };
    let branch = if share.branch.is_none() { "Main" } else { &share.title };
    let badge = row().px(8.).h(22.).gap(5.).items_center().radius(11.).fill(t.field)
        .child(icon("eye", 13., t.muted_fg)).child(label("View only", ty::LABEL, t.muted_fg));
    let header = col().w_full().gap(6.)
        .child(row().w_full().items_center().gap(8.)
            .child(if share.live() { live_dot(t) } else { icon("share", 17., t.ink) })
            .child(label(title, TextStyle { size: 15., ..ty::TITLE }, t.ink))
            .child(el().grow(1.))
            .child(badge)
            .child(icon_button(t, "share/close", "close", "Close").on_press(dismiss)))
        .child(row().w_full().items_center().gap(5.)
            .child(label(ed.design.name.clone(), ty::SM, t.muted_fg).help(ed.design.name.clone()).grow(1.).min_w(0.).truncate())
            .child(icon("branch", 13., t.muted_fg))
            .child(label(branch.to_owned(), ty::SM, t.muted_fg).help(share.title.clone()).max_w(140.).truncate()));
    let panel = col().w(416.).max_h(height - 32.).px(18.).py(if compact { 13. } else { 18. })
        .gap(if compact { 12. } else { 16. }).role("dialog").label(title).modal(true, dismiss)
        .child(header)
        .child(col().key(format!("share/step/{step}")).w_full().shrink().min_h(0.)
            .animated_changes().motion(rune::Spring::NONE)
            .transition(Transition::offset(0., 3.).combined(Transition::opacity()))
            .transition_motion(mo::FADE_IN, Anim::INSTANT)
            .child(body.instant_changes()));
    Some(modal(t, "share", rim(t, panel.radius(16.).continuous_corners()), dismiss))
}
