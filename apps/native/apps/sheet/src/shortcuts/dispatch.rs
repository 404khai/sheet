use rune::{TextEdit, Tx};

use super::Command;
use crate::editor::{LeftTab, RightTab, Tool, ZOOM_STEP};
use crate::text_keys::TextCommand;
use crate::{App, editor_view, menu, tabs};

impl Command {
    pub fn text(self) -> Option<TextCommand> {
        use Command::*;
        Some(match self {
            Bold => TextCommand::Bold,
            Italic => TextCommand::Italic,
            Underline => TextCommand::Underline,
            TextLeft => TextCommand::Align("left"),
            TextCenter => TextCommand::Align("center"),
            TextRight => TextCommand::Align("right"),
            Justify => TextCommand::Align("justify"),
            Larger => TextCommand::Size(1.0),
            Smaller => TextCommand::Size(-1.0),
            Larger10 => TextCommand::Size(10.0),
            Smaller10 => TextCommand::Size(-10.0),
            _ => return None,
        })
    }

    /// Modified tab shortcuts also work before a focused control handles the key.
    pub fn switch_tab(self, s: &mut App, tx: &mut Tx) -> bool {
        let taken = match self {
            Self::NextTab => s.step_tab(1),
            Self::PreviousTab => s.step_tab(-1),
            _ => {
                let Some(i) = Self::TABS.iter().position(|&tab| tab == self) else { return false };
                s.show_tab(i + 1)
            }
        };
        if taken { tabs::reveal_active(s, tx); }
        taken
    }

    pub fn run(self, s: &mut App, tx: &mut Tx) -> bool {
        use Command::*;
        match self {
            Settings | Shortcuts => {
                s.palette = None;
                s.open_settings();
                if self == Shortcuts && let Some(settings) = &mut s.settings {
                    settings.section = crate::settings::Section::Shortcuts;
                }
            }
            New => (menu::NEW_DESIGN.2)(s, tx),
            Search => s.open_palette(tx),
            Welcome => s.open_onboarding(tx),
            Theme => s.toggle_theme(s.view_theme.get().dark, tx),
            FigmaLink => (menu::FIGMA_LINK.2)(s, tx),
            FigmaFile => (menu::FIGMA_FILE.2)(s, tx),
            Html => (menu::HTML.2)(s, tx),
            NextTab | PreviousTab | Tab1 | Tab2 | Tab3 | Tab4 | Tab5 | Tab6 | Tab7 | Tab8 | LastTab => {
                return self.switch_tab(s, tx);
            }
            _ if s.editor().is_none() => return false,
            Home => s.go_home(),
            NewDraft => s.with_editor(|e, db| e.create_branch(db)),
            Main => s.with_editor(|e, db| { if e.branch.is_some() { e.switch_branch(db, None); } }),
            Close => {
                if let Some(id) = s.editor().map(|e| e.design.id.clone()) { s.close_tab(&id); }
            }
            Rename => {
                if let Some(e) = s.editor_mut() {
                    e.name_edit = Some(TextEdit::new(e.design.name.clone()));
                    tx.focus("design-name", true);
                }
            }
            Save => {
                s.with_editor(|e, db| { if !e.committing { e.toggle_commit(db); } });
                tx.focus("version-name", false);
            }
            Play => {
                s.toggle_play(tx);
                tx.wake_after(std::time::Duration::ZERO);
            }
            Select => s.with_editor(|e, db| e.set_tool(db, Tool::Select)),
            Hand => s.with_editor(|e, db| e.set_tool(db, Tool::Hand)),
            Rectangle => s.with_editor(|e, db| e.set_tool(db, Tool::Rect)),
            Pen => s.with_editor(|e, db| e.set_tool(db, Tool::Pen)),
            Text => s.with_editor(|e, db| e.set_tool(db, Tool::Text)),
            Frame => s.open_frame_menu(),
            Desktop => s.with_editor(|e, db| e.add_frame(db, 1440., 900., "Desktop")),
            Comment => s.with_editor(|e, db| e.begin_comment_mode(db)),
            Pan | Zoom => return false, // Held through key-up by the window.
            FinishPen => {
                if s.editor().is_none_or(|e| e.pen.is_empty()) { return false; }
                s.with_editor(|e, db| e.finish_pen(db, false));
            }
            ZoomIn | ZoomOut | ActualSize => {
                if let Some(e) = s.editor_mut() {
                    e.agent_motion.camera_input(tx);
                    let factor = if self == ZoomIn { ZOOM_STEP } else if self == ZoomOut { 1.0 / ZOOM_STEP } else { 1.0 / e.zoom };
                    e.zoom_about([e.viewport[2] * 0.5, e.viewport[3] * 0.5], factor);
                }
            }
            Fit | ZoomSelection => {
                if let Some(e) = s.editor_mut() {
                    e.agent_motion.camera_input(tx);
                    if self == Fit { e.fit(); } else { e.zoom_to_selection(); }
                }
            }
            NextFrame | PrevFrame => {
                if let Some(e) = s.editor_mut() {
                    e.agent_motion.camera_input(tx);
                    e.cycle_frame(self == PrevFrame);
                }
            }
            Rulers => (menu::RULERS.2)(s, tx),
            PixelGrid => (menu::PIXEL_GRID.2)(s, tx),
            ToggleUi => (menu::TOGGLE_UI.2)(s, tx),
            Stage => s.with_editor(|e, db| e.toggle_stage_visible(db)),
            Find => editor_view::navigation::open_find(s, tx),
            SelectAll => { if let Some(e) = s.editor_mut() { e.select_page_layers(); } }
            SelectParent | SelectChild => {
                let Some(e) = s.editor_mut() else { return false };
                let Some(id) = &e.selected else { return false };
                let target = if self == SelectParent {
                    e.doc.nodes.get(id).and_then(|n| n.parent_id()).filter(|&p| Some(p) != e.page.as_deref()).map(str::to_owned)
                } else if e.layer_has_children(id) {
                    e.index.children(id).first().cloned()
                } else { None };
                if let Some(target) = target { editor_view::navigation::navigate(e, &target, tx); }
            }
            Deselect => { if let Some(e) = s.editor_mut() { e.select(None); } }
            Undo => s.with_editor(|e, db| e.undo(db)),
            Redo => s.with_editor(|e, db| e.redo(db)),
            FrameSelection => (menu::FRAME_SELECTION.2)(s, tx),
            Wrap if s.editor().is_some_and(|e| e.canvas_text.is_some() || e.committing) => return false,
            Copy => s.copy_layers(tx),
            Paste => s.paste_layers(tx),
            PasteLocal => s.paste_local_html(tx),
            React => s.copy_code(sheet_model::code::Styling::Inline, tx),
            Tailwind => s.copy_code(sheet_model::code::Styling::Tailwind, tx),
            Duplicate => s.with_editor(|e, db| e.duplicate(db)),
            Group => s.with_editor(|e, db| e.group(db)),
            Wrap => (menu::WRAP_LAYOUT.2)(s, tx),
            Ungroup => s.with_editor(|e, db| e.ungroup(db)),
            Forward | Backward => s.with_editor(|e, db| e.restack(db, self == Forward)),
            NewComponent => s.with_editor(|e, db| e.new_component(db)),
            PasteComponent => tx.read_clipboard::<App>(|s, content, _| {
                s.with_editor(|e, db| e.paste_component(db, content.text()));
            }),
            Component => s.with_editor(|e, db| e.define_component(db)),
            Detach => s.with_editor(|e, db| e.detach_instance(db)),
            CommentSelection => s.with_editor(|e, db| e.comment_on_selection(db, tx)),
            Delete => s.with_editor(|e, db| e.delete_selected(db)),
            Lock | Hide => s.with_editor(|e, db| {
                if let Some(id) = e.selected.clone() { e.toggle_layer_state(db, &id, self == Lock); }
            }),
            Collapse | Expand => s.with_editor(|e, db| e.fold_page_layers(db, self == Collapse)),
            Left | Center | Right | Top | Middle | Bottom => s.with_editor(|e, db| {
                let at = if matches!(self, Left | Top) { 0.0 } else if matches!(self, Right | Bottom) { 1.0 } else { 0.5 };
                e.align_in_parent(db, matches!(self, Left | Center | Right), at);
            }),
            NudgeLeft | NudgeRight | NudgeUp | NudgeDown | JumpLeft | JumpRight | JumpUp | JumpDown => {
                if !s.editor().is_some_and(|e| e.canvas_text.is_none() && e.selected.is_some() && e.tool == Tool::Select) {
                    return false;
                }
                let step = if matches!(self, JumpLeft | JumpRight | JumpUp | JumpDown) { 10.0 } else { 1.0 };
                let (dx, dy) = match self {
                    NudgeLeft | JumpLeft => (-step, 0.0),
                    NudgeRight | JumpRight => (step, 0.0),
                    NudgeUp | JumpUp => (0.0, -step),
                    _ => (0.0, step),
                };
                s.with_editor(|e, db| e.nudge(db, dx, dy));
            }
            Bold | Italic | Underline | TextLeft | TextCenter | TextRight | Justify | Larger | Smaller | Larger10 | Smaller10 => {
                let Some(text) = self.text() else { return false };
                let mut done = false;
                s.with_editor(|e, db| done = e.text_command(db, text));
                return done;
            }
            ToggleLayers => {
                if let Some(e) = s.editor_mut() {
                    e.left_open = !e.left_open;
                    e.prefer_layers = e.left_open;
                    e.sync_shaders();
                }
            }
            ToggleInspector => {
                if let Some(e) = s.editor_mut() && e.inspector_open() {
                    #[cfg(target_os = "macos")]
                    e.close_inspector();
                    #[cfg(not(target_os = "macos"))]
                    { e.right_open = false; }
                } else { editor_view::open_right(s, RightTab::Design); }
            }
            Layers | Assets | Icons | Shaders => s.with_editor(|e, db| {
                e.left_open = true;
                e.prefer_layers = true;
                let tab = match self {
                    Assets => { e.refresh_assets(db); LeftTab::Assets }
                    Icons => LeftTab::Icons,
                    Shaders => LeftTab::Shaders,
                    _ => LeftTab::Layers,
                };
                e.set_left(tab);
            }),
            Design => editor_view::open_right(s, RightTab::Design),
            Comments => editor_view::open_right(s, RightTab::Comments),
            History => editor_view::open_right(s, RightTab::History),
            Export => editor_view::open_right(s, RightTab::Export),
            NewPage => s.with_editor(|e, db| e.add_page(db)),
            NextPage | PreviousPage => {
                if let Some(e) = s.editor_mut() {
                    let pages = e.doc.pages();
                    if let Some(i) = pages.iter().position(|page| page.id == e.page) {
                        let next = if self == NextPage { i + 1 } else { i + pages.len() - 1 };
                        e.agent_motion.pause_follow();
                        e.set_page(pages[next % pages.len()].id.clone());
                    }
                }
            }
            Svg => crate::inspector::open_svg(s, tx),
            Upload => editor_view::upload_assets(s, tx),
        }
        true
    }
}
