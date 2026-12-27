//! Sheet commands share their bindings across the window, menus and Settings.
//! Only overrides are persisted. An empty list explicitly unbinds a command.

mod dispatch;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use rune::{Key, KeyEvent, PhysicalKeyCode, Shortcut, Tx};
use serde_json::Value;

macro_rules! commands {
    ($($group:literal $icon:literal { $($cmd:ident $id:literal $title:literal $($key:literal)*;)* })*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Command { $($($cmd,)*)* }

        impl Command {
            pub const GROUPS: &'static [(&'static str, &'static str)] = &[$(($group, $icon),)*];
            pub const ALL: &'static [Self] = &[$($(Self::$cmd,)*)*];
            pub fn id(self) -> &'static str { match self { $($(Self::$cmd => $id,)*)* } }
            pub fn english(self) -> &'static str { match self { $($(Self::$cmd => $title,)*)* } }
            /// The command's name in the interface language.
            pub fn title(self) -> &'static str { crate::i18n::text(self.english()) }
            pub fn group(self) -> &'static str { match self { $($(Self::$cmd => $group,)*)* } }
            fn defaults(self) -> &'static [&'static str] { match self { $($(Self::$cmd => &[$($key),*],)*)* } }
        }
    };
}

commands! {
    "Tools" "pointer" {
        Select "select" "Select" "v";
        Hand "hand" "Hand" "h";
        Frame "frame" "Frame" "f";
        Desktop "desktop" "Add desktop frame";
        Rectangle "rectangle" "Rectangle" "r";
        Pen "pen" "Pen" "p";
        Text "text" "Text" "t";
        Comment "comment-tool" "Comment" "c";
        Pan "pan" "Hold to pan" "space";
        Zoom "zoom" "Hold to zoom" "z";
        FinishPen "finish-pen" "Finish pen path" "enter";
    }
    "Workspace" "window" {
        Search "search" "Search designs" "mod+k";
        New "new" "New design" "mod+n";
        Save "save" "Save" "mod+s";
        Rename "rename" "Rename design";
        Close "close" "Close design tab" "mod+w";
        Home "home" "All files";
        Settings "settings" "Settings" "mod+comma";
        Shortcuts "shortcuts" "Keyboard shortcuts";
        Theme "theme" "Toggle light and dark mode";
        Welcome "welcome" "Show welcome";
        GitTour "git-tour" "Show version control tour";
    }
    "Canvas" "viewfinder" {
        ZoomIn "zoom-in" "Zoom in" "mod+equal" "mod+shift+equal";
        ZoomOut "zoom-out" "Zoom out" "mod+minus";
        Fit "fit" "Zoom to fit" "mod+0" "shift+1";
        ZoomSelection "zoom-selection" "Zoom to selection" "shift+2";
        ActualSize "actual-size" "Actual size" "shift+0";
        NextFrame "next-frame" "Next frame" "n";
        PrevFrame "prev-frame" "Previous frame" "shift+n";
        Rulers "rulers" "Toggle rulers" "shift+r";
        LayoutGrids "layout-grids" "Toggle design grids" "shift+g";
        PixelGrid "pixel-grid" "Toggle pixel grid";
        Stage "stage" "Toggle stage background";
        ToggleUi "toggle-ui" "Show or hide panels" "mod+backslash";
        Play "play" "Maximize or restore frame" "mod+enter";
    }
    "Layers" "layers" {
        Find "find" "Find layers" "mod+f";
        SelectAll "select-all" "Select all top-level layers" "mod+a";
        SelectParent "select-parent" "Select parent";
        SelectChild "select-child" "Select first child";
        Deselect "deselect" "Deselect" "escape";
        Undo "undo" "Undo" "mod+z";
        Redo "redo" "Redo" "mod+shift+z";
        Copy "copy" "Copy layers" "mod+c";
        CopySvg "copy-svg" "Copy as SVG";
        Paste "paste" "Paste layers or HTML" "mod+v";
        PasteLocal "paste-local" "Paste HTML with local CSS";
        Duplicate "duplicate" "Duplicate" "mod+d";
        Group "group" "Group" "mod+g";
        Ungroup "ungroup" "Ungroup" "mod+shift+g";
        FrameSelection "frame-selection" "Frame selection" "mod+alt+g";
        Wrap "wrap-layout" "Wrap in auto layout" "shift+a";
        Forward "forward" "Bring forward" "bracketright";
        Backward "backward" "Send backward" "bracketleft";
        NewComponent "new-component" "New blank component";
        PasteComponent "paste-component" "Paste JSX or TSX component";
        Component "component" "Create component" "mod+alt+k";
        Detach "detach" "Detach instance";
        CommentSelection "comment" "Comment on selection";
        Lock "lock" "Lock or unlock layer";
        Hide "hide" "Hide or show layer";
        Collapse "collapse" "Collapse all layers";
        Expand "expand" "Expand all layers";
        Delete "delete" "Delete selection" "backspace" "delete";
    }
    "Alignment" "align-l" {
        Left "align-left" "Align left";
        Center "align-center" "Align horizontal centers";
        Right "align-right" "Align right";
        Top "align-top" "Align top";
        Middle "align-middle" "Align vertical centers";
        Bottom "align-bottom" "Align bottom";
    }
    "Movement" "hand" {
        NudgeLeft "left" "Move left 1 px" "left";
        NudgeRight "right" "Move right 1 px" "right";
        NudgeUp "up" "Move up 1 px" "up";
        NudgeDown "down" "Move down 1 px" "down";
        JumpLeft "left-10" "Move left 10 px" "shift+left";
        JumpRight "right-10" "Move right 10 px" "shift+right";
        JumpUp "up-10" "Move up 10 px" "shift+up";
        JumpDown "down-10" "Move down 10 px" "shift+down";
    }
    "Typography" "type" {
        Bold "bold" "Bold" "mod+b";
        Italic "italic" "Italic" "mod+i";
        Underline "underline" "Underline" "mod+u";
        TextLeft "text-left" "Align text left" "mod+alt+l";
        TextCenter "text-center" "Center text" "mod+alt+t";
        TextRight "text-right" "Align text right" "mod+alt+r";
        Justify "justify" "Justify text" "mod+alt+j";
        Larger "larger" "Increase font size 1 px" "mod+shift+period";
        Smaller "smaller" "Decrease font size 1 px" "mod+shift+comma";
        Larger10 "larger-10" "Increase font size 10 px" "mod+alt+shift+period";
        Smaller10 "smaller-10" "Decrease font size 10 px" "mod+alt+shift+comma";
    }
    "Panels and pages" "sidebar-both" {
        ToggleLayers "toggle-layers" "Toggle navigator";
        ToggleInspector "toggle-inspector" "Toggle inspector";
        Layers "layers" "Show layers";
        Assets "assets" "Show assets";
        Icons "icons" "Show icons";
        Shaders "shaders" "Show shaders";
        Design "design" "Show design inspector";
        Comments "comments" "Show comments";
        History "history" "Show history";
        Export "export" "Show export options";
        Components "kits" "Show components";
        ExportPng "export-png" "Export as PNG" "mod+shift+e";
        NewPage "new-page" "Add a page";
        NextPage "next-page" "Next page";
        PreviousPage "previous-page" "Previous page";
    }
    "Import" "file-import" {
        FigmaLink "figma-link" "Import Figma link";
        PaperLink "paper-link" "Import Paper link";
        FigmaFile "figma-file" "Import Figma file";
        Html "html" "Import HTML";
        Svg "svg" "Create icon from SVG";
        Upload "upload" "Upload assets";
    }
    "Tabs" "split-view" {
        NextTab "next-tab" "Next tab" "ctrl+tab" "mod+shift+bracketright";
        PreviousTab "previous-tab" "Previous tab" "ctrl+shift+tab" "mod+shift+bracketleft";
        Tab1 "tab-1" "Go to tab 1" "mod+1";
        Tab2 "tab-2" "Go to tab 2" "mod+2";
        Tab3 "tab-3" "Go to tab 3" "mod+3";
        Tab4 "tab-4" "Go to tab 4" "mod+4";
        Tab5 "tab-5" "Go to tab 5" "mod+5";
        Tab6 "tab-6" "Go to tab 6" "mod+6";
        Tab7 "tab-7" "Go to tab 7" "mod+7";
        Tab8 "tab-8" "Go to tab 8" "mod+8";
        LastTab "last-tab" "Go to last tab" "mod+9";
    }
}

impl Command {
    /// Whether it can be used here. Tours and link imports stay on the desktop.
    pub fn available(self) -> bool {
        use Command::*;
        !crate::LINKED || !matches!(self, Welcome | GitTour | FigmaLink | PaperLink)
    }

    pub const TABS: [Self; 9] = [Self::Tab1, Self::Tab2, Self::Tab3, Self::Tab4, Self::Tab5,
        Self::Tab6, Self::Tab7, Self::Tab8, Self::LastTab];

    pub fn default_keys(self) -> &'static [Shortcut] {
        static DEFAULTS: LazyLock<Vec<Vec<Shortcut>>> = LazyLock::new(|| Command::ALL.iter().map(|c| {
            c.defaults().iter().map(|key| key.parse().expect("valid built-in shortcut")).collect()
        }).collect());
        &DEFAULTS[self as usize]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bindings(BTreeMap<Command, Vec<Shortcut>>);

impl Bindings {
    pub fn keys(&self, cmd: Command) -> &[Shortcut] {
        self.0.get(&cmd).map_or_else(|| cmd.default_keys(), Vec::as_slice)
    }

    pub fn modified(&self, cmd: Command) -> bool { self.0.contains_key(&cmd) }

    pub fn count(&self) -> usize { self.0.len() }

    pub fn owner(&self, key: &Shortcut) -> Option<Command> {
        Command::ALL.iter().copied().find(|&cmd| cmd.available() && self.keys(cmd).contains(key))
    }

    /// The caller confirms conflicts before moving any keys. Preserve unrelated alternatives.
    pub fn assign(&mut self, cmd: Command, keys: Vec<Shortcut>) {
        for key in &keys {
            if let Some(other) = self.owner(key).filter(|&c| c != cmd) {
                let mut remaining = self.keys(other).to_vec();
                remaining.retain(|k| k != key);
                self.set(other, remaining);
            }
        }
        self.set(cmd, keys);
    }

    fn set(&mut self, cmd: Command, keys: Vec<Shortcut>) {
        if keys == cmd.default_keys() { self.0.remove(&cmd); } else { self.0.insert(cmd, keys); }
    }

    pub fn load(value: &Value) -> Self {
        let mut bindings = Self::default();
        for &cmd in Command::ALL {
            let Some(items) = value[cmd.id()].as_array() else { continue };
            let mut keys = Vec::new();
            for item in items {
                let Some(key) = item.as_str().and_then(|s| s.parse::<Shortcut>().ok()) else { continue };
                if allowed(cmd, &key) && !keys.contains(&key) { keys.push(key); }
            }
            if items.is_empty() || !keys.is_empty() { bindings.assign(cmd, keys); }
        }
        bindings
    }

    pub fn save(&self) -> Value {
        Value::Object(self.0.iter().map(|(cmd, keys)| {
            (cmd.id().to_owned(), Value::Array(keys.iter().map(|k| Value::String(k.to_string())).collect()))
        }).collect())
    }

    pub fn display(&self, cmd: Command) -> String {
        self.keys(cmd).first().map(display).unwrap_or_default()
    }

    pub fn hint(&self, cmd: Command, title: &str) -> String {
        match self.keys(cmd).first() {
            Some(key) => format!("{title}  {}", display(key)),
            None => title.to_owned(),
        }
    }

    pub fn command(&self, event: &KeyEvent, tx: &Tx) -> Option<Command> {
        self.owner(&shortcut(event, tx)?)
    }

    /// ⌥/Alt held before Z still arms hold-to-zoom (⌥ picks zoom-out) when nothing owns the chord.
    pub fn zoom_with_alt(&self, key: &Shortcut) -> bool {
        let mods = key.modifiers();
        mods.alt && !(mods.cmd || mods.ctrl || mods.logo) && self.owner(key).is_none()
            && physical(key.physical_key(), rune::Mods { alt: false, ..mods })
                .is_some_and(|plain| self.owner(&plain) == Some(Command::Zoom))
    }

    /// Warns when ⌘Z / Ctrl+Z no longer undoes, so customizing shortcuts cannot silently break Undo.
    pub fn undo_chord_warning(&self) -> Option<&'static str> {
        static UNDO_CHORD: LazyLock<Shortcut> =
            LazyLock::new(|| "mod+z".parse().expect("valid built-in shortcut"));
        match self.owner(&UNDO_CHORD) {
            Some(Command::Undo) => None,
            Some(_) => Some(
                "⌘Z / Ctrl+Z is assigned to another action. Restore Undo’s default if you still want one-key undo.",
            ),
            None => Some(
                "Undo is no longer bound to ⌘Z / Ctrl+Z. Restore Undo’s default so you can undo edits.",
            ),
        }
    }
}

pub fn display(key: &Shortcut) -> String {
    key.keycaps().join(if cfg!(target_os = "macos") { "" } else { "+" })
}

/// Text inputs keep character, navigation and Option/AltGr typing.
pub fn field_chord(event: &KeyEvent) -> bool {
    matches!(event.key, Key::Function(_)) ||
        (!matches!(&event.key, Key::Text(_)) && (event.mods.cmd || event.mods.ctrl || event.mods.logo))
}

pub fn allowed(cmd: Command, key: &Shortcut) -> bool {
    match key.physical_key() {
        PhysicalKeyCode::Escape => cmd == Command::Deselect && key.modifiers() == rune::Mods::NONE,
        PhysicalKeyCode::Tab => key.require_modifier().is_ok(),
        _ => true,
    }
}

pub fn physical(key: PhysicalKeyCode, mods: rune::Mods) -> Option<Shortcut> {
    let key = if key == PhysicalKeyCode::NumpadEnter { PhysicalKeyCode::Enter } else { key };
    Shortcut::from_physical_key(key, mods).ok()
}

/// Window events carry hardware codes. Scripts and accessibility events may only carry
/// a character, including the shifted punctuation produced by a US keyboard.
pub fn shortcut(ev: &KeyEvent, tx: &Tx) -> Option<Shortcut> {
    use PhysicalKeyCode as Code;
    let code = match tx.physical_key() {
        Some(key) => key,
        None => match &ev.key {
            Key::Enter => Code::Enter, Key::Escape => Code::Escape, Key::Tab => Code::Tab,
            Key::Backspace => Code::Backspace, Key::Delete => Code::Delete,
            Key::Left => Code::ArrowLeft, Key::Right => Code::ArrowRight,
            Key::Up => Code::ArrowUp, Key::Down => Code::ArrowDown,
            Key::Home => Code::Home, Key::End => Code::End,
            Key::PageUp => Code::PageUp, Key::PageDown => Code::PageDown,
            Key::Insert => Code::Insert, Key::PrintScreen => Code::PrintScreen,
            Key::Function(n) => format!("f{n}").parse::<Shortcut>().ok()?.physical_key(),
            Key::Command(_) | Key::Text(_) => {
                let c = match &ev.key {
                    Key::Command(c) => *c,
                    Key::Text(s) if s.chars().count() == 1 => s.chars().next()?,
                    _ => return None,
                };
                if c == ' ' { Code::Space } else {
                    let base = "~!@#$%^&*()_+{}|:\"<>?".find(c)
                        .and_then(|i| r#"`1234567890-=[]\;',./"#.get(i..i+1))
                        .map_or_else(|| c.to_string(), str::to_owned);
                    base.parse::<Shortcut>().ok()?.physical_key()
                }
            }
            _ => return None,
        },
    };
    physical(code, ev.mods)
}
