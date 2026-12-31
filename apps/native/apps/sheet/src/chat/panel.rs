use rune::{El, ScrollSpec, SurfaceFit, Tx, col, el, row, text_input};
use crate::files::DropFiles;
use crate::icons::{agent_logo_color, icon};
use crate::menu::{Anchor, Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, Seg, icon_button, label, secondary, segmented_commit};
use super::{App, Attachment, Chat, Editor, Turn, attachments, choose_mode, connect, settings};

const BODY: rune::TextStyle = rune::TextStyle { weight: 400., ..ty::MEDIUM };

pub(crate) fn preference(t: &Theme, app: &App) -> El {
    let choices = [("canvas", tr!("Canvas")), ("chat", tr!("Canvas + Chat"))].into_iter()
        .map(|(id, name)| Seg { id: id.into(), icon: None, label: name.into(), help: None }).collect();
    let workspace = tr!("Workspace");
    let switch = segmented_commit(t, "settings/agents/workspace", choices,
        if app.prefs.agent_chat { "chat" } else { "canvas" },
        |s, id, _| choose_mode(s, id == "chat")).w(238.).role("group").label(workspace);
    settings::setting(t, workspace, tr!("Chat with a local agent in the left sidebar. External agents work in both layouts."), switch)
}

fn settings(s: &mut App) {
    s.open_settings();
    if let Some(st) = &mut s.settings { st.section = settings::Section::Agents; }
}

pub(super) fn loading(t: &Theme, text: &str) -> El {
    let mut dots = row().gap(3.).h(18.).items_center();
    for i in 0..3 {
        dots = dots.child(el().size(4.,4.).radius(2.).fill(t.selection)
            .looping(rune::LoopSpec::opacity(1.05, i as f64 * 0.14, 0.24, 1.)));
    }
    row().gap(7.).items_center().role("status").child(dots).child(label(text.to_owned(),ty::SM,t.muted_fg).shrink().truncate())
}

pub(super) fn action(t: &Theme, key: &str, glyph: &'static str, text: &'static str) -> El {
    row().key(key).label(text).focusable(true).h(28.).gap(5.).px(7.).items_center()
        .radius(7.).hover(t.hover).felt().press_scale(mo::PRESS)
        .child(icon(glyph, 14., t.muted_fg)).child(label(text, ty::SM, t.muted_fg))
}

fn chooser(t: &Theme, app: &App, width: f32) -> El {
    let providers = app.providers.ready.as_deref().unwrap_or_default();
    let mut list = col().w((width - 40.).min(288.)).gap(7.).items_center()
        .child(label(tr!("Choose an agent"), ty::TITLE, t.ink).mb(8.));
    if app.providers.scanning.is_some() || app.providers.ready.is_none() {
        list = list.child(loading(t, tr!("Looking for local agents…")));
    } else if providers.is_empty() {
        let message = if app.agent_endpoint().is_none() {
            tr!("Check your MCP connection in Settings to start a chat.")
        } else {
            tr!("Set up a local agent in Settings. Claude Code and Codex also need their ACP adapter on your PATH.")
        };
        list = list.child(label(message, BODY, t.muted_fg).wrap().w_full().mb(6.))
            .child(secondary(t, "chat/rescan", tr!("Check again")).on_press(|s: &mut App| s.providers.scan(s.agent_endpoint())));
    } else {
        for p in providers {
            let provider = p.clone();
            let agent = p.agent;
            list = list.child(row().key(format!("chat/start/{}", agent.id())).label(agent.label())
                .help(p.executable.display().to_string()).h(49.).w_full().px(14.).gap(12.).items_center()
                .focusable(true).radius(13.).continuous_corners().fill(t.field).hover(t.secondary)
                .felt().press_scale(mo::PRESS).motion(mo::HOVER)
                .child(el().size(24.,24.).center().child(agent_logo_color(agent, 21., t.ink)))
                .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.))
                .child(icon("chevron-right", 14., t.muted_fg))
                .on_press(move |s: &mut App, tx: &mut Tx| connect(s, provider.clone(), tx)));
        }
    }
    let footer = row().w_full().justify_center().child(action(t,"chat/settings","settings",tr!("Manage agents")).on_press(settings));
    col().w_full().min_h(0.).grow(1.).pb(14.)
        .child(col().key("chat/chooser").w_full().grow(1.).min_h(0.).scroll(ScrollSpec::default())
            .items_center().child(el().grow(1.)).child(list.py(16.)).child(el().grow(1.)))
        .child(footer)
}

fn model_picker(s: &mut App) {
    let Some(ed) = s.editor() else { return };
    let mut menu = Menu::new(Anchor::Above("chat/model".into()), |s, value, _| {
        if let Some(ed) = s.editor_mut() && !ed.chat.busy() && let Some(session) = &ed.chat.session {
            ed.chat.switching = true;
            session.model(value.into());
        }
    });
    let models = &ed.chat.models;
    for (id, name) in &models.choices {
        menu = menu.item(Item::new(id, name).checked(*id == models.current));
    }
    s.menu = Some(menu);
}

fn strip(t: &Theme, items: &[Attachment], editing: bool) -> El {
    let mut strip = row().w_full().items_center().gap(6.);
    for (i, a) in items.iter().enumerate() {
        let mut tile = el().size(42.,42.).radius(8.).clip_rounded(8.).center().fill(t.secondary).help(a.name.clone());
        tile = match &a.preview {
            Some(px) => tile.pixels_fit(px, SurfaceFit::Fill),
            None => tile.child(col().w_full().items_center().child(icon("file", 14., t.ink))
                .child(label(a.name.clone(), ty::XS, t.ink).max_w(38.).truncate())),
        };
        if editing {
            tile = tile.key(format!("chat/remove/{i}")).focusable(true).label(tr!("Remove {{0}}", a.name))
                .child(el().size(16.,16.).absolute(25.,1.).center().radius(8.).fill(t.float).child(icon("x",11.,t.ink)))
                .on_press(move |s: &mut App| if let Some(ed) = s.editor_mut() && i < ed.chat.attachments.len() {
                    ed.chat.attachments.remove(i);
                });
        }
        strip = strip.child(tile);
    }
    strip
}

fn submit(s: &mut App, tx: &mut Tx) { s.with_editor(|ed, db| ed.ask(db,tx)); }

fn composer(t: &Theme, ed: &Editor) -> El {
    let c = &ed.chat;
    let input = text_input(&c.draft, BODY).key("chat/draft").label(tr!("Message agent")).w_full().color(t.ink)
        .placeholder(tr!("Ask for a design change…"), t.muted_fg)
        .on_input_paste(attachments::paste)
        .on_edit(|s: &mut App| s.editor_edit(|ed| Some(&mut ed.chat.draft)))
        .on_submit(submit);
    let mut form = col().key("chat/composer").w_full().padding(10.).gap(9.).radius(16.).continuous_corners()
        .fill(t.float).border(1.,t.input)
        .on_files(|_,_,_,_| (), |s,_,files,_| attachments::drop_files(s,files));
    if let Some(turn) = c.follow.and_then(|i| c.turns.get(i)) {
        form = form.child(row().w_full().gap(5.).items_center().child(icon("message-square",13.,t.selection))
            .child(label(turn.question.clone(),ty::SM,t.muted_fg).grow(1.).min_w(0.).truncate())
            .child(icon_button(t,"chat/unfollow","x",tr!("Cancel")).size(18.,18.)
                .on_press(|s: &mut App| if let Some(ed) = s.editor_mut() { ed.chat.follow = None; })));
    }
    if let Some(id) = &ed.selected {
        let name = ed.doc.layer_name(id);
        let count = ed.selection().count();
        let name = if count > 1 { tr!("{{0}} layers", count) } else { name };
        form = form.child(row().gap(5.).items_center()
            .child(icon("layers", 13., t.selection)).child(label(name, ty::SM, t.selection).shrink().min_w(0.).truncate()));
    }
    if !c.attachments.is_empty() { form = form.child(strip(t, &c.attachments, true)); }
    if c.loading.is_some() { form = form.child(loading(t,tr!("Loading…"))); }
    let mut controls = row().w_full().items_center().gap(5.)
        .child(icon_button(t, "chat/attach", "plus", tr!("Attach files")).label(tr!("Attach files"))
            .disabled(!c.ready || c.loading.is_some() || c.attachments.len() >= 4).on_press(attachments::pick))
        .child(el().grow(1.));
    let model = c.models.choices.iter().find(|(id,_)| id == &c.models.current).map(|(_,n)| n.as_str()).unwrap_or(&c.models.current);
    if !model.is_empty() {
        let name = if c.switching { tr!("Switching…") } else { model };
        controls = controls.child(row().key("chat/model").label(tr!("Choose model")).help(model.to_owned())
            .h(28.).shrink().min_w(0.).px(6.).items_center().gap(4.).radius(7.).focusable(true).hover(t.hover)
            .disabled(c.busy() || c.models.choices.is_empty())
            .child(label(name.to_owned(), ty::SM, t.ink).truncate().shrink().min_w(0.))
            .child(icon("chevron-down", 12., t.muted_fg)).on_press(model_picker));
    }
    let button = el().size(29.,29.).radius(10.).continuous_corners().focusable(true).felt().press_scale(mo::PRESS).center();
    let send = if c.started.is_some() {
        button.key("chat/stop").label(tr!("Stop response")).help(tr!("Stop response")).fill(t.ink).disabled(c.stopping)
            .child(icon("stop", 14., t.surface))
            .on_press(|s: &mut App| if let Some(ed) = s.editor_mut() { ed.chat.cancel(); })
    } else {
        button.key("chat/send").label(tr!("Send message")).help(tr!("Send message"))
            .fill(if c.can_send() { t.selection } else { t.secondary }).disabled(!c.can_send())
            .child(icon("send", 16., if c.can_send() { rune::Color::WHITE } else { t.muted_fg }))
            .on_press(submit)
    };
    form.child(rune::auto_grow(input, 2, 6).w_full()).child(controls.child(send))
}

fn turn(t: &Theme, ed: &Editor, msg: &Turn, i: usize, width: f32) -> El {
    let mut prompt = col().max_w_frac(0.94).gap(5.).radius(14.).continuous_corners().px(12.).py(9.).fill(t.field);
    if !msg.selection.is_empty() {
        prompt = prompt.child(row().gap(4.).items_center().child(icon("layers", 12., t.muted_fg))
            .child(label(msg.selection.clone(), ty::XS, t.muted_fg).shrink().min_w(0.).truncate()));
    }
    if !msg.attachments.is_empty() { prompt = prompt.child(strip(t, &msg.attachments, false)); }
    if !msg.question.is_empty() { prompt = prompt.child(label(msg.question.clone(), BODY, t.ink).wrap().selectable(true)); }
    let mut body = col().key(format!("chat/turn/{i}")).w_full().gap(10.)
        .child(row().w_full().justify_end().child(prompt));
    if !msg.steps.is_empty() {
        let count = msg.steps.len();
        let summary = if count == 1 { tr!("1 step").to_owned() } else { tr!("{{0}} steps", count) };
        let summary = if msg.stop.is_some() { tr!("{{0}} · {{1}}s", summary, msg.seconds) } else { summary };
        body = body.child(row().key(format!("chat/steps/{i}")).h(22.).items_center().gap(4.).focusable(true)
            .child(icon(if msg.expanded { "chevron-down" } else { "chevron-right" }, 12., t.muted_fg))
            .child(label(summary, ty::SM, t.muted_fg)).on_press(move |s: &mut App| {
                if let Some(m) = s.editor_mut().and_then(|ed| ed.chat.turns.get_mut(i)) { m.expanded = !m.expanded; }
            }));
        if msg.expanded {
            for step in &msg.steps {
                let (glyph, color) = match step.status.as_deref() {
                    Some("failed") => ("x",t.destructive),
                    Some("completed") => ("check",t.success),
                    _ => ("loader-ring",t.muted_fg),
                };
                body = body.child(row().w_full().items_center().gap(6.).pl(5.).child(icon(glyph,12.,color))
                    .child(label(step.title.as_deref().unwrap_or(&step.id).to_owned(),ty::SM,t.muted_fg).min_w(0.).grow(1.).wrap()));
            }
        }
    }
    if !msg.reply.is_empty() { body = body.child(label(msg.reply.clone(), BODY, t.ink).w_full().wrap().selectable(true)); }
    body = body.children(super::review::card(t, ed, i, width));
    match msg.stop.as_deref() {
        None if !ed.chat.permissions.is_empty() => body,
        None => {
            let progress = msg.steps.iter().rev().find(|step| !matches!(step.status.as_deref(),Some("completed"|"failed")))
                .and_then(|step| step.title.as_deref()).unwrap_or(tr!("Working…"));
            body.child(loading(t, progress))
        },
        Some("cancelled") => body.child(label(tr!("Stopped"), ty::SM, t.muted_fg)),
        Some("end_turn" | "error") => body,
        Some(reason) => body.child(label(tr!("Stopped · {{0}}", reason), ty::SM, t.muted_fg)),
    }
}

fn permission(t: &Theme, c: &Chat) -> Option<El> {
    let p = c.permissions.front()?;
    let mut card = col().w_full().padding(12.).gap(8.).fill(t.field).radius(12.)
        .child(label(tr!("Permission requested"), ty::LABEL, t.muted_fg))
        .child(label(p.title.clone(), ty::MEDIUM, t.ink).w_full().wrap());
    if !p.detail.is_empty() { card = card.child(label(p.detail.clone(),ty::MONO_XS,t.ink).w_full().wrap().selectable(true)); }
    for (id, name) in &p.options {
        let option = id.clone();
        card = card.child(secondary(t, &format!("chat/permission/{id}"), name.clone()).w_full()
            .on_press(move |s: &mut App| if let Some(e) = s.editor_mut() { e.chat.answer(Some(option.clone())); }));
    }
    if !p.options.is_empty() { return Some(card); }
    Some(card.child(secondary(t, "chat/deny", tr!("Cancel")).w_full()
        .on_press(|s: &mut App| if let Some(e) = s.editor_mut() { e.chat.answer(None); })))
}

pub(crate) fn view(t: &Theme, app: &App, ed: &Editor, width: f32) -> El {
    let c = &ed.chat;
    let Some(provider) = &c.provider else { return chooser(t, app, width) };
    let agent = provider.agent;
    let header = row().w_full().h(42.).pl(6.).items_center().gap(8.)
        .child(agent_logo_color(agent, 18., t.ink))
        .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
        .child(icon_button(t, "chat/new", "pencil-line", tr!("New chat")).label(tr!("New chat"))
            .disabled(c.started.is_some())
            .on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() { ed.chat = Chat::default(); }
                s.providers.scan(s.agent_endpoint());
            }))
        .child(icon_button(t,"chat/settings","settings",tr!("Manage agents")).on_press(settings));
    let mut thread = col().key("chat/thread").w_full().grow(1.).min_h(0.).px(5.).py(12.).gap(22.)
        .scroll(ScrollSpec { stick_bottom: true, ..Default::default() }).scroll_edge_fade(8.);
    if c.turns.is_empty() && c.session.is_some() {
        let hint = if c.ready { label(tr!("Select layers on the canvas to include them in your message."),BODY,t.muted_fg).wrap().w_full() }
            else { loading(t,tr!("Connecting…")) };
        thread = thread.child(col().w_full().gap(6.).child(label(ed.design.name.clone(),ty::MEDIUM,t.ink).truncate())
            .child(hint));
    }
    for (i, msg) in c.turns.iter().enumerate() { thread = thread.child(turn(t, ed, msg, i, width)); }
    thread = thread.children(permission(t,c));
    if let Some(error) = &c.error {
        let mut note = col().w_full().gap(8.).child(label(error.clone(), ty::SM, t.destructive).wrap().w_full().selectable(true));
        if c.session.is_none() {
            let retry = provider.clone();
            note = note.child(label(tr!("Check the agent’s sign-in and ACP setup, then reconnect."),ty::SM,t.muted_fg).w_full().wrap())
                .child(secondary(t, "chat/retry", tr!("Reconnect")).on_press(move |s: &mut App, tx: &mut Tx| connect(s, retry.clone(), tx)));
        }
        thread = thread.child(note);
    }
    col().w_full().px(10.).pb(10.).min_h(0.).grow(1.).child(header).child(thread).child(composer(t,ed))
}
