use rune::{El, ScrollSpec, TextStyle, Tx, col, el, row};
use sheet_server::web::Browser;

use super::{HOST, Pairing, Phase, Web};
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, ty};
use crate::widgets::{accent_shell, ghost, icon_button, label, modal, primary, primary_icon, switch};

/// Beside search, in the accent colour.
pub fn button(t: &Theme, s: &App, compact: bool) -> El {
    let open = s.pairing.browsers().iter().filter(|b| b.connected()).count();
    let help = match open {
        0 => tr!("Open Sheet in a browser").to_owned(),
        1 => tr!("Open in 1 browser now").to_owned(),
        n => tr!("Open in {{0}} browsers now", n),
    };
    accent_shell(t, row().key("home/pair").h(30.).px(if compact { 8. } else { 12. }).gap(6.).radius(10.).continuous_corners().items_center())
        .label(tr!("Pair a browser")).help(help)
        .child(icon("globe", 14., t.accent_fg))
        .children((!compact).then(|| label(tr!("Pair"), ty::MEDIUM, t.accent_fg)))
        .on_press(|s: &mut App| Pairing::open(s))
}

fn title(t: &Theme, heading: &str, hint: &str) -> El {
    row().key("pair/title").w_full().gap(10.).items_center()
        .child(el().size(34., 34.).radius(11.).continuous_corners().center()
            .fill(t.selection.alpha(if t.dark { 0.18 } else { 0.09 })).child(icon("globe", 17., t.selection)))
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label(heading.to_owned(), TextStyle { size: 15., ..ty::TITLE }, t.ink).role("heading").truncate())
            .child(label(hint.to_owned(), ty::SM, t.muted_fg).truncate()))
        .child(icon_button(t, "pair/close", "close", tr!("Close")).on_press(|s: &mut App| s.pairing.close()))
}

fn step(t: &Theme, number: &'static str, text: &'static str, control: El) -> El {
    row().w_full().gap(10.).items_start()
        .child(el().size(20., 20.).radius(10.).center().fill(t.hover).child(label(number, ty::XS, t.muted_fg)))
        .child(col().grow(1.).min_w(0.).gap(8.).pt(2.).child(label(text, ty::SM, t.muted_fg)).child(control))
}

fn code_button(t: &Theme, code: Option<String>, copied: bool) -> El {
    let tile = row().key("pair/code").w_full().h(58.).radius(12.).continuous_corners().center()
        .fill(t.selection.alpha(if t.dark { 0.16 } else { 0.08 }))
        .child(label(code.clone().unwrap_or_else(|| "····-····".into()), TextStyle { size: 28., weight: 600., tracking: 2., ..ty::MONO_SM }, t.ink));
    let Some(code) = code else { return tile };
    tile.focusable(true).role("button").label(tr!("Pairing code {{0}}", code))
        .help(if copied { tr!("Copied") } else { tr!("Copy pairing code") })
        .hover(t.selection.alpha(if t.dark { 0.24 } else { 0.14 })).press_scale(0.98)
        .child(icon(if copied { "check" } else { "copy" }, 17., if copied { t.success } else { t.muted_fg })
            .pin(None, Some(20.5), Some(16.), None).inert())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let Phase::Live(web) = &s.pairing.phase else { return };
            let Some((active, left)) = web.ready_code() else { return };
            if active != code { return; }
            s.pairing.copied = None;
            s.pairing.code_copy = Some(tx.copy_secret(active, left));
            tx.wake_after(std::time::Duration::from_millis(50));
        })
}

fn live(t: &Theme, pairing: &Pairing, web: &Web) -> El {
    let copied = matches!(pairing.copied, Some(Ok(_)));
    let address = row().w_full().gap(8.).items_center()
        .child(row().grow(1.).min_w(0.).h(34.).px(10.).radius(10.).continuous_corners().fill(t.field).border(1., t.field_edge).items_center()
            .child(label(HOST.to_owned(), ty::MEDIUM, t.ink).truncate().help_when_truncated(HOST).grow(1.).min_w(0.)))
        .child(primary_icon(t, "pair/copy", if copied { "check" } else { "copy" }, if copied { tr!("Copied") } else { tr!("Copy") }).on_press(copy));
    let (code, left) = web.ready_code().unzip();
    let left = match left.map(|left| left.as_secs().div_ceil(60)) {
        Some(1) => tr!("Works once, for 1 more minute").into(),
        Some(n) => tr!("Works once, for {{0}} more minutes", n),
        None if web.online() => tr!("Getting a new code…").into(),
        None => tr!("Connecting… Check your internet connection.").into(),
    };
    let status = pairing.code_copy.as_ref().map(rune::SecretCopy::state);
    let code = col().w_full().gap(6.)
        .child(code_button(t, code, matches!(status, Some(rune::SecretState::Holding))))
        .children(matches!(status, Some(rune::SecretState::Failed(_))).then(|| label(tr!("Couldn’t copy the code. Type it in the browser instead."), ty::SM, t.destructive).wrap().w_full()))
        .child(row().w_full().items_center().justify_between().child(label(left, ty::SM, t.muted_fg))
            .child(ghost(t, "pair/new-code", tr!("New code")).on_press(|s: &mut App| s.pairing.renew())));
    let sync = tr!("Cloud sync for this code");
    let mut panel = col().key("pair/live").w_full().gap(16.)
        .child(step(t, "1", tr!("Open this address in the browser"), address))
        .children(matches!(pairing.copied, Some(Err(()))).then(|| label(tr!("Couldn’t copy the address. Check clipboard access and try again."), ty::SM, t.destructive).wrap().w_full()))
        .child(step(t, "2", tr!("Type this code there"), code))
        .child(col().w_full().gap(5.)
            .child(row().w_full().items_center().gap(8.)
                .child(label(sync, ty::MEDIUM, t.ink).grow(1.).min_w(0.).wrap())
                .child(switch(t, "pair/sync", sync, web.code_sync(), |s, on, _| s.pairing.issue(on))))
            .child(label(tr!("Cloudflare stores your library and keeps pending edits for up to 30 days so you can work with Sheet closed. Changing this replaces the code."), ty::SM, t.muted_fg).wrap().w_full()))
        .child(el().w_full().h(1.).fill(t.line));
    let browsers = web.browsers();
    if browsers.is_empty() {
        panel = panel.child(label(tr!("No browsers are paired yet. A paired browser can open, change and delete every design here."), ty::SM, t.muted_fg).key("pair/none").wrap().w_full());
    } else {
        let mut list = col().key("pair/browsers").w_full().max_h(170.).gap(2.).scroll(ScrollSpec::default()).scroll_edge_fade(6.);
        for browser in &browsers { list = list.child(paired(t, browser)); }
        panel = panel.child(col().w_full().gap(6.).child(label(tr!("Paired browsers"), ty::MEDIUM, t.ink)).child(list));
    }
    panel
        .children(pairing.problem.as_ref().map(|e| label(crate::i18n::message(e), ty::SM, t.destructive).wrap().w_full()))
        .child(label(tr!("Browsers sign out after 7 days. Without cloud sync, keep Sheet running on this computer."), ty::SM, t.muted_fg).wrap().w_full())
}

fn paired(t: &Theme, browser: &Browser) -> El {
    let id = browser.id.clone();
    let open = browser.connected();
    row().key(format!("pair/browser/{}", browser.id)).w_full().h(40.).items_center().gap(10.)
        .child(el().size(7., 7.).radius(4.).fill(if open { t.success } else { t.line }))
        .child(col().grow(1.).min_w(0.).gap(1.)
            .child(label(browser.name.clone(), ty::MEDIUM, t.ink).truncate())
            .child(label(if open { tr!("Open now").into() } else { tr!("Paired {{0}}", crate::home::ago(browser.created_at)) }, ty::XS, t.muted_fg)))
        .children(browser.sync.then(|| label(tr!("Cloud sync"), ty::XS, t.muted_fg)))
        .child(ghost(t, &format!("pair/remove/{}", browser.id), tr!("Remove")).on_press(move |s: &mut App| s.pairing.remove(&id)))
}

fn copy(_: &mut App, tx: &mut Tx) {
    tx.copy_then(format!("https://{HOST}"), |s: &mut App, result, tx| {
        s.pairing.copied = Some(result.map(|()| tx.clock()).map_err(|_| ()));
        tx.wake_after(std::time::Duration::from_secs(2));
    });
}

fn failed(t: &Theme, reason: &str) -> El {
    col().key("pair/error").w_full().shrink().min_h(0.).gap(14.)
        .child(row().w_full().gap(9.).padding(11.).radius(11.).continuous_corners().fill(t.destructive.alpha(0.065))
            .child(icon("alert-circle", 16., t.destructive))
            .child(label(crate::i18n::message(reason), ty::SM, t.ink).grow(1.).min_w(0.).wrap()))
        .child(row().w_full().gap(8.).items_center()
            .child(el().grow(1.))
            .child(primary(t, "pair/retry", tr!("Try again")).on_press(Pairing::begin)))
}

fn progress(t: &Theme, pairing: &Pairing, message: &'static str) -> El {
    row().key("pair/loading").w_full().h(32.).gap(9.).items_center()
        .child(icon("loader-ring", 16., t.muted_fg).rotate(pairing.angle))
        .child(label(message, ty::SM, t.muted_fg).grow(1.).min_w(0.))
        .child(ghost(t, "pair/cancel", tr!("Cancel")).on_press(|s: &mut App| s.pairing.close()))
}

pub fn view(t: &Theme, s: &App, height: f32) -> Option<El> {
    let pairing = &s.pairing;
    if !pairing.shown { return None; }
    let hint = tr!("Your designs, in any browser");
    let (heading, body) = match &pairing.phase {
        Phase::Idle => return None,
        Phase::Preparing(_) => (tr!("Pair a browser"), progress(t, pairing, tr!("Connecting to Sheet…"))),
        Phase::Live(web) => (tr!("Pair a browser"), live(t, pairing, web)),
        Phase::Failed(reason) => (tr!("Couldn’t connect"), failed(t, reason)),
    };
    let dialog = col().key("pair/dialog").w(400.).max_h(height - 48.).padding(18.).gap(16.).role("dialog").label(tr!("Pair a browser"))
        .modal(true, |s: &mut App| s.pairing.close())
        .child(title(t, heading, hint))
        .child(col().w_full().shrink().min_h(0.).scroll(ScrollSpec::default()).child(body));
    Some(modal(t, "pair", dialog, |s: &mut App| s.pairing.close()))
}
