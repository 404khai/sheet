//! The shortcuts pane keeps search, recording feedback and undo in reach as the list scrolls.

use rune::{El, Key, KeyEvent, Mods, PhysicalInput, ScrollSpec, Shortcut, TextEdit, Transition, Tx, col, el, row, text_input};

use crate::App;
use crate::icons::icon;
use crate::shortcuts::{Bindings, Command, allowed, display, shortcut};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, ghost, label, primary, tick};

const SEARCH: &str = "shortcuts/search";
const LIST: &str = "settings/body/Shortcuts";

#[derive(Default)]
pub struct Editor {
    query: TextEdit,
    filter: Filter,
    mode: Mode,
    undo: Option<Undo>,
}

struct Undo {
    before: Bindings,
    note: Note,
    warning: Option<&'static str>,
}

enum Note {
    Set(Command, Shortcut),
    Reassigned(Command),
    Removed(Shortcut, Command),
    Restored(Command),
    RestoredAll,
}

impl Note {
    fn shown(&self) -> String {
        match self {
            Note::Set(cmd, key) => tr!("{{0}} set to {{1}}", cmd.title(), display(key)),
            Note::Reassigned(cmd) => tr!("Reassigned to {{0}}", cmd.title()),
            Note::Removed(key, cmd) => tr!("Removed {{0}} from {{1}}", display(key), cmd.title()),
            Note::Restored(cmd) => tr!("Restored {{0}}", cmd.title()),
            Note::RestoredAll => tr!("Restored all defaults").into(),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Custom,
    Group(&'static str),
}

#[derive(Default)]
enum Mode {
    #[default]
    Idle,
    Recording { cmd: Command, slot: usize, held: Mods, error: Option<&'static str> },
    Conflict { cmd: Command, keys: Vec<Shortcut>, taken: Vec<(Shortcut, Command)> },
    ResetAll,
}

impl Editor {
    pub fn cancel(&mut self) { self.mode = Mode::Idle; }

    fn recording(&self, command: Command, index: usize) -> bool {
        matches!(self.mode, Mode::Recording { cmd, slot, .. } if command == cmd && index == slot)
    }
}

fn editor(s: &mut App) -> Option<&mut Editor> {
    s.settings.as_mut().filter(|st| st.section == super::Section::Shortcuts).map(|st| &mut st.shortcuts)
}

fn apply(s: &mut App, next: Bindings, note: Option<Note>, tx: &mut Tx) {
    let Some(st) = &mut s.settings else { return };
    st.shortcuts.cancel();
    if next == s.prefs.shortcuts { return; }
    let before = s.prefs.shortcuts.clone();
    let warning = next.undo_chord_warning().filter(|_| before.undo_chord_warning().is_none());
    st.shortcuts.undo = note.map(|note| Undo { before, note, warning });
    st.messages.clear();
    s.set_prefs(|p| p.shortcuts = next);
    tick(tx);
}

fn change(s: &mut App, cmd: Command, keys: Vec<Shortcut>, note: Note, tx: &mut Tx) {
    let mut next = s.prefs.shortcuts.clone();
    next.assign(cmd, keys);
    apply(s, next, Some(note), tx);
}

fn propose(s: &mut App, cmd: Command, keys: Vec<Shortcut>, note: Note, tx: &mut Tx) {
    let taken: Vec<_> = keys.iter().filter_map(|key| {
        let other = s.prefs.shortcuts.owner(key)?;
        (cmd != other).then(|| (key.clone(), other))
    }).collect();
    if taken.is_empty() {
        change(s, cmd, keys, note, tx);
    } else if let Some(state) = editor(s) {
        state.mode = Mode::Conflict { cmd, keys, taken };
        tx.focus("shortcuts/cancel", false);
    }
}

fn remove(s: &mut App, cmd: Command, slot: usize, tx: &mut Tx) {
    let mut keys = s.prefs.shortcuts.keys(cmd).to_vec();
    if slot >= keys.len() { return; }
    let old = keys.remove(slot);
    change(s, cmd, keys, Note::Removed(old, cmd), tx);
}

fn record(s: &mut App, key: Option<Shortcut>, tx: &mut Tx) {
    let Some(Editor { mode: Mode::Recording { cmd, slot, error, .. }, .. }) = editor(s) else { return };
    let Some(key) = key else {
        *error = Some("This key isn’t supported. Try another.");
        return;
    };
    if key.physical_key() == rune::PhysicalKeyCode::Escape {
        if let Some(state) = editor(s) { state.cancel(); }
        return;
    }
    if !allowed(*cmd, &key) {
        *error = Some("Tab moves focus. Add a modifier or try another key.");
        return;
    }
    let (cmd, slot) = (*cmd, *slot);
    let mut keys = s.prefs.shortcuts.keys(cmd).to_vec();
    if keys.get(slot) == Some(&key) {
        if let Some(state) = editor(s) { state.cancel(); }
        return;
    }
    if keys.contains(&key) {
        if let Some(Editor { mode: Mode::Recording { error, .. }, .. }) = editor(s) {
            *error = Some("Already assigned here. Try another key.");
        }
        return;
    }
    let note = Note::Set(cmd, key.clone());
    if let Some(current) = keys.get_mut(slot) { *current = key; } else { keys.push(key); }
    propose(s, cmd, keys, note, tx);
}

/// Capture before Rune can activate a focused control, switch tabs or dismiss Settings.
pub(crate) fn capture(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(state) = editor(s) else { return false };
    if matches!(state.mode, Mode::Recording { .. }) {
        if !tx.key_repeat() { record(s, shortcut(ev, tx), tx); }
        return true;
    }
    if ev.key == Key::Escape {
        if !matches!(state.mode, Mode::Idle) { state.cancel(); return true; }
        if !state.query.text.is_empty() {
            state.query = TextEdit::new("");
            tx.scroll_to_instant(LIST, 0., 0.);
            return true;
        }
    }
    if ev.key == Key::Command('f') {
        state.cancel();
        tx.focus(SEARCH, true);
        return true;
    }
    false
}

fn search(t: &Theme, state: &Editor) -> El {
    let input = text_input(&state.query, ty::MEDIUM).key(SEARCH).label(tr!("Search shortcuts"))
        .placeholder(tr!("Search actions or keys"), t.muted_fg).color(t.ink).grow(1.).min_w(0.)
        .on_edit(|s: &mut App| match s.settings.as_mut() {
            Some(st) => &mut st.shortcuts.query,
            None => &mut s.scratch,
        })
        .on_input_change(|s: &mut App, tx: &mut Tx| {
            if let Some(state) = editor(s) {
                state.cancel();
                if matches!(state.filter, Filter::Group(_)) { state.filter = Filter::All; }
            }
            tx.scroll_to_instant(LIST, 0., 0.);
        });
    let mut field = row().h(32.).w_full().focus_within_ring(1.5, 0., t.selection).px(10.).gap(8.).items_center()
        .radius(10.).continuous_corners().fill(t.field)
        .child(icon("search", 15., t.muted_fg)).child(input);
    if !state.query.text.is_empty() {
        field = field.child(small_button(t, "shortcuts/clear", "close", tr!("Clear search"))
            .on_press(|s: &mut App, tx: &mut Tx| {
                if let Some(state) = editor(s) { state.query = TextEdit::new(""); state.cancel(); }
                tx.focus(SEARCH, false);
                tx.scroll_to_instant(LIST, 0., 0.);
            }));
    }
    if state.query.text.is_empty() {
        field = field.child(label(if cfg!(target_os = "macos") { "⌘F" } else { "Ctrl+F" }, ty::SM, t.muted_fg));
    }
    field
}

fn categories(t: &Theme, state: &Editor, count: usize) -> El {
    let category = |filter, name: &'static str, glyph| {
        let selected = state.filter == filter;
        let color = if selected { t.ink } else { t.muted_fg };
        let mut item = row().key(format!("shortcuts/filter/{name}")).w_full().h(31.).gap(8.).px(10.)
            .items_center().radius(9.).continuous_corners().label(crate::i18n::text(name)).role("tab").a11y_selected(selected)
            .focusable(true).focus_selected(selected).hover_group_pointer().felt().motion(mo::HOVER).press_scale(mo::PRESS)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(state) = editor(s) {
                    state.cancel();
                    state.filter = filter;
                    state.query = TextEdit::new("");
                    tx.scroll_to_instant(LIST, 0., 0.);
                }
            });
        if selected {
            let marker = el().key("shortcuts/category").matched("shortcuts/category").matched_in_place()
                .matched_motion(mo::ENTER).absolute(0., 0.).w_full().h_full().inert().a11y_hidden()
                .radius(9.).continuous_corners().fill(t.ink.alpha(0.085));
            item = item.paint_order(-1).child(marker);
        } else { item = item.hover(t.hover); }
        // Keyed so the marker joining as the first child doesn't replace them.
        item.child(icon(glyph, 14., color).key(format!("shortcuts/filter/{name}/icon")).group_color(t.ink))
            .child(label(crate::i18n::text(name), ty::SM, color).key(format!("shortcuts/filter/{name}/name")).group_color(t.ink).grow(1.))
            .children((filter == Filter::Custom && count > 0).then(|| label(count.to_string(), ty::LABEL, color)))
    };
    let mut list = col().w_full().px(10.).py(15.).gap(2.).role("tablist").label(tr!("Shortcut categories"))
        .focus_group().animated_changes()
        .child(category(Filter::All, "All actions", "list"))
        .child(category(Filter::Custom, "Customized", "sliders"))
        .child(el().h(1.).mx(8.).my(6.).fill(t.line));
    for &(group, icon) in Command::GROUPS {
        if !Command::ALL.iter().any(|cmd| cmd.group() == group && cmd.available()) { continue; }
        list = list.child(category(Filter::Group(group), group, icon));
    }
    col().key("shortcuts/categories").w(166.).h_full().min_h(0.)
        .fill(t.ink.alpha(0.018)).border_sides([0., 1., 0., 0.], t.line)
        .scroll(ScrollSpec::default()).scroll_edge_fade(8.).child(list)
}

fn small_button(t: &Theme, key: &str, glyph: &'static str, title: &str) -> El {
    el().key(key.to_owned()).size(24., 24.).radius(7.).center().hover(t.hover).focusable(true)
        .role("button").label(title.to_owned()).help(title.to_owned()).felt()
        .press_scale(0.91).motion(mo::HOVER).child(icon(glyph, 13., t.muted_fg))
}

fn appear(e: El) -> El {
    e.animated_changes().transition(Transition::opacity().combined(Transition::scale(0.92)))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT).enter_in_instant()
}

fn cap(t: &Theme, text: String, active: bool) -> El {
    let edge = if active { t.selection.alpha(0.45) } else { t.ink.alpha(0.13) };
    let face = if t.dark { t.input } else { t.surface };
    el().h(22.).min_w(24.).px(5.).center().radius(4.).continuous_corners()
        .fill(face).border(0.75, edge)
        .box_shadow(rune::Shadow { x: 0., y: 1., blur: 0., spread: 0., color: edge, inset: false })
        .child(label(text, ty::MEDIUM, if active { t.selection } else { t.ink }))
}

fn binding(t: &Theme, state: &Editor, cmd: Command, index: usize, key: Option<&Shortcut>, empty: bool) -> El {
    let id = format!("shortcut/{}/{index}", cmd.id());
    let recording = state.recording(cmd, index);
    let title = match key {
        Some(key) => tr!("Change {{0}} shortcut, {{1}}", cmd.title(), display(key)),
        None => tr!("Add shortcut for {{0}}", cmd.title()),
    };
    let mut button = row().key(id.clone()).h(30.).px(4.).gap(3.).items_center().justify_center()
        .radius(8.).continuous_corners().focusable(true).role("button").felt()
        .hover(t.hover).press_scale(0.94).motion(mo::HOVER).label(title.clone())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(state) = editor(s) {
                if state.recording(cmd, index) { state.cancel(); return; }
                state.mode = Mode::Recording { cmd, slot: index, held: tx.mods(), error: None };
                tx.focus(id.clone(), false);
                tx.scroll_into_view_in(LIST, id.clone());
            }
        })
        .on_physical_input(move |s: &mut App, input, tx| {
            let Some(state) = editor(s).filter(|st| st.recording(cmd, index)) else { return false };
            use rune::PhysicalKeyCode as Code;
            match input {
                // Some hosts send the physical press as well as the change in modifiers.
                PhysicalInput::Modifiers(mods) | PhysicalInput::Key {
                    key: Code::ShiftLeft | Code::ShiftRight | Code::ControlLeft | Code::ControlRight
                        | Code::SuperLeft | Code::SuperRight | Code::AltLeft | Code::AltRight
                        | Code::Meta | Code::Hyper | Code::Fn | Code::FnLock | Code::CapsLock,
                    mods, ..
                } => {
                    if let Mode::Recording { held, error, .. } = &mut state.mode {
                        *held = *mods;
                        if *mods != Mods::NONE { *error = None; }
                    }
                }
                PhysicalInput::Key { key, mods, pressed: true, repeat: false, .. } => {
                    record(s, crate::shortcuts::physical(*key, *mods), tx);
                }
                // FocusLost also fires when moving to Remove. The row owns in-window blur.
                _ => {}
            }
            true
        });
    if recording && let Mode::Recording { held, .. } = state.mode {
        button = button.label(tr!("Recording shortcut for {{0}}", cmd.title())).fill(t.selection.alpha(0.09)).border(1.25, t.selection).px(9.);
        for name in rune::modifier_keycaps(held) {
            button = button.child(appear(cap(t, name.clone(), true).key(name)));
        }
        return button.child(appear(label(if held == Mods::default() { tr!("Press keys…") } else { "…" }, ty::MEDIUM, t.selection)
            .key("listening").role("status")));
    }
    if let Some(key) = key {
        let mut caps = row().key(key.to_string()).gap(3.).items_center();
        for name in key.keycaps() { caps = caps.child(cap(t, name, false)); }
        button.on_key(move |s: &mut App, ev, tx| {
            if tx.key_repeat() { return true; }
            if matches!(ev.key, Key::Backspace | Key::Delete) && ev.mods == Mods::default() {
                remove(s, cmd, index, tx);
                return true;
            }
            false
        }).child(appear(caps))
    } else if empty {
        button.px(8.).gap(5.).child(icon("plus", 12., t.muted_fg)).child(label(tr!("Add shortcut"), ty::SM, t.muted_fg))
    } else {
        button.w(24.).help(title).group_opacity(0.46, 1.).child(icon("plus", 13., t.muted_fg))
    }
}

fn action(t: &Theme, bindings: &Bindings, state: &Editor, cmd: Command) -> El {
    let keys = bindings.keys(cmd);
    let active = matches!(state.mode, Mode::Recording { cmd: target, .. } | Mode::Conflict { cmd: target, .. } if target == cmd);
    let mut line = row().key(format!("shortcuts/row/{}", cmd.id())).w_full().min_h(38.).px(10.).py(4.)
        .radius(12.).continuous_corners().items_center().gap(4.).hover_group_pointer().motion(mo::HOVER)
        .role("group").label(cmd.title())
        .on_focus_within_change(move |s: &mut App, within, _| {
            if !within && let Some(state) = editor(s)
                && matches!(state.mode, Mode::Recording { cmd: target, .. } if target == cmd) {
                state.cancel();
            }
        });
    if active { line = line.fill(t.selection.alpha(0.075)); } else { line = line.hover(t.hover); }
    let mut name = row().items_center().gap(6.).min_w(0.).grow(1.)
        .child(label(cmd.title(), ty::MEDIUM, t.ink).truncate().help_when_truncated(cmd.title()).min_w(0.).shrink());
    if bindings.modified(cmd) {
        name = name.child(appear(small_button(t, &format!("shortcuts/reset/{}", cmd.id()), "reset", tr!("Restore default"))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                propose(s, cmd, cmd.default_keys().to_vec(), Note::Restored(cmd), tx);
            })));
    }
    let mut controls = row().gap(3.).items_center().justify_end().flex_wrap().max_w(239.);
    if let Mode::Conflict { cmd: target, keys: proposed, .. } = &state.mode && *target == cmd {
        // Preview the proposed keys without turning them into editable slots until confirmed.
        for (index, key) in proposed.iter().enumerate() {
            if index > 0 { controls = controls.child(label(tr!("or"), ty::XS, t.muted_fg).px(2.)); }
            let mut caps = row().key(format!("proposed/{key}")).gap(3.).items_center().label(display(key));
            for name in key.keycaps() { caps = caps.child(cap(t, name, !keys.contains(key))); }
            controls = controls.child(appear(caps));
        }
        return line.child(name).child(controls.pr(4.));
    }
    for (i, key) in keys.iter().enumerate() {
        if i > 0 { controls = controls.child(label(tr!("or"), ty::XS, t.muted_fg).px(2.)); }
        controls = controls.child(binding(t, state, cmd, i, Some(key), false));
    }
    if let Mode::Recording { cmd: target, slot, .. } = state.mode && target == cmd && slot < keys.len() {
        controls = controls.child(appear(small_button(t, "shortcuts/remove", "trash", tr!("Remove shortcut"))
            .on_press(move |s: &mut App, tx: &mut Tx| remove(s, cmd, slot, tx))));
    } else {
        controls = controls.child(binding(t, state, cmd, keys.len(), None, keys.is_empty()));
    }
    line.child(name).child(controls)
}

fn footer(t: &Theme, bindings: &Bindings, state: &Editor) -> El {
    let cancel = || ghost(t, "shortcuts/cancel", tr!("Cancel")).on_press(|s: &mut App| {
        if let Some(state) = editor(s) { state.cancel(); }
    });
    let mut bar = row().w_full().min_h(50.).px(20.).py(8.).items_center().gap(8.)
        .border_sides([1., 0., 0., 0.], t.line);
    let note = |message: String| label(message, ty::SM, t.muted_fg).role("status").grow(1.).min_w(0.).wrap();
    match &state.mode {
        Mode::Recording { cmd, error, .. } => {
            bar.child(icon(if error.is_some() { "alert-circle" } else { "pen-line" }, 15., t.selection))
                .child(note(error.map_or_else(|| tr!("Recording {{0}} · Esc to cancel", cmd.title()), crate::i18n::message)))
                .child(cancel())
        }
        Mode::Conflict { cmd, taken, .. } => {
            let taken: Vec<_> = taken.iter().map(|(key, other)| tr!("{{0}} is assigned to {{1}}", display(key), other.title())).collect();
            bar.child(icon("warning-triangle", 16., t.ink))
                .child(note(tr!("{{0}}. Move to {{1}}?", taken.join(". "), cmd.title())))
                .child(cancel()).child(primary(t, "shortcuts/replace", tr!("Reassign"))
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        let Some(state) = editor(s) else { return };
                        if let Mode::Conflict { cmd, keys, .. } = std::mem::take(&mut state.mode) {
                            change(s, cmd, keys, Note::Reassigned(cmd), tx);
                        }
                    }))
        }
        Mode::ResetAll => bar.child(note(tr!("Restore all default shortcuts?").into())).child(cancel())
            .child(primary(t, "shortcuts/confirm", tr!("Restore all")).on_press(|s: &mut App, tx: &mut Tx| {
                apply(s, Bindings::default(), Some(Note::RestoredAll), tx);
            })),
        Mode::Idle => {
            if let Some(undo) = &state.undo {
                let mut message = undo.note.shown();
                if let Some(warning) = undo.warning { message.push_str(&format!(" · {}", crate::i18n::message(warning))); }
                bar = bar.child(appear(icon("check", 15., t.success))).child(note(message))
                    .child(ghost(t, "shortcuts/undo", tr!("Undo")).on_press(|s: &mut App, tx: &mut Tx| {
                        if let Some(undo) = editor(s).and_then(|st| st.undo.take()) { apply(s, undo.before, None, tx); }
                    }));
            } else if let Some(warning) = bindings.undo_chord_warning() {
                bar = bar.child(icon("warning-triangle", 16., t.ink)).child(note(crate::i18n::message(warning)));
            } else {
                bar = bar.child(note(tr!("Click a shortcut to change it. Use + to add another.").into()));
            }
            if bindings.count() > 0 {
                bar = bar.child(ghost(t, "shortcuts/reset-all", tr!("Restore defaults")).on_press(|s: &mut App, tx: &mut Tx| {
                    if let Some(state) = editor(s) { state.mode = Mode::ResetAll; }
                    tx.focus("shortcuts/cancel", false);
                }));
            }
            bar
        }
    }
}

fn matches(cmd: Command, keys: &[Shortcut], query: &str) -> bool {
    if query.is_empty() { return true; }
    if query == "+" { return keys.iter().any(|k| k.physical_key() == rune::PhysicalKeyCode::Equal); }
    if query.contains('+') && let Ok(chord) = query.parse::<Shortcut>() {
        return keys.contains(&chord);
    }
    let mut terms = format!("{} {} {} {}", cmd.group(), cmd.english(), crate::i18n::text(cmd.group()), cmd.title()).to_lowercase();
    for key in keys {
        let raw = key.to_string().replace("super+", "cmd+command+").replace("alt+", "alt+option+");
        terms.push_str(&format!(" {raw} {}", display(key).to_lowercase()));
    }
    query.split([' ', '+']).all(|word| terms.contains(word))
}

pub fn view(t: &Theme, bindings: &Bindings, state: &Editor, compact: bool) -> El {
    let pad = if compact { 12. } else { 16. };
    let query = state.query.text.trim().to_lowercase();
    let mut list = col().w_full().px(pad - 8.).pb(12.);
    let mut group = "";
    for &cmd in Command::ALL {
        match state.filter {
            _ if !cmd.available() => continue,
            Filter::Custom if !bindings.modified(cmd) => continue,
            Filter::Group(name) if cmd.group() != name => continue,
            _ if !matches(cmd, bindings.keys(cmd), &query) => continue,
            _ => {}
        }
        if group != cmd.group() {
            group = cmd.group();
            list = list.child(row().w_full().h(34.).px(10.).gap(10.).items_center()
                .child(label(crate::i18n::text(group), ty::LABEL, t.muted_fg).role("heading"))
                .child(el().grow(1.).h(1.).fill(t.line)));
        }
        list = list.child(action(t, bindings, state, cmd));
    }
    if group.is_empty() {
        let empty = query.is_empty() && state.filter == Filter::Custom;
        list = list.child(col().w_full().py(44.).gap(8.).items_center()
            .child(icon(if empty { "check" } else { "search" }, 22., t.muted_fg))
            .child(label(if empty { tr!("All shortcuts use their defaults") } else { tr!("No matching shortcuts") }, ty::MEDIUM, t.ink))
            .child(label(if empty { tr!("Changes you make in All actions will appear here.") } else { tr!("Try an action name or a different key.") }, ty::SM, t.muted_fg)));
    }
    col().w_full().grow(1.).min_h(0.).label(tr!("Keyboard shortcuts"))
        .child(row().w_full().grow(1.).min_h(0.)
            .child(categories(t, state, bindings.count()))
            .child(col().grow(1.).min_w(0.).min_h(0.)
                .child(el().w_full().px(pad).pt(pad).pb(4.).child(search(t, state)))
                .child(col().key(LIST).w_full().grow(1.).min_h(0.).scroll(ScrollSpec::default()).scroll_edge_fade(10.).child(list))))
        .child(footer(t, bindings, state))
}
