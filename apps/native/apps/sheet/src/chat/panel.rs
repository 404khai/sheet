use super::picker;
use super::{App, Attachment, Editor, Turn, attachments, choose_mode, connect, settings};
use crate::files::DropFiles;
use crate::icons::{agent_logo_color, icon};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, Seg, icon_button, label, secondary, segmented_commit};
use rune::{El, ScrollSpec, SurfaceFit, Tx, col, el, row, text_input};

pub(super) const BODY: rune::TextStyle = rune::TextStyle { weight: 400., ..ty::MEDIUM };

pub(crate) fn preference(t: &Theme, app: &App) -> El {
    let choices = [("canvas", tr!("Canvas")), ("chat", tr!("Canvas + Chat"))]
        .into_iter()
        .map(|(id, name)| Seg { id: id.into(), icon: None, label: name.into(), help: None })
        .collect();
    let workspace = tr!("Workspace");
    let switch = segmented_commit(
        t,
        "settings/agents/workspace",
        choices,
        if app.prefs.agent_chat { "chat" } else { "canvas" },
        |s, id, _| choose_mode(s, id == "chat"),
    )
    .w(238.)
    .role("group")
    .label(workspace);
    let busy = super::in_progress(app);
    let hint = if busy {
        tr!("Finish or stop the active chat before switching layouts.")
    } else {
        tr!("Chat with a local agent in the left sidebar. External agents work in both layouts.")
    };
    settings::setting(t, workspace, hint, switch.disabled(busy))
}

fn settings(s: &mut App) {
    s.open_settings();
    if let Some(st) = &mut s.settings {
        st.section = settings::Section::Agents;
    }
}

pub(super) fn loading(t: &Theme, text: &str) -> El {
    let mut dots = row().gap(3.).h(18.).items_center();
    for i in 0..3 {
        dots = dots.child(el().size(4., 4.).radius(2.).fill(t.selection).looping(rune::LoopSpec::opacity(
            1.05,
            i as f64 * 0.14,
            0.24,
            1.,
        )));
    }
    row()
        .gap(7.)
        .items_center()
        .role("status")
        .child(dots)
        .child(label(text.to_owned(), ty::SM, t.muted_fg).shrink().truncate())
}

pub(super) fn action(t: &Theme, key: &str, glyph: &'static str, text: &'static str) -> El {
    row()
        .key(key)
        .label(text)
        .focusable(true)
        .h(28.)
        .gap(5.)
        .px(7.)
        .items_center()
        .radius(7.)
        .hover(t.hover)
        .felt()
        .press_scale(mo::PRESS)
        .child(icon(glyph, 14., t.muted_fg))
        .child(label(text, ty::SM, t.muted_fg))
}

// The same selection handles and pointer as the canvas, framing a speech bubble.
fn mark(t: &Theme) -> El {
    let ink = t.selection;
    let mut art = crate::widgets::blank_canvas(t)
        .size(174., 82.)
        .fill(rune::Color::TRANSPARENT)
        .mask_fade_x(0.27, 0.27)
        .a11y_hidden()
        .inert()
        .animated_changes();
    let mut frame = el()
        .size(64., 48.)
        .absolute(55., 13.)
        .border(1., ink.alpha(0.7))
        .center()
        .child(icon("message-square", 40., ink))
        .child(
            row()
                .absolute(23., 21.)
                .gap(3.)
                .children((0..3).map(|_| el().size(4., 4.).radius(2.).fill(rune::Color::WHITE))),
        );
    for (x, y) in [(0., 0.), (64., 0.), (0., 48.), (64., 48.)] {
        frame = frame.child(el().absolute(x - 3., y - 3.).size(6., 6.).radius(1.).fill(t.float).border(1., ink));
    }
    art = art.child(
        frame
            .key("chat/selection")
            .transition(rune::Transition::scale(0.9).combined(rune::Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT)
            .enter_in_instant(),
    );
    art.child(
        crate::icons::cursor_mark(26., rune::Color::srgb(0xff754b))
            .absolute(109., 49.)
            .key("chat/cursor")
            .transition(rune::Transition::offset(8., 6.).combined(rune::Transition::opacity()))
            .enter_delay(0.07)
            .transition_motion(mo::ENTER, mo::EXIT)
            .enter_in_instant(),
    )
}

pub(super) fn arrive(e: El) -> El {
    e.transition(rune::Transition::offset(0., 5.).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, rune::Anim::INSTANT)
        .enter_in_instant()
}

fn chooser(t: &Theme, app: &App, width: f32) -> El {
    let providers = app.providers.ready.as_deref().unwrap_or_default();
    let mut list = col()
        .w((width - 40.).min(280.))
        .gap(7.)
        .items_center()
        .animated_changes()
        .child(mark(t))
        .child(label(tr!("Choose an agent"), ty::TITLE, t.ink).mb(11.));
    if app.providers.scanning.is_some() || app.providers.ready.is_none() {
        list = list.child(loading(t, tr!("Looking for local agents…")));
    } else if providers.is_empty() {
        let message = if app.agent_endpoint().is_none() {
            tr!("Check your MCP connection in Settings to start a chat.")
        } else {
            tr!("Set up a local agent in Settings. Claude Code and Codex also need their ACP adapter on your PATH.")
        };
        list = list.child(label(message, BODY, t.muted_fg).wrap().w_full().mb(6.)).child(
            secondary(t, "chat/rescan", tr!("Check again"))
                .on_press(|s: &mut App| s.providers.scan(s.agent_endpoint())),
        );
    } else {
        for (index, p) in providers.iter().enumerate() {
            let provider = p.clone();
            let agent = p.agent;
            list = list.child(
                arrive(
                    row()
                        .key(format!("chat/start/{}", agent.id()))
                        .label(agent.label())
                        .help(p.executable.display().to_string())
                        .h(49.)
                        .w_full()
                        .px(14.)
                        .gap(12.)
                        .items_center()
                        .focusable(true)
                        .radius(13.)
                        .continuous_corners()
                        .fill(t.field)
                        .hover(t.secondary)
                        .felt()
                        .press_scale(mo::PRESS)
                        .motion(mo::HOVER)
                        .hover_group_pointer()
                        .child(
                            el().size(24., 24.)
                                .center()
                                .group_scale(1.1)
                                .group_motion(mo::LIFT, mo::HOVER)
                                .child(agent_logo_color(agent, 21., t.ink)),
                        )
                        .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.))
                        .child(icon("arrow-right", 14., t.muted_fg).group_color(t.ink)),
                )
                .enter_delay(0.035 * index as f32)
                .on_press(move |s: &mut App, tx: &mut Tx| connect(s, provider.clone(), tx)),
            );
        }
    }
    let footer = row()
        .w_full()
        .justify_center()
        .child(action(t, "chat/settings", "settings", tr!("Manage agents")).on_press(settings));
    col()
        .key("chat/picker")
        .w_full()
        .min_h(0.)
        .grow(1.)
        .pb(14.)
        .children(app.editor().is_some_and(|e| e.chat.choosing).then(|| {
            row().w_full().px(10.).child(action(t, "chat/back", "chevron-left", tr!("Back to chat")).on_press(
                |s: &mut App| {
                    if let Some(ed) = s.editor_mut() {
                        ed.chat.choosing = false;
                    }
                },
            ))
        }))
        .child(
            col()
                .key("chat/chooser")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .items_center()
                .child(el().grow(1.))
                .child(list.py(16.))
                .child(el().grow(1.)),
        )
        .child(footer)
}

fn strip(t: &Theme, items: &[Attachment], editing: bool) -> El {
    let mut strip = row()
        .key("chat/attachments")
        .w_full()
        .h(52.)
        .items_center()
        .gap(6.)
        .scroll_x()
        .scroll_x_wheel(true)
        .animated_changes();
    for (i, a) in items.iter().enumerate() {
        let mut tile =
            el().size(52., 52.).radius(11.).clip_rounded(11.).center().fill(t.secondary).help(a.name.clone());
        tile = match &a.preview {
            Some(px) => tile.pixels_fit(px, SurfaceFit::Fill),
            None => {
                let (glyph, tint) = match a.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
                    "pdf" => ("file", t.destructive),
                    "pptx" => ("file", t.component),
                    "csv" | "xlsx" => ("grid", t.success),
                    "json" | "css" | "html" => ("code-xml", t.success),
                    _ => ("file", t.selection),
                };
                tile.fill(t.float).border(1., t.edge).child(
                    col()
                        .w_full()
                        .px(5.)
                        .gap(7.)
                        .child(icon(glyph, 16., tint))
                        .child(label(a.name.clone(), ty::XS, t.ink).w_full().truncate()),
                )
            }
        };
        if editing {
            tile = tile
                .key(format!("chat/remove/{i}"))
                .focusable(true)
                .felt()
                .press_scale(0.94)
                .hover_brightness(1.08)
                .label(tr!("Remove {{0}}", a.name))
                .child(
                    el().size(16., 16.)
                        .absolute(33., 3.)
                        .center()
                        .radius(8.)
                        .fill(t.float)
                        .child(icon("x", 11., t.ink)),
                )
                .on_press(move |s: &mut App| {
                    if let Some(ed) = s.editor_mut()
                        && i < ed.chat.attachments.len()
                    {
                        ed.chat.attachments.remove(i);
                    }
                });
        }
        strip = strip.child(arrive(tile));
    }
    strip
}

fn submit(s: &mut App, tx: &mut Tx) {
    s.with_editor(|ed, db| ed.ask(db, tx));
}

fn composer(t: &Theme, ed: &Editor, width: f32) -> El {
    let c = &ed.chat;
    let input = text_input(&c.draft, BODY)
        .key("chat/draft")
        .label(tr!("Message agent"))
        .w_full()
        .color(t.ink)
        .placeholder(tr!("Ask for a design change…"), t.muted_fg)
        .on_input_paste(attachments::paste)
        .on_edit(|s: &mut App| s.editor_edit(|ed| Some(&mut ed.chat.draft)))
        .on_input_change(picker::changed)
        .on_input_selection(picker::changed)
        .on_submit(submit);
    let mut form = col()
        .key("chat/composer")
        .w_full()
        .px(11.)
        .pt(13.)
        .pb(10.)
        .gap(12.)
        .radius(19.)
        .continuous_corners()
        .fill(t.float)
        .border(0.75, t.input)
        .box_shadow(crate::theme::elevation(t)[1])
        .focus_within_ring(1., 0., t.selection.alpha(0.5))
        .animated_changes()
        .on_files(|_, _, _, _| (), |s, _, files, _| attachments::drop_files(s, files));
    if let Some(turn) = c.follow.and_then(|i| c.turns.get(i)) {
        form = form.child(
            row()
                .w_full()
                .gap(5.)
                .items_center()
                .child(icon("message-square", 13., t.selection))
                .child(label(turn.question.clone(), ty::SM, t.muted_fg).grow(1.).min_w(0.).truncate())
                .child(icon_button(t, "chat/unfollow", "x", tr!("Cancel")).size(18., 18.).on_press(|s: &mut App| {
                    if let Some(ed) = s.editor_mut() {
                        ed.chat.follow = None;
                    }
                })),
        );
    }
    if !c.targets.is_empty() {
        form = form.child(picker::references(t, ed, width));
    }
    if !c.attachments.is_empty() {
        form = form.child(strip(t, &c.attachments, true));
    }
    if c.loading.is_some() {
        form = form.child(
            row()
                .gap(8.)
                .items_center()
                .child(
                    el().size(52., 52.)
                        .center()
                        .radius(11.)
                        .border(1., t.selection.alpha(0.5))
                        .child(icon("loader-ring", 20., t.selection).looping(rune::LoopSpec::rotation(0.85))),
                )
                .child(label(tr!("Preparing attachments…"), ty::SM, t.muted_fg)),
        );
    }
    let mut controls = row()
        .key("chat/controls")
        .w_full()
        .items_center()
        .gap(4.)
        .animated_changes()
        .child(
            icon_button(t, "chat/attach", "plus", tr!("Attach files"))
                .radius(15.)
                .size(30., 30.)
                .fill(t.field)
                .label(tr!("Attach files"))
                .disabled(c.loading.is_some() || c.attachments.len() >= 4 || !c.ready)
                .on_press(attachments::pick),
        )
        .child(
            el().key("chat/mention")
                .label(tr!("Mention a frame"))
                .help(tr!("Mention a frame"))
                .size(26., 28.)
                .center()
                .radius(10.)
                .hover(t.hover)
                .focusable(true)
                .felt()
                .press_scale(0.92)
                .child(label("@", rune::TextStyle { size: 17., ..ty::MEDIUM }, t.muted_fg))
                .on_press(picker::mention),
        )
        .child(el().grow(1.));
    if c.session.is_some() && !c.ready {
        controls = controls.child(
            row()
                .gap(5.)
                .items_center()
                .child(icon("loader-ring", 13., t.selection).looping(rune::LoopSpec::rotation(0.9)))
                .child(label(tr!("Connecting…"), ty::SM, t.muted_fg)),
        );
    } else {
        controls = controls.children(picker::trigger(t, c));
    }
    let button = el()
        .size(29., 29.)
        .radius(14.5)
        .focusable(true)
        .felt()
        .press_scale(0.9)
        .center()
        .motion(mo::HOVER)
        .transition(rune::Transition::scale(0.88).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, rune::Anim::INSTANT);
    let send = if c.started.is_some() {
        button
            .key("chat/stop")
            .label(tr!("Stop response"))
            .help(tr!("Stop response"))
            .fill(t.ink)
            .disabled(c.stopping)
            .child(icon("stop", 14., t.surface))
            .on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.chat.cancel();
                }
            })
    } else {
        button
            .key("chat/send")
            .label(tr!("Send message"))
            .help(tr!("Send message"))
            .fill(if c.can_send() && !c.picker.open() { t.selection } else { t.secondary })
            .disabled(!c.can_send() || c.picker.open())
            .child(rune::icon(&SEND, 16.).color(if c.can_send() { rune::Color::WHITE } else { t.muted_fg }))
            .on_press(submit)
    };
    static SEND: rune::Icon = rune::Icon::svg(
        "chat-up",
        r#"<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M10 17V3M4 9l6-6 6 6"/></svg>"#,
    );
    let form = form.child(rune::auto_grow(input, 2, 5).w_full()).child(controls.child(send));
    let mut context = row().w_full().h(31.).items_center().gap(6.).px(12.);
    if let Some(branch) = ed.git.branch.as_ref() {
        context = context
            .child(icon("git-branch", 12., t.muted_fg))
            .child(label(branch.clone(), ty::XS, t.muted_fg).max_w(82.).truncate());
    }
    let page = ed
        .page
        .as_deref()
        .map(|id| ed.doc.layer_name(id))
        .or_else(|| ed.doc.metadata.page_one_name.clone())
        .unwrap_or_else(|| tr!("Page 1").to_owned());
    context = context
        .child(icon("file", 12., t.muted_fg))
        .child(label(ed.design.name.clone(), ty::SM, t.muted_fg).min_w(0.).shrink().truncate())
        .child(label("/", ty::SM, t.muted_fg))
        .child(label(page.to_owned(), ty::SM, t.muted_fg).min_w(0.).shrink().truncate());
    col()
        .w_full()
        .animated_changes()
        .child(el().w_full().px(9.).child(context.radius(13.).fill(t.field).pb(7.).h(39.)))
        .child(form.mt(-9.))
}

fn turn(t: &Theme, ed: &Editor, msg: &Turn, i: usize, width: f32) -> El {
    let mut prompt = col().max_w_frac(0.94).gap(5.).radius(14.).continuous_corners().px(12.).py(9.).fill(t.field);
    if !msg.selection.is_empty() {
        prompt = prompt.child(
            row()
                .gap(4.)
                .items_center()
                .child(icon("layers", 12., t.muted_fg))
                .child(label(msg.selection.clone(), ty::XS, t.muted_fg).shrink().min_w(0.).truncate()),
        );
    }
    if !msg.attachments.is_empty() {
        prompt = prompt.child(strip(t, &msg.attachments, false));
    }
    if !msg.question.is_empty() {
        prompt = prompt.child(label(msg.question.clone(), BODY, t.ink).wrap().selectable(true));
    }
    let mut body = arrive(col().key(format!("chat/turn/{i}")).w_full().gap(12.).animated_changes())
        .child(row().w_full().justify_end().child(prompt));
    if !msg.steps.is_empty() {
        let count = msg.steps.len();
        let summary = if count == 1 { tr!("1 step").to_owned() } else { tr!("{{0}} steps", count) };
        let summary =
            if msg.stop.is_some() || msg.seconds > 0 { tr!("{{0}} · {{1}}s", summary, msg.seconds) } else { summary };
        body = body.child(
            row()
                .key(format!("chat/steps/{i}"))
                .h(22.)
                .items_center()
                .gap(4.)
                .focusable(true)
                .child(icon(if msg.expanded { "chevron-down" } else { "chevron-right" }, 12., t.muted_fg))
                .child(label(summary, ty::SM, t.muted_fg))
                .on_press(move |s: &mut App| {
                    if let Some(m) = s.editor_mut().and_then(|ed| ed.chat.turns.get_mut(i)) {
                        m.expanded = !m.expanded;
                    }
                }),
        );
        if msg.expanded {
            for step in &msg.steps {
                let (glyph, color) = match step.status.as_deref() {
                    Some("failed") => ("x", t.destructive),
                    Some("completed") => ("check", t.success),
                    _ => ("loader-ring", t.muted_fg),
                };
                let status = icon(glyph, 12., color);
                let status = if glyph == "loader-ring" && msg.stop.is_none() {
                    status.looping(rune::LoopSpec::rotation(0.9))
                } else {
                    status
                };
                body = body.child(
                    arrive(row().key(format!("chat/step/{}", step.id)).w_full().items_center().gap(6.).pl(5.))
                        .child(status)
                        .child(
                            label(step.title.as_deref().unwrap_or(&step.id).to_owned(), ty::SM, t.muted_fg)
                                .min_w(0.)
                                .grow(1.)
                                .wrap(),
                        ),
                );
            }
        }
    }
    if !msg.reply.is_empty() {
        let streaming = msg.stop.is_none();
        let reduced = ed.agent_motion.reduced.get();
        let reply =
            rune::memo(format!("chat/markdown/{}", msg.id), (msg.reply.len(), streaming, reduced, t.dark), || {
                let style = rune_kit_core::MarkdownStyle::neutral(t.dark)
                    .text(t.ink)
                    .muted(t.muted_fg)
                    .body_font(BODY)
                    .heading_font(1, ty::TITLE)
                    .heading_font(2, ty::MEDIUM)
                    .heading_font(3, ty::MEDIUM)
                    .list(17., 4.)
                    .paragraph_margin(0., 7.)
                    .code_block_font(ty::MONO_SM)
                    .inline_code_bg(t.field);

                let reply = rune_kit_core::Markdown::new(msg.reply.clone()).selectable(true).streaming(streaming);
                let reply = if streaming && !reduced { reply.reveal(0.13) } else { reply.streaming_motion(false) };
                reply.render(&style).w_full().min_w(0.)
            });
        body = body.child(arrive(reply));
    }
    if let Some(card) = super::review::card(t, ed, i, width) {
        body = body.child(card);
    } else if msg.stop.is_some() && !msg.reply.is_empty() {
        body = body.child(row().w_full().items_center().justify_end().child(follow_up(t, i)));
    }
    match msg.stop.as_deref() {
        None if !ed.chat.permissions.is_empty() => body,
        None => {
            let progress = msg
                .steps
                .iter()
                .rev()
                .find(|step| !matches!(step.status.as_deref(), Some("completed" | "failed")))
                .and_then(|step| step.title.as_deref())
                .unwrap_or(tr!("Working…"));
            body.child(loading(t, if ed.chat.stopping { tr!("Stopping…") } else { progress }).key("chat/progress"))
        }
        Some("cancelled") => body.child(label(tr!("Stopped"), ty::SM, t.muted_fg)),
        Some("end_turn" | "error") => body,
        Some(reason) => body.child(label(tr!("Stopped · {{0}}", reason), ty::SM, t.muted_fg)),
    }
}

pub(super) fn follow_up(t: &Theme, i: usize) -> El {
    icon_button(t, &format!("chat/follow/{i}"), "message-square", tr!("Follow up"))
        .label(tr!("Follow up"))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(ed) = s.editor_mut() {
                ed.chat.follow = Some(i);
                tx.focus("chat/draft", false);
            }
        })
}

pub(crate) fn view(t: &Theme, app: &App, ed: &Editor, width: f32) -> El {
    let c = &ed.chat;
    let Some(provider) = c.provider.as_ref().filter(|_| !c.choosing) else { return chooser(t, app, width) };
    let agent = provider.agent;
    let header = row()
        .w_full()
        .h(42.)
        .pl(6.)
        .items_center()
        .gap(8.)
        .child(agent_logo_color(agent, 18., t.ink))
        .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
        .child(
            icon_button(t, "chat/new", "pencil-line", tr!("New chat"))
                .label(tr!("New chat"))
                .disabled(c.started.is_some() || !c.permissions.is_empty())
                .on_press(|s: &mut App| {
                    if let Some(ed) = s.editor_mut() {
                        ed.chat.choosing = true;
                    }
                    s.providers.scan(s.agent_endpoint());
                }),
        )
        .child(icon_button(t, "chat/settings", "settings", tr!("Manage agents")).on_press(settings));
    let mut thread = col()
        .key("chat/thread")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(5.)
        .py(12.)
        .gap(22.)
        .animated_changes()
        .scroll(ScrollSpec::default())
        .maintain_visible_content_position(rune::MaintainVisibleContentPosition::follow_bottom(28.))
        .scroll_edge_fade(8.);
    if c.turns.is_empty() && c.session.is_some() && !c.picker.open() && c.draft.text.is_empty() {
        thread =
            thread.child(el().key("chat/lead").grow(1.)).child(starters(t, ed)).child(el().key("chat/tail").grow(1.));
    }
    for i in 0..=c.turns.len() {
        if c.session_breaks.contains(&i) {
            thread = thread.child(
                col()
                    .key(format!("chat/session-break/{i}"))
                    .w_full()
                    .gap(5.)
                    .child(el().w_full().h(1.).fill(t.line))
                    .child(label(tr!("New session"), ty::MEDIUM, t.ink))
                    .child(
                        label(
                            tr!("The agent can’t see earlier messages. Use Follow up to share a reply."),
                            ty::SM,
                            t.muted_fg,
                        )
                        .w_full()
                        .wrap(),
                    ),
            );
        }
        if let Some(msg) = c.turns.get(i) {
            thread = thread.child(turn(t, ed, msg, i, width));
        }
    }
    thread = thread.children(super::approval::card(t, c));
    if let Some(error) = &c.error {
        let mut note = col()
            .key("chat/error")
            .w_full()
            .padding(13.)
            .radius(13.)
            .fill(t.field)
            .gap(8.)
            .child(label(error.clone(), ty::MEDIUM, t.ink).wrap().w_full().selectable(true));
        if c.session.is_none() {
            let retry = provider.clone();
            note = note
                .child(
                    label(tr!("Check sign-in and ACP setup. Reconnecting starts a fresh session."), ty::SM, t.muted_fg)
                        .w_full()
                        .wrap(),
                )
                .child(
                    secondary(t, "chat/retry", tr!("Reconnect"))
                        .on_press(move |s: &mut App, tx: &mut Tx| connect(s, retry.clone(), tx)),
                );
        }
        thread = thread.child(note);
    }
    arrive(col().key("chat/session").w_full().px(10.).pb(10.).min_h(0.).grow(1.))
        .child(header)
        .child(thread)
        .child(composer(t, ed, width))
}

fn starters(t: &Theme, ed: &Editor) -> El {
    let blank = ed.doc.nodes.is_empty();
    let options = if blank {
        [
            ("frame-tool", tr!("Start a landing page"), tr!("Design a landing page for ")),
            ("layers", tr!("Create a mobile screen"), tr!("Create a mobile screen for ")),
        ]
    } else {
        [
            (
                "layers",
                tr!("Review the layout"),
                tr!("Review the layout and suggest three ways to improve the visual hierarchy."),
            ),
            (
                "frame-tool",
                tr!("Adapt for mobile"),
                tr!("Create a mobile version next to the original, keeping its visual style."),
            ),
        ]
    };
    let mut group =
        col().w_full().gap(6.).items_center().child(label(tr!("What should we design?"), ty::TITLE, t.ink).mb(8.));
    for (i, (glyph, name, prompt)) in options.into_iter().enumerate() {
        group = group.child(
            row()
                .key(format!("chat/suggest/{i}"))
                .gap(7.)
                .h(32.)
                .px(12.)
                .radius(16.)
                .items_center()
                .focusable(true)
                .label(name)
                .hover(t.secondary)
                .fill(t.field)
                .felt()
                .press_scale(mo::PRESS)
                .child(icon(glyph, 14., t.muted_fg))
                .child(label(name, ty::SM, t.ink))
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    if let Some(ed) = s.editor_mut() {
                        let draft = &mut ed.chat.draft;
                        let prefix = draft.text.trim_end();
                        *draft = rune::TextEdit::new(if prefix.is_empty() {
                            prompt.to_owned()
                        } else {
                            format!("{prefix}\n{prompt}")
                        });
                        tx.focus("chat/draft", false);
                    }
                }),
        );
    }
    arrive(group.key("chat/suggestions"))
}

/// Only shown for agents already pointing at this library. Copying an install
/// command never runs it or changes the user's agent configuration.
pub(crate) fn setup(t: &Theme, agent: sheet_setup::Agent, installed: bool) -> El {
    use sheet_setup::Agent;
    if installed {
        return row().gap(5.).items_center().child(icon("check", 14., t.success)).child(label(
            tr!("Chat ready"),
            ty::SM,
            t.muted_fg,
        ));
    }
    let package = match agent {
        Agent::ClaudeCode => "@agentclientprotocol/claude-agent-acp",
        Agent::Codex => "@agentclientprotocol/codex-acp",
        Agent::Pi => "pi-acp",
        Agent::VsCode | Agent::PrimeAgent => return label(tr!("External only"), ty::SM, t.muted_fg),
        _ => return label(tr!("Install the CLI to chat"), ty::SM, t.muted_fg),
    };
    let command = format!("npm install -g {package}");
    action(t, &format!("chat/install/{}", agent.id()), "copy", tr!("Copy ACP install command"))
        .help(command.clone())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.cancel_pending_copy();
            tx.copy_then(command.clone(), |s: &mut App, result, _| {
                if let Some(st) = s.settings.as_mut() {
                    let info = if result.is_ok() {
                        tr!("Run the copied command in a terminal, then check the connection again.")
                    } else {
                        tr!("Couldn’t copy. Check clipboard access and try again.")
                    };
                    st.messages = vec![info.into()];
                }
            });
        })
}
