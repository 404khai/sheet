//! Text commands for the keyboard: bold, italic, underline, alignment and size steps on the
//! selected text layer. Each is one undo step on the element that holds the text, and toggles
//! from what the cascade shows, so text bold by a rule turns regular with one press.

use sheet_css::style::ComputedStyle;
use sheet_db::Db;

use crate::editor::Editor;

/// A text command a shortcut runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextCommand {
    Bold,
    Italic,
    Underline,
    Align(&'static str),
    /// Font size up or down by this many px.
    Size(f32),
}

impl Editor {
    fn text_style(&self) -> Option<&ComputedStyle> {
        let id = self.style_target()?;
        self.styled.by_id.get(&id).map(|&i| &*self.styled.nodes[i].style)
    }

    /// Runs `command` on the selected text. Returns false (and changes nothing) when the
    /// selection is not text, so the key can fall through.
    pub fn text_command(&mut self, db: &Db, command: TextCommand) -> bool {
        if !self.is_text() {
            return false;
        }
        if self.canvas_text.as_ref().is_some_and(|ct| ct.edit.is_composing()) { return false; }
        let selection = self.canvas_text.as_ref().is_some_and(|ct| ct.has_selection());
        let Some(style) = self.selected_run_style().or_else(|| self.text_style()) else { return false };
        let (name, value, label) = match command {
            TextCommand::Bold => ("font-weight", if style.font_weight >= 600.0 { "400".to_owned() } else { "700".to_owned() }, "Bold"),
            TextCommand::Italic => ("font-style", if style.italic { "normal".to_owned() } else { "italic".to_owned() }, "Italic"),
            TextCommand::Underline => ("text-decoration", if style.underline { "none".to_owned() } else { "underline".to_owned() }, "Underline"),
            TextCommand::Align(a) => ("text-align", a.to_owned(), "Align text"),
            TextCommand::Size(d) => {
                let next = (style.font_size + d).round().max(1.0);
                ("font-size", format!("{next}px"), "Font size")
            }
        };
        if selection && !matches!(command, TextCommand::Align(_)) {
            self.format_selection(db, name, &value);
        } else {
            let previous = self.revision();
            let committed = self.commit_styles(db, std::collections::BTreeMap::from([(name.to_owned(), Some(value))]), label);
            self.text_command_saved(previous, committed);
        }
        true
    }
}

/// The text command for a ⌘ shortcut, as in Figma: ⌘B, ⌘I, ⌘U; ⌥⌘L / ⌥⌘T / ⌥⌘R / ⌥⌘J align;
/// ⇧⌘> and ⇧⌘< step the size by 1 (10 with ⌥).
pub fn command_for(key: &rune::Key, shift: bool, alt: bool) -> Option<TextCommand> {
    let rune::Key::Command(c) = key else { return None };
    let c = c.to_ascii_lowercase();
    let step = if alt { 10.0 } else { 1.0 };
    match (c, shift, alt) {
        ('b', false, false) => Some(TextCommand::Bold),
        ('i', false, false) => Some(TextCommand::Italic),
        ('u', false, false) => Some(TextCommand::Underline),
        ('l', false, true) => Some(TextCommand::Align("left")),
        ('t', false, true) => Some(TextCommand::Align("center")),
        ('r', false, true) => Some(TextCommand::Align("right")),
        ('j', false, true) => Some(TextCommand::Align("justify")),
        ('.' | '>', true, _) => Some(TextCommand::Size(step)),
        (',' | '<', true, _) => Some(TextCommand::Size(-step)),
        _ => None,
    }
}
