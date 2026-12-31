//! The model and reasoning controls share a panel. Frame completion keeps
//! keyboard focus in the message while the user types a query.
use super::{App, Chat, Editor, LeftTab};
use crate::icons::{agent_logo_color, icon};
use crate::theme::{Theme, elevation, mo, ty};
use crate::widgets::{Felt, label};
use rune::{Align, El, Key, KeyEvent, ScrollSpec, Side, TextEdit, Transition, Tx, col, el, row, text_input};
use sheet_model::Document;

#[derive(Default)]
pub(super) struct Picker {
    model: bool,
    search: TextEdit,
    mention: Option<std::ops::Range<usize>>,
    at: usize,
    limit: usize,
}

impl Picker {
    pub(super) fn open(&self) -> bool {
        self.model || self.mention.is_some()
    }
}

pub(super) fn contains(doc: &Document, ancestor: &str, id: &str) -> bool {
    let mut at = doc.nodes.get(id);
    while let Some(node) = at {
        if node.id() == ancestor {
            return true;
        }
        at = node.parent_id().and_then(|id| doc.nodes.get(id));
    }
    false
}

impl Editor {
    // The canvas can move siblings together. Prompt references can span
    // unrelated containers without ever turning them into a move selection.
    pub(crate) fn reference(&mut self, id: &str) {
        if self.chat.provider.is_none() || self.chat.choosing || !self.chat.enabled {
            return;
        }
        if !self.doc.nodes.contains_key(id) || self.chat.targets.iter().any(|key| key == id) {
            return;
        }
        // Drilling into a frame narrows the request instead of silently
        // leaving the whole frame editable.
        self.chat.targets.retain(|other| !contains(&self.doc, other, id) && !contains(&self.doc, id, other));
        self.chat.targets.push(id.to_owned());
        if self.left == LeftTab::Chat {
            self.prefer_layers = true;
        }
    }

    pub(crate) fn reference_selection(&mut self) {
        if self.chat.provider.is_none() || !self.chat.enabled {
            return;
        }
        for id in self.selection().cloned().collect::<Vec<_>>() {
            self.reference(&id);
        }
    }

    pub(crate) fn chat_pointer(&mut self, id: &str) {
        if self.is_selected(id) {
            self.reference(id);
        } else {
            self.chat.targets.retain(|key| key != id);
        }
    }

    fn remove_reference(&mut self, id: &str) {
        self.chat.targets.retain(|target| target != id);
        if self.is_selected(id) {
            self.select_pointer(id.to_owned(), true);
        }
        if self.left == LeftTab::Chat {
            self.prefer_layers = true;
        }
    }
}

fn query(edit: &TextEdit) -> Option<std::ops::Range<usize>> {
    if edit.anchor != edit.focus {
        return None;
    }
    let prefix = edit.text.get(..edit.focus)?;
    let start = prefix.rfind('@')?;
    if prefix[..start].chars().next_back().is_some_and(|c| !c.is_whitespace() && c != '(') {
        return None;
    }
    let rest = &prefix[start + 1..];
    if rest.contains('\n') || rest.len() > 128 {
        return None;
    }
    Some(start..edit.focus)
}

// Read the current page at both display and activation. A page switch or
// outside edit can replace the frames without editing the draft.
fn frames(ed: &Editor) -> Vec<(&str, String)> {
    let c = &ed.chat;
    let Some(range) = query(&c.draft).filter(|range| Some(range) == c.picker.mention.as_ref()) else {
        return Vec::new();
    };
    let term = c.draft.text[range.start + 1..range.end].trim().to_lowercase();
    ed.page_frames()
        .filter_map(|id| {
            let element = ed.doc.element(id)?;
            if !element.attributes.contains_key(sheet_model::NAME_ATTRIBUTE) && !ed.instance_roots.contains(id) {
                return None;
            }
            let title = crate::editor_view::layer_title(ed, id);
            (!title.trim().is_empty() && (term.is_empty() || title.to_lowercase().contains(&term)))
                .then_some((id, title))
        })
        .take(c.picker.limit + 1)
        .collect()
}

pub(super) fn name(doc: &Document, id: &str) -> String {
    if let Some(e) = doc.element(id)
        && !e.attributes.contains_key(sheet_model::NAME_ATTRIBUTE)
    {
        let index = doc.index();
        if let [child] = index.children(id)
            && matches!(doc.nodes.get(child), Some(sheet_model::Node::Text(_)))
        {
            return doc.layer_name(child);
        }
    }
    let raw = doc.layer_name(id);
    match raw.as_str() {
        "div" => tr!("Container").to_owned(),
        "img" => tr!("Image").to_owned(),
        _ => raw,
    }
}

fn parent_name(ed: &Editor, id: &str) -> String {
    let mut at = ed.doc.nodes.get(id).and_then(|n| n.parent_id());
    while let Some(parent) = at {
        if let Some(n) = ed.doc.element(parent)
            && n.attributes.contains_key(sheet_model::NAME_ATTRIBUTE)
        {
            return ed.doc.layer_name(parent);
        }
        at = ed.doc.nodes.get(parent).and_then(|n| n.parent_id());
    }
    ed.page
        .as_deref()
        .map(|p| ed.doc.layer_name(p))
        .or_else(|| ed.doc.metadata.page_one_name.clone())
        .unwrap_or_else(|| tr!("Page 1").to_owned())
}

pub(super) fn glyph(doc: &Document, id: &str) -> &'static str {
    doc.nodes.get(id).map(|n| sheet_render::layer_glyph(n, usize::from(n.parent_id().is_some()))).unwrap_or("layers")
}

fn fill(ed: &mut Editor, limit: usize) {
    ed.chat.picker = Picker { mention: query(&ed.chat.draft), limit, ..Default::default() };
    if ed.chat.picker.mention.is_some() && frames(ed).is_empty() {
        ed.chat.picker.mention = None;
    }
}

pub(super) fn changed(s: &mut App, tx: &mut Tx) {
    if let Some(ed) = s.editor_mut() {
        if ed.chat.picker.model {
            return;
        }
        fill(ed, 80);
        if ed.chat.picker.mention.is_some() {
            tx.scroll_to_instant("chat/options", 0., 0.);
        }
    }
}

pub(super) fn mention(s: &mut App, tx: &mut Tx) {
    if let Some(ed) = s.editor_mut() {
        let draft = &mut ed.chat.draft;
        let space =
            draft.text.get(..draft.focus).and_then(|s| s.chars().next_back()).is_some_and(|c| !c.is_whitespace());
        draft.insert(if space { " @" } else { "@" });
        fill(ed, 80);
        tx.focus("chat/draft", false);
    }
}

fn pick_frame(s: &mut App, id: &str, tx: &mut Tx) {
    let Some(ed) = s.editor_mut() else { return };
    if !frames(ed).iter().any(|(key, _)| *key == id) {
        return;
    }
    let c = &mut ed.chat;
    let Some(range) = c.picker.mention.take() else { return };
    c.picker = Picker::default();
    c.draft.set_selection(range.start, range.end);
    c.draft.insert("");
    if c.targets.iter().any(|key| key == id) {
        ed.remove_reference(id);
    } else {
        ed.select(Some(id.to_owned()));
        ed.reference(id);
    }
    tx.focus("chat/draft", false);
    tx.scroll_into_view_in("chat/references", format!("chat/ref/{id}"));
    crate::widgets::tick(tx);
}

pub(super) fn references(t: &Theme, ed: &Editor, width: f32) -> El {
    let mut strip = row()
        .key("chat/references")
        .w_full()
        .h(32.)
        .items_center()
        .gap(5.)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_edge_fade(5.)
        .animated_changes();
    for target in &ed.chat.targets {
        let id = target.clone();
        let name = if ed.doc.nodes.contains_key(&id) { name(&ed.doc, &id) } else { tr!("Missing layer").to_owned() };
        let x = tr!("Remove {{0}}", name);
        let title = format!("{} / {}", parent_name(ed, &id), name);
        strip = strip.child(
            row()
                .key(format!("chat/ref/{id}"))
                .h(25.)
                .gap(5.)
                .pl(8.)
                .pr(3.)
                .radius(8.)
                .continuous_corners()
                .items_center()
                .fill(t.selection.alpha(if t.dark { 0.17 } else { 0.085 }))
                .help(title)
                .transition(Transition::scale(0.94).combined(Transition::opacity()))
                .transition_motion(mo::ENTER, mo::EXIT)
                .enter_in_instant()
                .child(icon(glyph(&ed.doc, &id), 13., t.selection))
                .child(label(name, ty::SM, t.ink).max_w((width * 0.39).min(134.)).truncate())
                .child(
                    el().key(format!("chat/unpin/{id}"))
                        .label(x.clone())
                        .help(x)
                        .size(18., 18.)
                        .center()
                        .radius(6.)
                        .hover(t.hover)
                        .focusable(true)
                        .felt()
                        .press_scale(0.9)
                        .child(icon("x", 11., t.muted_fg))
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            if let Some(ed) = s.editor_mut() {
                                ed.remove_reference(&id);
                            }
                            tx.focus("chat/draft", false);
                        }),
                ),
        );
    }
    strip.child(el().grow(1.))
}

fn close(s: &mut App) {
    if let Some(e) = s.editor_mut() {
        e.chat.picker = Picker::default();
    }
}

fn activate(s: &mut App, value: String, effort: bool, tx: &mut Tx) {
    let Some(ed) = s.editor_mut() else { return };
    let c = &mut ed.chat;
    if c.busy() {
        return;
    }
    if let Some(session) = &c.session {
        c.switching = true;
        c.error = None;
        if effort {
            session.effort(value);
        } else {
            session.model(value);
        }
        crate::widgets::tick(tx);
    }
}

fn model_name(c: &Chat) -> &str {
    c.models
        .choices
        .iter()
        .find(|(id, _)| *id == c.models.current)
        .map(|(_, n)| n.as_str())
        .unwrap_or(&c.models.current)
}

fn bars(t: &Theme, count: usize, level: usize) -> El {
    let mut set = row().h(13.).gap(1.5).items_center();
    for i in 0..count.min(6) {
        set = set.child(
            el().size(2.5, 10.).radius(1.25).fill(if i <= level { t.ink } else { t.ink.alpha(0.19) }).motion(mo::HOVER),
        );
    }
    set
}

pub(super) fn trigger(t: &Theme, c: &Chat) -> Option<El> {
    let provider = c.provider.as_ref()?;
    if c.models.choices.is_empty() && c.models.effort.is_none() {
        return None;
    }
    let name = model_name(c);
    let name = if name.is_empty() { provider.agent.label() } else { name.rsplit('/').next().unwrap_or(name) };
    let mut button = row()
        .key("chat/model")
        .label(tr!("Choose model"))
        .help(model_name(c).to_owned())
        .min_w(0.)
        .shrink()
        .gap(5.)
        .px(6.)
        .items_center()
        .h(29.)
        .radius(9.)
        .focusable(true)
        .hover(t.hover)
        .felt()
        .press_scale(mo::PRESS)
        .disabled(c.busy());
    if let Some(effort) = &c.models.effort {
        let level = effort.choices.iter().position(|(id, _)| id == &effort.current).unwrap_or_default();
        button = button.child(bars(t, effort.choices.len(), level));
    }
    Some(
        button
            .child(agent_logo_color(provider.agent, 14., t.ink))
            .child(label(name.to_owned(), ty::SM, t.ink).min_w(0.).shrink().truncate())
            .child(if c.switching {
                icon("loader-ring", 13., t.muted_fg).looping(rune::LoopSpec::rotation(0.8))
            } else {
                icon("chevron-down", 12., t.muted_fg)
            })
            .on_press(|s: &mut App, tx: &mut Tx| {
                if let Some(e) = s.editor_mut() {
                    e.chat.picker = Picker {
                        model: true,
                        at: e
                            .chat
                            .models
                            .choices
                            .iter()
                            .position(|(id, _)| id == &e.chat.models.current)
                            .unwrap_or_default(),
                        ..Default::default()
                    };
                    if e.chat.models.choices.len() > 7 {
                        tx.focus("chat/search", false);
                    }
                }
            }),
    )
}

fn models(c: &Chat) -> impl Iterator<Item = &(String, String)> {
    let term = c.picker.search.text.to_lowercase();
    c.models.choices.iter().filter(move |(_, label)| term.is_empty() || label.to_lowercase().contains(&term))
}

fn option(t: &Theme, n: usize, active: bool) -> El {
    row()
        .key(format!("chat/option/{n}"))
        .h(35.)
        .w_full()
        .px(9.)
        .gap(8.)
        .items_center()
        .focusable(true)
        .radius(9.)
        .fill(if active { t.hover } else { rune::Color::TRANSPARENT })
        .hover(t.secondary)
        .motion(mo::HOVER)
        .felt()
        .press_scale(0.985)
}

fn model_list(t: &Theme, c: &Chat, height: f32) -> El {
    let Some(provider) = &c.provider else { return col() };
    let mut body = col().w_full().gap(4.);
    if c.models.choices.len() > 7 {
        let field = text_input(&c.picker.search, ty::MEDIUM)
            .key("chat/search")
            .w_full()
            .color(t.ink)
            .single_line()
            .placeholder(tr!("Search models"), t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.chat.picker.search)))
            .on_input_change(|s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor_mut() {
                    ed.chat.picker.at = 0;
                }
                tx.scroll_to_instant("chat/options", 0., 0.);
            });
        body = body.child(
            row()
                .w_full()
                .items_center()
                .px(10.)
                .gap(7.)
                .h(33.)
                .radius(9.)
                .fill(t.field)
                .child(icon("search", 14., t.muted_fg))
                .child(el().grow(1.).min_w(0.).child(field)),
        );
    } else if !c.models.choices.is_empty() {
        body = body.child(label(tr!("Model"), ty::LABEL, t.muted_fg).pl(9.).pt(5.));
    }
    let mut list =
        col().key("chat/options").w_full().max_h((height - 310.).clamp(91., 242.)).scroll(Default::default());
    for (n, (value, name)) in models(c).enumerate() {
        let chosen = value == &c.models.current;
        let value = value.clone();
        let display = name.strip_prefix(provider.agent.label()).and_then(|s| s.strip_prefix('/')).unwrap_or(name);
        let (family, version) = display
            .rsplit_once(' ')
            .filter(|(_, part)| part.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or((display, ""));
        list = list.child(
            option(t, n, c.picker.at == n && c.models.choices.len() > 7)
                .label(name.clone())
                .checked(chosen)
                .disabled(c.switching)
                .child(agent_logo_color(provider.agent, 16., t.ink))
                .child(
                    label(family.to_owned(), ty::MEDIUM, t.ink)
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(name.clone()),
                )
                .children((!version.is_empty()).then(|| label(version.to_owned(), ty::MEDIUM, t.muted_fg)))
                .child(el().grow(1.))
                .children(chosen.then(|| icon("check", 15., t.ink)))
                .on_press(move |s: &mut App, tx: &mut Tx| activate(s, value.clone(), false, tx)),
        );
    }
    if models(c).next().is_none() && !c.picker.search.text.is_empty() {
        list = list.child(label(tr!("No matching models"), ty::SM, t.muted_fg).padding(10.));
    }
    body = body.child(list);
    if let Some(effort) = &c.models.effort {
        let mut track = col().w_full().padding(3.).gap(2.).radius(9.).fill(t.field).animated_changes();
        // Keep six-level selectors legible in a narrow navigator.
        let columns = if effort.choices.len() > 4 { 3 } else { 4 };
        for (line, choices) in effort.choices.chunks(columns).enumerate() {
            let mut buttons = row().w_full().gap(2.);
            for (column, (value, label_text)) in choices.iter().enumerate() {
                let i = line * columns + column;
                let chosen = value == &effort.current;
                let value = value.clone();
                let chip = el()
                    .key(format!("chat/effort/{i}"))
                    .grow(1.)
                    .min_w(0.)
                    .h(26.)
                    .px(5.)
                    .center()
                    .focusable(true)
                    .label(label_text.clone())
                    .checked(chosen)
                    .radius(7.)
                    .hover(t.hover)
                    .disabled(c.switching)
                    .felt()
                    .press_scale(mo::PRESS);
                let pill = el()
                    .key("chat/effort-active")
                    .matched("chat/effort-active")
                    .matched_in_place()
                    .matched_motion(mo::ENTER)
                    .absolute(0., 0.)
                    .w_full()
                    .h_full()
                    .inert()
                    .radius(7.)
                    .fill(t.float)
                    .border(0.5, t.edge);
                buttons = buttons.child(
                    chip.children(chosen.then_some(pill))
                        .child(
                            label(label_text.clone(), ty::SM, if chosen { t.ink } else { t.muted_fg })
                                .truncate()
                                .help_when_truncated(label_text.clone()),
                        )
                        .on_press(move |s: &mut App, tx: &mut Tx| activate(s, value.clone(), true, tx)),
                );
            }
            track = track.child(buttons);
        }
        body = body
            .child(el().w_full().h(1.).fill(t.line).my(3.))
            .child(label(tr!("Reasoning"), ty::LABEL, t.muted_fg).pl(9.).mb(2.))
            .child(track);
    }
    body
}

fn frame_list(t: &Theme, ed: &Editor, height: f32) -> El {
    let p = &ed.chat.picker;
    let hits = frames(ed);
    let count = hits.len().min(p.limit);
    let active = if count == 0 { 0 } else { p.at.min(count - 1) };
    let mut list =
        col().key("chat/options").w_full().max_h((height - 270.).clamp(93., 238.)).scroll(ScrollSpec::default());
    for (i, (id, title)) in hits.iter().take(p.limit).enumerate() {
        let chosen = ed.chat.targets.iter().any(|key| key == id);
        let target = (*id).to_owned();
        list = list.child(
            option(t, i, i == active)
                .h(38.)
                .label(title.clone())
                .checked(chosen)
                .child(icon("frame-tool", 15., if chosen { t.selection } else { t.muted_fg }))
                .child(
                    label(title.clone(), ty::MEDIUM, t.ink)
                        .grow(1.)
                        .min_w(0.)
                        .truncate()
                        .help_when_truncated(title.clone()),
                )
                .children(chosen.then(|| icon("check", 14., t.selection)))
                .on_press(move |s: &mut App, tx: &mut Tx| pick_frame(s, &target, tx)),
        );
    }
    if hits.is_empty() {
        list = list.child(label(tr!("No matching frames"), ty::SM, t.muted_fg).padding(10.));
    } else if hits.len() > p.limit {
        list = list.child(super::panel::action(t, "chat/more", "plus", tr!("Show more")).on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                fill(ed, ed.chat.picker.limit + 80);
            }
        }));
    }
    col().gap(6.).child(label(tr!("Frames"), ty::LABEL, t.muted_fg).pl(9.).pt(5.)).child(list)
}

pub(crate) fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(ed) = s.editor_mut().filter(|ed| ed.left == LeftTab::Chat && ed.left_open) else {
        return false;
    };
    let p = &ed.chat.picker;
    if !p.model && p.mention.is_none() {
        return false;
    }
    if p.mention.is_some() && !ev.mods.is_empty() {
        return false;
    }
    let hits = if p.model { Vec::new() } else { frames(ed) };
    let count = if p.model { models(&ed.chat).count() } else { hits.len().min(p.limit) };
    let active = if count == 0 { 0 } else { p.at.min(count - 1) };
    match ev.key {
        Key::Escape => {
            close(s);
            tx.focus("chat/draft", false);
            true
        }
        Key::Up | Key::Down if count > 0 => {
            let at = if ev.key == Key::Up { (active + count - 1) % count } else { (active + 1) % count };
            ed.chat.picker.at = at;
            tx.scroll_into_view_in("chat/options", format!("chat/option/{at}"));
            true
        }
        Key::Enter | Key::Tab if p.mention.is_some() => {
            if count == 0 {
                close(s);
                return false;
            }
            if let Some(id) = hits.get(active).map(|(id, _)| (*id).to_owned()) {
                pick_frame(s, &id, tx);
            }
            true
        }
        Key::Enter
            if p.model
                && !tx.focused().is_some_and(|k| k.starts_with("chat/effort/") || k.starts_with("chat/option/")) =>
        {
            let value = (count > 0).then(|| models(&ed.chat).nth(active).map(|(id, _)| id.clone())).flatten();
            if let Some(value) = value {
                activate(s, value, false, tx);
                close(s);
                tx.focus("chat/draft", false);
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn overlay(t: &Theme, ed: &Editor, height: f32) -> Option<El> {
    let c = &ed.chat;
    let p = &c.picker;
    if !ed.left_open || ed.left != LeftTab::Chat || c.choosing || (!p.model && p.mention.is_none()) {
        return None;
    }
    let content = if p.model { model_list(t, c, height) } else { frame_list(t, ed, height) };
    let [a, b, d] = elevation(t);
    let panel = col()
        .key("chat/popover")
        .w(if p.model { 302. } else { 312. })
        .padding(7.)
        .radius(15.)
        .continuous_corners()
        .fill(t.float)
        .border(0.7, t.edge)
        .box_shadow(a)
        .box_shadow(b)
        .box_shadow(d)
        .anchored_fit("chat/composer", Side::Top, Align::Center, 8.)
        .animated_changes()
        .transition(Transition::scale(0.975).combined(Transition::opacity()).combined(Transition::offset(0., 4.)))
        .transition_motion(mo::ENTER, mo::MENU_OUT)
        .enter_in_instant()
        .on_press(|_: &mut App| {})
        .child(content);
    Some(
        el().key("chat/overlay")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .on_press(close)
            .on_secondary_press(|s: &mut App, _: rune::PointerPress, _: &mut Tx| close(s))
            .child(panel),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mention_matches_the_caret_and_respects_email_and_unicode() {
        assert_eq!(query(&TextEdit::new("Change @名")), Some(7..11));
        assert_eq!(query(&TextEdit::new("mail@work.test")), None);
        assert_eq!(query(&TextEdit::new("Use @Checkout button")), Some(4..20));
        assert_eq!(query(&TextEdit::new("@hero\nOther")), None);
    }

    #[test]
    fn mentions_offer_only_named_frames_on_the_active_page() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Contacts");
        app.with_editor(|ed, db| {
            let html = "<div data-name='Inbox'><span data-name='Profile name'>Jenny</span></div><div data-name='Profile'><span>Jenny</span></div><div>Loose text</div>";
            let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("frames");
            let roots = plan.roots;
            ed.transact(db,sheet_model::Transaction::new("Seed", plan.operations));
            ed.chat.draft=TextEdit::new("@");
            fill(ed,80);
            assert_eq!(frames(ed), [(roots[0].as_str(),"Inbox".into()),(roots[1].as_str(),"Profile".into())]);
            ed.chat.draft=TextEdit::new("@PRO");
            fill(ed,80);
            assert_eq!(frames(ed),[(roots[1].as_str(),"Profile".into())]);
            ed.add_page(db);
            assert!(frames(ed).is_empty());
            ed.add_frame(db,100.,100.,"Project");
            assert_eq!(frames(ed),[(ed.selected.as_deref().expect("frame"),"Project".into())]);
            ed.switch_page(None);
            assert_eq!(frames(ed)[0].0,roots[1]);
            ed.chat.enabled=true;
            ed.show_chat();
            ed.chat.targets=roots[..2].to_vec();
            ed.select(Some(roots[1].clone()));
            ed.remove_reference(&roots[1]);
            assert_eq!(ed.chat.targets,roots[..1]);
            assert!(ed.selected.is_none());
        });
    }

    #[test]
    fn shift_enter_and_moving_the_caret_never_pick_a_stale_frame() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Contacts");
        app.with_editor(|ed, db| {
            ed.add_frame(db, 100., 100., "Inbox");
            ed.select(None);
            ed.show_chat();
            ed.chat.draft = TextEdit::new("@Inbox");
            fill(ed, 80);
        });
        let mut tx = Tx::default();
        let event = KeyEvent { key: Key::Enter, mods: rune::Mods { shift: true, ..Default::default() } };
        assert!(!key(&mut app, &event, &mut tx));
        let id = app.editor().expect("open").page_frames().next().expect("inbox").to_owned();
        app.editor_mut().expect("open").chat.draft.set_selection(0, 0);
        pick_frame(&mut app, &id, &mut tx);
        assert!(app.editor().expect("open").selected.is_none());
        changed(&mut app, &mut tx);
        assert!(!app.editor().expect("open").chat.picker.open());
    }

    #[test]
    fn no_hit_mention_closes_picker_for_enter_and_reopens_on_backspace() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Contacts");
        app.with_editor(|ed, db| {
            ed.add_frame(db, 100., 100., "Inbox");
            ed.select(None);
            ed.show_chat();
            ed.chat.draft = TextEdit::new("@zzz");
        });
        let mut tx = Tx::default();
        changed(&mut app, &mut tx);
        assert!(!app.editor().expect("open").chat.picker.open());
        let enter = KeyEvent { key: Key::Enter, mods: rune::Mods::default() };
        assert!(!key(&mut app, &enter, &mut tx));

        app.editor_mut().expect("open").chat.draft = TextEdit::new("@");
        changed(&mut app, &mut tx);
        assert!(app.editor().expect("open").chat.picker.open());
    }
}
