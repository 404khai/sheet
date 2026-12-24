use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use sheet_server::web::Browser;

use super::{Choices, Connection, Pairing, Phase};
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, accent_shell, ghost, icon_button, label, modal, primary, primary_icon};

/// Beside search, in the accent colour.
pub fn button(t: &Theme, s: &App, compact: bool) -> El {
    let open = s.pairing.browsers().iter().filter(|b| b.connected()).count();
    let help = match open {
        0 => "Open Sheet in a browser".to_owned(),
        1 => "Open in 1 browser now".to_owned(),
        n => format!("Open in {n} browsers now"),
    };
    accent_shell(t, row().key("home/pair").h(30.).px(if compact { 8. } else { 12. }).gap(6.).radius(10.).continuous_corners().items_center())
        .label("Pair a browser").help(help)
        .child(icon("globe", 14., t.accent_fg))
        .children((!compact).then(|| label("Pair", ty::MEDIUM, t.accent_fg)))
        .on_press(|s: &mut App| Pairing::open(s))
}

fn title(t: &Theme, heading: &str, hint: &str) -> El {
    row().key("pair/title").w_full().gap(10.).items_center()
        .child(el().size(34., 34.).radius(11.).continuous_corners().center()
            .fill(t.selection.alpha(if t.dark { 0.18 } else { 0.09 })).child(icon("globe", 17., t.selection)))
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label(heading.to_owned(), TextStyle { size: 15., ..ty::TITLE }, t.ink).role("heading").truncate())
            .child(label(hint.to_owned(), ty::SM, t.muted_fg).truncate()))
        .child(icon_button(t, "pair/close", "close", "Close").on_press(|s: &mut App| s.pairing.close()))
}

fn actions(t: &Theme, submit: El) -> El {
    row().key("pair/actions").w_full().gap(8.).justify_end().items_center()
        .child(ghost(t, "pair/cancel", "Cancel").on_press(|s: &mut App| s.pairing.cancel()))
        .child(submit)
}

fn step(t: &Theme, number: &'static str, text: &'static str, control: El) -> El {
    row().w_full().gap(10.).items_start()
        .child(el().size(20., 20.).radius(10.).center().fill(t.hover).child(label(number, ty::XS, t.muted_fg)))
        .child(col().grow(1.).min_w(0.).gap(8.).pt(2.).child(label(text, ty::SM, t.muted_fg)).child(control))
}

fn live(t: &Theme, pairing: &Pairing, connection: &Connection) -> El {
    let copied = matches!(pairing.copied, Some(Ok(_)));
    let address = row().w_full().gap(8.).items_center()
        .child(row().grow(1.).min_w(0.).h(34.).px(10.).radius(10.).continuous_corners().fill(t.field).border(1., t.field_edge).items_center()
            .child(label(connection.web.host().to_owned(), ty::MEDIUM, t.ink).truncate().help_when_truncated(connection.web.host()).grow(1.).min_w(0.)))
        .child(primary_icon(t, "pair/copy", if copied { "check" } else { "copy" }, if copied { "Copied" } else { "Copy" }).on_press(copy));
    let (code, left) = connection.web.code().unzip();
    let left = left.map_or_else(String::new, |left| match left.as_secs().div_ceil(60) { 1 => "Works once, for 1 more minute".into(), n => format!("Works once, for {n} more minutes") });
    let code = col().w_full().gap(6.)
        .child(row().w_full().h(58.).radius(12.).continuous_corners().center().fill(t.selection.alpha(if t.dark { 0.16 } else { 0.08 }))
            .child(label(code.clone().unwrap_or_else(|| "····-····".into()), TextStyle { size: 28., weight: 600., tracking: 2., ..ty::MONO_SM }, t.ink)
                .key("pair/code").label(format!("Pairing code {}", code.unwrap_or_default()))))
        .child(row().w_full().items_center().justify_between().child(label(left, ty::SM, t.muted_fg))
            .child(ghost(t, "pair/new-code", "New code").on_press(|s: &mut App| s.pairing.renew())));
    let mut panel = col().key("pair/live").w_full().gap(16.)
        .child(step(t, "1", "Open this address in the browser", address))
        .children(matches!(pairing.copied, Some(Err(()))).then(|| label("Couldn’t copy the address. Check clipboard access and try again.", ty::SM, t.destructive).wrap().w_full()))
        .child(step(t, "2", "Type this code there", code))
        .child(el().w_full().h(1.).fill(t.line));
    let browsers = connection.web.browsers();
    if browsers.is_empty() {
        panel = panel.child(label("No browsers are paired yet. A paired browser can open, change and delete every design here.", ty::SM, t.muted_fg).key("pair/none").wrap().w_full());
    } else {
        let mut list = col().key("pair/browsers").w_full().max_h(170.).gap(2.).scroll(ScrollSpec::default()).scroll_edge_fade(6.);
        for browser in &browsers { list = list.child(paired(t, browser)); }
        panel = panel.child(col().w_full().gap(6.).child(label("Paired browsers", ty::MEDIUM, t.ink)).child(list));
    }
    panel
        .children(pairing.problem.as_ref().map(|e| label(e.clone(), ty::SM, t.destructive).wrap().w_full()))
        .child(row().w_full().gap(8.).items_center()
            .child(label("Browsers connect while Sheet is open.", ty::SM, t.muted_fg).grow(1.).min_w(0.).wrap())
            .child(ghost(t, "pair/change", "Change address").on_press(Pairing::choose))
            .child(ghost(t, "pair/off", "Turn off").on_press(Pairing::turn_off)))
}

fn paired(t: &Theme, browser: &Browser) -> El {
    let id = browser.id.clone();
    let open = browser.connected();
    row().key(format!("pair/browser/{}", browser.id)).w_full().h(40.).items_center().gap(10.)
        .child(el().size(7., 7.).radius(4.).fill(if open { t.success } else { t.line }))
        .child(col().grow(1.).min_w(0.).gap(1.)
            .child(label(browser.name.clone(), ty::MEDIUM, t.ink).truncate())
            .child(label(if open { "Open now".into() } else { format!("Paired {}", crate::home::ago(browser.created_at)) }, ty::XS, t.muted_fg)))
        .child(ghost(t, &format!("pair/remove/{}", browser.id), "Remove").on_press(move |s: &mut App| s.pairing.remove(&id)))
}

fn copy(s: &mut App, tx: &mut Tx) {
    let Phase::Live(connection) = &s.pairing.phase else { return };
    tx.copy_then(format!("https://{}", connection.web.host()), |s: &mut App, result, tx| {
        s.pairing.copied = Some(result.map(|()| tx.clock()).map_err(|_| ()));
        tx.wake_after(std::time::Duration::from_secs(2));
    });
}

fn options(t: &Theme, names: impl Iterator<Item = String>, selected: Option<usize>, glyph: &'static str, rows: usize) -> El {
    let mut list = col().key("pair/options").w_full().max_h(rows as f32 * 36. - 2.).min_h(34.)
        .shrink().gap(2.).scroll(ScrollSpec::default()).scroll_edge_fade(6.);
    for (i, name) in names.enumerate() {
        let on = selected == Some(i);
        let ink = if on { t.selection } else { t.muted_fg };
        let option = row().key(format!("pair/option/{i}")).w_full().h(34.).px(10.).items_center().gap(8.)
            .focusable(true).felt().checked(on).label(name.clone()).radius(9.).continuous_corners()
            .press_scale(mo::PRESS).motion(mo::HOVER);
        let option = if name.len() > 38 { option.help(name.clone()) } else { option };
        list = list.child(option
            .fill(if on { t.selection.alpha(0.10) } else { Color::TRANSPARENT }).hover(t.hover)
            .child(icon(glyph, 15., ink))
            .child(label(name, ty::SM, t.ink).grow(1.).min_w(0.).truncate())
            .children(on.then(|| icon("check", 14., ink)))
            .on_press(move |s: &mut App| {
                if let Phase::Choose(_, selection) = &mut s.pairing.phase { *selection = Some(i); }
            }));
    }
    list
}

fn choose(t: &Theme, choices: &Choices, selected: Option<usize>, subdomain: &TextEdit, compact: bool) -> El {
    let mut panel = col().key("pair/choose").w_full().shrink().min_h(0.).gap(8.);
    let (action, enabled) = match choices {
        Choices::Accounts(items) => {
            panel = panel.child(label("Choose a Cloudflare account", ty::MEDIUM, t.ink))
                .child(options(t, items.iter().map(|item| item.name.clone()), selected, "users", 4));
            ("Continue", selected.is_some())
        }
        Choices::Domains(account, sites) => {
            let zone = selected.and_then(|i| sites.get(i));
            let error = zone.or_else(|| sites.first()).and_then(|site| site.address(&subdomain.text).err());
            let input = text_input(subdomain, ty::MEDIUM).key("pair/subdomain").label("Subdomain")
                .single_line().grow(1.).min_w(0.).color(t.ink).placeholder("Subdomain", t.muted_fg)
                .on_edit(|s: &mut App| &mut s.pairing.subdomain);
            let mut well = row().key("pair/subdomain/well").w_full().h(34.).px(10.).gap(8.).items_center()
                .radius(10.).continuous_corners().fill(t.field)
                .border(1., if error.is_some() { t.destructive.alpha(0.7) } else { t.field_edge })
                .child(icon("globe", 15., t.muted_fg)).child(input);
            if let Some(site) = zone {
                well = well.child(label(format!(".{}", site.name), ty::SM, t.muted_fg).key("pair/suffix")
                    .help(site.name.clone()).max_w(208.).truncate());
            } else {
                well = well.child(label("Choose a domain", ty::SM, t.muted_fg).key("pair/prompt"));
            }
            panel = panel.child(row().w_full().items_center().gap(12.).justify_between()
                    .child(label("Web address", ty::MEDIUM, t.ink))
                    .child(label(account.name.clone(), ty::SM, t.muted_fg).help(account.name.clone()).shrink().min_w(0.).truncate()))
                .child(well)
                .children(error.map(|reason| label(reason, ty::SM, t.destructive).key("pair/invalid").wrap().w_full()));
            if sites.len() > 1 {
                let rows = if !compact { 4 } else if error.is_some() { 2 } else { 3 };
                panel = panel.child(options(t, sites.iter().map(|site| site.name.clone()), selected, "link", rows));
            }
            panel = panel.child(label("Sheet creates a DNS record and tunnel in Cloudflare. The page runs from this computer.", ty::SM, t.muted_fg)
                    .key("pair/dns").wrap().w_full());
            ("Set up", zone.is_some() && error.is_none())
        }
    };
    panel.child(actions(t, primary(t, "pair/create", action).disabled(!enabled)
        .opacity(if enabled { 1. } else { 0.45 }).on_press(Pairing::submit)).pt(4.))
}

fn failed(t: &Theme, reason: &str) -> El {
    col().key("pair/error").w_full().shrink().min_h(0.).gap(14.)
        .child(row().w_full().gap(9.).padding(11.).radius(11.).continuous_corners().fill(t.destructive.alpha(0.065))
            .child(icon("alert-circle", 16., t.destructive))
            .child(label(reason.to_owned(), ty::SM, t.ink).grow(1.).min_w(0.).wrap()))
        .child(row().w_full().gap(8.).items_center()
            .child(row().key("pair/help").h(28.).px(5.).radius(7.).gap(5.).items_center()
                .label("Open Cloudflare setup guide").focusable(true).felt().hover(t.hover)
                .child(label("Setup guide", ty::SM, t.muted_fg)).child(icon("external-link", 12., t.muted_fg))
                .on_press(|s: &mut App, tx: &mut Tx| {
                    if tx.open_url("https://developers.cloudflare.com/tunnel/get-started/").is_err() {
                        s.pairing.phase = Phase::Failed("Open developers.cloudflare.com/tunnel/get-started/ in your browser.".into());
                    }
                }))
            .child(el().grow(1.))
            .child(ghost(t, "pair/change", "Edit address").on_press(Pairing::choose))
            .child(primary(t, "pair/retry", "Try again").on_press(Pairing::begin)))
}

fn progress(t: &Theme, pairing: &Pairing, message: &'static str) -> El {
    row().key("pair/loading").w_full().h(32.).gap(9.).items_center()
        .child(icon("loader-ring", 16., t.muted_fg).rotate(pairing.angle))
        .child(label(message, ty::SM, t.muted_fg).grow(1.).min_w(0.))
        .child(ghost(t, "pair/cancel", "Cancel").on_press(|s: &mut App| s.pairing.cancel()))
}

pub fn view(t: &Theme, s: &App, height: f32) -> Option<El> {
    let pairing = &s.pairing;
    if !pairing.shown { return None; }
    let compact = height < 410.;
    let hint = "Your designs, in any browser";
    let (heading, body) = match &pairing.phase {
        Phase::Idle => return None,
        Phase::Discovering(_) => ("Pair a browser", progress(t, pairing, "Checking Cloudflare access…")),
        Phase::Choose(choices, index) => ("Set up the web version", choose(t, choices, *index, &pairing.subdomain, compact)),
        Phase::Preparing(_) | Phase::Connecting(..) => ("Pair a browser", progress(t, pairing, "Connecting your address…")),
        Phase::SettingUp(_) => ("Set up the web version", progress(t, pairing, "Creating the Cloudflare tunnel…")),
        Phase::Live(connection) => ("Pair a browser", live(t, pairing, connection)),
        Phase::Failed(reason) => ("The web version is off", failed(t, reason)),
    };
    let dialog = col().key("pair/dialog").w(400.).max_h(height - 48.).padding(18.).gap(16.).role("dialog").label("Pair a browser")
        .modal(true, |s: &mut App| s.pairing.close())
        .child(title(t, heading, hint))
        .child(col().w_full().shrink().min_h(0.).scroll(ScrollSpec::default()).child(body));
    Some(modal(t, "pair", dialog, |s: &mut App| s.pairing.close()))
}
