//! The model and reasoning controls share a panel. Layer completion keeps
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
    layers: Vec<String>,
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

fn matches(ed: &Editor, term: &str, limit: usize) -> Vec<String> {
    let term = term.trim().to_lowercase();
    let mut hits = Vec::new();
    let mut todo: Vec<_> = ed.doc.visible_root_ids(&ed.page).iter().rev().cloned().collect();
    while let Some(id) = todo.pop() {
        let children = ed.index.children(&id);
        todo.extend(children.iter().rev().cloned());
        // A text-only wrapper and its run appear as one row in Layers.
        if matches!(ed.doc.nodes.get(&id), Some(sheet_model::Node::Text(_)))
            && ed.doc.nodes.get(&id).and_then(|n| n.parent_id()).is_some_and(|p| ed.index.children(p).len() == 1)
        {
            continue;
        }
        if term.is_empty()
            || name(&ed.doc, &id).to_lowercase().contains(&term)
            || ed.doc.layer_name(&id).to_lowercase().contains(&term)
        {
            hits.push(id);
            if hits.len() > limit {
                break;
            }
        }
    }
    hits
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
    let c = &ed.chat;
    let Some(range) = query(&c.draft) else {
        ed.chat.picker = Picker::default();
        return;
    };
    let layers = matches(ed, &c.draft.text[range.start + 1..range.end], limit);
    ed.chat.picker = Picker { mention: Some(range), layers, limit, ..Default::default() };
}

pub(super) fn changed(s: &mut App, tx: &mut Tx) {
    if let Some(ed) = s.editor_mut() {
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

fn pick_layer(s: &mut App, id: &str, tx: &mut Tx) {
    let Some(ed) = s.editor_mut() else { return };
    if !ed.doc.nodes.contains_key(id) {
        return;
    }
    let c = &mut ed.chat;
    if let Some(range) = c.picker.mention.take()
        && query(&c.draft).as_ref() == Some(&range)
    {
        c.draft.set_selection(range.start, range.end);
        c.draft.insert("");
    }
    c.picker = Picker::default();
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

fn layer_list(t: &Theme, ed: &Editor, height: f32) -> El {
    let p = &ed.chat.picker;
    let mut list =
        col().key("chat/options").w_full().max_h((height - 270.).clamp(93., 238.)).scroll(ScrollSpec::default());
    for (i, id) in p.layers.iter().take(p.limit).enumerate() {
        if !ed.doc.nodes.contains_key(id) {
            continue;
        }
        let name = name(&ed.doc, id);
        let parent = parent_name(ed, id);
        let chosen = ed.chat.targets.contains(id);
        let target = id.clone();
        list = list.child(
            option(t, i, i == p.at)
                .h(41.)
                .label(name.clone())
                .checked(chosen)
                .child(el().size(25., 25.).center().radius(7.).fill(t.field).child(icon(
                    glyph(&ed.doc, id),
                    14.,
                    t.ink,
                )))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(1.)
                        .child(label(name, ty::MEDIUM, t.ink).truncate())
                        .child(label(parent, ty::XS, t.muted_fg).truncate()),
                )
                .children(chosen.then(|| icon("check", 14., t.selection)))
                .on_press(move |s: &mut App, tx: &mut Tx| pick_layer(s, &target, tx)),
        );
    }
    if p.layers.is_empty() {
        list = list.child(label(tr!("No matching layers"), ty::SM, t.muted_fg).padding(10.));
    } else if p.layers.len() > p.limit {
        list = list.child(super::panel::action(t, "chat/more", "plus", tr!("Show more")).on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                fill(ed, ed.chat.picker.limit + 80);
            }
        }));
    }
    col().gap(6.).child(label(tr!("Layers"), ty::LABEL, t.muted_fg).pl(9.).pt(5.)).child(list)
}

pub(crate) fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(ed) = s.editor_mut().filter(|ed| ed.left == LeftTab::Chat && ed.left_open) else {
        return false;
    };
    let p = &ed.chat.picker;
    if !p.model && p.mention.is_none() {
        return false;
    }
    let count = if p.model { models(&ed.chat).count() } else { p.layers.len().min(p.limit) };
    match ev.key {
        Key::Escape => {
            close(s);
            tx.focus("chat/draft", false);
            true
        }
        Key::Up | Key::Down if count > 0 => {
            let at = if ev.key == Key::Up { (p.at + count - 1) % count } else { (p.at + 1) % count };
            ed.chat.picker.at = at;
            tx.scroll_into_view_in("chat/options", format!("chat/option/{at}"));
            true
        }
        Key::Enter | Key::Tab if p.mention.is_some() => {
            if let Some(id) = p.layers.get(p.at).cloned() {
                pick_layer(s, &id, tx);
            }
            true
        }
        Key::Enter
            if p.model
                && !tx.focused().is_some_and(|k| k.starts_with("chat/effort/") || k.starts_with("chat/option/")) =>
        {
            let value = models(&ed.chat).nth(p.at).map(|(id, _)| id.clone());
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
    let content = if p.model { model_list(t, c, height) } else { layer_list(t, ed, height) };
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
    fn layer_search_includes_folded_descendants_and_keeps_distinct_ids() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Contacts");
        app.with_editor(|ed, db| {
            let html =
                "<div data-name='Inbox'><span>Jenny</span></div><div data-name='Contacts'><span>Jenny</span></div>";
            let plan =
                ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("two frames");
            let roots = plan.roots;
            ed.transact(db, sheet_model::Transaction::new("seed", plan.operations));
            ed.collapsed.extend(roots.clone());
            let found = matches(ed, "Jenny", 80);
            assert_eq!(found.len(), 2);
            assert!(contains(&ed.doc, &roots[0], &found[0]));
            assert!(contains(&ed.doc, &roots[1], &found[1]));
            ed.chat.enabled = true;
            ed.show_chat();
            ed.chat.targets = found.clone();
            ed.select(Some(found[1].clone()));
            ed.remove_reference(&found[1]);
            assert_eq!(ed.chat.targets, found[..1]);
            assert!(ed.selected.is_none());
        });
    }
}
