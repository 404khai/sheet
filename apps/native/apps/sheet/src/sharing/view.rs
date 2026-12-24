use rune::time::Instant;
use rune::{Anim, Color, El, ScrollSpec, TextEdit, TextStyle, Transition, Tx, col, el, row, text_input};
use sheet_server::share::Guest;

use super::{Choices, LivePanel, Phase, Session, Sharing};
use crate::editor::Editor;
use crate::icons::icon;
use crate::theme::{Theme, control, elevation, mo, rim, ty};
use crate::widgets::{Seg, segmented, Felt, ghost, icon_button, label, primary, primary_icon};
use crate::App;

fn avatar(guest: &Guest) -> El {
    let colors = ["#2563bf", "#9a417c", "#117561", "#af511e", "#734cc2", "#a03c49", "#367277", "#69652e"];
    let color = rune::color::hex(colors[guest.color % colors.len()]).unwrap_or(Color::BLACK);
    let initials = guest.name.split_whitespace().filter_map(|s| s.chars().next()).collect::<String>();
    el().size(22., 22.).radius(11.).center().fill(color).help(guest.name.clone())
        .child(label(initials, ty::LABEL, Color::WHITE))
}

fn audience(t: &Theme, guests: &[Guest]) -> (f32, El) {
    if guests.is_empty() {
        return (72., label("No viewers", ty::SM, t.muted_fg).key("share/no-viewers"));
    }
    let shown = guests.len().min(3);
    let width = 26. + (shown - 1) as f32 * 19.;
    let mut stack = el().key("share/avatars").size(width, 26.)
        .label(format!("{} viewing now", guests.len()));
    for (i, guest) in guests.iter().take(shown).enumerate() {
        stack = stack.child(el().key(format!("share/guest/{}", guest.name))
            .pin(Some(i as f32 * 19.), Some(0.), None, None).size(26., 26.)
            .radius(13.).fill(if t.dark { Color::BLACK } else { t.background })
            .center().label(guest.name.clone()).child(avatar(guest)));
    }
    let extra = guests.len() - shown;
    if extra == 0 {
        return (width, stack);
    }
    (width + 28., row().items_center().gap(4.).child(stack)
        .child(label(format!("+{extra}"), ty::SM, t.muted_fg).key("share/more")))
}

pub fn button(t: &Theme, _: &App, ed: &Editor) -> El {
    let live = ed.sharing.live();
    let title = if live { "Live" } else { "Share" };
    let help = if live { "Manage live link" } else { "Share a link to this design" };
    control(t, row().key("share/open").h(28.).px(10.).gap(6.).items_center(), 9.)
        .label(help).help(help).hover_brightness(if t.dark { 1.14 } else { 0.97 })
        .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .child(if live { live_dot(t) } else { icon("share", 15., t.ink) })
        .child(label(title, TextStyle { weight: 500., ..ty::SM }, t.ink))
        .on_press(|s: &mut App| {
            let Some(ed) = s.editor_mut() else { return };
            match &mut ed.sharing.phase {
                Phase::Live(session) => session.panel = LivePanel::Expanded,
                Phase::Idle => Sharing::begin(s, true),
                _ => { ed.sharing.dismiss(); }
            }
        })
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
            if result.is_err() { session.panel = LivePanel::Expanded; }
            session.copy = Some((Instant::now(), result.map_err(|_| ())));
        }
    });
}

fn actions(t: &Theme, submit: El) -> El {
    row().key("share/actions").w_full().gap(8.).justify_end().items_center()
        .child(ghost(t, "share/cancel", "Cancel").on_press(dismiss))
        .child(submit)
}

fn access(t: &Theme, edit: bool) -> El {
    let option = |id: &str, label: &str| Seg { id: id.into(), icon: None, label: label.into(), help: None };
    let choice = segmented(t, "share/access/choice", vec![option("view", "Can view"), option("edit", "Can edit")], if edit { "edit" } else { "view" },
        |s: &mut App, id, _| if let Some(ed) = s.editor_mut() { ed.sharing.edit = id == "edit"; });
    let (glyph, text) = if edit {
        ("pen-tool", "Anyone with the link can change this design. They get all of it: hidden layers, components, interactions, comments and Git history. Edits save to your library while this tab is open.")
    } else {
        ("eye", "Anyone with the link can inspect all pages, live edits and this design’s Git history. Closing the tab ends sharing.")
    };
    col().key("share/access").w_full().gap(10.).child(choice)
        .child(row().w_full().gap(9.).child(icon(glyph, 15., t.muted_fg))
            .child(label(text, ty::SM, t.muted_fg).grow(1.).min_w(0.).wrap()))
}

fn address(t: &Theme, host: &str, page: Option<&str>) -> El {
    let live = page.is_some();
    let text = page.map_or_else(|| host.to_owned(), |page| format!("{host}/{page}/…"));
    row().grow(1.).min_w(0.).h(34.).radius(10.).continuous_corners().fill(t.field).border(1., t.field_edge).items_center().px(10.).gap(8.)
        .child(icon(if live { "link" } else { "globe" }, 15., t.muted_fg))
        .child(label(text, ty::SM, t.ink).help(host.to_owned()).truncate().grow(1.).min_w(0.))
}

fn title(t: &Theme, ed: &Editor, heading: &str) -> El {
    let share = &ed.sharing;
    let mark = if share.live() { "link" } else { "share" };
    row().key("share/title").w_full().gap(10.).items_center()
        .child(el().size(34., 34.).radius(11.).continuous_corners().center()
            .fill(t.selection.alpha(if t.dark { 0.18 } else { 0.09 }))
            .child(icon(mark, 17., t.selection)))
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label(heading.to_owned(), TextStyle { size: 15., ..ty::TITLE }, t.ink).truncate())
            .child(row().w_full().items_center().gap(5.)
                .child(label(ed.design.name.clone(), ty::SM, t.muted_fg).help(ed.design.name.clone()).shrink().min_w(0.).truncate())))
        .children((!share.live()).then(|| icon_button(t, "share/close", "close", "Close").on_press(dismiss)))
}

fn details(t: &Theme, ed: &Editor, session: &Session, compact: bool) -> El {
    let edits = session.link.editable();
    let copied = matches!(session.copy, Some((_, Ok(()))));
    let copy_button = primary_icon(t, "share/copy", if copied { "check" } else { "copy" }, if copied { "Copied" } else { "Copy link" })
        .w(100.).on_press(copy);
    let mut panel = col().key("share/details").w_full().shrink().min_h(0.).px(14.).py(14.).gap(12.)
        .child(title(t, ed, if edits { "Edit link" } else { "View-only link" }))
        .child(row().w_full().gap(8.).items_center()
            .child(address(t, session.connection.viewer.host(), Some(if edits { "edit" } else { "design" }))).child(copy_button))
        .children(matches!(session.copy, Some((_, Err(())))).then(|| {
            label("Couldn’t copy the link. Check clipboard access and try again.", ty::SM, t.destructive)
                .key("share/copy-error").w_full().wrap()
        }));
    if session.guests.is_empty() {
        panel = panel.child(row().key("share/no-viewers").h(22.).items_center().gap(7.)
            .child(icon("users", 15., t.muted_fg)).child(label("No viewers yet", ty::SM, t.muted_fg)));
    } else {
        let mut list = col().key("share/guests").w_full().max_h(if compact { 64. } else { 128. }).min_h(32.)
            .shrink().scroll(ScrollSpec::default()).scroll_edge_fade(6.);
        for guest in &session.guests {
            list = list.child(row().key(format!("viewer/{}", guest.name)).w_full().h(32.).items_center().gap(9.)
                .child(avatar(guest)).child(label(guest.name.clone(), ty::SM, t.ink).truncate().grow(1.).min_w(0.)));
        }
        panel = panel.child(col().key("share/viewers").w_full().shrink().min_h(50.).gap(4.)
            .child(label(format!("Viewing now · {}", session.guests.len()), ty::LABEL, t.muted_fg)).child(list));
    }
    panel
}

fn stop(t: &Theme) -> El {
    row().key("share/stop").h(28.).px(9.).radius(10.).items_center().gap(6.).focusable(true).felt()
        .fill(t.destructive.alpha(0.07)).hover(t.destructive.alpha(0.13)).label("Stop sharing")
        .press_scale(mo::PRESS).motion(mo::HOVER)
        .child(icon("stop", 12., t.destructive)).child(label("Stop sharing", ty::SM, t.destructive))
        .on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                ed.sharing = Sharing::default();
                ed.status = Some("Sharing stopped. The link is no longer active.".into());
            }
        })
}

/// The disclosure stays under the pointer as details unfold above the status row.
fn live(t: &Theme, ed: &Editor, session: &Session, compact: bool) -> (f32, El) {
    let expanded = session.panel == LivePanel::Expanded;
    let (width, message, action) = match session.panel {
        LivePanel::Started(_) => {
            let (mark, text) = if matches!(session.copy, Some((_, Ok(())))) { ("check", "Copied") } else { ("copy", "Copy link") };
            (278., "Sharing started", primary_icon(t, "share/copy", mark, text).h(28.).on_press(copy))
        }
        LivePanel::Compact => {
            let (width, stack) = audience(t, &session.guests);
            (116. + width, "Live", stack)
        }
        LivePanel::Expanded => (334., "Sharing live", stop(t)),
    };
    let hint = if expanded { "Collapse sharing controls" } else { "Expand sharing controls" };
    let disclosure = el().key("share/toggle").pin(None, None, Some(7.), Some(8.))
        .size(28., 28.).center().radius(9.).focusable(true)
        .expanded(expanded).label(hint).help(hint).felt().hover(t.hover).press_scale(mo::PRESS).motion(mo::HOVER)
        .child(icon("chevron-down", 15., t.ink).key("share/chevron")
            .rotate(if expanded { 0. } else { std::f32::consts::PI }).motion(mo::HOVER))
        .on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() && let Phase::Live(session) = &mut ed.sharing.phase {
                if session.panel == LivePanel::Expanded {
                    ed.sharing.dismiss();
                } else {
                    session.panel = LivePanel::Expanded;
                }
            }
        });
    let footer = row().key("share/status").w_full().h(44.).pl(13.).pr(41.).items_center().gap(6.)
        .child(live_dot(t))
        .child(label(message, ty::MEDIUM, t.ink))
        .child(el().grow(1.)).child(action).child(el().w(1.).h(14.).fill(t.line)).child(disclosure);
    let body = col().key("share/live").w_full().shrink().min_h(0.)
        .children(expanded.then(|| details(t, ed, session, compact)
            .animated_changes().transition(Transition::opacity()).transition_motion(mo::ENTER, mo::FADE_OUT)))
        .children(expanded.then(|| el().w_full().h(1.).fill(t.line)))
        .child(footer);
    (width, body)
}

fn change(t: &Theme, title: &'static str) -> El {
    ghost(t, "share/change", title).on_press(|s: &mut App| Sharing::begin(s, false))
}

fn confirm(t: &Theme, host: &str, can_change: bool, edit: bool) -> El {
    col().key("share/confirm").w_full().gap(13.)
        .child(row().w_full().items_center().gap(8.)
            .child(address(t, host, None)).children(can_change.then(|| change(t, "Change"))))
        .child(access(t, edit))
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

fn choose(t: &Theme, choices: &Choices, selected: Option<usize>, subdomain: &TextEdit, edit: bool, compact: bool) -> El {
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
            panel = panel.child(label("Sheet creates a DNS record and tunnel in Cloudflare. Both remain after sharing stops.", ty::SM, t.muted_fg)
                    .key("share/dns").wrap().w_full())
                .child(access(t, edit));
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

fn setup(t: &Theme, ed: &Editor, compact: bool) -> Option<El> {
    let share = &ed.sharing;
    let (step, heading, body) = match &share.phase {
        Phase::Idle | Phase::Live(_) => return None,
        Phase::Discovering(_) => ("discover", "Share design", progress(t, share, "Checking Cloudflare access…")),
        Phase::Choose(choices, index) => {
            let step = if matches!(choices, Choices::Accounts(_)) { "accounts" } else { "domains" };
            (step, "Set up sharing", choose(t, choices, *index, &share.subdomain, share.edit, compact))
        }
        Phase::Saved(saved) => ("saved", "Share design", confirm(t, &saved.host, true, share.edit)),
        Phase::Reuse(connection) => ("reuse", "Share design", confirm(t, connection.viewer.host(), false, share.edit)),
        Phase::Preparing(_) => ("prepare", "Starting sharing", progress(t, share, "Preparing your link…")),
        Phase::SettingUp(_) => ("setup", "Setting up sharing", progress(t, share, "Creating the Cloudflare tunnel…")),
        Phase::Connecting(..) => ("connect", "Starting sharing", progress(t, share, "Verifying the connection…")),
        Phase::Failed(reason) => ("failed", "Sharing unavailable", failed(t, reason)),
    };
    Some(col().key("share/setup").w_full().shrink().min_h(0.).px(14.).py(if compact { 10. } else { 14. }).gap(if compact { 9. } else { 13. })
        .child(title(t, ed, heading))
        .child(col().key(format!("share/step/{step}")).w_full().shrink().min_h(0.)
            .scroll(ScrollSpec::default()).scroll_edge_fade(5.)
            .animated_changes().motion(rune::Spring::NONE)
            .transition(Transition::offset(0., 3.).combined(Transition::opacity()))
            .transition_motion(mo::FADE_IN, Anim::INSTANT)
            .child(body.instant_changes())))
}

/// Only this surface receives events. The rest of the editor stays interactive
/// throughout setup, connection and the live session.
pub fn panel(t: &Theme, ed: &Editor, available: f32, height: f32, right: f32, bottom: f32) -> Option<El> {
    let compact = height < 410.;
    let (width, body) = match &ed.sharing.phase {
        Phase::Live(session) => live(t, ed, session, compact),
        _ => (364., setup(t, ed, compact)?),
    };
    let [highlight, contact, ambient] = elevation(t);
    let shell = col().key("share/panel").pin(None, None, Some(right), Some(bottom))
        .w(width.min(available)).max_h(height).min_h(0.).hit().role("group").label("Share design")
        .radius(24.).continuous_corners().shadow_outside()
        .box_shadow(contact).box_shadow(ambient).box_shadow(highlight)
        .box_shadow(rune::Shadow { x: 0., y: 16., blur: 42., spread: -12.,
            color: Color::BLACK.alpha(if t.dark { 0.46 } else { 0.13 }), inset: false });
    let shell = if t.dark {
        shell.fill(Color::BLACK)
    } else {
        let top = t.background.mix(Color::WHITE, 0.74);
        if t.vibrancy {
            shell.gradient(top.alpha(0.96), t.background.alpha(0.89)).backdrop_blur(32.)
        } else {
            shell.gradient(top, t.background)
        }
    };
    let shell = rim(t, shell).child(col().w_full().shrink().min_h(0.).clip_rounded(24.).child(body));
    Some(if ed.agent_motion.reduced.get() {
        shell.instant_changes().instant_entrances()
    } else {
        shell.animated_changes().motion(rune::Spring::NONE).frame_motion(mo::ENTER)
            .transition(Transition::offset(0., 8.).combined(Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT)
    })
}
