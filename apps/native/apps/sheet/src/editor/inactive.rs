//! Older tabs keep their UI state and the exact pre-reload document needed
//! for undo rebasing and agent animations. Layout, paint and lookup tables
//! can all be rebuilt. No document is written or replaced when parking a tab.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, Weak};

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use sheet_db::{Db, DesignSummary, repository::projects::DesignFiles};
use sheet_model::{Document, NodeId, PageId};

use super::Editor;
use crate::{App, agent_motion::AgentMotion, panels::ImagesShown};

/// Keep the previous tab immediately available. Two more can stay ready
/// when their combined layouts fit in the inactive page budget.
const HOT: usize = 3;
const HOT_BYTES: usize = 20 * 1024 * 1024;

enum Stored {
    Original(Arc<Document>),
    Packed(Box<[u8]>),
}

impl Stored {
    fn pack(doc: &Document) -> Option<Box<[u8]>> {
        let bytes = serde_json::to_vec(doc).ok()?;
        // Never retire a value that the wire format can't round-trip exactly
        // (e.g. floating point order values authored by another program).
        if &serde_json::from_slice::<Document>(&bytes).ok()? != doc {
            return None;
        }
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(&bytes).ok()?;
        Some(writer.finish().ok()?.into_boxed_slice())
    }

    fn keep(doc: Arc<Document>, retired: (Arc<sheet_css::StyledTree>, Arc<sheet_layout::Layout>)) -> Arc<Mutex<Self>> {
        let slot = Arc::new(Mutex::new(Self::Original(doc)));
        // A tab may be restored or closed before the pool even starts.
        // Never wait behind a compression job on the input thread.
        let weak = Arc::downgrade(&slot);
        let _ = sheet_render::workers::spawn_background(move || {
            // Destroy the layout on the worker, before allocating scratch
            // space for compression. Don't pin a closed tab in the queue.
            drop(retired);
            let Some(slot) = weak.upgrade() else { return };
            let doc = match &*slot.lock().unwrap_or_else(|e| e.into_inner()) {
                Self::Original(doc) => doc.clone(),
                Self::Packed(_) => return,
            };
            drop(slot);
            if let Some(bytes) = Self::pack(&doc)
                && let Some(slot) = weak.upgrade()
            {
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Self::Packed(bytes);
            }
        });
        slot
    }

    fn read(&self) -> Result<Arc<Document>, String> {
        let bytes = match self {
            Self::Original(doc) => return Ok(doc.clone()),
            Self::Packed(bytes) => bytes,
        };
        let mut data = Vec::new();
        ZlibDecoder::new(&bytes[..])
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&data).map(Arc::new).map_err(|e| e.to_string())
    }
}

pub(crate) struct Tab {
    pub design: DesignSummary,
    pub created_here: bool,
    pub files: Option<DesignFiles>,
    pub motion: AgentMotion,
    page: PageId,
    collapsed: HashSet<NodeId>,
    snapshot: Arc<Mutex<Stored>>,
    /// Takes the unpacked snapshot, before any rename made while it was parked.
    restore: Box<dyn FnOnce(&mut Editor, Weak<Document>)>,
}

impl Tab {
    fn eligible(ed: &Editor) -> bool {
        !ed.chat.busy()
            && ed.gesture.is_idle()
            && ed.canvas_text.is_none()
            && ed.scrub.is_none()
            && ed.live_base.is_none()
            && ed.playing.is_none()
            && ed.motion_frame.is_none()
            && ed.prototype.is_none()
            && ed.focus_motion.is_none()
            && ed.layer_drop.is_none()
            && ed.component_drag.is_none()
            && ed.kit_drag.is_none()
            && ed.slot_drop.is_none()
            && ed.mode_drag.is_none()
            && ed.spacing_start.is_none()
            && ed.visual_review.is_none()
            && ed.layout_preview.is_none()
            && !ed.has_pending_export()
            && ed.saves.idle()
            && ed
                .laid
                .as_ref()
                .is_some_and(|(doc, layout)| Arc::ptr_eq(doc, &ed.doc) && Arc::ptr_eq(layout, &ed.layout))
    }

    fn park(ed: Editor) -> Self {
        // Unpacking allocates a new document. Previews of this one stay valid;
        // any that were already out of date must not come back.
        let image_current = ed.export_preview.as_ref().is_some_and(|p| p.shows(&ed.doc));
        let code_current = ed.export_code_preview.as_ref().is_some_and(|p| p.shows(&ed.doc));
        // A dormant tab rarely has a pending edit. Keep the actual fields
        // (including caret and composition) without reserving the full size
        // of a text editor, picker, or preview for every absent one.
        macro_rules! inputs {
            ($($field:ident),+ $(,)?) => {{
                $(let $field = ed.$field.map(Box::new);)+
                move |next: &mut Editor| {
                    $(next.$field = $field.map(|value| *value);)+
                }
            }};
        }
        let restore_inputs = inputs!(
            layer_find,
            text_edit,
            name_edit,
            page_edit,
            component_edit,
            prop_edit,
            reset_preview,
            svg_draft,
            frame_picker,
            property_editor,
            var_edit,
            var_search,
            mode_edit,
            export_preview,
            export_code_preview,
            figma_report,
        );
        // Only the named fields move into this closure. Layout, derived
        // lists and the old editor drop as soon as the tab goes inactive.
        drop(ed.laid);
        Self {
            design: ed.design,
            created_here: ed.created_here,
            files: ed.files,
            motion: ed.agent_motion,
            page: ed.page,
            collapsed: ed.collapsed,
            snapshot: Stored::keep(ed.doc, (ed.styled, ed.layout)),
            restore: Box::new(move |next, snapshot| {
                restore_inputs(next);
                if image_current && let Some(preview) = &mut next.export_preview {
                    preview.doc = snapshot.clone();
                    // Opening the page counts every image so far as seen. One this
                    // preview waited on may have arrived while the tab was away.
                    if preview.images == ImagesShown::Loading {
                        next.images_seen = ed.images_seen;
                    }
                }
                if code_current && let Some(preview) = &mut next.export_code_preview {
                    preview.rebind(snapshot);
                }
                next.undo = ed.undo;
                next.redo = ed.redo;
                next.viewport = ed.viewport;
                #[cfg(target_os = "macos")]
                {
                    next.viewport_had_inspector = ed.viewport_had_inspector;
                }
                next.fitted = ed.fitted;
                next.page_cameras = ed.page_cameras;
                next.set_camera(ed.pan, ed.zoom);
                next.selected = ed.selected;
                next.additional_selection = ed.additional_selection;
                next.hovered = ed.hovered;
                next.sync_selection_vars();
                next.chat = ed.chat;
                next.left = ed.left;
                next.right = ed.right;
                next.left_open = ed.left_open;
                next.right_open = ed.right_open;
                next.page_inspector = ed.page_inspector;
                next.prefer_layers = ed.prefer_layers;
                next.pages_expanded = ed.pages_expanded;
                next.components_collapsed = ed.components_collapsed;
                next.icon_query = ed.icon_query;
                next.icon_filter = ed.icon_filter;
                next.icon_variant = ed.icon_variant;
                next.tool = ed.tool;
                next.rulers = ed.rulers;
                next.pixel_grid = ed.pixel_grid;
                next.layout_grids = ed.layout_grids;
                next.frame_grids = ed.frame_grids;
                next.canvas_guides = ed.canvas_guides;
                next.canvas_guides_loaded = ed.canvas_guides_loaded;
                next.pen = ed.pen;
                next.parked_pens = ed.parked_pens;
                next.pen_hover = ed.pen_hover;
                next.fields = ed.fields;
                next.quick = ed.quick;
                next.new_prop = ed.new_prop;
                next.stage_edit = ed.stage_edit;
                next.stage_alpha_edit = ed.stage_alpha_edit;
                next.editing_shared_props = ed.editing_shared_props;
                next.kit_placed = ed.kit_placed;
                next.inspection = ed.inspection;
                next.related_motion = ed.related_motion;
                next.rules = ed.rules;
                next.rendered_fonts = ed.rendered_fonts;
                next.common_styles = ed.common_styles;
                next.selection_colors = ed.selection_colors;
                next.css_open = ed.css_open;
                next.variables_open = ed.variables_open;
                next.vars_all = ed.vars_all;
                next.var_mode = ed.var_mode;
                next.comment_ui = ed.comment_ui;
                next.comment_draft = ed.comment_draft;
                next.comments = ed.comments;
                next.show_resolved = ed.show_resolved;
                next.comment_reveal = ed.comment_reveal;
                next.git = ed.git;
                next.nearby_project = ed.nearby_project;
                next.export_format = ed.export_format;
                next.export_scale = ed.export_scale;
                next.export_selection = ed.export_selection;
                next.export_embed_fonts = ed.export_embed_fonts;
                next.export_outline_text = ed.export_outline_text;
                next.exports = ed.exports;
                next.live_canvas = ed.live_canvas;
                next.status = ed.status;
                next.status_format = ed.status_format;
                next.status_seen = ed.status_seen;
                next.agents = ed.agents;
            }),
        }
    }

    pub fn active(&self, now: i64) -> bool {
        self.motion.tab_active(self.design.revision, now)
    }
}

impl App {
    pub(crate) fn trim_tabs(&mut self) {
        if self.background.len() < 2
            || self.save_dialog_open
            || self.figma_import.is_importing()
            || !self.paper_imports.is_empty()
        {
            return;
        }
        let Ok(db) = &self.db else { return };
        let mut remaining = HOT_BYTES;
        let len = self.background.len();
        for i in (0..len).rev() {
            let tab = &self.background[i];
            let size = super::layout_bytes(&tab.styled, &tab.layout);
            if i + 1 == len || (len - i <= HOT && size <= remaining) || !Tab::eligible(tab) {
                remaining = remaining.saturating_sub(size);
                continue;
            }
            let ed = self.background.remove(i);
            db.release_snapshots(&ed.design.id);
            self.inactive.insert(ed.design.id.clone(), Tab::park(*ed));
        }
    }

    /// Restore the previous revision before the normal external-change path
    /// runs. A newer SQLite row must still rebase history and animate edits.
    pub(crate) fn restore_tab(&mut self, id: &str) -> Result<(), String> {
        let Some(tab) = self.inactive.get(id) else {
            return Ok(());
        };
        let mut doc = tab.snapshot.lock().unwrap_or_else(|e| e.into_inner()).read()?;
        let snapshot = Arc::downgrade(&doc);
        if doc.name != tab.design.name {
            Arc::make_mut(&mut doc).name.clone_from(&tab.design.name);
        }
        let Some(tab) = self.inactive.remove(id) else {
            return Ok(());
        };
        let images = if self.headless {
            self.images.inline_local()
        } else {
            self.images.clone()
        };
        let mut ed = self
            .images
            .sweep(|| Editor::open_page(tab.design, doc, self.player.clone(), images, tab.collapsed, tab.page));
        ed.parked = true;
        (tab.restore)(&mut ed, snapshot);
        ed.files = tab.files;
        ed.created_here = tab.created_here;
        ed.agent_motion = tab.motion;
        self.background.push(Box::new(ed));
        Ok(())
    }
}

pub(crate) fn refresh(tabs: &mut HashMap<String, Tab>, db: &Db, now: i64, changed: &mut bool) -> bool {
    if tabs.is_empty() {
        return true;
    }
    let Ok(heads) = db.active_names(tabs.keys().map(String::as_str)) else {
        return false;
    };
    let mut ok = true;
    for (id, name, revision) in heads {
        let Some(tab) = tabs.get_mut(&id) else { continue };
        if tab.design.name != name {
            tab.design.name = name;
            *changed = true;
        }
        ok &= tab
            .motion
            .note_tab_revision(db, &tab.design, revision, now)
            .is_ok();
    }
    ok
}

#[cfg(test)]
mod tests;
