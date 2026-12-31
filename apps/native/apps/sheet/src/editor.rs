//! An open design: its document, layout, selection, camera and history.

pub(crate) mod ahead;
mod appearance;
mod auto_layout;
mod external;
mod saves;
mod media;
mod moves;
mod navigation;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod inactive;
mod selection_styles;
mod text_range;
#[cfg(test)]
mod duplicate_tests;
#[cfg(test)]
mod agent_undo_tests;
#[cfg(test)]
mod resize_tests;
pub(crate) use external::ExternalEdits;
pub(crate) use selection_styles::StyleGroup;
pub(crate) use auto_layout::{preview_dialog, wrap_button};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::rc::Rc;
use std::sync::Arc;

use rune::{FileHandle, Live, TextEdit};
use crate::motion::Motion;
use crate::history::{Step, can_rebase};
use sheet_css::StyledTree;
use sheet_db::{Db, DesignSummary, ImportAsset};
use sheet_layout::Layout;
use sheet_model::ops::NodePatch;
use sheet_model::clipboard::{Layers, layer_style_operation};
use sheet_model::export_presets::{self, ExportPreset, PresetFormat};
use sheet_model::frames::{DeviceFrame, FramePreset, status};
use sheet_model::{ApplyError, Document, Node, NodeId, Operation, PageId, Transaction};

use sheet_render::lay_out;

fn style_operation(doc: &Document, id: &str, styles: impl Into<sheet_model::PropsPatch>) -> Option<Operation> {
    layer_style_operation(bound_instance(doc, id), id, styles.into())
}

fn bound_instance<'a>(doc: &'a Document, id: &str) -> Option<&'a sheet_model::Instance> {
    doc.instance_rooted_at(id).or_else(|| doc.instances.values().find(|i| i.bindings.contains_key(id)))
}

/// What a pointer drag on the canvas is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    Idle,
    /// The saved guides stay untouched during preview. Returning to the source ruler removes one.
    Guide { index: Option<usize>, preview: sheet_db::guides::CanvasGuide, pointer: [f32; 2] },
    Panning { pan_at_press: [f32; 2] },
    /// Moving a free-positioned box; `left`/`top` are its authored values at the press, and
    /// `rest` the other selected boxes that go with it, with theirs.
    Moving { id: NodeId, left: f32, top: f32, rest: Vec<(NodeId, f32, f32)>, moved: [f32; 2], snap: crate::snapping::Snapping },
    /// Moving a layer laid out in the flow: it reorders (or changes container) where it is
    /// dropped, or with ⌥ held is placed freely. `drop` is the slot under the pointer now, and
    /// `rest` the other selected layers that go with it.
    Reordering { id: NodeId, rest: Vec<NodeId>, moved: [f32; 2], drop: Option<FlowDrop> },
    /// A drag that started on nothing movable: a no-op until release.
    Inert,
    /// Resizing from a handle. `handle` is -1, 0 or 1 per axis (left/none/right, top/none/bottom);
    /// `start` is the box in page points at the press, `origin` its authored left/top when it
    /// is free-positioned, `base` the document the preview is drawn from, and `insets`
    /// the padding and borders excluded from its CSS dimensions. `snap` holds the
    /// sibling guides the dragged edges can catch. `last` is the raw pointer delta for modifier
    /// changes, absent until the first drag move.
    Resizing { id: NodeId, handle: [i8; 2], start: [f32; 4], origin: Option<(f32, f32)>, insets: [f32; 2], base: Arc<Document>, styles: BTreeMap<String, Option<String>>, snap: crate::snapping::Snapping, last: Option<[f32; 2]> },
    /// Drawing a rectangle from `start` to `now`, both in page points.
    Drawing { start: [f32; 2], now: [f32; 2] },
    /// A press on the page or a frame background. Keep the selection intact until release.
    /// `now` stays absent until the pointer clears the click threshold.
    Selecting { start: [f32; 2], now: Option<[f32; 2]>, frame: Option<NodeId> },
    /// Hold-Z marquee: pointer preview only. `start`/`now` are page points; release zooms to fit
    /// (or steps about the press when the drag stayed under the slop).
    ZoomMarquee { start: [f32; 2], now: [f32; 2] },
    /// A pen press that placed a point; dragging pulls out its handle.
    Pen,
    /// A control (a slider) restyling `id` live from `base`; release saves `styles` once.
    Styling { id: NodeId, base: Arc<Document>, operations: Vec<Operation> },
    Variable { name: String, base: Arc<Document>, value: String },
    /// The page picker and opacity handle both preview without modifying the document.
    Stage { color: sheet_css::Rgba },
}

/// A flow layer's landing place: its new parent and order, and the drop line (page points).
#[derive(Clone, Debug, PartialEq)]
pub struct FlowDrop {
    pub parent: Option<NodeId>,
    pub order: f64,
    /// How far orders can go past `order` before the next sibling's, for dropping several layers.
    pub room: f64,
    /// The sibling it lands before, or `None` after the last.
    pub before: Option<NodeId>,
    pub line: [f32; 4],
}

/// The direction a container lays its children out in, for finding a drop slot.
#[derive(Clone, Copy)]
enum Flow {
    Row,
    Column,
    Grid,
}

impl Gesture {
    pub fn is_idle(&self) -> bool {
        matches!(self, Gesture::Idle)
    }
}

pub const MIN_SIZE: f32 = 1.0;

/// The styles a resize from `handle` by `delta` page points writes.
pub fn resize_styles(handle: [i8; 2], start: [f32; 4], origin: Option<(f32, f32)>, delta: [f32; 2], keep_ratio: bool) -> BTreeMap<String, Option<String>> {
    let [_, _, w0, h0] = start;
    let mut dw = f32::from(handle[0]) * delta[0];
    let mut dh = f32::from(handle[1]) * delta[1];
    if keep_ratio && handle[0] != 0 && handle[1] != 0 && w0 > 0.0 && h0 > 0.0 {
        // Shift keeps the aspect: follow whichever axis moved further.
        if dw.abs() / w0 > dh.abs() / h0 { dh = dw * h0 / w0 } else { dw = dh * w0 / h0 }
    }
    let w = (w0 + dw).max(MIN_SIZE).round();
    let h = (h0 + dh).max(MIN_SIZE).round();
    let mut out = BTreeMap::new();
    if handle[0] != 0 {
        out.insert("width".into(), Some(fmt_px(w)));
    }
    if handle[1] != 0 {
        out.insert("height".into(), Some(fmt_px(h)));
    }
    if let Some((left, top)) = origin {
        if handle[0] == -1 {
            out.insert("left".into(), Some(fmt_px((left + w0 - w).round())));
        }
        if handle[1] == -1 {
            out.insert("top".into(), Some(fmt_px((top + h0 - h).round())));
        }
    }
    out
}

/// Handles and constraints work in border boxes. Keep a content-box layer's
/// sizing model so dragging a side cannot also shrink the untouched axis.
fn resize_content_sizes(styles: &mut BTreeMap<String, Option<String>>, insets: [f32; 2]) {
    for (key, extra) in ["width", "height"].into_iter().zip(insets) {
        if extra <= 0. { continue; }
        let Some(Some(size)) = styles.get_mut(key) else { continue };
        if let Some(value) = px(Some(size)) {
            *size = fmt_px((value - extra).max(0.));
        } else if size.ends_with('%') {
            *size = format!("calc({size} - {})", fmt_px(extra));
        }
    }
}

/// One property row in the inspector being edited.
pub struct PropField {
    pub name: String,
    pub edit: TextEdit,
    original: String,
}

// Bound inactive pages by their estimated layout size as well as their count.
// Count a style per node even when shared. Strings, text runs, images and GPU
// resources have separate allocations, so this is not a process memory limit.
const PAGE_CACHE_BYTES: usize = 256 * 1024 * 1024;
const PAGES_CACHED: usize = 64;

fn layout_bytes(styled: &StyledTree, layout: &Layout) -> usize {
    let node = size_of::<sheet_css::Styled>() + size_of::<sheet_css::ComputedStyle>() + size_of::<sheet_css::style::StyleProperties>();
    let entry = size_of::<usize>() + size_of::<(NodeId, usize)>();
    styled.nodes.len() * (node + entry) + layout.boxes.len() * (size_of::<sheet_layout::LaidBox>() + entry)
}

/// [`layout_bytes`] for one layer with one box.
fn node_bytes() -> usize {
    let entry = size_of::<usize>() + size_of::<(NodeId, usize)>();
    size_of::<sheet_css::Styled>() + size_of::<sheet_css::ComputedStyle>() + size_of::<sheet_layout::LaidBox>() + 2 * entry
}

/// Cached layout + memo epoch for a page of the current document.
struct CachedPageLayout {
    doc: std::sync::Weak<Document>,
    images_gen: u64,
    /// Every image had its size when this was laid out, so later arrivals only repaint it.
    settled: bool,
    styled: Arc<StyledTree>,
    layout: Arc<Layout>,
    canvas_gen: u64,
    frame_gens: HashMap<NodeId, u64>,
}

impl CachedPageLayout {
    fn fits_images(&self, generation: u64) -> bool {
        self.settled || self.images_gen == generation
    }
}

pub(crate) struct ImportDisplay {
    page: PageId,
    layout: external::PageLayout,
}

/// How the player draws one shader box: what `sync_shaders` compares to skip repeats.
#[derive(Clone, Copy, PartialEq)]
struct ShaderDraw {
    scale: f32,
    still: bool,
    picture: Option<(u64, u64)>,
}

pub struct Editor {
    pub design: DesignSummary,
    pub doc: Arc<Document>,
    pub page: PageId,
    pub styled: Arc<StyledTree>,
    pub layout: Arc<Layout>,
    /// Bumped on every document or page change; the canvas memo keys on it.
    pub version: u64,
    pub selected: Option<NodeId>,
    /// Siblings selected alongside the primary layer. The primary is always present first.
    pub additional_selection: Vec<NodeId>,
    pub hovered: Option<NodeId>,
    pub layer_find: Option<TextEdit>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    pub pan: [f32; 2],
    page_cameras: std::collections::HashMap<PageId, ([f32; 2], f32)>,
    saves: saves::Saves,
    pub zoom: f32,
    pub live_pan: Live<[f32; 2]>,
    /// A single tile of overscan covers even unbounded live-only pans.
    #[cfg(target_os = "macos")]
    pub dot_offset: Live<[f32; 2]>,
    #[cfg(target_os = "macos")]
    pub dot_scale: Live<f32>,
    pub live_zoom: Live<f32>,
    pub zoom_label: rune::LiveText,
    /// Largest width of a frame that could have a screen-space title.
    pub widest_frame: std::cell::Cell<f32>,
    pub gesture: Gesture,
    /// The dragged box's offset in page points, and the same in screen points for its outline.
    pub drag_live: Live<[f32; 2]>,
    pub drag_screen: Live<[f32; 2]>,
    pub resize_region: rune::RetainedRegion,
    pub overlay_region: rune::RetainedRegion,
    pub viewport: [f32; 4],
    #[cfg(target_os = "macos")]
    pub viewport_had_inspector: bool,
    /// Page-space edges covered by the retained canvas, or None if it includes every root.
    pub paint_bounds: std::cell::Cell<Option<[f32; 4]>>,
    frame_bounds: std::cell::RefCell<navigation::FrameBounds>,
    pub fitted: bool,
    /// The page point an opened comment centred, kept for the next viewport resize.
    pub comment_reveal: Option<[f32; 2]>,
    pub collapsed: HashSet<NodeId>,
    pub fields: Vec<PropField>,
    pub new_prop: TextEdit,
    pub text_edit: Option<TextEdit>,
    pub text_field_focused: bool,
    pub name_edit: Option<TextEdit>,
    pub status: Option<String>,
    status_format: Option<crate::i18n::Message>,
    /// Agents working in this design now, from the server's presence.
    pub agents: Vec<sheet_server::presence::Badge>,
    pub agent_motion: crate::agent_motion::AgentMotion,
    /// What the left panel shows.
    pub left: LeftTab,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) chat: crate::chat::Chat,
    pub pages_expanded: bool,
    pub components_collapsed: bool,
    pub icon_query: TextEdit,
    /// What the Icons tab shows: every library, one, or the design's own SVG icons.
    pub icon_filter: IconFilter,
    /// The variant the Icons tab shows and inserts, where a library draws it.
    pub icon_variant: sheet_icons::Variant,
    /// Draws the shaders on screen; its frames are what the canvas shows for them.
    pub player: sheet_shaders::Player,
    pub shader_frames: sheet_render::Frames,
    pub(crate) frame_cache: crate::frame_cache::FrameCache,
    pub(crate) nav: crate::frame_nav::FrameNav,
    /// Decoded images, shared with the app; `images_seen` is the generation laid out last.
    pub images: sheet_render::Images,
    pub images_seen: u64,
    /// The current layout asked for an image still loading: its arrival changes sizes.
    layout_awaits: bool,
    /// The last committed layout and the document it was made from. A commit splices one
    /// frame into it only while it is still the layout shown (or the gesture's base), diffing
    /// against that document; a preview's layout never becomes a splice base.
    laid: Option<(Arc<Document>, Arc<Layout>)>,
    /// Recently visited pages' layouts for the current document so switching pages is instant.
    page_layouts: Vec<(PageId, CachedPageLayout)>,
    pages_ahead: ahead::PagesAhead,
    display_lists: std::cell::Cell<sheet_render::DisplayLists>,
    /// A frame painted while an image it shows was loading: its arrival repaints the canvas.
    pub paint_awaits: std::cell::Cell<bool>,
    /// The page and component lists of the document they were read from; see [`Editor::lists`].
    lists: std::cell::RefCell<Option<(std::sync::Weak<Document>, Rc<Lists>)>>,
    pub assets: Vec<AssetItem>,
    asset_stamp: Option<(i64, bool)>,
    /// Lists every design's uploads instead of this design's (Settings → Shared assets).
    pub global_assets: bool,
    pub right: RightTab,
    pub git: crate::repository::Log,
    /// The project files this design syncs with.
    pub files: Option<sheet_db::repository::projects::DesignFiles>,
    /// The open project a library-only design could move to.
    pub nearby_project: Option<sheet_db::repository::projects::Project>,
    pub visual_review: Option<crate::repository::VisualReview>,
    /// A commit whose Restore was pressed once; the second press restores, but only onto the
    /// work that was reviewed at the first.
    confirm_restore: Option<RestoreConfirmation>,
    pub comments: Vec<sheet_db::Comment>,
    pub comment_ui: crate::comments::ReviewUi,
    pub comment_draft: TextEdit,
    pub show_resolved: bool,
    /// Last choice in the format picker. A scene has its own fixed format.
    pub export_format: ExportFormat,
    pub export_scale: f32,
    pub export_preview: Option<crate::panels::ExportPreview>,
    pub export_code_preview: Option<crate::panels::CodePreview>,
    pub export_check: std::cell::RefCell<Option<crate::panels::ExportCheck>>,
    pub figma_report: Option<crate::figma_import::Report>,
    /// Export the selection alone (else the page).
    pub export_selection: bool,
    pub export_embed_fonts: bool,
    /// Also applies to Copy as SVG and layer presets in this tab.
    pub export_outline_text: bool,
    pub exports: crate::export::Jobs,
    /// Text being edited in place on the canvas.
    pub canvas_text: Option<CanvasText>,
    parked: bool,
    /// What the shader player was last told (layout version, gallery open, each box's scale and
    /// stillness); `sync_shaders` skips repeats. `None` makes the next call send it again.
    shader_plan: Option<(u64, bool, Vec<ShaderDraw>)>,
    /// Bumped on every full layout; the canvas memoizes each top-level frame on it. Starts at
    /// a value no other editor used, so a reopened design never matches an old memo.
    pub canvas_gen: u64,
    /// Top-level frames laid out again on their own since the last full layout, each with a
    /// value unique to that splice: the canvas repaints those frames and keeps the rest.
    pub frame_gens: HashMap<NodeId, u64>,
    /// During a live resize or restyle: the press-time layout that previews splice one
    /// frame into, the frame being laid out again, and a counter for its redraws.
    pub live_base: Option<(Arc<StyledTree>, Arc<Layout>)>,
    pub live_root: Option<NodeId>,
    pub live_gen: u64,
    /// The page's shader boxes (id, page rect, shader, params) for a layout version.
    pub shader_boxes: (u64, Vec<(NodeId, [f32; 4], &'static sheet_shaders::Shader, sheet_shaders::Params)>),
    /// Where a dragged layer would land: the row under the pointer and the zone, or `None` with
    /// the pointer past the last row (the page's top level).
    pub layer_drop: Option<Option<(usize, sheet_model::pages::DropZone)>>,
    /// A page tab being renamed: its page and the field.
    pub page_edit: Option<(PageId, TextEdit)>,
    pub stage_edit: TextEdit,
    /// The page colour's opacity in percent.
    pub stage_alpha_edit: TextEdit,
    /// The inspector's structured fields (position, appearance, type) for the selection.
    pub quick: Vec<PropField>,
    /// Bumped whenever `rows` is rebuilt, so the virtual layer list rekeys.
    pub rows_gen: u64,
    /// The document's parent→children index and the layers panel's rows, rebuilt when the
    /// document, page or folding changes rather than on every frame.
    pub index: Arc<sheet_model::Index>,
    pub rows: Rc<Vec<(NodeId, usize)>>,
    pub layer_tree: LayerTree,
    /// Nodes that belong to a component instance (roots and bound clones), drawn in the
    /// component colour in the layers panel and on the canvas. Rebuilt with `rows`.
    pub in_instance: Rc<HashSet<NodeId>>,
    pub instance_roots: Rc<HashSet<NodeId>>,
    /// Instance slot elements: bound, but their children are the instance's own layers.
    pub slots: Rc<HashSet<NodeId>>,
    /// The design's custom properties for the Variables panel. Rebuilt with `rows`.
    pub variables: Rc<Vec<crate::variables::Variable>>,
    pub variables_open: bool,
    /// The variables the selected layer (and its contents) use; `None` with nothing selected.
    /// Kept in step with the selection and every relayout.
    pub selection_vars: Option<Rc<Vec<crate::variables::Variable>>>,
    /// Show every variable even while something is selected.
    pub vars_all: bool,
    /// The Variables panel's open edit, if any, and its search field (open when `Some`).
    pub var_edit: Option<crate::variables::Edit>,
    pub var_search: Option<TextEdit>,
    /// The mode the Variables panel shows and edits (`dark`); `None` is the default values.
    pub var_mode: Option<String>,
    /// Padding and gap when a spacing handle drag began (`spacing::Values`).
    pub spacing_start: Option<crate::spacing::Values>,
    pub(crate) layout_preview: Option<auto_layout::Preview>,
    /// The name field for a new mode, open when `Some`.
    pub mode_edit: Option<TextEdit>,
    /// `icons_in_use`, rebuilt with `rows`.
    icons_used: std::cell::RefCell<Option<(u64, Rc<Vec<UsedIcon>>)>>,
    pub effect_open: Option<usize>,
    pub(crate) shader_draft: Option<crate::inspector::shader::Draft>,
    /// The "Create icon from SVG" dialog, while open.
    pub svg_draft: Option<SvgDraft>,
    pub frame_picker: Option<crate::frame_picker::Picker>,
    /// A component being renamed in the Components panel: its id and the field.
    pub component_edit: Option<(String, TextEdit)>,
    /// A prop value or a new variant being typed in the instance inspector.
    pub prop_edit: Option<crate::component_props::PropEdit>,
    pub size_rule_edit: Option<crate::component_props::responsive::Edit>,
    pub size_rules_open: bool,
    pub reset_preview: Option<crate::component_props::ResetPreview>,
    /// The image the delete confirmation is about.
    pub asset_deletion: Option<AssetDeletion>,
    pub editing_shared_props: bool,
    /// The instance through which the inspector is editing template styles.
    /// A new selection always starts with local edits.
    pub shared_style_instance: Option<String>,
    pub component_drag: Option<(String, [f32; 2])>,
    /// A library component being dragged from the panel: its name and the page point under it.
    pub kit_drag: Option<(String, [f32; 2])>,
    /// What a kit placed last, which the next one goes beside rather than inside.
    pub kit_placed: Option<NodeId>,
    pub slot_drop: Option<NodeId>,
    /// The selection last written for agents.
    published_focus: Option<sheet_db::EditorFocus>,
    pub tool: Tool,
    /// When the current status message appeared, so a notice can leave on its own.
    pub status_seen: Option<(String, f64)>,
    /// True when a deep-linked node was selected before the canvas viewport was measured.
    pending_zoom_selection: bool,
    /// The pen path being drawn, and where the pointer is (page points) for the segment it
    /// would add next.
    pub pen: Vec<crate::props::PenPoint>,
    pub pen_hover: Option<[f32; 2]>,
    /// Page coordinates are only meaningful on the page where the path began.
    parked_pens: HashMap<PageId, Vec<crate::props::PenPoint>>,
    /// Whether the layers panel and the inspector are open. The inspector opens with a
    /// selection and closes without one; its button opens or closes it by hand.
    pub left_open: bool,
    pub right_open: bool,
    pub page_inspector: bool,
    /// On a narrow window, the Layers toggle can temporarily replace the inspector.
    pub prefer_layers: bool,
    /// View > Rulers: pixel rulers along the canvas top and left edges.
    pub rulers: bool,
    /// View > Pixel Grid: a one-pixel grid drawn once zoomed in far enough to see pixels.
    pub pixel_grid: bool,
    /// View > Design grids. The grids themselves belong to their frames.
    pub layout_grids: bool,
    pub(crate) canvas_guides: HashMap<PageId, Vec<sheet_db::guides::CanvasGuide>>,
    /// False when the last `design_guides` read failed, blocking writes so empty state cannot wipe saved guides.
    pub(crate) canvas_guides_loaded: bool,
    pub(crate) frame_grids: crate::frame_grids::FrameGrids,
    /// The inspector's raw CSS list, folded by default.
    pub css_open: bool,
    /// A numeric field being scrubbed (its label dragged): the field and its value at the press.
    pub scrub: Option<(String, f32)>,
    /// The selection's motion playing on the canvas, previewed each frame and never saved.
    pub playing: Option<crate::playback::Playback>,
    /// Live is a canvas input mode. Only a frame the user has entered needs a runtime.
    pub(crate) live_canvas: bool,
    pub(crate) mode_drag: Option<f32>,
    pub(crate) focus_motion: Option<crate::prototype::FocusMotion>,
    pub(crate) prototype: Option<Box<crate::prototype::Prototype>>,
    pub(crate) play_targets: std::cell::RefCell<crate::prototype::Targets>,
    pub(crate) motion_frame: Option<(Arc<Document>, Arc<StyledTree>, Arc<Layout>)>,
    motion_sample: Option<BTreeMap<String, Option<String>>>,
    pub(crate) motion_root: Option<NodeId>,
    pub(crate) motion_gen: u64,
    pub inspection: sheet_css::cascade::Inspection,
    pub(crate) related_motion: crate::motion::Related,
    pub rendered_fonts: Vec<sheet_render::fonts::ResolvedFont>,
    pub(crate) property_editor: Option<appearance::PropertyEditor>,
    pub(crate) common_styles: Vec<StyleGroup>,
    pub(crate) selection_colors: Option<Vec<StyleGroup>>,
    /// The stylesheet rules that style the inspector's target, and the `@keyframes` its
    /// animation plays, for the CSS list.
    pub rules: Vec<sheet_css::rules::Matched>,
    /// Only a scratch file created in this session is eligible for automatic archival.
    pub created_here: bool,
}

/// What pressing Restore a second time does: `commit` replaces the design as it was at `revision`
/// on `branch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreConfirmation {
    pub commit: String,
    pub revision: i64,
    pub branch: Option<String>,
}

pub const RESTORE_STALE: &str = "The design changed after you pressed Restore, so the commit was not restored. Review the newer work, then press Restore again.";
const SUPERSEDED: &str = "This edit was superseded by a change from another client. The newer work was kept.";

/// The one page a replayed step changed, if its operations say so. Variables, shared rules and
/// component templates belong to none.
fn changed_page(tx: &Transaction, before: &Document, after: &Document) -> Option<PageId> {
    let root = |id: &str| after.instances.get(id).or_else(|| before.instances.get(id)).map(|instance| instance.root_id.as_str());
    let mut pages = tx.operations.iter().map(|op| {
        let id = match op {
            Operation::PageSetName { .. } => return Some(None),
            Operation::PageSetStage { page_id, .. } => return Some(page_id.clone()),
            Operation::NodeInsert { node } => node.id(),
            Operation::SubtreeInsert { nodes, .. } => nodes.first()?.id(),
            Operation::SubtreeRestore { id, .. } | Operation::NodePatch { id, .. } | Operation::NodeMove { id, .. }
            | Operation::NodeDelete { id } | Operation::InteractionSet { id, .. } | Operation::InstanceSetOverride { id, .. } => id,
            Operation::InstanceDelete { id } => root(id)?,
            Operation::InstanceSetProps { instance_id, .. } | Operation::InstanceClearOverride { instance_id, .. } => root(instance_id)?,
            Operation::InstanceRestore { instance } => &instance.root_id,
            _ => return None,
        };
        let doc = if after.nodes.contains_key(id) { after } else { before };
        (doc.nodes.contains_key(id) && doc.template_owner(id).is_none()).then(|| sheet_render::page_of(doc, id))
    });
    let first = pages.next()??;
    pages.all(|page| page.as_ref() == Some(&first)).then_some(first)
}

/// A layer a drawing tool makes: where it goes (page points), whether it takes that size or
/// sizes to its content (text), what it is, the styles beyond its place, and its children.
struct Drawn<'a> {
    rect: [f32; 4],
    size: bool,
    name: &'a str,
    namespace: sheet_model::Namespace,
    tag: &'a str,
    extra: &'a [(&'a str, String)],
    attributes: sheet_model::Props,
    children: Vec<Node>,
    label: &'a str,
}

impl<'a> Drawn<'a> {
    /// A sized HTML `div` with no children.
    fn html(rect: [f32; 4], name: &'a str, extra: &'a [(&'a str, String)], label: &'a str) -> Drawn<'a> {
        Drawn { rect, size: true, name, namespace: sheet_model::Namespace::Html, tag: "div", extra, attributes: Default::default(), children: Vec::new(), label }
    }
}

/// A database error as the person reads it in a toast: what happened and what to do, in
/// sentences, without ids or operation names (those stay in the agent-facing message).
pub fn say(e: &sheet_db::DbError) -> String {
    use sheet_model::ApplyError as A;
    let nothing = "Nothing was changed.";
    match e {
        sheet_db::DbError::Apply { source, .. } => match source {
            A::Component { reason } => {
                let mut s = sentences(reason);
                s.push(' ');
                s.push_str(nothing);
                s
            }
            A::BoundToComponent { .. } => format!("That layer belongs to a component instance. Edit the component, or override it on this instance. {nothing}"),
            A::Locked { .. } => format!("Unlock the layer in Layers before changing it or its contents. {nothing}"),
            A::BadParent { reason, .. } => format!("That layer can't go there: {reason}. {nothing}"),
            A::TooManyNodes => format!("This design is at its {} layer limit. Delete some layers first. {nothing}", sheet_model::MAX_NODES),
            _ => format!("The design changed under this edit, so it wasn't applied. Try it again. {nothing}"),
        },
        other => other.to_string(),
    }
}

/// `a; b` as `A. B.`: clauses joined by semicolons read as sentences.
fn sentences(s: &str) -> String {
    s.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "the document was left as it was")
        .map(|p| {
            let mut c = p.chars();
            let first = c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default();
            let body = format!("{first}{}", c.as_str());
            if body.ends_with(['.', '!', '?']) { body } else { format!("{body}.") }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The Icons tab's filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconFilter {
    All,
    Library(sheet_icons::Library),
    /// Icons made from SVG code in this design, and the form that makes one.
    Svg,
}

/// Where an icon in the design comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSource {
    Library(sheet_icons::Library),
    /// Made from SVG markup (`data-icon-library="svg"`).
    Custom,
}

/// One icon the design uses, with every node that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct UsedIcon {
    pub source: IconSource,
    pub name: String,
    pub ids: Vec<NodeId>,
}

/// The "Create icon from SVG" dialog's fields.
pub struct SvgDraft {
    pub name: TextEdit,
    pub code: TextEdit,
}

/// A name for an icon made from markup: its root `id` or `aria-label`, else "SVG icon".
fn svg_name(root: &sheet_icons::svg::SvgElement) -> String {
    root.attributes.get("aria-label").or_else(|| root.attributes.get("id")).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "SVG icon".into())
}

/// An in-place text edit: the text node, the element whose box it draws in, and the field.
#[derive(Clone, Debug)]
pub struct CanvasText {
    pub text: NodeId,
    pub owner: NodeId,
    original: String,
    pub edit: TextEdit,
    runs: Option<sheet_model::text_range::InlineText>,
    revision: i64,
    formatted: bool,
    pub preview_color: Option<sheet_css::Rgba>,
}

/// How an inspector field reads and writes its style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A length: a bare number gets `px`.
    Length,
    /// Written as typed.
    Raw,
    /// Degrees, kept in `transform` beside its other functions.
    Rotation,
    /// `opacity` as a percentage.
    Percent,
    /// The fill's six hex digits: `background`, or `color` on text.
    FillHex,
    /// The fill's opacity as a percentage.
    FillAlpha,
    /// One part (by index) of the first layer of `transition` or `animation`.
    Motion(crate::motion::Motion, usize),
}

/// The inspector's structured fields. Real CSS names, except the synthetic `rotation`,
/// `fill` and `fill-alpha`.
pub const QUICK: &[(&str, FieldKind)] = &[
    ("left", FieldKind::Length),
    ("top", FieldKind::Length),
    ("width", FieldKind::Length),
    ("height", FieldKind::Length),
    ("rotation", FieldKind::Rotation),
    ("border-radius", FieldKind::Length),
    ("opacity", FieldKind::Percent),
    ("fill", FieldKind::FillHex),
    ("fill-alpha", FieldKind::FillAlpha),
    ("border-width", FieldKind::Length),
    ("border-color", FieldKind::Raw),
    ("box-shadow", FieldKind::Raw),
    ("text-shadow", FieldKind::Raw),
    ("filter", FieldKind::Raw),
    ("font-size", FieldKind::Length),
    ("font-family", FieldKind::Raw),
    ("line-height", FieldKind::Raw),
    ("letter-spacing", FieldKind::Length),
    ("padding", FieldKind::Length),
    ("gap", FieldKind::Length),
    ("padding-top", FieldKind::Length),
    ("padding-right", FieldKind::Length),
    ("padding-bottom", FieldKind::Length),
    ("padding-left", FieldKind::Length),
    ("row-gap", FieldKind::Length),
    ("column-gap", FieldKind::Length),
    // Motion's times; its other parts are picked from menus.
    ("transition/duration", FieldKind::Motion(Motion::Transition, 1)),
    ("transition/delay", FieldKind::Motion(Motion::Transition, 3)),
    ("animation/duration", FieldKind::Motion(Motion::Animation, 1)),
    ("animation/delay", FieldKind::Motion(Motion::Animation, 4)),
];

/// What a drag on empty canvas does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Hand,
    /// Drag out a rectangle (a click makes a 100 × 100 one).
    Rect,
    /// Click to place points, drag to bend; Return, Escape or another tool finishes, a click
    /// on the first point closes the shape.
    Pen,
    /// Click to place a text layer and type into it.
    Text,
    Comment,
}

/// A gallery tile's size in px.
pub const GALLERY_TILE: (f32, f32) = (104.0, 78.0);

/// The left panel's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftTab {
    #[cfg(not(target_arch = "wasm32"))]
    Chat,
    Layers,
    Assets,
    Icons,
    Components,
    Shaders,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LayerTree {
    Flat,
    Folded,
    Expanded,
}

/// The right panel's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightTab {
    Design,
    Comments,
    History,
    Export,
}

pub use sheet_server::export::{Format as ExportFormat, Request};

/// A file name from a design name, as the TS export names its downloads.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let s: String = out.trim_matches('-').chars().take(60).collect();
    let s = s.trim_end_matches('-').to_owned();
    if s.is_empty() { "design".into() } else { s }
}

/// What the pages and components lists show, read from one document.
pub struct Lists {
    pub pages: Vec<sheet_model::Page>,
    pub components: Vec<String>,
    pub component_uses: HashMap<String, usize>,
    pub duplicate_components: HashSet<String>,
}

/// An uploaded image in the Assets tab.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetItem {
    pub id: String,
    pub name: String,
    pub size: i64,
    pub media_type: String,
}

/// An image to delete once confirmed, with the ID and name of each design that uses it.
pub struct AssetDeletion {
    pub id: String,
    pub name: String,
    pub designs: Vec<(String, String)>,
    digest: Option<String>,
}

impl AssetDeletion {
    fn read(db: &Db, id: &str, name: &str) -> Result<AssetDeletion, sheet_db::DbError> {
        Ok(AssetDeletion { id: id.into(), name: name.into(), designs: db.asset_users(id)?, digest: db.asset_digest(id)? })
    }
}

/// Where files were dropped, kept while a browser reads them.
pub struct Landing {
    page: PageId,
    parent: Option<NodeId>,
    origin: [f32; 2],
    at: [f32; 2],
}

#[derive(Clone, Copy)]
enum ImagePlacement {
    Paste,
    Drop([f32; 2]),
    Automatic,
}

impl AssetItem {
    pub fn src(&self) -> String {
        format!("/api/asset/{}", self.id)
    }
}

/// 0.2% displays as 0% in the zoom pill while keeping page-coordinate division finite.
pub const MIN_ZOOM: f32 = 0.002;
pub const MAX_ZOOM: f32 = 16.0;
/// One zoom step: the toolbar's zoom in / out and one notch of a ⌘ mouse wheel.
pub const ZOOM_STEP: f32 = 1.25;
/// Screen points a Z-drag must travel before it becomes a marquee instead of a click zoom.
pub const ZOOM_MARQUEE_SLOP: f32 = 4.0;

/// Camera that fits `rect` (`[x, y, w, h]` in page points) into `viewport`, capped by `zoom_limit`.
/// `pad` is the horizontal and vertical inset in screen points.
pub fn camera_fitting_rect(viewport: [f32; 4], rect: [f32; 4], zoom_limit: f32, pad: [f32; 2]) -> Option<([f32; 2], f32)> {
    let [_, _, vw, vh] = viewport;
    let [x, y, w, h] = rect;
    if vw <= 0.0 || vh <= 0.0 || w <= 0.0 || h <= 0.0 || !zoom_limit.is_finite() {
        return None;
    }
    let zoom = ((vw - pad[0]) / w.max(1.0)).min((vh - pad[1]) / h.max(1.0)).clamp(MIN_ZOOM, zoom_limit.max(MIN_ZOOM));
    let pan = [(vw - w * zoom) * 0.5 - x * zoom, (vh - h * zoom) * 0.5 - y * zoom];
    Some((pan, zoom))
}

/// How far a ⌘ / Ctrl wheel zooms. A notched wheel steps by [`ZOOM_STEP`] per notch, so its zoom
/// does not depend on the OS lines-per-notch setting; a trackpad scales with its points. Shift
/// turns a vertical wheel into `dx`, so the vertical turn is read from `unrouted_dy`.
pub fn wheel_zoom_factor(e: &rune::WheelEvent) -> f32 {
    // A forward turn is positive with natural scrolling off and negative with it on.
    // Keep zooming in on negative deltas when the host doesn't report the setting.
    let direction = if e.inverted == Some(false) { 1.0 } else { -1.0 };
    match e.ticks {
        Some(t) if t != 0.0 && !e.page => ZOOM_STEP.powf(direction * t),
        _ => 1.0 + direction * e.unrouted_dy.unwrap_or(e.dy) / 200.0,
    }
    .clamp(0.5, 2.0)
}

fn px(v: Option<&String>) -> Option<f32> {
    v.and_then(|v| v.trim().strip_suffix("px").unwrap_or(v.trim()).parse::<f32>().ok())
}

fn unproject_hit_point(layout: &Layout, styled: &StyledTree, index: usize, point: [f32; 2]) -> Option<[f32; 2]> {
    let b = &layout.boxes[index];
    let style = &styled.nodes[b.styled].style;
    if index == 0 || b.anonymous || style.transforms().is_empty() {
        Some(point)
    } else {
        sheet_render::paint::BoxTransform::new(b.rect, style).unproject(point)
    }
}

/// A canvas generation no editor has used: each editor starts a range of 2^32 of them.
fn next_canvas_epoch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1 << 32, Ordering::Relaxed)
}

/// A value for [`Editor::frame_gens`] never handed out before.
pub(crate) fn next_frame_gen() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn fmt_px(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}px", r as i64) } else { format!("{r}px") }
}

impl Editor {
    pub fn open(design: DesignSummary, doc: impl Into<Arc<Document>>, player: sheet_shaders::Player, images: sheet_render::Images) -> Editor {
        Self::open_with_collapsed(design, doc, player, images, HashSet::new())
    }

    pub fn open_with_collapsed(design: DesignSummary, doc: impl Into<Arc<Document>>, player: sheet_shaders::Player, images: sheet_render::Images, collapsed: HashSet<NodeId>) -> Editor {
        let mut ed = Self::open_page(design, doc.into(), player, images, collapsed, None);
        ed.sync_shaders();
        ed.live_canvas = ed.opens_live();
        ed
    }

    fn open_page(design: DesignSummary, doc: Arc<Document>, player: sheet_shaders::Player, images: sheet_render::Images, collapsed: HashSet<NodeId>, page: PageId) -> Editor {
        // Read before laying out: an image finishing during layout still counts as news.
        let images_seen = images.generation();
        let external::PageLayout { styled, layout, lists, awaits: layout_awaits, .. } =
            external::PageLayout::full(&doc, &page, &images, None);
        let stage_edit = TextEdit::new(doc.stage_color(&page).unwrap_or(""));
        let layout = Arc::new(layout);
        let mut ed = Editor {
            design,
            laid: Some((doc.clone(), layout.clone())),
            page_layouts: Vec::new(),
            pages_ahead: Default::default(),
            display_lists: std::cell::Cell::new(lists),
            doc,
            page,
            styled: Arc::new(styled),
            layout,
            version: 1,
            selected: None,
            additional_selection: Vec::new(),
            hovered: None,
            layer_find: None,
            undo: Vec::new(),
            redo: Vec::new(),
            pan: [0.0, 0.0],
            page_cameras: Default::default(),
            saves: Default::default(),
            zoom: 1.0,
            live_pan: Live::new([0.0, 0.0]),
            #[cfg(target_os = "macos")]
            dot_offset: Live::new([0.0, 0.0]),
            #[cfg(target_os = "macos")]
            dot_scale: Live::new(1.0),
            live_zoom: Live::new(1.0),
            zoom_label: rune::LiveText::new("100%"),
            widest_frame: std::cell::Cell::new(f32::INFINITY),
            gesture: Gesture::Idle,
            drag_live: Live::new([0.0, 0.0]),
            drag_screen: Live::new([0.0, 0.0]),
            resize_region: rune::RetainedRegion::new(),
            overlay_region: Default::default(),
            viewport: [0.0, 0.0, 0.0, 0.0],
            #[cfg(target_os = "macos")]
            viewport_had_inspector: false,
            paint_bounds: std::cell::Cell::new(None),
            frame_bounds: Default::default(),
            fitted: false,
            comment_reveal: None,
            collapsed,
            fields: Vec::new(),
            new_prop: TextEdit::new(""),
            text_edit: None,
            text_field_focused: false,
            name_edit: None,
            status: None,
            status_format: None,
            agents: Vec::new(),
            agent_motion: Default::default(),
            left: LeftTab::Layers,
            #[cfg(not(target_arch = "wasm32"))]
            chat: Default::default(),
            pages_expanded: false,
            components_collapsed: false,
            icon_query: TextEdit::new(""),
            icon_filter: IconFilter::All,
            icon_variant: Default::default(),
            player,
            shader_frames: sheet_render::Frames::default(),
            frame_cache: Default::default(),
            nav: Default::default(),
            images_seen,
            layout_awaits,
            paint_awaits: std::cell::Cell::new(false),
            lists: std::cell::RefCell::new(None),
            images,
            assets: Vec::new(),
            asset_stamp: None,
            global_assets: false,
            right: RightTab::Design,
            files: None,
            nearby_project: None,
            git: Default::default(),
            visual_review: None,
            confirm_restore: None,
            comments: Vec::new(),
            comment_ui: crate::comments::ReviewUi::default(),
            comment_draft: TextEdit::new(""),
            show_resolved: false,
            export_format: ExportFormat::Png,
            export_scale: 2.0,
            export_preview: None,
            export_code_preview: None,
            export_check: Default::default(),
            figma_report: None,
            export_selection: true,
            export_embed_fonts: false,
            export_outline_text: false,
            exports: Default::default(),
            canvas_text: None,
            parked: false,
            pending_zoom_selection: false,
            shader_plan: None,
            canvas_gen: next_canvas_epoch(),
            frame_gens: HashMap::new(),
            live_base: None,
            live_root: None,
            live_gen: 0,
            shader_boxes: (0, Vec::new()),
            layer_drop: None,
            page_edit: None,
            stage_edit,
            stage_alpha_edit: TextEdit::new("100"),
            quick: Vec::new(),
            rows_gen: 0,
            index: Arc::default(),
            rows: Rc::new(Vec::new()),
            layer_tree: LayerTree::Flat,
            in_instance: Rc::new(Default::default()),
            instance_roots: Rc::new(Default::default()),
            slots: Rc::new(Default::default()),
            variables: Rc::new(Vec::new()),
            variables_open: false,
            selection_vars: None,
            vars_all: false,
            var_edit: None,
            var_search: None,
            var_mode: None,
            spacing_start: None,
            layout_preview: None,
            mode_edit: None,
            icons_used: std::cell::RefCell::new(None),
            effect_open: None,
            shader_draft: None,
            svg_draft: None,
            frame_picker: None,
            component_edit: None,
            prop_edit: None,
            size_rule_edit: None,
            size_rules_open: false,
            reset_preview: None,
            asset_deletion: None,
            editing_shared_props: false,
            shared_style_instance: None,
            component_drag: None,
            kit_drag: None,
            kit_placed: None,
            slot_drop: None,
            published_focus: None,
            tool: Tool::Select,
            status_seen: None,
            pen: Vec::new(),
            pen_hover: None,
            parked_pens: HashMap::new(),
            left_open: !cfg!(target_os = "macos"),
            right_open: true,
            page_inspector: false,
            prefer_layers: false,
            rulers: false,
            pixel_grid: true,
            layout_grids: true,
            canvas_guides: Default::default(),
            canvas_guides_loaded: true,
            frame_grids: Default::default(),
            css_open: false,
            scrub: None,
            playing: None,
            live_canvas: false,
            mode_drag: None,
            focus_motion: None,
            prototype: None,
            play_targets: Default::default(),
            motion_frame: None,
            motion_sample: None,
            motion_root: None,
            motion_gen: 0,
            inspection: Default::default(),
            related_motion: Default::default(),
            rendered_fonts: Vec::new(),
            property_editor: None,
            common_styles: Vec::new(),
            selection_colors: None,
            rules: Vec::new(),
            created_here: false,
        };
        ed.refresh_rows();
        ed.sync_stage_fields();
        ed
    }

    /// A draft only replaces a player job. Saving, exporting and undo continue
    /// to see the last committed document until Apply.
    pub fn refresh_shader_preview(&mut self) {
        self.shader_boxes.0 = u64::MAX;
        self.shader_plan = None;
        self.canvas_gen += 1;
        self.sync_shaders();
    }

    /// Tells the player which shaders are on screen: every shader box on the page, and the
    /// gallery's tiles while the Shaders tab is open.
    ///
    /// Each box draws at the resolution the camera shows it (a power-of-two step of the zoom,
    /// at most 2 device pixels per px). Boxes off screen hold a still frame. The moving ones
    /// share a pixel budget per frame, so a page of large shaders can't saturate the GPU and
    /// starve the canvas. Cheap to call on every camera move: the player is only told when
    /// the plan changes.
    pub fn sync_shaders(&mut self) {
        /// Device pixels the moving shaders may draw per frame, together.
        const MOVING_BUDGET: f32 = 2.5e6;
        if self.parked { return; }
        let zoom_scale = (2.0 * self.zoom).log2().ceil().exp2().clamp(0.25, 2.0);
        let view = self.padded_view();
        // The shader boxes change only with the layout; the camera moves far more often.
        if self.shader_boxes.0 != self.version {
            let mut boxes = Vec::new();
            for b in self.layout.boxes.iter().filter(|b| !b.anonymous) {
                let node = &self.styled.nodes[b.styled];
                let Some(id) = node.node_id() else { continue };
                if let Some(draft) = self.shader_draft.as_ref().filter(|d| d.id == id) {
                    boxes.push((id.to_owned(), b.rect, draft.shader, draft.preview()));
                } else if node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)
                    && !node.attributes.contains_key(sheet_shaders::HIDDEN_ATTRIBUTE)
                    && let Some((shader, params)) = sheet_shaders::info(self.doc.nodes.get(id)) {
                    boxes.push((id.to_owned(), b.rect, shader, params));
                }
            }
            self.shader_boxes = (self.version, boxes);
        }
        let on_screen = |[x, y, w, h]: [f32; 4]| {
            view.is_none_or(|[x0, y0, x1, y1]| x + w >= x0 && x <= x1 && y + h >= y0 && y <= y1)
        };
        let boxes = &self.shader_boxes.1;
        let sidebar = self.left == LeftTab::Shaders && (!cfg!(target_os = "macos") || self.left_open);
        let gallery = sidebar || self.shader_draft.as_ref().is_some_and(|d| !d.code_open);
        let moving: f32 = boxes.iter().filter(|(_, rect, ..)| on_screen(*rect))
            .map(|(_, [_, _, w, h], ..)| w * h * zoom_scale * zoom_scale).sum();
        let active_scale = if moving > MOVING_BUDGET {
            // Snap the shared factor to eighths so small layout changes don't redraw everything.
            let factor = ((MOVING_BUDGET / moving).sqrt() * 8.0).floor().max(1.0) / 8.0;
            (zoom_scale * factor).max(0.25)
        } else {
            zoom_scale
        };
        // Offscreen frames only serve as a placeholder until the camera reaches them.
        let quality = |rect| if on_screen(rect) { (active_scale, false) } else { (0.25, true) };
        // A picture still loading is drawn once it arrives.
        let pictures: Vec<_> = boxes.iter().map(|(.., params)| params.image().and_then(|src| self.images.get(src)).map(|(px, _)| px)).collect();
        let draw = |(rect, picture): ([f32; 4], &Option<rune::Pixels>)| {
            let (scale, still) = quality(rect);
            ShaderDraw { scale, still, picture: picture.as_ref().map(rune::Pixels::signature) }
        };
        let draws = || boxes.iter().map(|(_, rect, ..)| *rect).zip(&pictures).map(draw);
        // Keys, sizes and params follow the layout version. Camera moves usually keep
        // this plan, including gallery defaults, entirely unchanged.
        if let Some((version, show_gallery, plan)) = &self.shader_plan
            && *version == self.version && *show_gallery == gallery
            && plan.iter().copied().eq(draws())
        {
            return;
        }
        let plan: Vec<_> = draws().collect();
        let mut jobs = Vec::with_capacity(boxes.len() + if gallery { sheet_shaders::all().len() } else { 0 });
        for (((id, [_, _, w, h], shader, params), picture), &ShaderDraw { scale, still, .. }) in boxes.iter().zip(&pictures).zip(&plan) {
            jobs.push(sheet_shaders::Job { key: sheet_shaders::JobKey::Node(id.clone()), shader, params: params.clone(), size: (*w, *h), scale, picture: picture.clone(), still });
        }
        if gallery {
            for shader in sheet_shaders::all() {
                jobs.push(sheet_shaders::Job { key: sheet_shaders::JobKey::Gallery(&shader.name), shader, params: shader.defaults(), size: GALLERY_TILE, scale: if sidebar { 2.0 } else { 1.0 }, picture: None, still: !sidebar });
            }
        }
        self.shader_plan = Some((self.version, gallery, plan));
        self.shader_frames = self.player.set_jobs(jobs);
    }

    /// Draws every shader again, when what the player has to draw them with changed.
    #[cfg(target_arch = "wasm32")]
    pub fn redraw_shaders(&mut self) {
        self.shader_plan = None;
        self.canvas_gen += 1;
        self.sync_shaders();
    }

    pub fn set_left(&mut self, tab: LeftTab) {
        self.left = tab;
        self.sync_shaders();
    }

    pub fn inspector_open(&self) -> bool {
        self.right_open && (self.right != RightTab::Design || self.selected.is_some() || self.page_inspector)
    }

    #[cfg(target_os = "macos")]
    pub fn docked_inspector(&self) -> bool {
        self.selected.is_some() || (self.right == RightTab::Comments && (self.tool == Tool::Comment || self.comment_ui.active.is_some()))
    }

    #[cfg(target_os = "macos")]
    pub fn close_inspector(&mut self) {
        if self.tool == Tool::Comment { self.tool = Tool::Select; }
        self.right = RightTab::Design;
        self.right_open = false;
        self.page_inspector = false;
        self.confirm_restore = None;
        self.prefer_layers = false;
    }

    pub fn set_right(&mut self, db: &Db, tab: RightTab) {
        if tab == RightTab::Export && !self.can_export_selection() { return; }
        self.right = tab;
        self.right_open = true;
        self.page_inspector = tab == RightTab::Design && self.selected.is_none();
        self.prefer_layers = false;
        self.confirm_restore = None;
        match tab {
            RightTab::Comments => { self.refresh_comments(db); }
            RightTab::History => {
                self.refresh_files(db);
                self.git.stale = true;
            }
            _ => {}
        }
    }

    /// Whether the next press of Restore on `commit` replaces what is open.
    pub fn confirming_restore(&self, commit: &str) -> bool {
        self.confirm_restore.as_ref().is_some_and(|c| c.commit == commit && c.revision == self.revision())
    }

    /// The first press on `commit` asks; the second takes the confirmation to restore with if
    /// neither the revision nor the checked-out Git `branch` changed meanwhile.
    pub fn press_restore(&mut self, commit: &str, branch: Option<String>) -> Option<RestoreConfirmation> {
        if let Some(c) = &self.confirm_restore
            && c.commit == commit
            && c.revision == self.revision()
        {
            if c.branch == branch {
                return self.confirm_restore.take();
            }
            self.confirm_restore = None;
            self.git.branch = branch;
            self.git.stale = true;
            self.status = Some(RESTORE_STALE.into());
            self.status_seen = None;
            return None;
        }
        self.confirm_restore = Some(RestoreConfirmation { commit: commit.to_owned(), revision: self.revision(), branch });
        None
    }

    pub fn withdraw_restore(&mut self) {
        self.confirm_restore = None;
    }

    /// Withdraws a confirmation armed on another Git branch once polling catches up, and says why.
    pub fn withdraw_stale_branch(&mut self) {
        if self.confirm_restore.as_ref().is_some_and(|c| c.branch != self.git.branch) {
            self.confirm_restore = None;
            self.status = Some(RESTORE_STALE.into());
            self.status_seen = None;
        }
    }

    /// Withdraws a confirmation given for work that someone else has since changed, and says why.
    fn withdraw_stale_restore(&mut self) {
        if self.confirm_restore.as_ref().is_some_and(|c| c.revision != self.revision()) {
            self.confirm_restore = None;
            self.status = Some(RESTORE_STALE.into());
            self.status_seen = None;
        }
    }

    pub fn set_notice(&mut self, notice: impl Into<Option<crate::i18n::Message>>) {
        self.status_format = notice.into();
        self.status = self.status_format.as_ref().map(crate::i18n::Message::english);
        self.status_seen = None;
    }

    pub fn status_text(&self, status: &str) -> String {
        match &self.status_format {
            Some(format) if format.english() == status => format.shown(),
            _ => crate::i18n::message(status),
        }
    }

    /// Announces a new sync problem once; History keeps showing it.
    pub fn refresh_files(&mut self, db: &Db) -> bool {
        let Ok(files) = db.design_files(&self.design.id) else { return false };
        let nearby = if files.is_some() { None } else {
            db.projects().ok().and_then(|p| p.iter().find(|p| p.current).or(p.first()).cloned())
        };
        let moved = std::mem::replace(&mut self.nearby_project, nearby.clone()) != nearby;
        if files == self.files {
            return moved;
        }
        let problem = |f: &Option<sheet_db::repository::projects::DesignFiles>| f.as_ref().and_then(|f| f.error.clone());
        if let Some(error) = problem(&files).filter(|e| problem(&self.files).as_ref() != Some(e)) {
            self.status = Some(format!("Files not synced. {error}"));
            self.status_seen = None;
        } else if let (Some(was), Some(now)) = (&self.files, &files)
            && was.folder != now.folder
            && let Some(place) = now.place()
        {
            self.set_notice(if was.folder.is_none() {
                notice!("Saved to {{0}}. Edits save there automatically.", place)
            } else {
                notice!("Saved to {{0}}. The folder follows the design’s name.", place)
            });
        }
        self.files = files;
        true
    }

    pub fn refresh_comments(&mut self, db: &Db) -> bool {
        match db.comments(&self.design.id) {
            Ok(c) => {
                if c != self.comments {
                    self.refresh_comment_pictures(db, &c);
                    self.nav.comments_changed();
                }
                self.comments = c;
                self.comment_ui.reconcile(&self.comments);
                self.remember_comment_positions(db);
                true
            }
            Err(e) => {
                self.status = Some(e.to_string());
                false
            }
        }
    }

    pub fn add_comment(&mut self, db: &Db) {
        self.save_comment(db);
    }

    pub fn resolve_comment(&mut self, db: &Db, id: &str, resolved: bool) {
        if let Err(e) = db.set_comment_resolved(&self.design.id, id, resolved) {
            self.status = Some(say(&e));
        }
        self.refresh_comments(db);
    }

    pub fn delete_comment(&mut self, db: &Db, id: &str) {
        if let Err(e) = db.delete_comment(&self.design.id, id) {
            self.status = Some(say(&e));
        }
        self.refresh_comments(db);
    }

    /// The Export panel can target the current page even while layers are selected.
    /// Layer commands and presets target the layers regardless of the panel setting.
    pub fn export_scope(&self, source: crate::export::Source) -> crate::export::Scope {
        use crate::export::{Scope, Source};
        if source == Source::Panel && !self.export_selection && !self.scene_selection() {
            return Scope::Page(self.page.clone());
        }
        let mut selected = HashSet::new();
        let mut layers: Vec<_> = self.selection()
            .filter(|id| self.doc.nodes.contains_key(*id) && !self.doc.is_page_node(id) && selected.insert(id.as_str()))
            .collect();
        if layers.len() > 1 {
            // A selected ancestor already draws its entire subtree.
            let parent = |id: &str| self.doc.nodes.get(id).and_then(Node::parent_id);
            layers.retain(|id| !std::iter::successors(parent(id), |id| parent(id)).any(|id| selected.contains(id)));
        }
        match layers.split_first() {
            Some((first, rest)) => Scope::Selection { first: (*first).clone(), rest: rest.iter().copied().cloned().collect() },
            None => Scope::Page(self.selection().find(|id| self.doc.is_page_node(id)).cloned().or_else(|| self.page.clone())),
        }
    }

    pub fn svg_request(&self, source: crate::export::Source) -> Request {
        self.export_scope(source).request(ExportFormat::Svg, self.export_scale, false, self.export_outline_text)
    }

    /// The file the Export tab makes, and its name. JSON always contains the entire document.
    pub fn export_request(&self, db: &Db) -> Result<(String, Request), String> {
        self.export_request_for(db, self.panel_format(), crate::export::Source::Panel)
    }

    pub(crate) fn export_request_for(&self, db: &Db, format: ExportFormat, source: crate::export::Source) -> Result<(String, Request), String> {
        use crate::export::Scope;
        let scope = if format == ExportFormat::Json { Scope::Page(None) } else { self.export_scope(source) };
        if format.is_mobile() && !self.expo_available(&scope) {
            return Err(tr!("Select a phone or tablet frame, or choose a page with mobile frames.").into());
        }
        if format != ExportFormat::Svg { scope.single()?; }
        let base = match &scope {
            Scope::Selection { first, rest } if rest.is_empty() => self.layer_file_base(first),
            _ => slug(&db.design_name(&self.design.id).map_err(|e| say(&e))?),
        };
        let request = scope.request(format, self.export_scale, self.export_embed_fonts, self.export_outline_text);
        Ok((format!("{base}.{}", format.ext()), request))
    }

    /// Reuse a fully measured, committed page. Pointer previews and stale
    /// image dimensions must never leak into an exported project.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mobile_layout(&self) -> Option<(Arc<StyledTree>, Arc<Layout>)> {
        let (doc, layout) = self.laid.as_ref()?;
        (!self.layout_awaits && self.playing.is_none() && self.motion_frame.is_none()
            && Arc::ptr_eq(doc, &self.doc) && Arc::ptr_eq(layout, &self.layout))
            .then(|| (self.styled.clone(), layout.clone()))
    }

    /// Use the name on disk even before the next refresh after a rename.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub fn export_document(&self, db: &Db) -> Result<Arc<Document>, String> {
        let name = db.design_name(&self.design.id).map_err(|e| say(&e))?;
        let mut doc = self.doc.clone();
        if doc.name != name { Arc::make_mut(&mut doc).name = name; }
        Ok(doc)
    }

    #[cfg(test)]
    pub fn export_file(&self, db: &Db) -> Result<(Vec<u8>, String), String> {
        let (name, request) = self.export_request(db)?;
        let file = request.run(db, &self.export_document(db)?, &self.images.synchronous())?;
        let mut made = crate::files::Made::default();
        made.push(name, file);
        made.files.pop().map(|(name, bytes)| (bytes, name)).ok_or_else(|| "nothing was made".into())
    }

    /// The selected layer's export presets, or why they could not be read.
    pub fn export_presets(&self) -> Result<Vec<ExportPreset>, String> {
        let Some(id) = self.selected.as_deref() else { return Ok(Vec::new()) };
        let value = self.doc.element(id).and_then(|e| e.attributes.get(export_presets::ATTRIBUTE));
        export_presets::parse(value.map(String::as_str))
    }

    /// Replaces the selected layer's export presets as one undoable edit.
    pub fn set_export_presets(&mut self, db: &Db, presets: &[ExportPreset], label: &str) {
        let Some(id) = self.selected.clone() else { return };
        if self.doc.element(&id).is_none() {
            self.status = Some("Only elements can carry export settings. Select the text's parent box instead.".into());
            return;
        }
        if let Err(error) = export_presets::validate(presets) {
            self.status = Some(error);
            return;
        }
        let attributes = BTreeMap::from([(export_presets::ATTRIBUTE.to_owned(), export_presets::serialize(presets))]);
        let op = Operation::NodePatch { id, patch: NodePatch::Element { tag: None, attributes, styles: Default::default() } };
        self.transact(db, Transaction::new(label, vec![op]));
    }

    /// Changes one preset of the selected layer; `edit` gets a copy to change.
    pub fn edit_export_preset(&mut self, db: &Db, index: Option<usize>, label: &str, edit: impl FnOnce(&mut Vec<ExportPreset>, Option<usize>)) {
        match self.export_presets() {
            Ok(mut presets) => {
                edit(&mut presets, index);
                self.set_export_presets(db, &presets, label);
            }
            Err(e) => self.status = Some(e),
        }
    }

    /// The file name a layer's presets start from: its layer name as a slug.
    pub fn layer_file_base(&self, id: &str) -> String {
        slug(&self.doc.layer_name(id))
    }

    /// Every file the selected layer's presets make.
    pub fn layer_export_requests(&self) -> Result<Vec<(String, Request)>, String> {
        let Some(id) = self.selected.as_deref() else { return Err("Select a layer to export.".into()) };
        let presets = self.export_presets()?;
        if presets.is_empty() {
            return Err("This layer has no export presets. Add one with + in the Export section.".into());
        }
        let base = self.layer_file_base(id);
        let dupes = export_presets::duplicate_names(&presets, &base);
        if !dupes.is_empty() {
            return Err(format!("Two presets would both write {}. Give one a different suffix.", dupes.join(", ")));
        }
        Ok(presets.iter().map(|p| {
            let format = match p.format {
                PresetFormat::Png => ExportFormat::Png,
                PresetFormat::Jpg => ExportFormat::Jpg,
                PresetFormat::Svg => ExportFormat::Svg,
                PresetFormat::Pdf => ExportFormat::Pdf,
            };
            let scope = crate::export::Scope::Selection { first: id.to_owned(), rest: Vec::new() };
            (p.file_name(&base), scope.request(format, f32::from(p.scale.get()), false, self.export_outline_text))
        }).collect())
    }

    pub fn refresh_assets(&mut self, db: &Db) -> bool {
        if let Err(error) = self.sync_assets(db) {
            self.status = Some(error.to_string());
            return false;
        }
        true
    }

    pub fn refresh_open_assets(&mut self, db: &Db, changed: &mut bool) -> bool {
        if self.left != LeftTab::Assets { return true; }
        match self.sync_assets(db) {
            Ok(updated) => { *changed |= updated; true }
            Err(error) if error.is_busy() => false,
            Err(error) => {
                let message = error.to_string();
                *changed |= self.status.as_ref() != Some(&message);
                self.status = Some(message);
                false
            }
        }
    }

    fn sync_assets(&mut self, db: &Db) -> Result<bool, sheet_db::DbError> {
        // Read the clock first so a concurrent upload can never mark a stale list current.
        let stamp = (db.asset_stamp()?, self.global_assets);
        if self.asset_stamp == Some(stamp) { return Ok(false); }
        let scope = if self.global_assets { sheet_db::AssetScope::All } else { sheet_db::AssetScope::Design(&self.design.id) };
        let assets: Vec<_> = db.assets(scope)?.into_iter()
            .map(|(id, name, media_type, size)| AssetItem { id, name, size, media_type }).collect();
        self.asset_stamp = Some(stamp);
        if assets == self.assets { return Ok(false); }
        self.assets = assets;
        Ok(true)
    }

    pub fn import_images(&mut self, db: &Db, files: &[FileHandle], at: Option<[f32; 2]>) {
        self.load_images(db, files, at.map(ImagePlacement::Drop), None);
    }

    /// What a drop at `point` in the window lands on.
    pub fn landing(&self, point: [f32; 2]) -> Landing {
        let at = self.to_page(point);
        let (parent, origin) = self.draw_parent(at);
        Landing { page: self.page.clone(), parent, origin, at }
    }

    pub fn drop_images(&mut self, db: &Db, files: &[FileHandle], landing: Option<&Landing>) {
        if landing.and_then(|l| l.parent.as_ref()).is_some_and(|id| !self.doc.nodes.contains_key(id)) {
            self.status = Some("The place you dropped the image on is gone. Drop it again.".into());
            return;
        }
        self.load_images(db, files, Some(landing.map_or(ImagePlacement::Automatic, |l| ImagePlacement::Drop(l.at))), landing);
    }

    pub(crate) fn upload_shader_image(&mut self, db: &Db, file: &FileHandle) -> Option<String> {
        self.load_images(db, std::slice::from_ref(file), None, None)
    }

    fn load_images(&mut self, db: &Db, files: &[FileHandle], placement: Option<ImagePlacement>, landing: Option<&Landing>) -> Option<String> {
        let mut uploaded = None;
        let mut problems = Vec::new();
        let mut offset = 0.0;
        let mut batch = None;
        for file in files {
            let name = file.name().to_owned();
            let media = match crate::files::extension(file).as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => {
                    problems.push(format!("{name} has an unsupported file type"));
                    continue;
                }
            };
            let result = (|| -> Result<(), String> {
                use std::io::Read;
                let reader = file.reader().map_err(|e| e.to_string())?;
                if file.size().is_some_and(|size| size > Db::MAX_ASSET_BYTES as u64) {
                    return Err(format!("{name} exceeds the 1 GiB file limit"));
                }
                let mut bytes = Vec::new();
                reader.take(Db::MAX_ASSET_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                if bytes.len() > Db::MAX_ASSET_BYTES {
                    return Err(format!("{name} exceeds the 1 GiB file limit"));
                }
                if let Some(target) = placement {
                    let size = sheet_render::images::natural_size(&bytes).map_err(|e| format!("Could not open {name} ({e})"))?;
                    let at = match target {
                        ImagePlacement::Drop([x, y]) => ImagePlacement::Drop([x + offset, y + offset]),
                        _ => target,
                    };
                    self.place_image(db, &name, media, &bytes, size, at, landing)?;
                    if matches!(at, ImagePlacement::Automatic)
                        && let Some(r) = self.selected.as_deref().and_then(|id| self.media_rect(id))
                    {
                        batch = Some(batch.map_or(r, |b| media::union(b, r)));
                    }
                    offset += 24.0;
                } else {
                    let id = db.create_asset(Some(&self.design.id), &name, media, &bytes).map_err(|e| e.to_string())?;
                    uploaded = Some(format!("/api/asset/{id}"));
                }
                Ok(())
            })();
            if let Err(e) = result {
                problems.push(e);
            }
        }
        if !problems.is_empty() {
            self.status = Some(problems.join(" · "));
        }
        if let Some(rect) = batch {
            self.reveal_insert(rect);
        }
        self.refresh_assets(db);
        uploaded
    }

    /// Asks before deleting an image for good, naming the designs that would lose it.
    pub fn ask_delete_asset(&mut self, db: &Db, asset: &AssetItem) {
        match AssetDeletion::read(db, &asset.id, &asset.name) {
            Ok(deletion) => self.asset_deletion = Some(deletion),
            Err(e) => self.status = Some(say(&e)),
        }
    }

    /// Deletes the image the confirmation names, unless it or the designs using it changed since.
    pub fn delete_asset(&mut self, db: &Db) {
        let Some(asked) = self.asset_deletion.take() else { return };
        let (mut replaced, mut changed) = (false, None);
        let deleted = db.delete_asset_if(&asked.id, |db| {
            let now = AssetDeletion::read(db, &asked.id, &asked.name)?;
            replaced = now.digest.is_some() && now.digest != asked.digest;
            changed = (now.designs != asked.designs).then_some(now);
            Ok(!replaced && changed.is_none())
        });
        if replaced {
            self.status = Some("This image was replaced while you were deciding, so it was not deleted.".into());
            self.refresh_assets(db);
            return;
        }
        if changed.is_some() {
            self.asset_deletion = changed;
            return;
        }
        if let Err(e) = deleted {
            self.status = Some(say(&e));
        }
        self.images.forget_asset(&asked.id);
        // The canvas keeps what it has drawn, so draw every page again without the image.
        self.page_layouts.clear();
        self.pages_ahead = Default::default();
        self.keep_drafts(Self::relayout);
        self.refresh_assets(db);
    }

    /// An `<img>` of the asset, placed like any insert, 240×160 and cropped to fill.
    pub fn insert_asset(&mut self, db: &Db, asset: &AssetItem) {
        let spot = match self.media_spot(240., 160.) {
            Ok(spot) => spot,
            Err(message) => {
                self.status = Some(message);
                return;
            }
        };
        let node = self.asset_layer(asset, 240.0, 160.0, spot);
        let id = node.id().to_owned();
        self.transact(db, Transaction::new("Insert image", vec![Operation::NodeInsert { node }]));
        if self.select_media(id) {
            self.set_left(LeftTab::Layers);
        }
    }

    pub fn paste_image(&mut self, db: &Db, image: &rune::ClipboardImage) {
        if let Err(error) = self.place_image(db, "Pasted image.png", "image/png", image.png(), image.size(), ImagePlacement::Paste, None) {
            self.status = Some(error);
        } else {
            self.refresh_assets(db);
        }
    }

    fn place_image(&mut self, db: &Db, name: &str, media: &str, bytes: &[u8], (width, height): (u32, u32), placement: ImagePlacement, landing: Option<&Landing>) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err(format!("{name} has no visible pixels. Choose a different image."));
        }
        let scale = (1024.0 / width.max(height) as f32).min(1.0);
        let asset = ImportAsset::new(name.into(), media, bytes);
        let item = AssetItem { id: asset.id().into(), name: name.into(), size: bytes.len() as i64, media_type: media.into() };
        let (width, height) = (width as f32 * scale, height as f32 * scale);
        let spot = match placement {
            ImagePlacement::Drop(p) => {
                let (parent, [x, y]) = landing.map_or_else(|| self.draw_parent(p), |l| (l.parent.clone(), l.origin));
                (parent, f64::from(p[0] - x - width / 2.0), f64::from(p[1] - y - height / 2.0))
            }
            ImagePlacement::Paste => {
                let target = self.place_insert(width.into(), height.into());
                if target.0 == self.page { self.media_spot(width.into(), height.into())? } else { target }
            }
            ImagePlacement::Automatic => self.media_spot(width.into(), height.into())?,
        };
        let reveal = matches!(placement, ImagePlacement::Paste) && spot.0 == self.page;
        let node = self.asset_layer(&item, width, height, spot);
        let id = node.id().to_owned();
        let label = if matches!(placement, ImagePlacement::Paste) { "Paste image" } else { "Drop image" };
        let tx = Transaction::new(label, vec![Operation::NodeInsert { node }]);
        let inverse = self.commit_with_assets(db, &tx, &[asset], true)
            .ok_or_else(|| self.status.take().unwrap_or_else(|| format!("Could not insert {name}. Try again.")))?;
        self.record_undo(inverse);
        if landing.is_some_and(|l| l.page != self.page) { return Ok(()); }
        if reveal {
            self.select_media(id);
        } else {
            self.select(Some(id));
        }
        self.set_left(LeftTab::Layers);
        Ok(())
    }

    fn asset_layer(&self, asset: &AssetItem, width: f32, height: f32, (parent, x, y): (PageId, f64, f64)) -> Node {
        let attributes = sheet_model::Props::from([("src".into(), asset.src()), ("alt".into(), asset.name.clone())]);
        let mut styles = sheet_model::Props::new();
        for (k, v) in [("position", "absolute".to_owned()), ("left", fmt_px(x as f32)), ("top", fmt_px(y as f32)), ("width", fmt_px(width)), ("height", fmt_px(height)), ("object-fit", "cover".to_owned())] {
            styles.insert(k.into(), v);
        }
        if parent.as_ref().is_some_and(|id| self.slots.contains(id)) {
            styles.retain(|k, _| !matches!(k.as_str(), "position" | "left" | "top"));
        }
        let order = self.doc.next_order(parent.as_deref());
        Node::Element(sheet_model::ElementNode { id: sheet_model::new_id("element"), parent_id: parent, order, namespace: sheet_model::Namespace::Html, tag: "img".into(), attributes, styles })
    }

    /// A shader from the gallery: top level and free-positioned, placed like a frame.
    pub fn insert_shader(&mut self, db: &Db, name: &str) {
        let Some(shader) = sheet_shaders::get(name) else { return };
        let (x, y) = self.doc.free_frame_spot(self.page.as_deref());
        let node = sheet_shaders::node(shader, &sheet_shaders::Options { parent: self.page.clone(), order: self.doc.next_order(self.page.as_deref()), at: Some((x, y)), ..Default::default() });
        let id = node.id().to_owned();
        self.transact(db, Transaction::new(format!("Insert {name} shader"), vec![Operation::NodeInsert { node }]));
        self.select(Some(id));
        self.set_left(LeftTab::Layers);
    }

    /// Catches up with images that arrived since the last look; true when the view changes.
    /// The current document's pages and component ids in list order. Read once per document
    /// (any replacement of `doc` is a new one), so a list row costs O(1) however long the list.
    pub fn lists(&self) -> Rc<Lists> {
        let mut cached = self.lists.borrow_mut();
        if let Some((doc, lists)) = cached.as_ref()
            && std::ptr::eq(doc.as_ptr(), Arc::as_ptr(&self.doc))
        {
            return lists.clone();
        }
        let template_roots: HashSet<&str> = self
            .doc
            .components
            .values()
            .flat_map(|c| c.template_root_ids.iter().map(String::as_str))
            .collect();
        let mut component_uses: HashMap<String, usize> = HashMap::new();
        for inst in self.doc.instances.values() {
            if self.doc.top_of(&inst.root_id).is_none_or(|top| !template_roots.contains(top)) {
                *component_uses.entry(inst.component_id.clone()).or_insert(0) += 1;
            }
        }
        let mut name_counts: HashMap<String, usize> = HashMap::with_capacity(self.doc.components.len());
        for c in self.doc.components.values() {
            *name_counts.entry(c.name.to_ascii_lowercase()).or_insert(0) += 1;
        }
        let duplicate_components: HashSet<String> = self
            .doc
            .components
            .values()
            .filter(|c| name_counts.get(&c.name.to_ascii_lowercase()).copied().unwrap_or(0) > 1)
            .map(|c| c.id.clone())
            .collect();
        let lists = Rc::new(Lists {
            pages: self.doc.pages(),
            components: self.doc.components.keys().cloned().collect(),
            component_uses,
            duplicate_components,
        });
        *cached = Some((Arc::downgrade(&self.doc), lists.clone()));
        lists
    }

    /// Only a layout that waited on one lays out again, and only a canvas that painted
    /// without one repaints: an asset tile's preview arriving leaves the canvas alone.
    pub fn images_arrived(&mut self) -> bool {
        let g = self.images.generation();
        if g == self.images_seen {
            return false;
        }
        self.images_seen = g;
        self.nav.peeks.clear();
        if self.layout_awaits || self.motion_frame.is_some() || self.prototype.is_some() {
            self.keep_drafts(|ed| {
                ed.clear_motion_frame();
                ed.layout_document();
            });
        } else if self.paint_awaits.replace(false) {
            self.canvas_gen += 1;
            self.frame_gens.clear();
        }
        self.sync_shaders();
        true
    }

    /// Runs a layout that only an image caused, keeping what is typed in the fields that save on Enter.
    fn keep_drafts(&mut self, lay_out: impl FnOnce(&mut Self)) {
        let (text, stage, alpha) = (self.text_edit.clone(), self.stage_edit.clone(), self.stage_alpha_edit.clone());
        lay_out(self);
        (self.text_edit, self.stage_edit, self.stage_alpha_edit) = (text, stage, alpha);
    }

    pub(crate) fn relayout(&mut self) {
        self.stop_motion();
        self.layout_document();
    }

    fn layout_document(&mut self) {
        self.install_layout(external::PageLayout::full(&self.doc, &self.page, &self.images, self.padded_view()));
    }

    /// Lays out only the top-level frame that changed since the last committed layout, when
    /// one placed frame holds every change; true when it did. On a page of many frames an
    /// edit then costs one frame's layout and repaint instead of the page's.
    fn layout_changed_frame(&mut self) -> bool {
        if self.playing.is_some() || self.motion_frame.is_some() {
            return false;
        }
        // A gesture's preview spliced into the press-time layout; otherwise the one shown.
        let (styled, layout) = self.live_base.clone().unwrap_or_else(|| (self.styled.clone(), self.layout.clone()));
        let Some((base_doc, base_layout)) = self.laid.clone() else { return false };
        if !Arc::ptr_eq(&layout, &base_layout) {
            return false;
        }
        let Some(page) = external::PageLayout::splice(&base_doc, &self.doc, &self.page, &self.images, &styled, &layout) else { return false };
        self.install_layout(page);
        true
    }

    /// Keeps the committed boxes when the edit only changed how they paint (colours, opacity,
    /// shadows, transforms), across any number of frames or through a stylesheet; true when it did.
    fn restyle_in_place(&mut self) -> bool {
        if self.playing.is_some() || self.motion_frame.is_some() || self.layout_awaits {
            return false;
        }
        let (styled, layout) = self.live_base.clone().unwrap_or_else(|| (self.styled.clone(), self.layout.clone()));
        if !self.laid.as_ref().is_some_and(|(_, base)| Arc::ptr_eq(&layout, base)) {
            return false;
        }
        let Some(page) = external::PageLayout::restyle(&self.doc, &self.page, &styled, &layout) else { return false };
        self.install_layout(page);
        true
    }

    pub(crate) fn take_display_lists(&self, paint: &sheet_render::Paint<'_>) -> sheet_render::DisplayLists {
        let lists = self.display_lists.take();
        if self.laid.as_ref().is_some_and(|(doc, layout)| {
            std::ptr::eq(paint.layout, layout.as_ref()) && std::ptr::eq(paint.doc, doc.as_ref())
                && std::ptr::eq(paint.styled, self.styled.as_ref())
        }) {
            lists
        } else {
            Default::default()
        }
    }

    fn install_layout(&mut self, page: external::PageLayout) {
        // An edit can make the cached trees unusable. Release those now, even if
        // the next page switch is a long way off.
        let before = self.laid.take();
        self.carry_page_layouts(before.as_ref().map(|(doc, _)| doc));
        self.display_lists.set(page.lists);
        let styled = std::mem::replace(&mut self.styled, Arc::new(page.styled));
        let layout = std::mem::replace(&mut self.layout, Arc::new(page.layout));
        self.laid = Some((self.doc.clone(), self.layout.clone()));
        if layout.boxes.len() > 2000 { ahead::release((before, styled, layout)); }
        let same_tree = if !page.frames.is_empty() {
            self.layout_awaits |= page.awaits;
            for frame in page.frames {
                self.frame_gens.insert(frame, next_frame_gen());
            }
            // A splice verified the roots, components, instances and CSS.
            Arc::ptr_eq(&self.index, &self.doc.index())
        } else {
            self.layout_awaits = page.awaits;
            self.paint_awaits.set(false);
            self.canvas_gen += 1;
            self.frame_gens.clear();
            false
        };
        self.laid_out(same_tree);
    }

    /// What follows a new layout of the current document, whole or one frame.
    fn laid_out(&mut self, same_tree: bool) {
        self.version += 1;
        self.live_base = None;
        self.live_root = None;
        self.sync_shaders();
        if let Some(id) = &self.selected
            && !self.doc.nodes.contains_key(id)
        {
            self.select(None);
        }
        if let Some(primary) = self.selected.as_ref().and_then(|id| self.doc.nodes.get(id)) {
            self.additional_selection.retain(|id| self.doc.nodes.get(id).is_some_and(|n| n.parent_id() == primary.parent_id()));
        } else {
            self.additional_selection.clear();
        }
        if same_tree {
            self.sync_selection_vars();
        } else {
            self.refresh_rows();
        }
        self.sync_fields();
    }

    /// Rebuilds the cached index and layer rows.
    pub fn refresh_rows(&mut self) {
        self.index = self.doc.index();
        self.instance_roots = Rc::new(self.doc.instances.values().map(|i| i.root_id.clone()).collect());
        self.in_instance = Rc::new(self.doc.instances.values().flat_map(|i| std::iter::once(i.root_id.clone()).chain(i.bindings.keys().cloned())).collect());
        self.slots = Rc::new(self.doc.live_slots());
        self.rebuild_layer_rows();
        self.variables = Rc::new(crate::variables::Variable::collect(&self.doc));
        self.sync_selection_vars();
    }

    /// Recomputes `selection_vars` from the styled tree the canvas already built.
    pub fn sync_selection_vars(&mut self) {
        self.selection_vars = self.selected.as_ref().map(|id| Rc::new(crate::variables::used_by(&self.variables, &self.doc, &self.index, &self.styled, id)));
    }

    /// Folds or unfolds a layer in the layers panel, and remembers it for the next open.
    pub fn toggle_collapsed(&mut self, db: &Db, id: &str, recursive: bool) {
        let opening = self.collapsed.remove(id);
        if !opening {
            self.collapsed.insert(id.to_owned());
        } else if recursive {
            let mut descendants = self.index.children(id).to_vec();
            while let Some(child) = descendants.pop() {
                self.collapsed.remove(&child);
                descendants.extend_from_slice(self.index.children(&child));
            }
        } else {
            let folds: Vec<_> = self.index.children(id).iter().filter(|child| self.layer_has_children(child)).cloned().collect();
            self.collapsed.extend(folds);
        }
        self.save_layer_folds(db);
    }

    fn save_layer_folds(&mut self, db: &Db) {
        self.rebuild_layer_rows();
        let mut ids: Vec<String> = self.collapsed.iter().filter(|n| self.doc.nodes.contains_key(*n)).cloned().collect();
        ids.sort();
        self.save_folded(db, ids);
    }

    /// Restores the layers folded shut when this design was last open.
    pub fn load_collapsed(&mut self, db: &Db) {
        match Self::read_folds(db, &self.design.id, &self.doc) {
            Ok(next) => {
                if next != self.collapsed {
                    self.collapsed = next;
                    self.rebuild_layer_rows();
                }
            }
            Err(e) => self.status = Some(format!("The folded layers could not be read ({e}); every layer starts open.")),
        }
    }

    /// Restores the camera each page had when this design was last open, so it reopens where
    /// the person left it instead of zoomed to fit.
    pub fn load_cameras(&mut self, db: &Db) {
        match db.page_cameras(&self.design.id) {
            Ok(cams) => {
                for (page, pan, zoom) in cams {
                    if page.as_ref().is_none_or(|id| self.doc.nodes.contains_key(id)) {
                        self.page_cameras.insert(page, (pan, zoom.clamp(MIN_ZOOM, MAX_ZOOM)));
                    }
                }
            }
            Err(e) => self.status = Some(format!("The saved camera could not be read ({e}); the canvas zooms to fit instead.")),
        }
    }

    pub fn has_saved_camera(&self) -> bool {
        self.page_cameras.contains_key(&self.page)
    }

    /// The first camera for the page on screen: the one saved for it, else zoom to fit.
    pub fn fit_or_restore(&mut self) {
        if self.pending_zoom_selection && self.viewport[2] > 0.0 && self.viewport[3] > 0.0 {
            self.pending_zoom_selection = false;
            if self.selected.is_some() {
                self.zoom_to_selection();
                if self.fitted { return; }
            }
        }
        match self.page_cameras.get(&self.page).copied() {
            Some((pan, zoom)) => {
                self.set_camera(pan, zoom);
                self.limit_restored_zoom();
                self.fitted = true;
            }
            None => self.fit(),
        }
    }

    /// Refills both fields from the same colour the canvas shows.
    pub fn sync_stage_fields(&mut self) {
        let paint = self.stage_rgba().map(crate::props::Paint::from_rgba);
        self.stage_alpha_edit = TextEdit::new(paint.as_ref().map_or(100, |p| p.alpha).to_string());
        self.stage_edit = TextEdit::new(paint.map(|p| p.hex).unwrap_or_else(|| self.doc.stage_color(&self.page).unwrap_or("").to_owned()));
    }

    /// This page's stage colour, resolved.
    pub fn stage_rgba(&self) -> Option<sheet_css::Rgba> {
        if let Gesture::Stage { color } = self.gesture { return Some(color); }
        self.doc.stage_color(&self.page).and_then(sheet_css::color::parse_color).map(|c| c.resolve(sheet_css::Rgba::BLACK))
    }

    pub fn preview_stage(&mut self, color: sheet_css::Rgba) {
        if matches!(self.gesture, Gesture::Idle | Gesture::Stage { .. }) {
            self.gesture = Gesture::Stage { color };
            self.sync_stage_fields();
        }
    }

    pub fn finish_stage_preview(&mut self, db: &Db, cancelled: bool, label: &str) {
        let Gesture::Stage { color } = self.gesture else { return };
        self.gesture = Gesture::Idle;
        if cancelled {
            self.sync_stage_fields();
        } else {
            self.set_stage_rgba(db, color, label);
        }
    }

    fn set_stage_rgba(&mut self, db: &Db, c: sheet_css::Rgba, label: &str) {
        let hex = c.to_hex();
        if self.doc.stage_color(&self.page) != Some(hex.as_str()) {
            self.transact(db, Transaction::new(label, vec![Operation::PageSetStage { page_id: self.page.clone(), color: Some(hex) }]));
        }
        self.sync_stage_fields();
    }

    /// Sets the page colour's opacity from its field (0–100 %).
    pub fn commit_stage_alpha(&mut self, db: &Db, fallback: sheet_css::Rgba) {
        let raw = self.stage_alpha_edit.text.trim().trim_end_matches('%').trim().to_owned();
        let Some(pct) = raw.parse::<f32>().ok().filter(|p| (0.0..=100.0).contains(p)) else {
            self.status = Some(format!("“{raw}” is not an opacity. Use a number from 0 to 100."));
            self.sync_stage_fields();
            return;
        };
        let c = self.stage_rgba().unwrap_or(fallback);
        self.set_stage_rgba(db, c.with_alpha(pct / 100.0), "Page colour opacity");
    }

    /// Hides the page colour (opacity 0, keeping the colour) or shows it again at full opacity.
    pub fn toggle_stage_visible(&mut self, db: &Db) {
        let Some(c) = self.stage_rgba() else {
            self.status = Some("This page has no colour to hide. Type one in the Page field first.".into());
            return;
        };
        let shown = c.a > 0.001;
        self.set_stage_rgba(db, c.with_alpha(if shown { 0.0 } else { 1.0 }), if shown { "Hide page colour" } else { "Show page colour" });
    }

    fn cache_current_page_layout(&mut self, budget: usize) {
        if self.layout_awaits || self.playing.is_some() || self.motion_frame.is_some() {
            return;
        }
        if !self.laid.as_ref().is_some_and(|(d, l)| Arc::ptr_eq(d, &self.doc) && Arc::ptr_eq(l, &self.layout)) {
            return;
        }
        let Some(mut remaining) = budget.checked_sub(layout_bytes(&self.styled, &self.layout)) else { return };
        // Keep the most recent layouts that fit alongside this one.
        for (i, (_, c)) in self.page_layouts.iter().enumerate().rev() {
            if self.page_layouts.len() - i >= PAGES_CACHED
                || layout_bytes(&c.styled, &c.layout) > remaining
            {
                ahead::release(self.page_layouts.drain(..=i).map(|(_, c)| (c.styled, c.layout)).collect::<Vec<_>>());
                break;
            }
            remaining -= layout_bytes(&c.styled, &c.layout);
        }
        self.page_layouts.push((
            self.page.clone(),
            CachedPageLayout {
                doc: Arc::downgrade(&self.doc),
                images_gen: self.images_seen,
                settled: false,
                styled: self.styled.clone(),
                layout: self.layout.clone(),
                canvas_gen: self.canvas_gen,
                frame_gens: self.frame_gens.clone(),
            },
        ));
    }

    fn swap_page_layout(&mut self, page: &PageId) -> Option<CachedPageLayout> {
        self.page_layouts.retain(|(p, c)| {
            p != &self.page && c.doc.as_ptr() == Arc::as_ptr(&self.doc) && c.fits_images(self.images_seen)
        });
        // Take the destination first so making room cannot evict it.
        let next = self.page_layouts.iter().position(|(p, _)| p == page)
            .map(|pos| self.page_layouts.remove(pos).1);
        self.cache_current_page_layout(PAGE_CACHE_BYTES);
        next
    }

    fn restore_page_layout(&mut self, cached: Option<CachedPageLayout>) {
        // Release the outgoing page's raster jobs and textures even when
        // the destination has never been opened.
        self.frame_cache.clear();
        let Some(cached) = cached else { return self.relayout() };
        self.display_lists.take();
        let old = (std::mem::replace(&mut self.styled, cached.styled), std::mem::replace(&mut self.layout, cached.layout));
        if old.1.boxes.len() > 2000 { ahead::release((old, self.laid.take())); }
        self.laid = Some((self.doc.clone(), self.layout.clone()));
        self.layout_awaits = false;
        self.paint_awaits.set(false);
        if cached.images_gen == self.images_seen {
            self.canvas_gen = cached.canvas_gen;
            self.frame_gens = cached.frame_gens;
        } else {
            self.canvas_gen = next_canvas_epoch();
            self.frame_gens.clear();
        }
        // The document index, instance bindings and variables are unchanged.
        self.rebuild_layer_rows();
        self.laid_out(true);
    }

    /// Sidebar and keyboard navigation can keep the same viewport, so a layout
    /// callback may never arrive to fit a page that has no saved camera yet.
    pub fn switch_page(&mut self, page: PageId) {
        self.agent_motion.pause_follow();
        self.set_page(page);
        if !self.fitted { self.fit_or_restore(); }
    }

    /// Switches to `page` and fits it whole. When clearing the selection will close a docked
    /// inspector on the next layout pass, wait for that wider viewport to do the final fit.
    pub(crate) fn switch_page_overview(&mut self, page: PageId, tx: &mut rune::Tx) {
        #[cfg(target_os = "macos")]
        let docked = |e: &Self| e.inspector_open() && e.docked_inspector();
        #[cfg(not(target_os = "macos"))]
        let docked = |e: &Self| e.inspector_open();
        let had_docked = docked(self);
        if self.page == page {
            self.agent_motion.pause_follow();
            if self.live_canvas {
                self.clear_inline_focus(tx);
                self.nav.set_live_overview();
            } else if self.selected.is_some() {
                self.select(None);
            }
        } else {
            self.switch_page(page);
        }
        self.fit();
        if had_docked && !docked(self) {
            self.page_cameras.remove(&self.page);
            self.fitted = false;
        }
    }

    fn target_rect(&self, id: &str) -> Option<[f32; 4]> {
        self.displayed_rect(id).or_else(|| {
            if self.doc.hidden_by(id).is_some() { return None; }
            let Node::Text(text) = self.doc.nodes.get(id)? else { return None };
            self.displayed_rect(text.parent_id.as_deref()?)
        })
    }

    /// Jumps to a deep-linked page and/or node (frame). When `node` exists and is drawn, it
    /// determines the page so the target is always visible. Returns a status message if a target
    /// was missing or not drawn.
    pub fn focus_target(&mut self, page: Option<PageId>, node: Option<&str>) -> Option<String> {
        let mut warning = None;
        if let Some(node_id) = node {
            if self.doc.is_page_node(node_id) {
                self.pending_zoom_selection = false;
                self.switch_page(Some(node_id.to_owned()));
                self.select(None);
                return None;
            }
            if self.doc.nodes.contains_key(node_id) && self.doc.template_owner(node_id).is_none() {
                self.stop_prototype();
                let target_page = sheet_render::page_of(&self.doc, node_id);
                let previous_page = self.page.clone();
                let switched = target_page != previous_page;
                let (previous_selected, previous_additional) = if switched {
                    let prev = (self.selected.clone(), self.additional_selection.clone());
                    self.switch_page(target_page);
                    prev
                } else {
                    (None, Vec::new())
                };
                if self.target_rect(node_id).is_some() {
                    self.select(Some(node_id.to_owned()));
                    if self.viewport[2] > 0.0 && self.viewport[3] > 0.0 {
                        self.pending_zoom_selection = false;
                        self.zoom_to_selection();
                    } else {
                        self.pending_zoom_selection = true;
                        self.fitted = false;
                    }
                    return None;
                }
                // Undrawable (e.g. display: none): restore previous state unless an explicit valid page is given.
                if switched {
                    self.switch_page(previous_page);
                    self.select(previous_selected);
                    if !previous_additional.is_empty() {
                        self.additional_selection = previous_additional;
                        self.refresh_common_styles();
                    }
                }
                warning = Some("That layer is not drawn on the canvas.".to_owned());
            } else if self.doc.nodes.contains_key(node_id) {
                warning = Some("That layer is not drawn on the canvas.".to_owned());
            } else {
                warning = Some("That layer could not be found in this design.".to_owned());
            }
        }
        if let Some(target_page) = page {
            let exists = target_page.is_none() || self.doc.pages().iter().any(|p| p.id == target_page);
            if exists {
                self.pending_zoom_selection = false;
                self.switch_page(target_page);
            } else if warning.is_none() {
                warning = Some("That page could not be found in this design.".to_owned());
            }
        }
        warning
    }

    pub fn set_page(&mut self, page: PageId) {
        self.stop_prototype();
        if self.page == page {
            return;
        }
        if self.fitted {
            self.page_cameras.insert(self.page.clone(), (self.pan, self.zoom));
        }
        let cached = self.swap_page_layout(&page);
        self.reset_page(page);
        if let Some(&(pan, zoom)) = self.page_cameras.get(&self.page) {
            self.set_camera(pan, zoom);
            self.fitted = true;
        }
        self.restore_page_layout(cached);
        self.live_canvas = self.opens_live();
        if self.fitted {
            self.limit_restored_zoom();
        }
    }

    pub(crate) fn set_play_page(&mut self, page: PageId) {
        let cached = self.swap_page_layout(&page);
        self.reset_page(page);
        self.restore_page_layout(cached);
    }

    fn reset_page(&mut self, page: PageId) {
        self.agent_motion.clear();
        self.agent_motion.land();
        if matches!(self.gesture, Gesture::Stage { .. } | Gesture::Guide { .. } | Gesture::Selecting { .. }) { self.gesture = Gesture::Idle; }
        if self.page != page {
            self.comment_ui.clear_draft();
            self.comment_draft = TextEdit::new("");
            if !self.pen.is_empty() {
                self.parked_pens.insert(self.page.clone(), std::mem::take(&mut self.pen));
            }
            self.restore_pen(&page);
        }
        self.page = page;
        self.nav.leave_page();
        self.selected = None;
        self.additional_selection.clear();
        self.sync_stage_fields();
        self.fitted = false;
    }

    fn restore_pen(&mut self, page: &PageId) {
        self.pen_hover = None;
        if matches!(self.gesture, Gesture::Pen) { self.gesture = Gesture::Idle; }
        self.pen = self.parked_pens.remove(page).unwrap_or_default();
        if !self.pen.is_empty() { self.tool = Tool::Pen; }
    }

    /// Subdivide at powers of two so dots stay on the page grid at every zoom.
    #[cfg(target_os = "macos")]
    pub fn dot_pitch(&self) -> f32 {
        24.0 * self.zoom / self.zoom.log2().round().exp2()
    }

    pub fn set_camera(&mut self, pan: [f32; 2], zoom: f32) {
        self.agent_motion.cancel_insert();
        self.pan = pan;
        let previous = (self.zoom * 100.).round();
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let percent = (self.zoom * 100.).round();
        if percent != previous {
            self.zoom_label.set(format!("{}%", percent as i32));
        }
        self.live_pan.set(self.pan);
        #[cfg(target_os = "macos")]
        {
            let pitch = self.dot_pitch();
            self.dot_scale.set(pitch / 24.);
            self.dot_offset.set(pan.map(|v| v.rem_euclid(pitch)));
        }
        self.live_zoom.set(self.zoom);
        self.project_focus(self.viewport[0]);
        // Shaders follow the camera: sharper when zoomed in, still once off screen.
        self.sync_shaders();
    }

    /// Canvas-local point → page point.
    pub fn to_page(&self, p: [f32; 2]) -> [f32; 2] {
        [(p[0] - self.pan[0]) / self.zoom, (p[1] - self.pan[1]) / self.zoom]
    }

    /// Page-space edges with a quarter screen of overscan on each side.
    pub fn padded_view(&self) -> Option<[f32; 4]> {
        let [_, _, w, h] = self.viewport;
        self.padded_view_in((w, h))
    }

    pub(crate) fn padded_view_in(&self, (w, h): (f32, f32)) -> Option<[f32; 4]> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let [left, top] = self.to_page([-0.25 * w, -0.25 * h]);
        let [right, bottom] = self.to_page([1.25 * w, 1.25 * h]);
        Some([left, top, right, bottom])
    }

    /// A live offset alone is enough until a previously omitted frame could become visible.
    pub fn pan_is_covered(&self) -> bool {
        self.paint_bounds.get().is_none_or(|[left, top, right, bottom]| {
            let [x, y] = self.to_page([0.0, 0.0]);
            let [r, b] = self.to_page([self.viewport[2], self.viewport[3]]);
            x >= left && y >= top && r <= right && b <= bottom
        })
    }

    /// Stop when the frame fills both dimensions of the canvas, always allowing
    /// actual size. Use the nearest frame in a gutter, and paint order for overlaps.
    pub(crate) fn zoom_limit_at(&self, point: [f32; 2]) -> f32 {
        let [_, _, vw, vh] = self.viewport;
        if vw <= 0. || vh <= 0. { return MAX_ZOOM; }
        let page = self.page.as_ref().and_then(|id| self.layout.by_node.get(id)).copied().unwrap_or(0);
        let Some(root) = self.layout.boxes.get(page) else { return MAX_ZOOM };
        let point = unproject_hit_point(&self.layout, &self.styled, page, point).unwrap_or(point);
        let near = self.zoom_candidates(page, point);
        self.nearest_zoom_limit(point, near.as_deref().unwrap_or(&root.children)).1
    }

    fn nearest_zoom_limit(&self, point: [f32; 2], frames: &[usize]) -> (f32, f32) {
        let [_, _, vw, vh] = self.viewport;
        let mut nearest = f32::INFINITY;
        let mut limit = MAX_ZOOM;
        for &i in sheet_render::paint::in_paint_order(&self.layout, &self.styled, frames).iter().rev() {
            let b = &self.layout.boxes[i];
            let [x, y, w, h] = b.rect;
            let style = &self.styled.nodes[b.styled].style;
            if b.anonymous || !style.visible || style.opacity <= 0.001 || w <= 0. || h <= 0. { continue; }
            let Some([px, py]) = unproject_hit_point(&self.layout, &self.styled, i, point) else { continue };
            let dx = (x - px).max(px - x - w).max(0.);
            let dy = (y - py).max(py - y - h).max(0.);
            let distance = dx * dx + dy * dy;
            if distance < nearest {
                nearest = distance;
                limit = (vw / w).max(vh / h).clamp(1., MAX_ZOOM);
                if distance == 0. { break; }
            }
        }
        (nearest, limit)
    }

    /// A camera saved in a larger window can exceed the current frame's limit.
    fn limit_restored_zoom(&mut self) {
        if self.zoom <= 1. { return; }
        let center = [self.viewport[2] * 0.5, self.viewport[3] * 0.5];
        let point = self.to_page(center);
        let limit = self.zoom_limit_at(point);
        if self.zoom > limit {
            self.set_camera([center[0] - point[0] * limit, center[1] - point[1] * limit], limit);
        }
    }

    /// Zooms by `factor` keeping canvas point `about` still.
    pub fn zoom_about(&mut self, about: [f32; 2], factor: f32) {
        if !factor.is_finite() { return; }
        self.agent_motion.pause_follow();
        // Even at a zoom limit, where nothing else happens.
        self.agent_motion.cancel_insert();
        let before = self.to_page(about);
        let mut zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if zoom > self.zoom && zoom > 1. {
            // Panning onto a larger frame must never turn a zoom-in into a zoom-out.
            zoom = zoom.min(self.zoom_limit_at(before).max(self.zoom));
        }
        if zoom == self.zoom { return; }
        self.set_camera([about[0] - before[0] * zoom, about[1] - before[1] * zoom], zoom);
    }

    /// The camera that fits the page's content (or the page box) into the canvas.
    pub fn fit_camera(&self) -> Option<([f32; 2], f32)> {
        self.camera_around(self.whole_page())
    }

    /// What Zoom to fit shows, and whether devices stand on it.
    pub(crate) fn whole_page(&self) -> ([f32; 4], bool) {
        let open_page_content = if self.doc.is_bounded_page(&self.page) { None } else { self.page_artwork() };
        open_page_content.unwrap_or_else(|| {
            let rect = sheet_render::content_bounds(&self.layout).unwrap_or([0.0, 0.0, self.layout.size.0, self.layout.size.1]);
            (rect, false)
        })
    }

    pub(crate) fn camera_around(&self, (bounds, has_device): ([f32; 4], bool)) -> Option<([f32; 2], f32)> {
        let [_, _, vw, vh] = self.viewport;
        if vw <= 0.0 || vh <= 0.0 {
            return None;
        }
        let vertical = if has_device { 84. } else { 64. };
        let zoom = ((vw - 128.) / bounds[2].max(1.0)).min((vh - vertical * 2.) / bounds[3].max(1.0)).clamp(MIN_ZOOM, 1.0);
        let pan = [(vw - bounds[2] * zoom) / 2.0 - bounds[0] * zoom, (vh - bounds[3] * zoom) / 2.0 - bounds[1] * zoom];
        Some((pan, zoom))
    }

    pub fn fit(&mut self) {
        let Some((pan, zoom)) = self.fit_camera() else { return };
        self.set_camera(pan, zoom);
        self.fitted = true;
    }

    pub fn displayed_rect(&self, id: &str) -> Option<[f32; 4]> {
        let (styled, layout) = match self.live_frame(id).or(self.motion_frame.as_ref()) {
            Some((_, styled, layout)) => (styled, layout),
            None if self.prototype.is_some() => (&self.styled, &self.layout),
            None => return self.layout.by_node.get(id).map(|&i| self.layout.boxes[i].rect),
        };
        let [x, y, w, h] = layout.boxes[*layout.by_node.get(id)?].rect;
        let mut points = [[x, y], [x + w, y], [x, y + h], [x + w, y + h]];
        let mut at = styled.by_id.get(id).copied();
        while let Some(i) = at {
            let node = &styled.nodes[i];
            if !node.style.transforms().is_empty()
                && let Some(b) = node.node_id().and_then(|id| layout.by_node.get(id)).map(|&i| &layout.boxes[i])
                && !b.anonymous
            {
                let transform = sheet_render::paint::BoxTransform::new(b.rect, &node.style);
                points = points.map(|point| transform.project(point));
            }
            at = node.parent;
        }
        let x0 = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
        let y0 = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        let x1 = points.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
        let y1 = points.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        Some([x0, y0, x1 - x0, y1 - y0])
    }

    /// The topmost document node drawn at page point `p`.
    pub fn hit(&self, p: [f32; 2]) -> Option<NodeId> {
        let preview = self.motion_frame.as_ref();
        let (styled, layout) = preview.map_or((&self.styled, &self.layout), |(_, styled, layout)| (styled, layout));
        let mut hit = self.hit_layout(styled, layout, 0, p, preview.is_some())?;
        while let Some(owner) = self.doc.locked_by(&hit) {
            hit = self.doc.nodes.get(owner)?.parent_id()?.to_owned();
            if self.page.as_ref() == Some(&hit) { return None; }
        }
        Some(hit)
    }

    pub(crate) fn hit_layout(&self, styled: &StyledTree, layout: &Layout, root: usize, p: [f32; 2], preview: bool) -> Option<NodeId> {
        fn contains(l: &Layout, i: usize, [x, y]: [f32; 2]) -> bool {
            let [x0, y0, x1, y1] = l.boxes[i].hit_bounds;
            x >= x0 - 0.5 && x <= x1 + 0.5 && y >= y0 - 0.5 && y <= y1 + 0.5
        }
        fn walk(ed: &Editor, l: &Layout, st: &StyledTree, i: usize, p: [f32; 2], preview: bool) -> Option<usize> {
            if !contains(l, i, p) { return None; }
            let b = &l.boxes[i];
            let [x, y, w, h] = b.rect;
            let s = &st.nodes[b.styled].style;
            if preview && i != 0 && !b.anonymous && (!s.visible || s.opacity <= 0.001) {
                return None;
            }
            let p = unproject_hit_point(l, st, i, p)?;
            let inside = p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h;
            let clips = s.overflow_x != sheet_css::style::Overflow::Visible
                || s.overflow_y != sheet_css::style::Overflow::Visible;
            if clips && !inside {
                return None;
            }
            // Avoid sorting or even fetching the styles of thousands of
            // unrelated siblings on every pointer event.
            let candidates: Vec<usize>;
            let children = if b.children.len() > 64 {
                let [px, py] = p;
                let near = if preview { None } else { ed.frame_candidates(i, [px - 0.5, py - 0.5, px + 0.5, py + 0.5]) };
                candidates = near.as_deref().unwrap_or(&b.children).iter().copied().filter(|&c| contains(l, c, p)).collect();
                &candidates
            } else {
                &b.children
            };
            sheet_render::paint::in_paint_order(l, st, children).iter().rev().copied()
                .find_map(|child| walk(ed, l, st, child, p, preview))
                .or_else(|| (inside && !b.anonymous && i != 0).then_some(i))
        }
        let b = &layout.boxes[walk(self, layout, styled, root, p, preview)?];
        styled.nodes[b.styled].node_id().map(str::to_owned)
    }

    /// Every layer drawn at page point `p`, deepest first.
    pub fn hits_at(&self, p: [f32; 2]) -> Vec<NodeId> {
        fn walk(ed: &Editor, i: usize, p: [f32; 2], out: &mut Vec<usize>) {
            let (l, st) = (&ed.layout, &ed.styled);
            let b = &l.boxes[i];
            let [bx0, by0, bx1, by1] = b.hit_bounds;
            if p[0] < bx0 - 0.5 || p[0] > bx1 + 0.5 || p[1] < by0 - 0.5 || p[1] > by1 + 0.5 {
                return;
            }
            let Some(p) = unproject_hit_point(l, st, i, p) else { return };
            let [x, y, w, h] = b.rect;
            let inside = p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h;
            let s = &st.nodes[b.styled].style;
            let clips = s.overflow_x != sheet_css::style::Overflow::Visible
                || s.overflow_y != sheet_css::style::Overflow::Visible;
            if clips && !inside {
                return;
            }
            if inside && !b.anonymous && i != 0 {
                out.push(i);
            }
            // Use the same conservative bounds as a normal click, in the
            // parent's local coordinates. Preserve the menu's sibling order.
            let [x, y] = p;
            let near = ed.frame_candidates(i, [x - 0.5, y - 0.5, x + 0.5, y + 0.5]);
            for &c in near.as_deref().unwrap_or(&b.children) {
                walk(ed, c, p, out);
            }
        }
        let mut boxes = Vec::new();
        walk(self, 0, p, &mut boxes);
        let mut out: Vec<NodeId> = Vec::new();
        let mut seen = HashSet::new();
        for &i in boxes.iter().rev() {
            let Some(id) = self.styled.nodes[self.layout.boxes[i].styled].node_id() else { continue };
            if self.page.as_deref() == Some(id) || self.doc.locked_by(id).is_some() {
                continue;
            }
            if seen.insert(id) {
                out.push(id.to_owned());
            }
        }
        out
    }

    /// The outermost instance at this node, including an instance placed inside another.
    fn selection_target<'a>(&'a self, id: &'a str) -> &'a str {
        let mut root = id;
        let mut at = Some(id);
        while let Some(node) = at.filter(|node| self.in_instance.contains(*node)) {
            if self.instance_roots.contains(node) {
                root = node;
            }
            at = self.doc.nodes.get(node).and_then(Node::parent_id);
            if at.is_some_and(|parent| self.slots.contains(parent)) {
                break;
            }
        }
        root
    }

    /// Where a drop at a node lands: the nearest instance slot holding it, else (as for
    /// selection) the outermost instance around it, else the node itself.
    fn drop_target<'a>(&'a self, id: &'a str) -> &'a str {
        let mut root = id;
        let mut at = Some(id);
        while let Some(node) = at.filter(|node| self.in_instance.contains(*node)) {
            if self.slots.contains(node) {
                return node;
            }
            if self.instance_roots.contains(node) {
                root = node;
            }
            at = self.doc.nodes.get(node).and_then(Node::parent_id);
        }
        root
    }

    pub fn can_move(&self, id: &str) -> bool {
        self.doc.locked_by(id).is_none() && self.page.as_deref() != Some(id) && (!self.in_instance.contains(id)
            || self.instance_roots.contains(id) && self.doc.nodes.get(id).and_then(Node::parent_id)
                .is_none_or(|p| !self.in_instance.contains(p) || self.slots.contains(p)))
    }

    /// Selection goes to the top-level frame first, then deeper on repeated clicks inside it,
    /// as design tools do: a click selects the outermost unselected ancestor below the selection.
    pub fn pick(&self, deepest: &str) -> NodeId {
        if self.in_instance.contains(deepest) {
            return self.selection_target(deepest).to_owned();
        }
        let mut chain = vec![deepest.to_owned()];
        let mut cur = self.doc.nodes.get(deepest).and_then(Node::parent_id).map(str::to_owned);
        while let Some(c) = cur {
            if self.page.as_deref() == Some(c.as_str()) {
                break;
            }
            chain.push(c.clone());
            cur = self.doc.nodes.get(&c).and_then(Node::parent_id).map(str::to_owned);
        }
        chain.reverse();
        match &self.selected {
            Some(sel) => match chain.iter().position(|c| c == sel) {
                Some(k) if k + 1 < chain.len() => chain[k + 1].clone(),
                Some(_) => sel.clone(),
                None => {
                    // Selecting a sibling at the selection's depth keeps that depth.
                    let depth = self.depth(sel);
                    chain.get(depth.min(chain.len() - 1)).cloned().unwrap_or_else(|| chain[0].clone())
                }
            },
            None => chain[0].clone(),
        }
    }

    fn depth(&self, id: &str) -> usize {
        let mut d = 0;
        let mut cur = self.doc.nodes.get(id).and_then(Node::parent_id);
        while let Some(c) = cur {
            if self.page.as_deref() == Some(c) {
                break;
            }
            d += 1;
            cur = self.doc.nodes.get(c).and_then(Node::parent_id);
        }
        d
    }

    /// Unfolds every layer above `id` in the layers panel (for this session; the remembered
    /// folding is untouched) and returns its row there.
    pub fn expand_to(&mut self, id: &str) -> Option<usize> {
        let mut opened = false;
        let mut cur = self.doc.nodes.get(id).and_then(Node::parent_id).map(str::to_owned);
        while let Some(c) = cur {
            opened |= self.collapsed.remove(&c);
            cur = self.doc.nodes.get(&c).and_then(Node::parent_id).map(str::to_owned);
        }
        if opened {
            self.rebuild_layer_rows();
        }
        self.rows.iter().position(|(r, _)| r == id)
    }

    /// Selects `id`, switching to the page it is on first.
    pub fn reveal(&mut self, id: &str) {
        let mut top = id.to_owned();
        while let Some(p) = self.doc.nodes.get(&top).and_then(|n| n.parent_id()) {
            top = p.to_owned();
        }
        let page = self.doc.is_page_node(&top).then_some(top);
        if page != self.page {
            self.set_page(page);
        }
        self.select(Some(id.to_owned()));
    }

    /// Cached icons placed in this design, computed lazily when the Icons tab reads it.
    pub fn icons_used(&self) -> Rc<Vec<UsedIcon>> {
        if let Some((v, list)) = self.icons_used.borrow().as_ref()
            && *v == self.version
        {
            return list.clone();
        }
        let list = Rc::new(self.icons_in_use());
        *self.icons_used.borrow_mut() = Some((self.version, list.clone()));
        list
    }

    /// The icons placed in this design (library ones and ones made from SVG), once each by
    /// source and name, with the nodes that draw them, in name order.
    pub fn icons_in_use(&self) -> Vec<UsedIcon> {
        let mut found: BTreeMap<(String, &'static str), (IconSource, Vec<NodeId>)> = BTreeMap::new();
        for node in self.doc.nodes.values() {
            let Node::Element(e) = node else { continue };
            if e.tag != "svg" {
                continue;
            }
            let (Some(lib), Some(name)) = (e.attributes.get("data-icon-library"), e.attributes.get("data-icon-name")) else { continue };
            let source = match sheet_icons::Library::parse(lib) {
                Some(l) => IconSource::Library(l),
                None if lib == sheet_icons::svg::CUSTOM_LIBRARY => IconSource::Custom,
                None => continue,
            };
            let key = match source {
                IconSource::Library(l) => l.id(),
                IconSource::Custom => sheet_icons::svg::CUSTOM_LIBRARY,
            };
            found.entry((name.clone(), key)).or_insert((source, Vec::new())).1.push(e.id.clone());
        }
        found
            .into_iter()
            .map(|((name, _), (source, mut ids))| {
                ids.sort();
                UsedIcon { source, name, ids }
            })
            .collect()
    }

    /// Parked tabs keep their editable state. The player belongs to the visible
    /// screen, which will produce fresh pixel handles when the tab is restored.
    pub fn park(&mut self) {
        self.park_exports();
        self.text_field_focused = false;
        self.frame_cache.clear();
        self.nav.park();
        self.display_lists.take();
        self.page_layouts.clear();
        self.agent_motion.clear();
        self.agent_motion.land();
        self.parked = true;
        self.asset_deletion = None;
        self.confirm_restore = None;
        self.shader_plan = None;
        if !self.shader_frames.is_empty() {
            self.shader_frames = sheet_render::Frames::default();
            self.canvas_gen += 1;
        }
    }

    /// Another tab may have replaced the shared selection while this one was parked.
    pub fn reactivated(&mut self) {
        self.parked = false;
        self.published_focus = None;
        // A Git client or an agent may have changed the checkout while away.
        self.git.stale = true;
    }

    /// Writes the open design, page and selection for agents' `getSelection`, when
    /// they changed since the last write. A failed write keeps the old one and tries again.
    pub fn publish_focus(&mut self, db: &Db) -> bool {
        if self.published_focus.as_ref().is_some_and(|old| {
            old.design_id == self.design.id && old.page_id == self.page
                && old.selection.iter().eq(self.selection())
        }) {
            return db.refresh_editor_focus().is_ok();
        }
        let focus = sheet_db::EditorFocus {
            design_id: self.design.id.clone(),
            page_id: self.page.clone(),
            selection: self.selection().cloned().collect(),
        };
        if db.try_set_editor_focus(&focus).is_ok() {
            self.published_focus = Some(focus);
            return true;
        }
        false
    }

    pub fn selection(&self) -> impl Iterator<Item = &NodeId> {
        self.selected.iter().chain(&self.additional_selection)
    }

    pub fn is_selected(&self, id: &str) -> bool {
        self.selection().any(|selected| selected == id)
    }

    /// Shift toggles one sibling. Clicking another container starts a new selection.
    pub fn select_pointer(&mut self, id: NodeId, shift: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        let target = id.clone();
        let siblings = self.selected.as_ref().and_then(|sel| self.doc.nodes.get(sel))
            .zip(self.doc.nodes.get(&id)).is_some_and(|(a, b)| a.parent_id() == b.parent_id());
        if !shift || !siblings {
            self.select(Some(id));
        } else if self.selected.as_ref() == Some(&id) {
            let mut rest = std::mem::take(&mut self.additional_selection).into_iter();
            self.select(rest.next());
            self.additional_selection.extend(rest);
        } else {
            #[cfg(target_os = "macos")]
            self.focus_selection();
            if let Some(i) = self.additional_selection.iter().position(|n| *n == id) {
                self.additional_selection.remove(i);
            } else {
                self.additional_selection.push(id);
            }
        }
        self.refresh_common_styles();
        #[cfg(not(target_arch = "wasm32"))]
        self.chat_pointer(&target);
    }

    fn focus_selection(&mut self) {
        self.prefer_layers = false;
        self.page_inspector = false;
        // The Mac inspector is contextual. Re-clicking the same layer also brings
        // its properties back after the sheet was dismissed.
        #[cfg(target_os = "macos")]
        if self.tool != Tool::Comment {
            self.right = RightTab::Design;
            self.right_open = true;
            self.confirm_restore = None;
        }
    }

    pub fn select(&mut self, id: Option<NodeId>) {
        self.leave_live_canvas();
        self.focus_selection();
        if !self.additional_selection.is_empty() {
            self.common_styles.clear();
            self.selection_colors = None;
            self.property_editor = None;
        }
        self.additional_selection.clear();
        if self.selected != id {
            self.effect_open = None;
            if self.shader_draft.take().is_some() { self.refresh_shader_preview(); }
            self.reset_preview = None;
            self.size_rule_edit = None;
            self.size_rules_open = false;
            self.editing_shared_props = false;
            self.shared_style_instance = None;
            // Deselecting hides the right panel: it goes back to Design, which shows only with
            // a selection. Comment mode keeps its tab, as a click there is for a comment.
            if id.is_none() && self.tool != Tool::Comment {
                self.right = RightTab::Design;
            }
            self.selected = id;
            if let Some(rect) = self.selected.as_deref().and_then(|id| self.displayed_rect(id)) {
                self.agent_motion.focus_layer(rect);
            }
            self.sync_fields();
            self.sync_selection_vars();
            // A new selection shows its own variables again.
            self.vars_all = false;
        }
    }

    /// The element the inspector styles: the selection, or a selected text run's element.
    pub fn style_target(&self) -> Option<NodeId> {
        let id = self.selected.as_ref()?;
        match self.doc.nodes.get(id)? {
            Node::Element(_) => Some(id.clone()),
            Node::Text(t) => t.parent_id.clone().filter(|p| self.doc.element(p).is_some()),
        }
    }

    /// Whether the inspector shows type controls for an editable text layer.
    pub fn is_text(&self) -> bool {
        self.text_edit.is_some()
    }

    /// The style the Fill row edits: the text colour on text, the background otherwise.
    pub fn fill_property(&self) -> &'static str {
        if !self.is_text() { return "background-color"; }
        if self.inspection.declared.get("-webkit-text-fill-color").is_some_and(|v| {
            sheet_css::color::parse_color(&sheet_css::cascade::split_important(v).0)
                .is_some_and(|color| color.resolve(sheet_css::Rgba::BLACK).is_visible())
        }) { "-webkit-text-fill-color" } else { "color" }
    }

    pub fn fill_paint(&self) -> Option<crate::props::Paint> {
        let computed = self.target_style()?;
        if self.is_text() {
            Some(crate::props::Paint::from_rgba(computed.color))
        } else {
            (!self.layered_fill() && (computed.background_color.is_visible() || self.inspection.declared.contains_key("background-color")))
                .then(|| crate::props::Paint::from_rgba(computed.background_color))
        }
    }

    pub fn is_svg(&self) -> bool {
        self.style_target().and_then(|id| self.doc.element(&id)).is_some_and(|e| e.namespace == sheet_model::Namespace::Svg)
    }

    pub fn svg_paints(&self) -> Vec<(NodeId, sheet_render::SvgPaintKind, Option<sheet_css::Rgba>)> {
        self.style_target().map_or_else(Vec::new, |id| sheet_render::svg_paints(&self.styled, &id))
    }

    pub fn svg_fill_kind(&self, paints: &[(NodeId, sheet_render::SvgPaintKind, Option<sheet_css::Rgba>)]) -> sheet_render::SvgPaintKind {
        use sheet_render::SvgPaintKind::{Fill, Stroke};
        let has = |kind| paints.iter().any(|(_, k, color)| *k == kind && color.is_some());
        if !has(Fill) && (has(Stroke) || !paints.iter().any(|(_, kind, _)| *kind == Fill)) { Stroke } else { Fill }
    }

    fn svg_paint_operations(
        base: &Document, paints: &[(NodeId, sheet_render::SvgPaintKind, Option<sheet_css::Rgba>)],
        kind: sheet_render::SvgPaintKind, replace: Option<sheet_css::Rgba>, value: &str,
    ) -> Option<Vec<Operation>> {
        let color = sheet_css::color::parse_color(value).map(|c| c.resolve(sheet_css::Rgba::BLACK));
        let painted = paints.iter().any(|(_, property, color)| *property == kind && color.is_some());
        let mut operations = Vec::new();
        for (id, property, current) in paints {
            if *property != kind || replace.is_some_and(|c| *current != Some(c)) || (painted && current.is_none()) || *current == color {
                continue;
            }
            let mut value = value.to_owned();
            if base.element(id).and_then(|node| node.styles.get(kind.property())).is_some_and(|v| v.trim_end().ends_with("!important")) {
                value.push_str(" !important");
            }
            let styles = BTreeMap::from([(kind.property().into(), Some(value))]);
            operations.push(style_operation(base, id, styles)?);
        }
        Some(operations)
    }

    pub fn set_svg_paint(&mut self, db: &Db, kind: sheet_render::SvgPaintKind, replace: Option<sheet_css::Rgba>, value: &str) {
        match Self::svg_paint_operations(&self.doc, &self.svg_paints(), kind, replace, value) {
            Some(operations) if !operations.is_empty() => self.transact(db, Transaction::new("Edit SVG colour", operations)),
            None => self.status = Some("Clear the existing component override before editing this SVG colour.".into()),
            _ => {}
        }
    }

    pub(crate) fn scrub_shader_opacity(&mut self, dx: f32) {
        let Some(id) = self.selected.clone() else { return };
        let base = match &self.gesture {
            Gesture::Styling { base, .. } => base.clone(),
            Gesture::Idle => self.doc.clone(),
            _ => return,
        };
        let Some(node) = base.element(&id) else { return };
        let start = sheet_shaders::opacity(&node.attributes);
        let value = ((start * 100. + dx).round() / 100.).clamp(0., 1.);
        let ops = if (value - start).abs() < 0.0001 { vec![] } else {
            self.attribute_operations(id.clone(), BTreeMap::from([(sheet_shaders::OPACITY_ATTRIBUTE.into(), (value < 1.).then(|| value.to_string()))]))
        };
        self.preview_operations(id, base, ops);
    }

    pub fn preview_svg_paint(&mut self, kind: sheet_render::SvgPaintKind, replace: Option<sheet_css::Rgba>, value: &str) {
        let Some(id) = self.style_target() else { return };
        let base = match &self.gesture {
            Gesture::Styling { base, .. } => base.clone(),
            Gesture::Idle => self.doc.clone(),
            _ => return,
        };
        let styled = self.live_base.as_ref().map_or(&self.styled, |(styled, _)| styled);
        let paints = sheet_render::svg_paints(styled, &id);
        let Some(operations) = Self::svg_paint_operations(&base, &paints, kind, replace, value) else { return };
        self.preview_operations(id, base, operations);
    }

    /// The inspector's editable rows for the selection.
    pub fn sync_fields(&mut self) {
        if !self.can_export_selection() {
            if self.right == RightTab::Export { self.right = RightTab::Design; }
            self.close_export_preview();
        }
        self.refresh_common_styles();
        self.fields.clear();
        self.quick.clear();
        self.text_edit = None;
        self.property_editor = None;
        self.inspection = Default::default();
        self.related_motion = Default::default();
        self.rendered_fonts.clear();
        let Some(id) = self.selected.clone() else {
            self.sync_stage_fields();
            return;
        };
        match self.doc.nodes.get(&id) {
            Some(Node::Element(_)) => {
                // A text-only element edits its text in place, as the text layer does.
                if let [only] = self.index.children(&id)
                    && let Some(Node::Text(t)) = self.doc.nodes.get(only)
                {
                    self.text_edit = Some(TextEdit::new(t.text.clone()));
                } else if let Some(content) = self.inline_content(&id) {
                    self.text_edit = Some(TextEdit::new(content.text));
                }
            }
            Some(Node::Text(t)) => self.text_edit = Some(TextEdit::new(t.text.clone())),
            None => {}
        }
        let Some(target) = self.style_target() else { return };
        self.sync_declared(&target);
        let Some(e) = self.doc.element(&target) else { return };
        let fill = if self.is_svg() {
            let paints = self.svg_paints();
            let kind = self.svg_fill_kind(&paints);
            let mut colors = paints.iter().filter_map(|(_, k, color)| (*k == kind).then_some(*color).flatten());
            colors.next().filter(|first| colors.all(|color| color == *first)).map(crate::props::Paint::from_rgba)
        } else {
            self.fill_paint()
        };
        let value = |name: &str, kind: FieldKind| -> String {
            let key = if name == "gap" { self.main_gap() } else { name };
            let style = self.effective(key).or_else(|| e.styles.get(name).map(String::as_str));
            match kind {
                FieldKind::Length if name == "padding" => self.padding_value(),
                FieldKind::Length if crate::spacing::PADS.contains(&name) => self.padding_side_value(name),
                FieldKind::Length if name == "border-radius" && style.is_some_and(|value| value.contains("var(")) => {
                    self.computed(name).unwrap_or_default()
                }
                FieldKind::Length => style.map(crate::props::bare_px).unwrap_or_default(),
                FieldKind::Raw => style.map(str::to_owned).unwrap_or_default(),
                FieldKind::Rotation => {
                    let r = crate::props::rotation(e.styles.get("transform").map(String::as_str));
                    if r == 0.0 { String::new() } else { format!("{r}") }
                }
                FieldKind::Percent => style.and_then(|o| o.trim().parse::<f32>().ok()).map(|o| format!("{}", (o * 100.0).round())).unwrap_or_default(),
                FieldKind::FillHex => fill.as_ref().map(|p| p.hex.clone()).unwrap_or_default(),
                FieldKind::FillAlpha => fill.as_ref().map(|p| p.alpha.to_string()).unwrap_or_default(),
                FieldKind::Motion(m, i) => {
                    let part = m.effective(&self.inspection.declared).and_then(|l| l.parts.get(i).cloned()).unwrap_or_default();
                    if m.is_time(i) { crate::motion::as_ms(&part) } else { part }
                }
            }
        };
        self.quick = QUICK.iter().map(|&(k, kind)| {
            let original = value(k, kind);
            PropField { name: k.to_owned(), edit: TextEdit::new(original.clone()), original }
        }).collect();
        if let Some(device) = DeviceFrame::phone_from_attributes(&e.attributes) {
            let bar = device.status_bar(&e.attributes);
            for (name, original) in [(status::TIME, bar.time.to_owned()), (status::BATTERY, bar.battery.to_string()), (status::SIGNAL, bar.signal.to_string())] {
                self.quick.push(PropField { name: name.into(), edit: TextEdit::new(original.clone()), original });
            }
        }
        self.fields = e.styles.iter().map(|(k, v)| PropField { name: k.to_string(), edit: TextEdit::new(v.clone()), original: v.clone() }).collect();
    }

    /// Writes `styles` on the inspector's target as one undo step.
    pub fn set_styles(&mut self, db: &Db, styles: BTreeMap<String, Option<String>>, label: &str) {
        self.commit_styles(db, styles, label);
    }

    /// As `set_styles`, returning whether a local transaction was committed.
    pub(crate) fn commit_styles(&mut self, db: &Db, styles: BTreeMap<String, Option<String>>, label: &str) -> bool {
        let Some(id) = self.style_target() else { return false };
        match self.inspector_style_operations(&self.doc, &id, styles) {
            Ok(ops) if !ops.is_empty() => match self.commit(db, &Transaction::new(label, ops)) {
                Some(inverse) => { self.record_undo(inverse); true }
                None => false,
            },
            Ok(_) => false,
            Err(message) => { self.status = Some(message); false }
        }
    }

    /// One style on the inspector's target (`None` removes it).
    pub fn set_style(&mut self, db: &Db, name: &str, value: Option<String>) {
        self.set_styles(db, BTreeMap::from([(name.to_owned(), value)]), "Edit style");
    }

    /// The current value of style `name` on the inspector's target.
    pub fn style(&self, name: &str) -> Option<&str> {
        let id = self.style_target()?;
        self.doc.element(&id)?.styles.get(name).map(String::as_str)
    }

    /// Restyles the inspector's target live from the document as it was when the control was
    /// pressed, without saving; [`Editor::end_style_preview`] saves it.
    pub fn preview_styles(&mut self, styles: BTreeMap<String, Option<String>>) {
        self.stop_motion();
        let (id, base) = match &self.gesture {
            Gesture::Styling { id, base, .. } => (id.clone(), base.clone()),
            Gesture::Idle => {
                let Some(id) = self.style_target() else { return };
                (id, self.doc.clone())
            }
            _ => return,
        };
        let operations = match self.inspector_style_operations(&base, &id, styles) {
            Ok(ops) => ops,
            Err(message) => { self.status = Some(message); return; }
        };
        self.preview_operations(id, base, operations);
    }

    fn preview_operations(&mut self, id: NodeId, base: Arc<Document>, operations: Vec<Operation>) {
        if operations.is_empty() && self.gesture.is_idle() { return; }
        let tx = Transaction::new("Preview style", operations.clone());
        if let Ok(result) = base.apply(&tx) {
            self.gesture = Gesture::Styling { id: id.clone(), base, operations };
            self.doc = Arc::new(result.document);
            self.lay_out_live(&id);
        }
    }

    /// Saves a live restyle as one transaction, or puts the document back when cancelled.
    pub fn end_style_preview(&mut self, db: &Db, cancelled: bool, label: &str) {
        if !matches!(self.gesture, Gesture::Styling { .. }) { return; }
        let Gesture::Styling { base, operations, .. } = std::mem::replace(&mut self.gesture, Gesture::Idle) else { return };
        self.doc = base;
        if cancelled || operations.is_empty() {
            self.relayout();
        } else {
            self.transact(db, Transaction::new(label, operations));
        }
    }

    /// Reads what styles `target`: its matching rules, and the declarations that win at rest.
    fn sync_declared(&mut self, target: &str) {
        let viewport = sheet_render::page_box(&self.doc, &self.page);
        let sizes = sheet_render::container_sizes(&self.styled, &self.layout);
        let targets = HashSet::from([target.to_owned()]);
        let env = sheet_css::Env { viewport };
        // The committed tree proves that this target is on the page. A
        // sibling-independent inspection needs its path to the scope, even
        // for inherited styles, variables and container queries.
        let root = self.laid.as_ref()
            .filter(|(doc, layout)| Arc::ptr_eq(doc, &self.doc) && Arc::ptr_eq(layout, &self.layout))
            .filter(|_| self.page.is_none() && !self.styled.sibling_selectors && self.styled.by_id.contains_key(target))
            .and_then(|_| self.doc.top_of(target));
        let roots = root.map_or_else(|| self.doc.visible_root_ids(&self.page), |id| std::borrow::Cow::Owned(vec![id.to_owned()]));
        let mut rules = sheet_css::rules::rules_for_roots(&self.doc, viewport, target, &roots);
        let mut matched = StyledTree::inspect_roots(&self.doc, &roots, env, &targets, &sizes, Default::default(), None);
        // Tailwind's preflight resets every element it covers; listing it would bury the rest.
        rules.retain(|r| r.sheet != sheet_model::tailwind::BASE_STYLESHEET);
        self.inspection = matched.remove(target).unwrap_or_default();
        self.related_motion = crate::motion::Related::inspect(self, target, &roots, env, &sizes);
        self.rendered_fonts = sheet_render::fonts::for_element(&self.doc, target, &self.inspection);
        // The keyframes the animation plays sit with the rules, so the CSS list shows them.
        if let Some(name) = Motion::Animation.effective(&self.inspection.declared).map(|l| l.parts[0].clone()) {
            for sheet in self.doc.ordered_stylesheets() {
                for rule in sheet.ordered_rules() {
                    if rule.conditions.iter().any(|c| matches!(c, sheet_model::Condition::Keyframes { name: n, .. } if *n == name)) {
                        rules.push(sheet_css::rules::Matched { sheet: sheet.name.clone(), selector: rule.selector.clone(), conditions: vec![format!("@keyframes {name}")], declarations: rule.declarations.clone(), state: sheet_css::rules::State::Rest });
                    }
                }
            }
        }
        self.rules = rules;
    }

    /// The motion `m` the inspector's target shows, from inline styles, class CSS or Tailwind.
    pub fn motion_layer(&self, m: Motion) -> Option<crate::motion::Layer> {
        m.effective(&self.inspection.declared)
    }

    /// Inline longhands of `m` on the target, each mapped to removal: a shorthand written
    /// beside them would be ambiguous.
    fn inline_longhands_cleared(&self, m: Motion) -> BTreeMap<String, Option<String>> {
        let doc = match &self.gesture {
            Gesture::Styling { base, .. } => base,
            _ => &self.doc,
        };
        let inline = self.style_target().and_then(|id| doc.element(&id)).map(|e| &e.styles);
        m.longhands().iter().copied().chain(m.extra_longhands().iter().map(|(key, _)| *key)).filter(|k| inline.is_some_and(|styles| styles.contains_key(*k))).map(|k| (k.to_owned(), None)).collect()
    }

    /// The styles that set part `index` of motion `m` to `value`: the shorthand, built on what
    /// the target shows now (a class or Tailwind's longhands included), written inline.
    pub fn motion_styles(&self, m: Motion, index: usize, value: &str) -> BTreeMap<String, Option<String>> {
        let mut layer = self.motion_layer(m).unwrap_or_else(|| m.parse(""));
        if let Some(p) = layer.parts.get_mut(index) {
            *p = value.trim().to_owned();
        }
        if m == Motion::Animation && index == 0 && layer.parts[1].is_empty() {
            layer.parts[1] = "400ms".into();
        }
        let mut styles = self.inline_longhands_cleared(m);
        styles.insert(m.property().to_owned(), None);
        styles.extend(m.declarations(&layer));
        styles
    }

    /// Sets part `index` of motion `m` to `value` as one undo step.
    pub fn set_motion(&mut self, db: &Db, m: Motion, index: usize, value: &str) {
        let styles = self.motion_styles(m, index, value);
        self.set_styles(db, styles, "Edit motion");
    }

    /// Removes motion `m`: its inline styles go, and when a rule still sets it, an inline
    /// `none` turns it off.
    pub fn clear_motion(&mut self, db: &Db, m: Motion) {
        let from_rules = self.rules.iter().any(|r| r.state == sheet_css::rules::State::Rest && r.declarations.keys().any(|k| k == m.property() || m.longhands().contains(&k.as_str()) || m.extra_longhands().iter().any(|(key, _)| *key == &**k)));
        let mut styles = self.inline_longhands_cleared(m);
        let important = self.motion_layer(m).is_some_and(|layer| layer.important);
        styles.insert(m.property().to_owned(), from_rules.then(|| if important { "none !important".into() } else { "none".into() }));
        self.set_styles(db, styles, "Remove motion");
    }

    /// Plays the selection's motion on the canvas from `clock`, or says why there is none.
    pub fn play_motion(&mut self, clock: f64) {
        self.stop_motion();
        if !self.gesture.is_idle() || self.scrub.is_some() { return; }
        let Some(id) = self.style_target() else { return };
        if self.doc.element(&id).is_none() {
            return;
        }
        let env = sheet_css::Env { viewport: sheet_render::page_box(&self.doc, &self.page) };
        let sizes = sheet_render::container_sizes(&self.styled, &self.layout);
        let (rest, hover) = StyledTree::hover_declarations(&self.doc, &self.page, env, &id, &sizes);
        match crate::playback::Playback::new_in(&self.doc, &id, rest, hover, clock, env.viewport) {
            Ok(play) => self.playing = Some(play),
            Err(silent) => self.status = Some(silent.message()),
        }
    }

    /// Discards the canvas-only frame without touching an active edit gesture.
    pub fn stop_motion(&mut self) {
        self.playing = None;
        self.clear_motion_frame();
    }

    fn clear_motion_frame(&mut self) {
        self.motion_sample = None;
        if self.motion_frame.take().is_some() && self.motion_root.is_none() {
            self.canvas_gen += 1;
        }
        self.motion_root = None;
    }

    /// Samples into a temporary render document; saves and gestures read the authored document.
    pub fn step_motion(&mut self, clock: f64) -> bool {
        let Some(play) = &self.playing else { return false };
        if !self.gesture.is_idle() || self.style_target().as_deref() != Some(play.id.as_str()) {
            self.stop_motion();
            return true;
        }
        let Some(styles) = play.styles_at(clock) else {
            self.stop_motion();
            return true;
        };
        if self.motion_sample.as_ref() == Some(&styles) {
            return false;
        }
        if styles.is_empty() {
            let changed = self.motion_frame.is_some();
            self.clear_motion_frame();
            self.motion_sample = Some(styles);
            return changed;
        }
        let id = play.id.clone();
        let Some(op) = style_operation(&self.doc, &id, styles.clone()) else {
            self.stop_motion();
            return true;
        };
        let Ok(result) = self.doc.apply(&Transaction::new("Motion preview", vec![op])) else {
            self.stop_motion();
            return true;
        };
        let doc = Arc::new(result.document);
        let root = self.top_root(&self.layout, &id);
        let partial = root.as_deref()
            .filter(|root| *root != id || !styles.contains_key("position"))
            .and_then(|root| sheet_render::relayout_root(&doc, &self.page, &self.images, &self.styled, &self.layout, root));
        let (styled, layout) = match partial {
            Some(frame) => {
                if self.motion_frame.is_some() && self.motion_root.is_none() {
                    self.canvas_gen += 1;
                }
                self.motion_root = root;
                self.motion_gen += 1;
                frame
            }
            None => {
                self.motion_root = None;
                self.canvas_gen += 1;
                lay_out(&doc, &self.page, &self.images)
            }
        };
        self.motion_sample = Some(styles);
        self.motion_frame = Some((doc, Arc::new(styled), Arc::new(layout)));
        true
    }

    /// Gives the selection a preset animation: writes its `@keyframes` when the design has none
    /// by that name, and sets `animation`, keeping any duration or easing already chosen.
    pub fn apply_animation_preset(&mut self, db: &Db, preset: &crate::motion::Preset) {
        let Some(id) = self.style_target() else { return };
        let mut ops = Vec::new();
        let viewport = sheet_render::page_box(&self.doc, &self.page);
        let name = crate::playback::preset_keyframe_name(&self.doc, preset, viewport);
        if !crate::playback::has_keyframes(&self.doc, &name) {
            let sheet_id = match self.doc.ordered_stylesheets().first() {
                Some(sheet) => sheet.id.clone(),
                None => {
                    let sheet = sheet_model::StyleSheet { id: sheet_model::new_id("sheet"), name: "Motion".into(), order: 0.0, rules: Default::default(), rule_order: Vec::new() };
                    let id = sheet.id.clone();
                    ops.push(Operation::StylesheetInsert { stylesheet: sheet });
                    id
                }
            };
            let mut order = self.doc.stylesheets.get(&sheet_id).map_or(0.0, |s| s.rules.values().map(|r| r.order).fold(0.0_f64, f64::max)) + 1.0;
            for (selector, decls) in preset.frames {
                let declarations = decls.iter().map(|(k, v)| (sheet_model::Key::from(*k), (*v).to_owned())).collect();
                let rule = sheet_model::StyleRule { id: sheet_model::new_id("rule"), selector: (*selector).to_owned(), declarations, conditions: vec![sheet_model::Condition::Keyframes { name: name.clone(), definition: None }], order };
                order += 1.0;
                ops.push(Operation::RuleInsert { stylesheet_id: sheet_id.clone(), rule });
            }
        }
        let defaults = Motion::Animation.parse(&format!("{name} {}", preset.timing));
        let mut layer = Motion::Animation.effective(&self.inspection.declared).unwrap_or_else(|| defaults.clone());
        for (i, part) in layer.parts.iter_mut().enumerate() {
            if i == 0 || part.is_empty() {
                part.clone_from(&defaults.parts[i]);
            }
        }
        let mut styles = self.inline_longhands_cleared(Motion::Animation);
        styles.insert("animation".into(), None);
        styles.extend(Motion::Animation.declarations(&layer));
        let Some(op) = style_operation(&self.doc, &id, styles) else { return };
        ops.push(op);
        self.transact(db, Transaction::new(format!("Animate: {}", preset.title), ops));
    }

    /// Whether dragging `id` moves it: a box positioned by `left`/`top`.
    pub fn movable(&self, id: &str) -> Option<(f32, f32)> {
        if !self.can_move(id) {
            return None;
        }
        let e = self.doc.element(id)?;
        let pos = e.styles.get("position").map(String::as_str);
        let i = *self.styled.by_id.get(id)?;
        let computed = &self.styled.nodes[i].style;
        let absolute = matches!(pos, Some("absolute") | Some("fixed")) || matches!(computed.position, sheet_css::style::Position::Absolute | sheet_css::style::Position::Fixed);
        if !absolute {
            return None;
        }
        // A layer pinned right, bottom, centre or by scale has no px offset to read; take it
        // from where it is laid out in its frame.
        let laid = || self.spans(id).map(|spans| spans.map(|span| span.at));
        let left = px(e.styles.get("left")).or_else(|| computed.inset.left.fixed()).or_else(|| laid().map(|at| at[0])).unwrap_or(0.0);
        let top = px(e.styles.get("top")).or_else(|| computed.inset.top.fixed()).or_else(|| laid().map(|at| at[1])).unwrap_or(0.0);
        Some((left, top))
    }

    /// Applies `tx`, records its inverse for undo, saves, and lays out again.
    /// Writes `tx` through the store (compare-and-swap, logged). When an agent moved the
    /// design meanwhile, the editor takes the newer document and applies `tx` on top once.
    /// Returns the inverse on success.
    fn commit(&mut self, db: &Db, tx: &Transaction) -> Option<Transaction> {
        self.commit_with_assets(db, tx, &[], true)
    }

    pub(crate) fn commit_with_assets(&mut self, db: &Db, tx: &Transaction, assets: &[ImportAsset<'_>], allow_rebase: bool) -> Option<Transaction> {
        self.commit_edit(db, tx, assets, allow_rebase, &[])
    }

    fn commit_edit(&mut self, db: &Db, tx: &Transaction, assets: &[ImportAsset<'_>], allow_rebase: bool, pages: &[crate::guides::PageUpdate]) -> Option<Transaction> {
        for _ in 0..2 {
            let applied = if assets.is_empty() {
                db.apply_with_guides(&self.design.id, self.design.revision, tx, "editor", None, pages)
            } else {
                db.apply_import(&self.design.id, self.revision(), tx, assets)
            };
            match applied {
                Ok(sheet_db::Applied::Applied { revision, document, inverse, .. }) => {
                    self.accept_commit(db, revision, document);
                    return Some(inverse);
                }
                Ok(sheet_db::Applied::Duplicate { .. }) => {
                    self.read_newer(db);
                    return None;
                }
                Ok(sheet_db::Applied::Stale { .. }) => {
                    let before = self.doc.clone();
                    if !self.read_newer(db) {
                        return None;
                    }
                    if !allow_rebase {
                        self.status = Some("The design changed. Review the affected layers again before applying this edit.".into());
                        return None;
                    }
                    if !can_rebase(tx, &before, &self.doc) {
                        self.status = Some("Another edit changed the same content. The newer version was kept. Review it before trying again.".into());
                        return None;
                    }
                    // Deletion plans depend on the old tree, and undo can generate one too.
                    if tx.operations.iter().any(|op| matches!(op, Operation::NodeDelete { .. })) {
                        self.status = Some("The design changed before this deletion was saved. Review the updated layers and try again.".into());
                        return None;
                    }
                }
                Err(e) => {
                    self.status = Some(say(&e));
                    return None;
                }
            }
        }
        self.status = Some("The design kept changing while this edit was saved, so it was not applied. Try it again.".into());
        None
    }

    pub fn transact(&mut self, db: &Db, tx: Transaction) {
        if let Some(inverse) = self.commit(db, &tx) {
            self.record_undo(inverse);
        }
    }

    pub(crate) fn transact_reviewed(&mut self, db: &Db, tx: &Transaction) {
        if let Some(inverse) = self.commit_with_assets(db, tx, &[], false) {
            self.record_undo(inverse);
        }
    }

    /// Prepare the imported destination page without running layout on the UI thread.
    pub(crate) fn prepare_import_display(doc: &Document, root: &str, images: &sheet_render::Images) -> ImportDisplay {
        let page = doc.top_of(root).filter(|top| doc.is_page_node(top)).map(str::to_owned);
        let layout = external::PageLayout::full(doc, &page, images, None);
        ImportDisplay { page, layout }
    }

    /// Shows an import a worker saved. `base` is the revision and document it was applied to:
    /// the editor reads no outside edits while importing, so `base` can hold some it never saw.
    pub(crate) fn accept_import(&mut self, db: &Db, base: (i64, &Arc<Document>), revision: i64, document: Arc<Document>, display: ImportDisplay) {
        if base.0 != self.revision() {
            self.catch_up(db, base);
        }
        self.design.revision = revision;
        self.status = None;
        self.withdraw_stale_restore();
        self.stop_motion();
        self.doc = document;
        self.reset_page(display.page);
        self.install_layout(display.layout);
        self.remember_comment_positions(db);
    }

    pub(crate) fn accept_commit(&mut self, db: &Db, revision: i64, document: Arc<Document>) {
        self.design.revision = revision;
        self.status = None;
        self.confirm_restore = None;
        self.accept_document(document);
        self.remember_comment_positions(db);
    }

    fn accept_document(&mut self, document: Arc<Document>) {
        self.agent_motion.clear();
        self.doc = document;
        if self.page.as_ref().is_some_and(|id| !self.doc.is_page_node(id)) {
            self.set_play_page(None);
        } else if !self.layout_changed_frame() && !self.restyle_in_place() {
            self.relayout();
        }
    }

    pub(crate) fn record_undo(&mut self, inverse: Transaction) {
        self.push_undo(Step::Edit(inverse, None));
    }

    fn push_undo(&mut self, step: Step) {
        self.undo.push(step);
        self.trim_undo();
        self.redo.clear();
    }

    fn trim_undo(&mut self) {
        let extra = self.undo.len().saturating_sub(200);
        self.undo.drain(..extra);
    }

    fn commit_step(&mut self, db: &Db, tx: &Transaction, change: Option<crate::guides::PageChange>) -> Option<Step> {
        let Some(change) = change else { return self.commit(db, tx).map(|tx| Step::Edit(tx, None)) };
        if !self.canvas_guides_loaded {
            self.load_canvas_guides(db);
            if !self.canvas_guides_loaded { return None; }
        }
        let (pages, reverse) = change.plan(self);
        let inverse = self.commit_edit(db, tx, &[], true, &pages)?;
        for (page, guides) in pages { self.replace_guides(page, guides); }
        Some(Step::Edit(inverse, Some(reverse)))
    }

    fn replay(&mut self, db: &Db, undo: bool) {
        let stack = if undo { &mut self.undo } else { &mut self.redo };
        let (mut tx, change, agent) = match stack.last() {
            None => return,
            Some(Step::Superseded) => {
                stack.pop();
                self.status = Some(SUPERSEDED.into());
                return;
            }
            Some(Step::Edit(tx, change)) => (tx.clone(), change.clone(), false),
            Some(Step::Agent(tx)) => (tx.clone(), None, true),
        };
        // Saving can find newer agent edits, which land above this step.
        let at = stack.len() - 1;
        let before = self.doc.clone();
        // A replayed inverse is a new write: it needs its own idempotency id.
        tx.id = sheet_model::new_id("tx");
        let saved = self.commit_step(db, &tx, change);
        let (stack, reverse) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        match saved {
            Some(inverse) => {
                stack.remove(at);
                reverse.push(match inverse {
                    Step::Edit(tx, None) if agent => Step::Agent(tx),
                    inverse => inverse,
                });
                self.refresh_text_after_replay();
                if agent { self.say_agent_replayed(undo, &tx, &before); }
            }
            // Another change replaced what this step would put back.
            None if matches!(stack[at], Step::Superseded) => { stack.remove(at); }
            // The layer or parent this step needs left with a newer edit. Kept, the step
            // would fail on every press and hide the older ones behind it. Under an agent's
            // edit it stays, since taking that back can return them.
            None if at + 1 == stack.len()
                && matches!(self.doc.apply(&tx), Err(ApplyError::MissingNode { .. } | ApplyError::BadParent { .. } | ApplyError::BoundToComponent { .. })) =>
            {
                stack.pop();
                self.status = Some(SUPERSEDED.into());
            }
            None => {}
        }
        self.trim_undo();
    }

    /// Names the page only when the change is on one that isn't in view.
    fn say_agent_replayed(&mut self, undo: bool, tx: &Transaction, before: &Document) {
        let page = changed_page(tx, before, &self.doc).filter(|id| *id != self.page)
            .and_then(|id| [&*self.doc, before].into_iter().flat_map(Document::pages).find(|page| page.id == id));
        self.set_notice(match (undo, page) {
            (true, Some(page)) => notice!("Agent edit undone · {{0}}", page.name),
            (true, None) => notice!("Agent edit undone"),
            (false, Some(page)) => notice!("Agent edit redone · {{0}}", page.name),
            (false, None) => notice!("Agent edit redone"),
        });
    }

    pub fn revision(&self) -> i64 {
        self.design.revision
    }

    /// Undo exactly the displayed set of agent transactions as one CAS.
    /// No rebasing and no falling through to an older manual edit.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn undo_chat(&mut self, db: &Db, from: i64, through: i64) -> bool {
        if self.revision() != through || !self.gesture.is_idle() || self.live_base.is_some() { return false; }
        let Ok(count) = usize::try_from(through - from) else { return false };
        if count == 0 || count > self.undo.len() { return false; }
        let keep = self.undo.len() - count;
        let mut operations = Vec::new();
        let Ok(Some(log)) = db.edits_between(&self.design.id, from, through) else { return false };
        for (step, edit) in self.undo[keep..].iter().zip(log).rev() {
            let Step::Agent(tx) = step else { return false };
            if tx.id != edit.transaction.id { return false; }
            operations.extend(tx.operations.iter().cloned());
        }
        let tx = Transaction::new("Undo canvas changes", operations);
        let Some(inverse) = self.commit_with_assets(db, &tx, &[], false) else { return false };
        self.undo.truncate(keep);
        self.redo.push(Step::Agent(inverse));
        self.refresh_text_after_replay();
        true
    }

    pub fn undo(&mut self, db: &Db) {
        self.replay(db, true);
    }

    pub fn redo(&mut self, db: &Db) {
        self.replay(db, false);
    }

    /// Restyles `id`. On a node bound to a component instance the change becomes that
    /// instance's override (merged over the one it has), as the TS editor does.
    pub fn patch_styles(&mut self, db: &Db, id: &str, styles: BTreeMap<String, Option<String>>, label: &str) {
        let Some(op) = style_operation(&self.doc, id, styles) else {
            self.status = Some("This part of the instance already has a different override. Clear it before restyling.".into());
            return;
        };
        self.transact(db, Transaction::new(label, vec![op]));
    }

    /// The instance the selection belongs to, with its component's name.
    pub fn selected_instance(&self) -> Option<(&sheet_model::Instance, String)> {
        let id = self.selected.as_deref()?;
        let inst = bound_instance(&self.doc, id)?;
        let name = self.doc.components.get(&inst.component_id).map(|c| c.name.clone()).unwrap_or_default();
        Some((inst, name))
    }

    pub fn slot_name(&self, id: &str) -> Option<&str> {
        if !self.slots.contains(id) { return None; }
        let inst = bound_instance(&self.doc, id)?;
        let template = inst.bindings.get(id)?;
        self.doc.components.get(&inst.component_id)?.props.iter().find_map(|p| {
            matches!(&p.kind, sheet_model::PropKind::Slot { target } if target == template).then_some(p.name.as_str())
        })
    }

    pub fn can_define_component(&self) -> bool {
        self.additional_selection.is_empty() && self.selected.as_deref().is_some_and(|id| {
            self.doc.element(id).is_some() && !self.doc.is_page_node(id) && !self.in_instance.contains(id)
        })
    }

    /// A root's position is stored alongside style overrides. Reset only appearance
    /// here. Exposed properties have their own individual reset controls.
    pub fn override_reset(&self) -> Option<(&'static str, Operation)> {
        use sheet_model::Override;
        let id = self.selected.clone()?;
        let (instance, _) = self.selected_instance()?;
        let instance_id = instance.id.clone();
        let current = instance.overrides.get(&id)?;
        let label = match current {
            Override::Text { .. } => "Reset text",
            Override::Attributes { .. } => "Reset appearance and attributes",
            Override::CustomProperties { .. } => "Reset appearance",
        };
        if let Some(value) = current.placement(instance.root_id == id) {
            return (&value != current).then_some((label, Operation::InstanceSetOverride { instance_id, id, value }));
        }
        Some((label, Operation::InstanceClearOverride { instance_id, id }))
    }

    pub fn clear_override(&mut self, db: &Db) {
        if let Some((label, op)) = self.override_reset() {
            self.transact(db, Transaction::new(label, vec![op]));
        }
    }

    /// Makes a component from the selected element: its subtree, copied as the template, and
    /// the element itself replaced in place by the component's first instance.
    pub fn define_component(&mut self, db: &Db) {
        if !self.additional_selection.is_empty() {
            self.status = Some("Group the selection first to make one component.".into());
            return;
        }
        let Some(id) = self.selected.clone() else {
            self.status = Some("Select an element to make a component from it.".into());
            return;
        };
        let Some(Node::Element(_)) = self.doc.nodes.get(&id) else {
            self.status = Some("Select an element, not text, to make a component from it.".into());
            return;
        };
        if self.page.as_deref() == Some(id.as_str()) {
            self.status = Some("A page can't become a component; select a frame or layer on it instead.".into());
            return;
        }
        if self.in_instance.contains(&id) {
            self.status = Some("Components are made from ordinary layers, not from an instance's content.".into());
            return;
        }
        let mut original = Layers::capture(&self.doc, std::slice::from_ref(&id));
        let mut copy = match original.fresh_copy() {
            Ok(layers) => layers,
            Err(error) => {
                self.status = Some(error);
                return;
            }
        };
        let Some(Node::Element(root)) = copy.nodes.first_mut() else { return };
        root.parent_id = None;
        let template_root = root.id.clone();
        let mut properties = BTreeMap::new();
        root.styles.retain(|k, v| {
            if sheet_model::is_placement(k) {
                properties.insert(k.to_string(), Some(v.clone()));
                false
            } else {
                true
            }
        });
        // The first instance must have the same declaration order as a fresh
        // render. Otherwise even undoing a template attribute edit moves its
        // placement declarations from the beginning of the style to the end.
        if let Some(Node::Element(live)) = original.nodes.first_mut() {
            live.styles.clone_from(&root.styles);
            live.styles.extend(properties.iter().filter_map(|(k, v)| Some((k.into(), v.clone()?))));
        }
        let mut template = Vec::new();
        let mut nested = Layers { instances: copy.instances, ..Default::default() };
        let mut interiors = HashSet::new();
        let mut bindings = BTreeMap::new();
        for (live, node) in original.nodes.iter().zip(copy.nodes) {
            let inside = live.parent_id().is_some_and(|p| interiors.contains(p));
            if !inside {
                bindings.insert(live.id().to_owned(), node.id().to_owned());
            }
            if inside || self.instance_roots.contains(live.id()) {
                interiors.insert(live.id().to_owned());
                nested.nodes.push(node);
            } else {
                template.push(node);
            }
        }
        let name = self.doc.layer_name(&id);
        let (component_id, define) = Self::define_op(&name, template_root, template);
        let mut ops = vec![define];
        if !nested.is_empty() {
            ops.push(nested.into_operation());
        }
        let mut overrides = BTreeMap::new();
        if !properties.is_empty() {
            overrides.insert(id.clone(), sheet_model::Override::CustomProperties { properties });
        }
        original.instances.push(sheet_model::Instance {
            id: sheet_model::new_id("instance"), component_id, root_id: id.clone(), bindings, overrides, props: BTreeMap::new(), populated: false, source: None,
        });
        ops.push(Operation::NodeDelete { id });
        ops.push(original.into_operation());
        self.transact(db, Transaction::new(format!("Make {name} a component"), ops));
    }

    /// The operation defining component `name` from `template` (rooted at `root`, off every
    /// page), with the new component's id.
    fn define_op(name: &str, root: NodeId, template: Vec<Node>) -> (String, Operation) {
        let sheet = sheet_model::StyleSheet { id: sheet_model::new_id("stylesheet"), name: format!("component:{name}"), order: 1024.0, rules: Default::default(), rule_order: Vec::new() };
        let component = sheet_model::Component { id: sheet_model::new_id("component"), name: name.to_owned(), template_root_ids: vec![root], stylesheet_id: Some(sheet.id.clone()), description: None, props: Vec::new(), program: None };
        (component.id.clone(), Operation::ComponentDefine { component, template, stylesheet: Some(sheet) })
    }

    /// Defines component `name` from `template`, a subtree rooted at `root` off every page.
    fn define(&mut self, db: &Db, name: String, root: NodeId, template: Vec<Node>) -> Option<String> {
        let (id, op) = Self::define_op(&name, root, template);
        let before = self.doc.components.len();
        self.transact(db, Transaction::new(format!("Define {name}"), vec![op]));
        (self.doc.components.len() > before).then_some(id)
    }

    /// A new component from nothing: a labelled button to restyle, placed as an instance.
    pub fn new_component(&mut self, db: &Db) {
        let n = self.doc.components.len() + 1;
        let name = format!("Component {n}");
        let (root, text) = (sheet_model::new_id("element"), sheet_model::new_id("text"));
        let styles: sheet_model::Props = [
            ("display", "inline-flex"),
            ("align-items", "center"),
            ("justify-content", "center"),
            ("gap", "8px"),
            ("padding", "10px 18px"),
            ("border-radius", "10px"),
            ("background", "#171717"),
            ("color", "#ffffff"),
            ("font-size", "14px"),
            ("font-weight", "500"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.to_owned()))
        .collect();
        let template = vec![
            Node::Element(sheet_model::ElementNode { id: root.clone(), parent_id: None, order: 1.0, namespace: sheet_model::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles }),
            Node::Text(sheet_model::TextNode { id: text, parent_id: Some(root.clone()), order: 1.0, text: "Button".into() }),
        ];
        if let Some(c) = self.define(db, name, root, template) {
            self.insert_instance(db, &c);
        }
    }

    /// A component's template as HTML to paste into a codebase.
    pub fn component_code(&self, component: &str) -> Option<String> {
        let c = self.doc.components.get(component)?;
        let root = c.template_root_ids.first()?;
        Some(self.doc.clipboard_html(std::slice::from_ref(root)))
    }

    /// Turns the instance the selection belongs to into ordinary layers that look exactly as
    /// it does now (overrides included), in its place, as one undo step. The component itself
    /// stays; this copy just stops following it, so its layers can be moved and restyled.
    pub fn detach_instance(&mut self, db: &Db) {
        let Some((inst, _)) = self.selected_instance() else {
            self.status = Some("Select a component instance to detach it.".into());
            return;
        };
        if !self.can_move(&inst.root_id) {
            self.status = Some("This instance is part of another component. Detach the outer instance first.".into());
            return;
        }
        let root = inst.root_id.clone();
        let layers = match Layers::standalone(&self.doc, std::slice::from_ref(&root), Some(&inst.id)) {
            Ok(layers) => layers,
            Err(error) => {
                self.status = Some(error);
                return;
            }
        };
        let ops = vec![Operation::InstanceDelete { id: inst.id.clone() }, layers.into_operation()];
        let name = self.doc.components.get(&inst.component_id).map(|c| c.name.clone()).unwrap_or_else(|| "instance".into());
        self.transact(db, Transaction::new(format!("Detach {name}"), ops));
        if self.doc.instance_rooted_at(&root).is_none() {
            self.select(Some(root));
        }
    }

    /// Renames the component `component_edit` holds; a blank name leaves it as it was.
    pub fn rename_component(&mut self, db: &Db) {
        let Some((id, edit)) = self.component_edit.take() else { return };
        let name = edit.text.trim().to_owned();
        if name.is_empty() || self.doc.components.get(&id).is_some_and(|c| c.name == name) {
            return;
        }
        self.transact(db, Transaction::new(format!("Rename component to {name}"), vec![Operation::ComponentRename { id, name }]));
    }

    /// Applies one change to the design's variables as one undo step; a refusal (bad name or
    /// value) goes to the status line and changes nothing.
    fn change_variables(&mut self, db: &Db, label: String, planned: Result<Vec<Operation>, sheet_model::variables::VariableError>) {
        match planned {
            Ok(ops) if ops.is_empty() => {}
            Ok(ops) => self.transact(db, Transaction::new(label, ops)),
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    /// Saves the variable edit the panel holds (a value, a rename, or a new variable).
    pub fn commit_variable(&mut self, db: &Db) {
        use crate::variables::Edit;
        let Some(edit) = self.var_edit.take() else { return };
        match edit {
            Edit::Value { name, field } => {
                let value = field.text.trim().to_owned();
                if self.variable_value(&name).as_ref() == Some(&value) {
                    return;
                }
                let planned = self.plan_variable(&self.doc, &name, Some(value));
                self.change_variables(db, format!("Set --{name}"), planned);
            }
            Edit::Name { name, field } => {
                let to = field.text.trim().trim_start_matches("--").to_owned();
                let planned = self.doc.rename_variable_ops(&name, &to);
                self.change_variables(db, format!("Rename --{name} to --{to}"), planned);
            }
            Edit::New { name, value } => {
                let name = name.text.trim().trim_start_matches("--").to_owned();
                if self.doc.variables().contains_key(&name) {
                    self.status = Some(sheet_model::variables::VariableError::Exists { name }.to_string());
                    return;
                }
                let planned = self.doc.variable_ops(&[(name.clone(), Some(value.text.clone()))].into_iter().collect());
                self.change_variables(db, format!("Add --{name}"), planned);
            }
        }
    }

    /// Sets variable `name` to `value` (a picked font or weight) as one undo step.
    pub fn set_variable(&mut self, db: &Db, name: &str, value: &str) {
        if self.variable_value(name).as_deref() == Some(value) {
            return;
        }
        let planned = self.plan_variable(&self.doc, name, Some(value.to_owned()));
        self.change_variables(db, format!("Set --{name}"), planned);
    }

    pub fn preview_variable(&mut self, name: &str, value: String) {
        let base = match &self.gesture {
            Gesture::Variable { base, .. } => base.clone(),
            Gesture::Idle => self.doc.clone(),
            _ => return,
        };
        let Ok(ops) = self.plan_variable(&base, name, Some(value.clone())) else { return };
        let Ok(result) = base.apply(&Transaction::new("Preview variable", ops)) else { return };
        self.gesture = Gesture::Variable { name: name.to_owned(), base, value };
        self.doc = Arc::new(result.document);
        let (styled, layout) = lay_out(&self.doc, &self.page, &self.images);
        self.styled = Arc::new(styled);
        self.layout = Arc::new(layout);
        self.canvas_gen += 1;
        self.version += 1;
    }

    pub fn finish_variable_preview(&mut self, db: &Db, cancelled: bool) {
        if !matches!(self.gesture, Gesture::Variable { .. }) { return; }
        let Gesture::Variable { name, base, value } = std::mem::replace(&mut self.gesture, Gesture::Idle) else { return };
        self.doc = base;
        if cancelled || self.variable_value(&name).as_ref() == Some(&value) {
            self.relayout();
        } else {
            self.set_variable(db, &name, &value);
        }
    }

    /// Removes variable `name` from every rule that declares it. Styles that still use it fall
    /// back as CSS does; undo brings it back.
    pub fn delete_variable(&mut self, db: &Db, name: &str) {
        let planned = self.doc.variable_ops(&[(name.to_owned(), None)].into_iter().collect());
        self.change_variables(db, format!("Delete --{name}"), planned);
    }

    /// Deletes a component; refused (with the reason in the status line) while instances use it.
    pub fn delete_component(&mut self, db: &Db, component: &str) {
        let name = self.doc.components.get(component).map(|c| c.name.clone()).unwrap_or_default();
        self.transact(db, Transaction::new(format!("Delete {name}"), vec![Operation::ComponentDelete { id: component.to_owned() }]));
    }

    /// Selects an instance of `component` and brings it into view, switching page if needed.
    /// Pressing again steps to its next instance; with none placed yet, inserts the first.
    pub fn go_to_component(&mut self, db: &Db, component: &str) {
        let roots: Vec<NodeId> = self.component_uses(component).map(|i| i.root_id.clone()).collect();
        let next = self.selected.as_ref().and_then(|s| roots.iter().position(|r| r == s)).map_or(0, |i| (i + 1) % roots.len());
        let Some(root) = roots.get(next).cloned() else {
            self.insert_instance(db, component);
            return;
        };
        self.reveal(&root);
        self.expand_to(&root);
        self.zoom_to_selection();
    }

    pub fn component_uses<'a>(&'a self, component: &'a str) -> impl Iterator<Item = &'a sheet_model::Instance> {
        self.doc.instances.values().filter(move |i| i.component_id == component && self.doc.template_owner(&i.root_id).is_none())
    }

    /// Centres the selection without exceeding its frame's zoom limit.
    pub fn zoom_to_selection(&mut self) {
        self.pending_zoom_selection = false;
        let Some([x, y, w, h]) = self.selection_area() else { return };
        let rect = [x, y, if w > 0.0 { w } else { 1.0 }, if h > 0.0 { h } else { 1.0 }];
        let limit = self.zoom_limit_at([rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]).min(4.);
        let Some((pan, zoom)) = camera_fitting_rect(self.viewport, rect, limit, [96.0, 152.0]) else { return };
        self.agent_motion.pause_follow();
        self.set_camera(pan, zoom);
        self.fitted = true;
    }

    /// Fits a page-space rectangle into the viewport (Z + drag marquee). Camera only — no document write.
    pub fn zoom_to_rect(&mut self, rect: [f32; 4]) {
        self.pending_zoom_selection = false;
        let limit = self.zoom_limit_at([rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]);
        let Some((pan, zoom)) = camera_fitting_rect(self.viewport, rect, limit, [64.0, 64.0]) else { return };
        self.agent_motion.pause_follow();
        self.set_camera(pan, zoom);
        self.fitted = true;
    }

    /// Clears a live Z-marquee without changing the camera or document.
    pub fn cancel_zoom_marquee(&mut self) {
        if matches!(self.gesture, Gesture::ZoomMarquee { .. }) {
            self.gesture = Gesture::Idle;
        }
    }

    /// An instance of `component`: inside the selected element, or placed like an insert.
    pub fn insert_instance(&mut self, db: &Db, component: &str) {
        self.insert_instance_in(db, component, None, Vec::new());
    }

    pub fn paste_component(&mut self, db: &Db, code: &str) {
        let plan = sheet_model::jsx::single_component_name(code).and_then(|symbol| {
            if self.doc.components.values().any(|c| c.name.eq_ignore_ascii_case(&symbol)) {
                return Err(format!("A component named {symbol} already exists. Rename the pasted component or refresh the original with your agent."));
            }
            self.doc.import_component(&sheet_model::jsx::Import { symbol, code: code.into(), ..Default::default() })
        });
        match plan {
            Ok(plan) => self.insert_instance_in(db, &plan.component_id, None, plan.operations),
            Err(reason) => self.status = Some(reason),
        }
    }

    pub fn drop_instance(&mut self, db: &Db, component: &str, at: [f32; 2]) {
        self.place_component(db, component, Some(at), Vec::new());
    }

    pub(crate) fn place_component(&mut self, db: &Db, component: &str, at: Option<[f32; 2]>, ops: Vec<Operation>) {
        let Some(at) = at else { return self.insert_instance_in(db, component, None, ops) };
        let (parent, [x, y]) = self.draw_parent(at);
        if parent.as_ref().is_some_and(|id| !self.doc.accepts_children(id)) {
            self.status = Some("Drop into an editable slot, or outside the instance.".into());
            return;
        }
        self.insert_instance_in(db, component, Some((parent, [(at[0] - x).round(), (at[1] - y).round()])), ops);
    }

    fn insert_instance_in(&mut self, db: &Db, component: &str, drop: Option<(PageId, [f32; 2])>, mut ops: Vec<Operation>) {
        let automatic = drop.is_none();
        let (parent, [x, y]) = drop.unwrap_or_else(|| {
            let (parent, mut x, y) = self.place_insert(0.0, 0.0);
            if parent == self.page && !self.doc.is_bounded_page(&parent) {
                let left = parent.as_deref().and_then(|p| self.displayed_rect(p)).map_or(0., |r| r[0]);
                for child in self.doc.ordered_children(parent.as_deref()) {
                    if !self.doc.is_page_node(child.id()) && let Some([start, _, w, _]) = self.displayed_rect(child.id()) {
                        x = x.max(f64::from(start + w - left) + sheet_model::frames::FRAME_GAP);
                    }
                }
            }
            (parent, [x as f32, y as f32])
        });
        let reveal = automatic && parent == self.page;
        let order = self.doc.next_order(parent.as_deref());
        let label = self.doc.components.get(component).map_or_else(|| "Insert component".to_owned(), |c| format!("Insert {}", c.name));
        let place = if parent.as_ref().is_some_and(|id| self.slots.contains(id)) {
            BTreeMap::new()
        } else {
            BTreeMap::from([
                ("position".into(), Some("absolute".to_owned())),
                ("left".into(), Some(fmt_px(x))),
                ("top".into(), Some(fmt_px(y))),
            ])
        };
        let instance_id = sheet_model::new_id("instance");
        let root = sheet_model::new_id("element");
        ops.push(Operation::InstanceCreate {
            id: Some(instance_id.clone()), root_id: Some(root.clone()), component_id: component.to_owned(), parent_id: parent,
            order, props: BTreeMap::new(), slots: BTreeMap::new(),
        });
        if !place.is_empty() {
            ops.push(Operation::InstanceSetOverride {
                instance_id,
                id: root.clone(),
                value: sheet_model::Override::CustomProperties { properties: place },
            });
        }
        self.transact(db, Transaction::new(label, ops));
        if self.doc.nodes.contains_key(&root) {
            self.expand_to(&root);
            if reveal && let Some([x, y, w, h]) = self.displayed_rect(&root) {
                let [_, _, vw, vh] = self.viewport;
                let [x0, y0] = self.to_page([0., 0.]);
                let [x1, y1] = self.to_page([vw, vh]);
                if x < x0 || y < y0 || x + w > x1 || y + h > y1 {
                    self.fit();
                }
            }
            self.select(Some(root));
        }
    }

    pub fn slot_rect(&self, id: &str) -> Option<[f32; 4]> {
        let [x, y, w, h] = self.displayed_rect(id)?;
        if !self.index.children(id).is_empty() {
            return Some([x, y, w, h]);
        }
        Some([x, y, w.max(92.0 / self.zoom), h.max(24.0 / self.zoom)])
    }

    pub fn visible_empty_slot(&self, id: &str) -> bool {
        self.index.children(id).is_empty() && (self.component_drag.is_some()
            || matches!(self.gesture, Gesture::Moving { .. } | Gesture::Reordering { .. })
            || self.selected.as_deref().is_some_and(|selected| self.selection_target(id) == self.selection_target(selected)))
    }

    pub fn slot_at(&self, p: [f32; 2], skip: &HashSet<NodeId>) -> Option<NodeId> {
        if self.slots.is_empty() {
            return None;
        }
        let mut target = self.hit_outside(p, skip);
        while let Some(id) = target {
            if self.slots.contains(&id) {
                return Some(id);
            }
            target = self.doc.nodes.get(&id).and_then(Node::parent_id).map(str::to_owned);
        }
        self.slots.iter().find(|id| {
            !skip.contains(*id) && self.visible_empty_slot(id)
                && self.slot_rect(id).is_some_and(|[x, y, w, h]| p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h)
        }).cloned()
    }

    pub fn move_to_slot(&mut self, db: &Db, id: &str, slot: &str) {
        if !self.can_move(id) || !self.slots.contains(slot) {
            return;
        }
        let mut ops = vec![Operation::NodeMove {
            id: id.to_owned(), parent_id: Some(slot.to_owned()), order: self.doc.next_order(Some(slot)),
        }];
        if self.movable(id).is_some() {
            let styles: sheet_model::PropsPatch = ["position", "left", "top", "right", "bottom", "inset"].into_iter().map(|k| (k.into(), None)).collect();
            let Some(op) = style_operation(&self.doc, id, styles) else { return };
            ops.push(op);
        }
        self.transact(db, Transaction::new("Move into slot", ops));
        self.expand_to(id);
    }

    pub fn preview_slot_drop(&mut self, id: &str, at: [f32; 2]) -> bool {
        if self.slots.is_empty() {
            return false;
        }
        let mut skip: HashSet<_> = self.doc.descendants(&self.index, id).into_iter().collect();
        skip.insert(id.to_owned());
        let target = self.slot_at(at, &skip).filter(|slot| self.doc.nodes.get(id).and_then(Node::parent_id) != Some(slot));
        if target == self.slot_drop {
            return false;
        }
        self.slot_drop = target;
        true
    }

    /// The deepest box at page point `p` outside `skip` (the dragged layer and its subtree).
    fn hit_outside(&self, p: [f32; 2], skip: &std::collections::HashSet<NodeId>) -> Option<NodeId> {
        fn walk(ed: &Editor, i: usize, p: [f32; 2], skip: &std::collections::HashSet<NodeId>, best: &mut Option<usize>) {
            let b = &ed.layout.boxes[i];
            let id = ed.styled.nodes[b.styled].node_id();
            if id.is_some_and(|n| skip.contains(n)) {
                return;
            }
            let Some(p) = unproject_hit_point(&ed.layout, &ed.styled, i, p) else { return };
            let [x, y, w, h] = b.rect;
            let inside = p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h;
            if ed.styled.nodes[b.styled].style.overflow_x != sheet_css::style::Overflow::Visible && !inside {
                return;
            }
            if inside && !b.anonymous && i != 0 && id.is_some() {
                *best = Some(i);
            }
            for &c in &b.children {
                walk(ed, c, p, skip, best);
            }
        }
        let mut best = None;
        walk(self, 0, p, skip, &mut best);
        self.styled.nodes[self.layout.boxes[best?].styled].node_id().map(str::to_owned)
    }

    /// Where dropping layer `id` (laid out in the flow, not free-positioned) at page point `p`
    /// puts it: into the container under the pointer, at the slot the pointer is in along that
    /// container's flow (flex direction, grid reading order, or top to bottom). `None` over
    /// nothing it can go in, or where it already is.
    #[cfg(test)]
    pub fn plan_flow_drop(&self, id: &str, p: [f32; 2]) -> Option<FlowDrop> {
        self.plan_flow_drops(&[id.to_owned()], p)
    }

    /// [`Self::plan_flow_drop`] for sibling layers dropped together.
    pub fn plan_flow_drops(&self, ids: &[NodeId], p: [f32; 2]) -> Option<FlowDrop> {
        if !ids.iter().all(|id| self.can_move(id)) { return None; }
        let index = self.index.clone();
        let mut skip: std::collections::HashSet<NodeId> = ids.iter().flat_map(|id| self.doc.descendants(&index, id)).collect();
        skip.extend(ids.iter().cloned());
        let target = self.slot_at(p, &skip).or_else(|| self.hit_outside(p, &skip).map(|id| self.drop_target(&id).to_owned()));
        let holds = |n: &str| {
            self.slots.contains(n) || !self.in_instance.contains(n) && self.doc.element(n).is_some_and(|e| {
                e.namespace == sheet_model::Namespace::Html
                    && !matches!(e.tag.as_str(), "img" | "input" | "textarea" | "video" | "canvas" | "br" | "hr")
                    && index.children(n).iter().any(|c| (!skip.contains(c) || ids.contains(c)) && matches!(self.doc.nodes.get(c), Some(Node::Element(_))))
            })
        };
        let parent = match target.as_deref() {
            Some(target) if holds(target) => Some(target.to_owned()),
            Some(target) => self.doc.nodes.get(target)?.parent_id().map(str::to_owned),
            None => self.page.clone(),
        };
        if parent.as_ref().is_some_and(|id| (self.in_instance.contains(id) && !self.slots.contains(id)) || self.doc.element(id).is_none()) {
            return None;
        }
        // A slot takes one new layer. Layers already in it can still reorder together.
        if ids.len() > 1 && parent.as_ref().is_some_and(|slot| self.slots.contains(slot)
            && ids.iter().any(|id| self.doc.nodes.get(id).and_then(Node::parent_id) != Some(slot)))
        {
            return None;
        }
        let parent_box = parent.as_ref().and_then(|id| self.layout.by_node.get(id)).copied().unwrap_or(0);
        let style = &self.styled.nodes[self.layout.boxes.get(parent_box)?.styled].style;
        let flow = if style.display.is_grid() {
            Flow::Grid
        } else if style.display.is_flex() && matches!(style.flex_direction, sheet_css::style::FlexDirection::Row | sheet_css::style::FlexDirection::RowReverse) {
            Flow::Row
        } else {
            Flow::Column
        };
        let rect = |n: &str| self.layout.by_node.get(n).map(|&i| self.layout.boxes[i].rect);
        let siblings = parent.as_ref().map_or_else(|| self.doc.visible_roots(&None), |id| index.children(id).to_vec());
        let kids: Vec<(NodeId, f64, [f32; 4])> = siblings
            .iter()
            .filter(|c| !skip.contains(*c))
            .filter_map(|c| Some((c.clone(), self.doc.nodes.get(c)?.order(), rect(c)?)))
            .collect();
        let before = |r: &[f32; 4]| match flow {
            Flow::Row => r[0] + r[2] / 2.0 < p[0],
            Flow::Column => r[1] + r[3] / 2.0 < p[1],
            Flow::Grid => r[1] + r[3] < p[1] || (r[1] <= p[1] && r[0] + r[2] / 2.0 < p[0]),
        };
        let k = kids.iter().take_while(|(_, _, r)| before(r)).count();
        let several = 1024.0 * ids.len() as f64;
        let (order, room) = match (k.checked_sub(1).and_then(|i| kids.get(i)), kids.get(k)) {
            (Some(a), Some(b)) => ((a.1 + b.1) / 2.0, (b.1 - a.1) / 2.0),
            (Some(a), None) => (a.1 + 1024.0, several),
            (None, Some(b)) => (b.1 - several, several),
            (None, None) => (1024.0, several),
        };
        // Already there: same parent, between the same neighbours.
        let stays = |id: &NodeId| self.doc.nodes.get(id).is_some_and(|node| {
            node.parent_id() == parent.as_deref()
                && siblings.iter().filter(|c| !ids.contains(c)).take_while(|c| self.doc.nodes.get(*c).is_some_and(|n| n.order() < node.order())).count() == k
        });
        if ids.iter().all(stays) {
            return None;
        }
        // The drop line: the leading edge of the slot's next sibling, else after the last one,
        // else along the top of the empty container.
        let horizontal_line = !matches!(flow, Flow::Row);
        let line = match (kids.get(k), k.checked_sub(1).and_then(|i| kids.get(i))) {
            (Some((_, _, r)), _) if horizontal_line => [r[0], r[1] - 1.0, r[2], 2.0],
            (Some((_, _, r)), _) => [r[0] - 1.0, r[1], 2.0, r[3]],
            (None, Some((_, _, r))) if horizontal_line => [r[0], r[1] + r[3] - 1.0, r[2], 2.0],
            (None, Some((_, _, r))) => [r[0] + r[2] - 1.0, r[1], 2.0, r[3]],
            (None, None) => {
                let r = self.layout.boxes[parent_box].rect;
                [r[0], r[1], r[2], 2.0]
            }
        };
        Some(FlowDrop { parent, order, room, before: kids.get(k).map(|kid| kid.0.clone()), line })
    }

    /// Moves flow layer `id` to `drop` as one undo step.
    #[cfg(test)]
    pub fn commit_flow_drop(&mut self, db: &Db, id: &str, drop: FlowDrop) {
        self.commit_flow_drops(db, &[id.to_owned()], drop);
    }

    pub fn nested_instance(&self, id: &str) -> bool {
        self.instance_roots.contains(id) && self.doc.nodes.get(id).and_then(Node::parent_id) != self.page.as_deref()
    }

    /// A nested instance can leave its frame when dropped beyond the frame or a clipping ancestor.
    pub fn instance_leaves_frame(&self, id: &str, pointer: [f32; 2]) -> bool {
        if !self.nested_instance(id) {
            return false;
        }
        let mut parent = self.doc.nodes.get(id).and_then(Node::parent_id);
        while let Some(id) = parent.filter(|id| Some(*id) != self.page.as_deref()) {
            parent = self.doc.nodes.get(id).and_then(Node::parent_id);
            if let Some(&i) = self.layout.by_node.get(id) {
                let b = &self.layout.boxes[i];
                let style = &self.styled.nodes[b.styled].style;
                let [x, y, w, h] = b.rect;
                let outside = pointer[0] < x || pointer[0] > x + w || pointer[1] < y || pointer[1] > y + h;
                if outside
                    && (parent == self.page.as_deref()
                        || style.overflow_x != sheet_css::style::Overflow::Visible
                        || style.overflow_y != sheet_css::style::Overflow::Visible)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Drops the same instance directly on the page at its previewed position.
    pub fn commit_instance_canvas_drop(&mut self, db: &Db, id: &str, moved: [f32; 2]) {
        let Some(&i) = self.layout.by_node.get(id) else { return };
        let [x, y, w, h] = self.layout.boxes[i].rect;
        // A box stretched by its former parent can otherwise collapse on the open canvas.
        let styles = BTreeMap::from([
            ("position".into(), Some("absolute".to_owned())),
            ("left".into(), Some(format!("{} !important", fmt_px((x + moved[0]).round())))),
            ("top".into(), Some(format!("{} !important", fmt_px((y + moved[1]).round())))),
            ("right".into(), Some("auto".to_owned())),
            ("bottom".into(), Some("auto".to_owned())),
            ("box-sizing".into(), Some("border-box".to_owned())),
            ("width".into(), Some(fmt_px(w))),
            ("height".into(), Some(fmt_px(h))),
        ]);
        let parent_id = self.page.clone();
        let order = self.doc.next_order(parent_id.as_deref());
        let Some(geometry) = style_operation(&self.doc, id, styles.clone()) else {
            self.status = Some("This instance has an override that prevents moving it onto the canvas. Clear the override first.".into());
            return;
        };
        let mut tx = Transaction::new("Move instance onto canvas", vec![Operation::NodeMove { id: id.to_owned(), parent_id, order }, geometry]);
        let moved = match self.doc.apply(&tx) {
            Ok(moved) => moved.document,
            Err(error) => {
                self.status = Some(error.to_string());
                return;
            }
        };
        let env = sheet_css::Env { viewport: sheet_render::page_box(&self.doc, &self.page) };
        let before = sheet_render::container_sizes(&self.styled, &self.layout);
        let after = if self.styled.container_queries {
            let (styled, layout) = sheet_render::lay_out_in(&moved, &self.page, env.viewport, &self.images);
            sheet_render::container_sizes(&styled, &layout)
        } else {
            Default::default()
        };
        let mut patches = StyledTree::reparented_styles(&self.doc, &moved, &self.page, env, id, (&before, &after));
        if let Some(patch) = patches.get_mut(id) {
            patch.retain(|key, _| !styles.contains_key(key));
        }
        for (node, styles) in patches {
            if styles.is_empty() { continue; }
            let Some(op) = style_operation(&moved, &node, styles) else {
                self.status = Some("This instance has an override that prevents preserving its appearance. Clear the override before moving it out of the frame.".into());
                return;
            };
            tx.operations.push(op);
        }
        self.transact(db, tx);
    }

    #[cfg(test)]
    pub fn commit_free_drop(&mut self, db: &Db, id: &str, moved: [f32; 2]) {
        self.commit_free_drops(db, &[id.to_owned()], moved);
    }

    /// The styles that place flow layer `id` freely, `moved` page points from where it was laid
    /// out, measured from its containing block (the nearest positioned ancestor).
    fn free_drop_styles(&self, id: &str, moved: [f32; 2]) -> Option<BTreeMap<String, Option<String>>> {
        if !self.can_move(id) {
            return None;
        }
        let [x, y] = self.spans(id)?;
        let mut styles = BTreeMap::new();
        styles.insert("position".into(), Some("absolute".to_owned()));
        styles.insert("left".into(), Some(fmt_px(x.at + moved[0].round())));
        styles.insert("top".into(), Some(fmt_px(y.at + moved[1].round())));
        Some(styles)
    }

    pub fn nudge(&mut self, db: &Db, dx: f32, dy: f32) {
        let mut ops = Vec::new();
        for id in self.selection() {
            let Some((left, top)) = self.movable(id).filter(|_| self.can_move(id)) else { return };
            let mut styles = BTreeMap::new();
            if dx != 0.0 { styles.insert("left".into(), Some(fmt_px(left + dx))); }
            if dy != 0.0 { styles.insert("top".into(), Some(fmt_px(top + dy))); }
            self.keep_constraints(id, &mut styles);
            let Some(op) = style_operation(&self.doc, id, styles) else { return };
            ops.push(op);
        }
        if !ops.is_empty() {
            self.transact(db, Transaction::new("Nudge", ops));
        }
    }

    pub fn begin_resize(&mut self, handle: [i8; 2]) {
        let Some(id) = self.selected.clone() else { return };
        let Some(&i) = self.layout.by_node.get(&id) else { return };
        if !matches!(self.doc.nodes.get(&id), Some(Node::Element(_))) {
            return;
        }
        let start = self.layout.boxes[i].rect;
        let origin = self.movable(&id);
        let layer = &self.layout.boxes[i];
        let insets = if self.styled.nodes[layer.styled].style.box_sizing_border {
            [0., 0.]
        } else {
            [layer.rect[2] - layer.content_size.0, layer.rect[3] - layer.content_size.1]
        };
        let snap = if origin.is_some() { self.resize_snapping(&id, start) } else { crate::snapping::Snapping::default() };
        self.agent_motion.clear();
        self.live_base = self.open_page_resize_base(&id);
        if let Some((styled, layout)) = &self.live_base {
            self.styled = styled.clone();
            self.layout = layout.clone();
        }
        self.gesture = Gesture::Resizing {
            id, handle, start, origin, insets, base: self.doc.clone(),
            styles: BTreeMap::new(), snap, last: None,
        };
    }

    fn open_page_resize_base(&self, id: &str) -> Option<(Arc<StyledTree>, Arc<Layout>)> {
        use sheet_css::{ComputedStyle, Length, style::{Display, Position}};
        let page = self.page.as_deref()?;
        let roots = self.index.children(page);
        if roots.len() < 2 || self.styled.container_queries || self.doc.is_bounded_page(&self.page) {
            return None;
        }
        let size = sheet_render::page_box(&self.doc, &self.page);
        let scope = &self.styled.nodes[0].style;
        let plain = ComputedStyle {
            display: Display::Block,
            position: Position::Relative,
            width: Length::px(size.0),
            height: Length::px(size.1),
            ..sheet_css::style::compute(&BTreeMap::new(), scope, scope.font_size, size)
        };
        let wrapper = &self.layout.boxes[*self.layout.by_node.get(page)?];
        if wrapper.rect != [0., 0., size.0, size.1] || *self.styled.nodes[wrapper.styled].style != plain {
            return None;
        }
        let (styled, layout) = sheet_render::lay_out_roots(&self.doc, roots, size, &self.images);
        let frame = self.top_root(&layout, id)?;
        if styled.sibling_selectors || layout.size != size || !sheet_render::anchored_root(&styled.nodes[*styled.by_id.get(&frame)?].style) {
            return None;
        }
        let same_styles = self.styled.nodes.len() == styled.nodes.len() + 1
            && self.styled.nodes[2..].iter().zip(&styled.nodes[1..]).all(|(a, b)| {
                a.node_id() == b.node_id() && a.style == b.style && a.attributes == b.attributes
            });
        let same_boxes = self.layout.boxes.len() == layout.boxes.len() + 1
            && self.layout.boxes[2..].iter().zip(&layout.boxes[1..]).all(|(a, b)| {
                a.styled == b.styled + 1 && a.rect == b.rect && a.content == b.content
            });
        (same_styles && same_boxes).then(|| (Arc::new(styled), Arc::new(layout)))
    }

    /// Redraws the resized box from the press-time document, without saving.
    pub fn preview_resize(&mut self, delta: [f32; 2], keep_ratio: bool) -> bool {
        self.preview_resize_with(delta, keep_ratio, false)
    }

    /// `free` holds Cmd or Ctrl, which lets the edge go of guides. A corner with Shift keeps the
    /// aspect ratio and does not snap, because a snap on one axis would have to bend the ratio on
    /// the other; side handles are unaffected by Shift and keep snapping.
    pub fn preview_resize_with(&mut self, delta: [f32; 2], keep_ratio: bool, free: bool) -> bool {
        let reach = crate::snapping::REACH / self.zoom;
        let Gesture::Resizing { handle, origin, snap, last, .. } = &mut self.gesture else { return false };
        *last = Some(delta);
        let ratio_locked = keep_ratio && handle[0] != 0 && handle[1] != 0;
        let (delta, lines) = if origin.is_some() && !free && !ratio_locked {
            snap.apply_resize(*handle, delta, reach)
        } else {
            (delta, [None; 2])
        };
        let changed = self.preview_resize_styles(delta, keep_ratio);
        // Even when the styles didn't change, a modifier can release or restore a guide.
        let Gesture::Resizing { id, handle, snap, .. } = &mut self.gesture else { return changed };
        let before = snap.guides.clone();
        let rect = self.layout.by_node.get(id).map(|&i| self.layout.boxes[i].rect);
        snap.guide_resize(*handle, lines, rect, reach);
        changed || snap.guides != before
    }

    fn preview_resize_styles(&mut self, delta: [f32; 2], keep_ratio: bool) -> bool {
        let Gesture::Resizing { id, handle, start, origin, insets, base, styles, .. } = &mut self.gesture else { return false };
        let next = resize_styles(*handle, *start, *origin, delta, keep_ratio);
        if *styles == next {
            return false;
        }
        let id = id.clone();
        // An instance's nodes take styles as overrides; a plain patch would be refused and the
        // box would only move on release.
        let mut css = next.clone();
        resize_content_sizes(&mut css, *insets);
        let Some(op) = style_operation(base, &id, css) else { return false };
        let tx = Transaction::new("Resize", vec![op]);
        let preview = std::mem::replace(&mut self.doc, base.clone());
        let Ok(result) = Arc::unwrap_or_clone(preview).apply_owned(&tx) else { return false };
        *styles = next;
        self.doc = Arc::new(result.document);
        self.lay_out_live(&id);
        true
    }

    /// Lays out a live preview that changed `id`: only its top-level frame when that frame is
    /// free-placed (spliced into the press-time layout), else the whole page. The release
    /// commits and lays the page out in full, so what is saved is exact.
    fn lay_out_live(&mut self, id: &str) {
        let base = self.live_base.get_or_insert_with(|| (self.styled.clone(), self.layout.clone())).clone();
        // A shared colour or radius scrub can repaint copies across several
        // frames. Splicing only the selected frame would leave the rest stale.
        let shared = self.shared_style_instance.is_some() && matches!(self.gesture, Gesture::Styling { .. });
        let root = self.top_root(&base.1, id).filter(|_| !shared);
        let spliced = root.as_deref().is_some_and(|r| {
            // If we already spliced this root on the previous drag move, mutate our uniquely-owned
            // preview trees in place instead of cloning 10k-element Vec<Arc>s from base.
            if self.live_root.as_deref() == Some(r) {
                sheet_render::relayout_root_mut(&self.doc, &self.page, &self.images, &mut self.styled, &mut self.layout, r)
            } else if let Some((styled, layout)) = sheet_render::relayout_root(&self.doc, &self.page, &self.images, &base.0, &base.1, r) {
                self.styled = Arc::new(styled);
                self.layout = Arc::new(layout);
                true
            } else {
                false
            }
        });
        match (root, spliced) {
            (Some(root), true) => {
                self.live_root = Some(root);
                self.live_gen += 1;
            }
            _ => {
                let (styled, layout) = lay_out(&self.doc, &self.page, &self.images);
                self.styled = Arc::new(styled);
                self.layout = Arc::new(layout);
                self.canvas_gen += 1;
                self.live_root = None;
            }
        }
        self.version += 1;
    }

    /// The top-level frame of `layout` that `id` is drawn in (itself, or its nearest ancestor
    /// that is a child of the page box).
    pub fn top_root(&self, layout: &Layout, id: &str) -> Option<NodeId> {
        self.root_in(layout, 0, id).map(|(_, id)| id.to_owned())
    }

    /// The painted child of a container that owns this layer. A page may
    /// contain display:contents wrappers that have no box of their own.
    pub(crate) fn root_in<'a>(&'a self, layout: &Layout, container: usize, id: &'a str) -> Option<(usize, &'a str)> {
        let tops = &layout.boxes.get(container)?.children;
        let mut at = id;
        loop {
            // Layout assigns box indices in preorder, before any paint sorting.
            if let Some(&i) = layout.by_node.get(at) && tops.binary_search(&i).is_ok() {
                return Some((i, at));
            }
            at = self.doc.nodes.get(at)?.parent_id()?;
        }
    }

    /// Saves the resize as one transaction (one undo step) from the press-time document.
    pub fn end_resize(&mut self, db: &Db, cancelled: bool) {
        let Gesture::Resizing { id, base, styles, insets, .. } = std::mem::replace(&mut self.gesture, Gesture::Idle) else { return };
        self.doc = base;
        if cancelled || styles.is_empty() {
            self.relayout();
            return;
        }
        let mut styles = styles;
        self.keep_constraints(&id, &mut styles);
        resize_content_sizes(&mut styles, insets);
        self.patch_styles(db, &id, styles, "Resize");
    }

    pub fn delete_selected(&mut self, db: &Db) {
        if self.selected.is_none() { return; }
        let mut ops = Vec::new();
        // Delete back to front so Undo reinserts siblings in their original order.
        for id in self.ordered_selection().into_iter().rev() {
            if self.doc.is_page_node(&id) {
                self.status = Some("Use the Pages panel to delete a page. No layers were deleted.".into());
                return;
            }
            if !self.can_move(&id) {
                self.status = Some("This layer is part of a component instance. Delete the whole instance, or edit the component.".into());
                return;
            } else if let Some(instance) = self.doc.instance_rooted_at(&id) {
                ops.push(Operation::InstanceDelete { id: instance.id.clone() });
            } else {
                ops.push(Operation::NodeDelete { id });
            }
        }
        let label = if matches!(ops.as_slice(), [Operation::InstanceDelete { .. }]) { "Delete instance" } else { "Delete" };
        self.transact(db, Transaction::new(label, ops));
    }

    /// Commits the inspector row `name` from its edit field (an empty value removes it).
    pub fn commit_field(&mut self, db: &Db, name: &str) {
        let Some(id) = self.style_target() else { return };
        let Some(field) = self.fields.iter().find(|f| f.name == name) else { return };
        let value = field.edit.text.trim().to_owned();
        let current = self.doc.element(&id).and_then(|e| e.styles.get(name)).cloned();
        if current.as_deref() == Some(value.as_str()) {
            return;
        }
        let mut styles = BTreeMap::new();
        styles.insert(name.to_owned(), if value.is_empty() { None } else { Some(value) });
        self.patch_inspector_css(db, &id, styles, "Edit style");
    }

    pub fn edit_status_bar(&mut self, db: &Db, key: &str, value: &str) {
        let Some(id) = self.selected.clone() else { return };
        if self.doc.element(&id).and_then(|e| DeviceFrame::phone_from_attributes(&e.attributes)).is_none() { return; }
        let value = if key == status::BATTERY { value.trim_end_matches('%').trim() } else { value };
        if !status::valid(key, value) {
            self.status = Some(match key {
                status::TIME => tr!("Enter a time from 0:00 to 23:59."),
                status::BATTERY => tr!("Enter a battery level from 0 to 100%."),
                _ => tr!("Enter a signal strength from 0 to 4."),
            }.into());
            self.sync_fields();
            return;
        }
        let ops = self.attribute_operations(id, BTreeMap::from([(key.to_owned(), Some(value.to_owned()))]));
        self.transact(db, Transaction::new("Edit status bar", ops));
    }

    pub(crate) fn attribute_operations(&self, id: NodeId, change: BTreeMap<String, Option<String>>) -> Vec<Operation> {
        let mut ops = Vec::new();
        if let Some(instance) = bound_instance(&self.doc, &id) {
            use sheet_model::Override;
            let instance_id = instance.id.clone();
            let (mut attributes, properties) = match instance.overrides.get(&id) {
                Some(Override::Attributes { attributes, properties }) => (attributes.clone(), properties.clone()),
                Some(Override::CustomProperties { properties }) => {
                    // The first attribute edit changes the override kind. Keep placement and styles.
                    ops.push(Operation::InstanceClearOverride { instance_id: instance_id.clone(), id: id.clone() });
                    (BTreeMap::new(), properties.clone())
                }
                Some(Override::Text { .. }) => return Vec::new(),
                None => (BTreeMap::new(), BTreeMap::new()),
            };
            attributes.extend(change);
            ops.push(Operation::InstanceSetOverride { instance_id, id, value: Override::Attributes { attributes, properties } });
        } else {
            let attributes = change;
            let patch = NodePatch::Element { tag: None, attributes, styles: Default::default() };
            ops.push(Operation::NodePatch { id, patch });
        }
        ops
    }

    /// A structured inspector field: a bare number for a length gets `px`; empty removes it.
    pub fn commit_quick(&mut self, db: &Db, name: &str) {
        if status::attribute(name) {
            if let Some(field) = self.quick.iter().find(|f| f.name == name)
                && field.original != field.edit.text.trim()
            {
                self.edit_status_bar(db, name, &field.edit.text.trim().to_owned());
            }
            return;
        }
        let Some(&(_, kind)) = QUICK.iter().find(|(k, _)| *k == name) else { return };
        let text = |n: &str| self.quick.iter().find(|f| f.name == n).map(|f| f.edit.text.trim().to_owned()).unwrap_or_default();
        let value = text(name);
        if self.quick.iter().any(|f| f.name == name && f.original.trim() == value) {
            return;
        }
        let some = |v: String| (!v.is_empty()).then_some(v);
        let (prop, css): (String, Option<String>) = match kind {
            FieldKind::Length => (name.to_owned(), some(crate::props::length(&value))),
            FieldKind::Raw => (name.to_owned(), some(value)),
            FieldKind::Motion(m, i) => {
                self.set_motion(db, m, i, &value);
                return;
            }
            FieldKind::Rotation => {
                let Ok(deg) = value.trim_end_matches('°').trim().parse::<f32>().or_else(|e| if value.is_empty() { Ok(0.0) } else { Err(e) }) else {
                    self.status = Some(format!("Rotation takes a number of degrees, not \u{201c}{value}\u{201d}. The layer was not rotated."));
                    return;
                };
                ("transform".into(), crate::props::with_rotation(self.style("transform"), deg))
            }
            FieldKind::Percent if value.is_empty() => (name.to_owned(), None),
            FieldKind::Percent => match crate::props::percent(&value) {
                Some(p) => (name.to_owned(), Some(format!("{}", f32::from(p) / 100.0))),
                None => {
                    self.status = Some(format!("Opacity takes a percentage, not \u{201c}{value}\u{201d}. It was left as it was."));
                    return;
                }
            },
            FieldKind::FillHex | FieldKind::FillAlpha => {
                let hex = text("fill");
                let alpha = crate::props::percent(&text("fill-alpha")).unwrap_or(100);
                if hex.is_empty() {
                    (self.fill_property().to_owned(), None)
                } else {
                    match (crate::props::Paint { hex: hex.clone(), alpha }).css() {
                        Some(css) => (self.fill_property().to_owned(), Some(css)),
                        None => {
                            self.status = Some(format!("\u{201c}{hex}\u{201d} is not a hex colour; use three or six digits, as in D9D9D9. The fill was left as it was."));
                            return;
                        }
                    }
                }
            }
        };
        if self.is_svg() && matches!(kind, FieldKind::FillHex | FieldKind::FillAlpha) {
            let kind = self.svg_fill_kind(&self.svg_paints());
            self.set_svg_paint(db, kind, None, css.as_deref().unwrap_or("none"));
        } else {
            self.set_styles(db, BTreeMap::from([(prop, css)]), "Edit style");
        }
    }

    /// Whether field `name` holds a number a drag on its label can scrub.
    pub fn scrubs(name: &str) -> bool {
        QUICK.iter().any(|(k, kind)| *k == name && match kind {
            FieldKind::Length | FieldKind::Rotation | FieldKind::Percent | FieldKind::FillAlpha => true,
            FieldKind::Motion(m, i) => m.is_time(*i),
            _ => false,
        })
    }

    /// Starts a scrub on field `name`: its value now is what it holds, else what the layout
    /// computes, else the property's default.
    pub fn begin_scrub(&mut self, name: &str) {
        let Some(&(_, kind)) = QUICK.iter().find(|(k, _)| *k == name) else { return };
        if !Editor::scrubs(name) {
            return;
        }
        self.stop_motion();
        let typed = self.quick.iter().find(|f| f.name == name).and_then(|f| {
            if crate::spacing::is_field(name) && f.edit.text == f.original && let Some(px) = self.spacing_scrub_start(name) {
                return Some(px);
            }
            crate::props::number(&f.edit.text)
        });
        let fallback = if matches!(kind, FieldKind::Percent | FieldKind::FillAlpha) { 100.0 } else { 0.0 };
        let start = typed.or_else(|| self.computed(name).and_then(|c| c.parse().ok())).unwrap_or(fallback);
        self.scrub = Some((name.to_owned(), start));
    }

    /// Moves a scrub to `delta` units from where it started, restyling live; sizes stay at
    /// zero or more and opacity within 0–100.
    pub fn scrub_to(&mut self, delta: f32) {
        let Some((name, start)) = self.scrub.clone() else { return };
        let Some(&(_, kind)) = QUICK.iter().find(|(k, _)| *k == name) else { return };
        if delta == 0.0 && crate::spacing::is_field(&name) {
            if let Some(f) = self.quick.iter_mut().find(|f| f.name == name) {
                f.edit = TextEdit::new(f.original.clone());
            }
            self.preview_styles(BTreeMap::new());
            return;
        }
        // Times move 10ms per point (100ms with Shift), so a short drag spans a useful range.
        let step = if matches!(kind, FieldKind::Motion(..)) { 10.0 } else { 1.0 };
        let mut v = (start + delta * step).round();
        if matches!(kind, FieldKind::Percent | FieldKind::FillAlpha) {
            v = v.clamp(0.0, 100.0);
        } else if !matches!(name.as_str(), "left" | "top" | "rotation" | "letter-spacing" | "transition/delay" | "animation/delay") {
            v = v.max(0.0);
        }
        let text = format!("{v}");
        if let Some(f) = self.quick.iter_mut().find(|f| f.name == name) {
            f.edit = TextEdit::new(text.clone());
        }
        if kind == FieldKind::FillAlpha && self.is_svg() {
            let Some(hex) = self.quick.iter().find(|f| f.name == "fill").map(|f| f.original.clone()) else { return };
            if let Some(css) = (crate::props::Paint { hex, alpha: v as u8 }).css() {
                let styled = self.live_base.as_ref().map_or(&self.styled, |(styled, _)| styled);
                let paints = self.style_target().map_or_else(Vec::new, |id| sheet_render::svg_paints(styled, &id));
                self.preview_svg_paint(self.svg_fill_kind(&paints), None, &css);
            }
            return;
        }
        let (prop, css) = match kind {
            FieldKind::FillAlpha => {
                let Some(hex) = self.quick.iter().find(|f| f.name == "fill").map(|f| f.original.clone()) else { return };
                let paint = crate::props::Paint { hex, alpha: v as u8 };
                (self.fill_property().to_owned(), paint.css())
            }
            FieldKind::Rotation => ("transform".to_owned(), crate::props::with_rotation(self.style("transform"), v)),
            FieldKind::Percent => (name.clone(), Some(format!("{}", v / 100.0))),
            FieldKind::Motion(m, i) => {
                let styles = self.motion_styles(m, i, &text);
                self.preview_styles(styles);
                return;
            }
            _ => (name.clone(), Some(crate::props::length(&text))),
        };
        self.preview_styles(BTreeMap::from([(prop, css)]));
    }

    /// Ends a scrub: saves it as one undo step, or puts the layer back when `cancelled`.
    pub fn end_scrub(&mut self, db: &Db, cancelled: bool) {
        if self.scrub.take().is_none() { return; }
        self.end_style_preview(db, cancelled, "Edit style");
        self.sync_fields();
    }

    /// The computed value of `name` on the selection, for a field's placeholder.
    pub fn computed(&self, name: &str) -> Option<String> {
        let id = self.selected.as_ref()?;
        let &i = self.layout.by_node.get(id)?;
        let [x, y, w, h] = self.layout.boxes[i].rect;
        let r = |v: f32| format!("{}", (v * 10.0).round() / 10.0);
        Some(match name {
            "left" => r(x),
            "top" => r(y),
            "width" => r(w),
            "height" => r(h),
            "border-width" => r(self.styled.nodes[self.layout.boxes[i].styled].style.border.top.used_width()),
            "border-radius" => {
                let [rx, ry] = &self.styled.nodes[self.layout.boxes[i].styled].style.radius[0];
                r(rx.resolve(w).unwrap_or(0.0).min(ry.resolve(h).unwrap_or(0.0)))
            }
            _ => return None,
        })
    }

    /// `name: value` typed into the inspector's new-property row.
    pub fn commit_new_prop(&mut self, db: &Db) {
        let Some(id) = self.style_target() else { return };
        let raw = self.new_prop.text.clone();
        let Some((k, v)) = raw.split_once(':') else {
            self.status = Some("Type a property as `name: value`, for example `gap: 12px`.".into());
            return;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().trim_end_matches(';').trim().to_owned());
        if k.is_empty() || v.is_empty() {
            self.status = Some("Both a property name and a value are needed, as in `gap: 12px`.".into());
            return;
        }
        self.new_prop = TextEdit::new("");
        let mut styles = BTreeMap::new();
        styles.insert(k, Some(v));
        self.patch_inspector_css(db, &id, styles, "Add style");
    }

    pub fn copy_roots(&self) -> Vec<NodeId> {
        self.ordered_selection().into_iter()
            .filter(|id| !self.doc.is_page_node(id) && self.doc.nodes.contains_key(id))
            .collect()
    }

    /// Selected sibling subtrees, in paint order and parents first.
    pub fn copy_selection(&mut self) -> Layers {
        if self.selection().any(|id| self.in_instance.contains(id) && !self.instance_roots.contains(id)) {
            self.status = Some("Copy the whole instance or select layers inside one of its slots.".into());
            return Layers::default();
        }
        Layers::standalone(&self.doc, &self.copy_roots(), None).unwrap_or_else(|error| {
            self.status = Some(error);
            Layers::default()
        })
    }

    /// Inserts copied layers with fresh ids under `parent`.
    fn insert_copy(&mut self, db: &Db, clip: &Layers, parent: PageId, label: &str) {
        let plan = match clip.plan_copy(&self.doc, parent) {
            Ok(plan) => plan,
            Err(e) => {
                self.status = Some(e);
                return;
            }
        };
        self.transact(db, Transaction::new(label, plan.operations));
        if let Some(root) = plan.roots.first().filter(|id| self.doc.nodes.contains_key(*id)) {
            self.expand_to(root);
            self.select(Some(root.clone()));
            self.additional_selection.extend(plan.roots.into_iter().skip(1));
            self.refresh_common_styles();
            let copies = plan.board_sources.iter().filter_map(|id| self.media_rect(&plan.mapping[id])).reduce(media::union);
            if let Some(copies) = copies {
                let both = plan.board_sources.iter().filter_map(|id| self.media_rect(id)).fold(copies, media::union);
                let [_, _, vw, vh] = self.viewport;
                let fit = both[2] * MIN_ZOOM <= vw && both[3] * MIN_ZOOM <= vh;
                self.reveal_insert(if fit { both } else { copies });
            }
        }
    }

    /// Pastes beside the selection (in its parent), or into the page with nothing selected.
    pub fn paste(&mut self, db: &Db, nodes: &Layers) {
        if nodes.is_empty() {
            return;
        }
        let parent = match self.selected.as_deref().and_then(|s| self.doc.nodes.get(s)) {
            Some(n) if self.page.as_deref() == Some(n.id()) || self.slots.contains(n.id()) => Some(n.id().to_owned()),
            Some(n) => n.parent_id().map(str::to_owned),
            None => self.page.clone(),
        };
        if parent.as_deref().is_some_and(|p| !self.doc.accepts_children(p)) {
            self.status = Some("Layers can't be pasted into a component instance outside its slots; paste beside it, or into a slot.".into());
            return;
        }
        self.insert_copy(db, nodes, parent, "Paste");
    }

    pub fn duplicate(&mut self, db: &Db) {
        if self.selection().any(|id| self.doc.locked_by(id).is_some()) {
            self.status = Some("Unlock the selection in Layers before duplicating it.".into());
            return;
        }
        if self.selection().any(|id| !self.can_move(id)) {
            self.status = Some("Part of a component instance can't be duplicated on its own; duplicate the whole instance.".into());
            return;
        }
        let nodes = self.copy_selection();
        let Some(first) = nodes.nodes.first() else { return };
        let parent = first.parent_id().map(str::to_owned);
        self.insert_copy(db, &nodes, parent, "Duplicate");
    }

    /// Wraps the selection in a group: a plain box in its place, keeping where it sits.
    pub fn group(&mut self, db: &Db) {
        self.wrap_selection(db, "Group", &[]);
    }

    /// Object > Frame Selection: like Group, but the wrapper is named Frame and clips its content.
    pub fn frame_selection(&mut self, db: &Db) {
        self.wrap_selection(db, "Frame", &[("overflow", "hidden")]);
    }

    /// Siblings stay in paint order, independent of which one was clicked first.
    pub fn ordered_selection(&self) -> Vec<NodeId> {
        let mut ids: Vec<_> = self.selection().cloned().collect();
        ids.sort_by(|a, b| {
            let order = |id: &NodeId| self.doc.nodes.get(id).map_or(0.0, Node::order);
            order(a).total_cmp(&order(b))
        });
        ids
    }

    /// A positioned wrapper uses the union of the selected border boxes. Rebase each
    /// child's offsets into that box before reparenting, all in one transaction.
    fn wrap_selection(&mut self, db: &Db, name: &str, extra: &[(&str, &str)]) {
        use sheet_css::style::Position;
        let ids = self.ordered_selection();
        let Some(first) = ids.first() else { return };
        if ids.iter().any(|id| !self.can_move(id)) {
            self.status = Some("Group whole instances, or select layers inside their slots.".into());
            return;
        }
        let Some(node) = self.doc.nodes.get(first) else { return };
        let parent_id = node.parent_id().map(str::to_owned);
        let gid = sheet_model::new_id("element");
        let mut styles = sheet_model::Props::new();
        let mut ops = Vec::new();
        let position = |id: &NodeId| self.styled.by_id.get(id).map(|&i| self.styled.nodes[i].style.position);
        let positioned = |id: &NodeId| matches!(position(id), Some(Position::Absolute | Position::Fixed));
        if ids.iter().any(positioned) {
            if !ids.iter().all(|id| position(id) == position(first) && self.layout.by_node.contains_key(id)) {
                self.status = Some("Group layers with the same positioning. Select only free layers or only layers in the flow.".into());
                return;
            }
            let rect = |id: &NodeId| self.layout.boxes[self.layout.by_node[id]].rect;
            let [mut x, mut y, w, h] = rect(first);
            let (mut right, mut bottom) = (x + w, y + h);
            for id in &ids[1..] {
                let [a, b, w, h] = rect(id);
                x = x.min(a);
                y = y.min(b);
                right = right.max(a + w);
                bottom = bottom.max(b + h);
            }
            let fixed = position(first) == Some(Position::Fixed);
            let [left, top, ..] = if fixed {
                [0.0; 4]
            } else {
                self.containing_box(first).or_else(|| self.page.as_ref()
                    .and_then(|page| self.layout.by_node.get(page).map(|&i| self.layout.boxes[i].rect)))
                    .unwrap_or([0.0; 4])
            };
            styles.extend([
                ("position".into(), if fixed { "fixed" } else { "absolute" }.into()),
                ("left".into(), fmt_px(x - left)), ("top".into(), fmt_px(y - top)),
                ("width".into(), fmt_px(right - x)), ("height".into(), fmt_px(bottom - y)),
                ("box-sizing".into(), "border-box".into()),
            ]);
            for id in &ids {
                let [a, b, w, h] = rect(id);
                let child = [
                    ("position", "absolute".into()), ("left", fmt_px(a - x)), ("top", fmt_px(b - y)),
                    ("right", "auto".into()), ("bottom", "auto".into()), ("margin", "0px".into()),
                    ("box-sizing", "border-box".into()), ("width", fmt_px(w)), ("height", fmt_px(h)),
                ];
                let styles: sheet_model::PropsPatch = child.into_iter().map(|(key, value)| (key.into(), Some(value))).collect();
                let Some(op) = style_operation(&self.doc, id, styles) else { return };
                ops.push(op);
            }
        }
        for (k, v) in extra {
            styles.insert((*k).into(), (*v).to_owned());
        }
        let attributes = sheet_model::Props::from([(sheet_model::NAME_ATTRIBUTE.into(), name.to_owned())]);
        let group = Node::Element(sheet_model::ElementNode { id: gid.clone(), parent_id, order: node.order(), namespace: sheet_model::Namespace::Html, tag: "div".into(), attributes, styles });
        ops.insert(0, Operation::NodeInsert { node: group });
        for (i, id) in ids.into_iter().enumerate() {
            ops.push(Operation::NodeMove { id, parent_id: Some(gid.clone()), order: (i + 1) as f64 * 1024.0 });
        }
        self.transact(db, Transaction::new(name, ops));
        if self.doc.nodes.contains_key(&gid) {
            self.select(Some(gid));
        }
    }

    /// On Mac a single contextual panel also counts as visible UI.
    pub fn toggle_ui(&mut self) {
        let show = if cfg!(target_os = "macos") { !(self.left_open || self.inspector_open()) } else { !(self.left_open && self.right_open) };
        self.left_open = show;
        self.right_open = show;
        self.prefer_layers = cfg!(target_os = "macos") && show;
        #[cfg(target_os = "macos")]
        {
            if !show && self.tool == Tool::Comment { self.tool = Tool::Select; }
            self.sync_shaders();
        }
    }

    /// Moves a group's children into its place and removes the group.
    pub fn ungroup(&mut self, db: &Db) {
        let Some(id) = self.selected.clone() else { return };
        if self.in_instance.contains(&id) || !self.can_move(&id) {
            self.status = Some("Detach this instance before ungrouping its layers.".into());
            return;
        }
        let Some(Node::Element(g)) = self.doc.nodes.get(&id).cloned() else { return };
        let kids: Vec<Node> = self.doc.ordered_children(Some(&id)).into_iter().cloned().collect();
        if kids.is_empty() {
            return;
        }
        let absolute = g.styles.get("position").map(String::as_str) == Some("absolute");
        let (gl, gt) = (px(g.styles.get("left")).unwrap_or(0.0), px(g.styles.get("top")).unwrap_or(0.0));
        let step = 1.0 / (kids.len() as f64 + 1.0);
        let mut ops = Vec::new();
        for (k, kid) in kids.iter().enumerate() {
            ops.push(Operation::NodeMove { id: kid.id().to_owned(), parent_id: g.parent_id.clone(), order: g.order + step * k as f64 });
            if absolute
                && let Node::Element(e) = kid
                && e.styles.get("position").map(String::as_str) == Some("absolute")
            {
                let mut at = BTreeMap::new();
                at.insert("left".into(), Some(fmt_px(px(e.styles.get("left")).unwrap_or(0.0) + gl)));
                at.insert("top".into(), Some(fmt_px(px(e.styles.get("top")).unwrap_or(0.0) + gt)));
                let Some(op) = style_operation(&self.doc, &e.id, at) else { return };
                ops.push(op);
            }
        }
        ops.push(Operation::NodeDelete { id: id.clone() });
        let first = kids[0].id().to_owned();
        self.transact(db, Transaction::new("Ungroup", ops));
        self.select(Some(first));
    }

    /// Swaps the selection with its next (`up`) or previous sibling in paint order.
    pub fn restack(&mut self, db: &Db, up: bool) {
        let Some(id) = self.selected.clone() else { return };
        if !self.can_move(&id) {
            return;
        }
        let Some(node) = self.doc.nodes.get(&id) else { return };
        let parent = node.parent_id().map(str::to_owned);
        let sibs: Vec<(NodeId, f64)> = self.doc.ordered_children(parent.as_deref()).into_iter().map(|n| (n.id().to_owned(), n.order())).collect();
        let Some(i) = sibs.iter().position(|(s, _)| *s == id) else { return };
        let j = if up { i + 1 } else { i.wrapping_sub(1) };
        let Some((other, other_order)) = sibs.get(j).cloned() else { return };
        if !self.can_move(&other) {
            return;
        }
        let mine = sibs[i].1;
        self.transact(db, Transaction::new(if up { "Bring forward" } else { "Send backward" }, vec![
            Operation::NodeMove { id: id.clone(), parent_id: parent.clone(), order: other_order },
            Operation::NodeMove { id: other, parent_id: parent, order: mine },
        ]));
    }

    /// The text node a press on `id` edits: itself, or an element's only text child.
    pub fn text_target(&self, id: &str) -> Option<(NodeId, NodeId)> {
        match self.doc.nodes.get(id)? {
            Node::Text(t) => Some((t.id.clone(), t.parent_id.clone()?)),
            Node::Element(_) => match self.doc.index().children(id) {
                [only] if matches!(self.doc.nodes.get(only), Some(Node::Text(_))) => Some((only.clone(), id.to_owned())),
                _ => None,
            },
        }
    }

    /// Saves the in-place edit (an override on instance content), and ends it. Text that is
    /// SVG markup (`<svg …>…</svg>`) becomes an icon in the text layer's place instead.
    pub fn commit_canvas_text(&mut self, db: &Db) {
        let Some(ct) = self.canvas_text.take() else { return };
        if ct.edit.is_composing() {
            self.canvas_text = Some(ct);
            return;
        }
        if ct.edit.text == ct.original {
            return;
        }
        if ct.runs.is_some() {
            self.save_inline_text(db, ct, None);
            return;
        }
        if !matches!(self.doc.nodes.get(&ct.text), Some(Node::Text(t)) if t.parent_id.as_ref() == Some(&ct.owner) && (t.text == ct.original || t.text == ct.edit.text))
        {
            self.status = Some("Text changed elsewhere. Copy your unsaved text and press Escape to see the saved version.".into());
            self.canvas_text = Some(ct);
            return;
        }
        let mut refused = None;
        if sheet_icons::svg::looks_like_svg(&ct.edit.text) && self.text_target(&ct.owner).is_some_and(|(id, _)| id == ct.text) && !self.doc.is_bound(&ct.owner) {
            match self.text_to_svg(&ct.owner, &ct.edit.text) {
                Ok((id, ops)) => {
                    self.transact(db, Transaction::new("Turn SVG text into an icon", ops));
                    if self.doc.nodes.contains_key(&id) {
                        self.select(Some(id));
                    } else {
                        self.canvas_text = Some(ct);
                    }
                    return;
                }
                Err(e) => refused = Some(e),
            }
        }
        self.set_text(db, &ct.text, ct.edit.text.clone());
        if !matches!(self.doc.nodes.get(&ct.text), Some(Node::Text(t)) if t.text == ct.edit.text) {
            self.canvas_text = Some(ct);
            return;
        }
        // Kept as typed so it can be fixed; said after the save, which clears the status line.
        if let Some(e) = refused {
            self.status = Some(format!("{e} The text was kept as typed."));
        }
    }

    /// The operations replacing text layer `owner` with an icon drawn from `markup`, in the
    /// same parent, order and position; with the new icon's id.
    fn text_to_svg(&self, owner: &str, markup: &str) -> Result<(NodeId, Vec<Operation>), sheet_icons::svg::SvgError> {
        let root = sheet_icons::svg::parse(markup)?;
        let Some(Node::Element(o)) = self.doc.nodes.get(owner) else { return Err(sheet_icons::svg::SvgError::Empty) };
        let px = |k: &str| o.styles.get(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok());
        let at = (o.styles.get("position").map(String::as_str) == Some("absolute")).then(|| (px("left").unwrap_or(0.0), px("top").unwrap_or(0.0)));
        let opts = sheet_icons::Options { parent: o.parent_id.clone(), order: o.order, at, ..Default::default() };
        let nodes = sheet_icons::svg::custom_nodes(&root, &svg_name(&root), &opts);
        let id = nodes.first().map(|n| n.id().to_owned()).unwrap_or_default();
        let mut ops = vec![Operation::NodeDelete { id: owner.to_owned() }];
        ops.extend(nodes.into_iter().map(|node| Operation::NodeInsert { node }));
        Ok((id, ops))
    }

    /// Inserts an icon drawn from SVG `markup`, named `name` (else its `<title>`-less id or
    /// "Icon"), where a library icon would go. False, with the reason in the status line, when
    /// the markup is refused.
    pub fn insert_svg(&mut self, db: &Db, markup: &str, name: &str) -> bool {
        let root = match sheet_icons::svg::parse(markup) {
            Ok(r) => r,
            Err(e) => {
                self.status = Some(e.to_string());
                return false;
            }
        };
        self.insert_svg_root(db, &root, name)
    }

    pub(crate) fn insert_svg_root(&mut self, db: &Db, root: &sheet_icons::svg::SvgElement, name: &str) -> bool {
        let name = if name.trim().is_empty() { svg_name(root) } else { name.trim().to_owned() };
        let mut nodes = sheet_icons::svg::custom_nodes(root, &name, &Default::default());
        if (root.styles.contains_key("width") || root.styles.contains_key("height"))
            && let Some(Node::Element(svg)) = nodes.first_mut()
        {
            svg.styles.clone_from(&root.styles);
            svg.attributes.remove("viewBox");
            for key in ["width", "height", "viewBox"] {
                if let Some(value) = root.attributes.get(key) {
                    svg.attributes.insert(key.into(), value.clone());
                }
            }
        }
        self.insert_icon_nodes(db, &name, nodes)
    }

    /// Places another copy of icon `source` (its svg and every shape under it, with new ids)
    /// where a library icon would go, and selects it.
    pub fn insert_icon_copy(&mut self, db: &Db, source: &str) {
        let Some(Node::Element(root)) = self.doc.nodes.get(source).cloned() else {
            self.status = Some("That icon is no longer in the design. Nothing was inserted.".into());
            return;
        };
        let index = self.doc.index();
        let mut ids = vec![source.to_owned()];
        ids.extend(self.doc.descendants(&index, source));
        let fresh: std::collections::HashMap<String, String> = ids.iter().map(|n| (n.clone(), sheet_model::new_id("element"))).collect();
        let mut nodes = Vec::new();
        for n in &ids {
            let Some(mut node) = self.doc.nodes.get(n).cloned() else { continue };
            match &mut node {
                Node::Element(e) if e.id == source => {
                    e.id = fresh[source].clone();
                }
                Node::Element(e) => {
                    e.parent_id = e.parent_id.as_ref().map(|p| fresh[p].clone());
                    e.id = fresh[&e.id].clone();
                }
                Node::Text(t) => {
                    t.parent_id = t.parent_id.as_ref().map(|p| fresh[p].clone());
                    t.id = fresh[&t.id].clone();
                }
            }
            nodes.push(node);
        }
        let name = root.attributes.get("data-icon-name").cloned().unwrap_or_else(|| "icon".into());
        self.insert_icon_nodes(db, &name, nodes);
    }

    /// Creates the icon the SVG dialog holds, and closes it when that worked.
    pub fn create_svg_icon(&mut self, db: &Db) {
        let Some(d) = &self.svg_draft else { return };
        let (code, name) = (d.code.text.clone(), d.name.text.clone());
        if self.insert_svg(db, &code, &name) {
            self.svg_draft = None;
        }
    }

    fn set_text(&mut self, db: &Db, target: &str, text: String) {
        if matches!(self.doc.nodes.get(target), Some(Node::Text(t)) if t.text == text) {
            return;
        }
        match self.doc.plan_text_edit(target, text) {
            Ok(ops) if ops.is_empty() => {}
            Ok(ops) => self.transact(db, Transaction::new("Edit text", ops)),
            Err(error) => self.status = Some(error),
        }
    }

    pub fn commit_text(&mut self, db: &Db) {
        let Some(id) = self.selected.clone() else { return };
        let Some(edit) = &self.text_edit else { return };
        let text = edit.text.clone();
        let Some((target, _)) = self.text_target(&id) else { return };
        self.set_text(db, &target, text);
    }

    pub fn rename(&mut self, db: &Db) {
        let Some(edit) = self.name_edit.take() else { return };
        let name = edit.text.trim().to_owned();
        if name.is_empty() || name == self.design.name {
            return;
        }
        match db.rename(&self.design.id, &name) {
            Ok(()) => self.update_name(name),
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    pub fn refresh_name(&mut self, db: &Db, changed: &mut bool) -> bool {
        let name = match db.design_name(&self.design.id) {
            Ok(name) => name,
            Err(error) if error.is_busy() => return false,
            Err(error) => {
                let message = say(&error);
                *changed |= self.status.as_ref() != Some(&message);
                self.status = Some(message);
                return matches!(error, sheet_db::DbError::NotFound { .. });
            }
        };
        if self.design.name != name {
            self.update_name(name);
            *changed = true;
        }
        true
    }

    fn update_name(&mut self, name: String) {
        Arc::make_mut(&mut self.doc).name.clone_from(&name);
        self.design.name = name;
    }

    /// The layers panel's rows top to bottom, with their depth, as `layer_row` draws them.
    fn rebuild_layer_rows(&mut self) {
        fn walk(ed: &Editor, id: &NodeId, depth: usize, out: &mut Vec<(NodeId, usize)>) {
            if ed.doc.element(id).and_then(|e| e.styles.get("display")).is_some_and(|d| d == "none")
                && let Some(inst) = bound_instance(&ed.doc, id)
                && let Some(program) = ed.doc.components.get(&inst.component_id).and_then(|c| c.program.as_ref())
                && inst.bindings.get(id).and_then(|target| program.parts.get(target)).is_some_and(|part| part.show.is_some())
            {
                return;
            }
            out.push((id.clone(), depth));
            if ed.collapsed.contains(id) || !ed.layer_has_children(id) {
                return;
            }
            for k in ed.index.children(id) {
                walk(ed, k, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        for root in self.doc.visible_roots(&self.page) {
            if self.page.as_deref() == Some(root.as_str()) {
                for k in self.index.children(&root) {
                    walk(self, k, 0, &mut out);
                }
            } else {
                walk(self, &root, 0, &mut out);
            }
        }
        self.layer_tree = if out.iter().any(|(_, depth)| *depth > 0) {
            LayerTree::Expanded
        } else if out.iter().any(|(id, _)| self.collapsed.contains(id) && self.layer_has_children(id)) {
            LayerTree::Folded
        } else {
            LayerTree::Flat
        };
        if self.rows.as_ref() != &out {
            self.rows = Rc::new(out);
            // Unique across tabs, including a reopen at the same revision.
            static NEXT_ROWS: AtomicU64 = AtomicU64::new(1);
            self.rows_gen = NEXT_ROWS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Moves layer `id` where a drop on the layers panel puts it, keeping a free-positioned
    /// layer where it is on the page.
    pub fn move_layer(&mut self, db: &Db, id: &str, target: Option<(&str, sheet_model::pages::DropZone)>) {
        if !self.can_move(id) {
            return;
        }
        if let Some((t, zone)) = target
            && self.in_instance.contains(t)
            && !(self.slots.contains(t) && matches!(zone, sheet_model::pages::DropZone::Inside))
            && (!self.can_move(t) || matches!(zone, sheet_model::pages::DropZone::Inside))
        {
            self.status = Some("Layers inside a component instance cannot be moved by hand.".into());
            return;
        }
        if let Some((slot, sheet_model::pages::DropZone::Inside)) = target
            && self.slots.contains(slot)
        {
            self.move_to_slot(db, id, slot);
            return;
        }
        let Some((parent, order)) = self.doc.plan_layer_move(id, target, &self.page) else { return };
        let mut ops = vec![Operation::NodeMove { id: id.to_owned(), parent_id: parent.clone(), order }];
        let old_parent = self.doc.nodes.get(id).and_then(Node::parent_id).map(str::to_owned);
        if old_parent != parent
            && let Some(e) = self.doc.element(id)
            && e.styles.get("position").map(String::as_str) == Some("absolute")
            && let Some(&b) = self.layout.by_node.get(id)
        {
            let [x, y, ..] = self.layout.boxes[b].rect;
            let origin = parent.as_ref().filter(|p| self.page.as_ref() != Some(*p)).and_then(|p| self.layout.by_node.get(p)).map(|&i| {
                let r = self.layout.boxes[i].rect;
                [r[0], r[1]]
            });
            let [ox, oy] = origin.unwrap_or([0.0, 0.0]);
            let mut at = BTreeMap::new();
            at.insert("left".into(), Some(fmt_px((x - ox).round())));
            at.insert("top".into(), Some(fmt_px((y - oy).round())));
            let Some(op) = style_operation(&self.doc, id, at) else { return };
            ops.push(op);
        }
        self.transact(db, Transaction::new("Move layer", ops));
    }

    /// Adds an open page after the last one and shows it.
    pub fn add_page(&mut self, db: &Db) {
        let n = self.doc.pages().len() + 1;
        let (w, h) = self.doc.page_box();
        let order = self.doc.ordered_roots().iter().filter_map(|r| self.doc.nodes.get(r)).map(Node::order).fold(0.0, f64::max) + 1024.0;
        let node = sheet_model::frames::page_node(sheet_model::frames::PageSpec { name: &format!("Page {n}"), order, width: w, height: h, background: None, open: true });
        let id = node.id().to_owned();
        let tx = Transaction::new("Add page", vec![Operation::NodeInsert { node }]);
        if let Some(inverse) = self.commit(db, &tx) {
            let remove = crate::guides::PageChange::Remove { page: Some(id.clone()), promoted: None };
            self.push_undo(Step::Edit(inverse, Some(remove)));
            self.set_page(Some(id));
        }
    }

    /// Deletes `page` and its layers, undoably. The last page stays.
    pub fn delete_page(&mut self, db: &Db, page: &PageId) {
        let Some(ops) = self.doc.plan_page_delete(page) else {
            self.status = Some("A design needs at least one page. Add another page before deleting this one.".into());
            return;
        };
        let current = self.page.clone();
        let promoted = if page.is_none() { self.doc.pages().into_iter().nth(1) } else { None };
        let tx = Transaction::new("Delete page", ops);
        let remove = crate::guides::PageChange::Remove {
            page: page.clone(), promoted: promoted.as_ref().and_then(|p| p.id.clone()),
        };
        let Some(inverse) = self.commit_step(db, &tx, Some(remove)) else { return };
        self.push_undo(inverse);
        self.parked_pens.remove(page);
        // Deleting Page 1 reuses its implicit id for the next page.
        if let Some(promoted) = promoted {
            if self.page.is_none() {
                self.restore_pen(&promoted.id);
            } else if let Some(points) = self.parked_pens.remove(&promoted.id) {
                self.parked_pens.insert(None, points);
            }
        }
        if self.page_edit.as_ref().is_some_and(|(editing, _)| editing == page) {
            self.page_edit = None;
        }
        if current != self.page || (current.is_none() && page.is_none()) {
            self.page_cameras.remove(&current);
            self.page_cameras.remove(&None);
            self.fitted = false;
        }
    }

    pub fn rename_page(&mut self, db: &Db) {
        let Some((page, edit)) = self.page_edit.take() else { return };
        let name = edit.text.trim().to_owned();
        let unchanged = self.doc.pages().iter().any(|p| p.id == page && p.name == name);
        if name.is_empty() || unchanged {
            return;
        }
        let op = match &page {
            None => Operation::PageSetName { name: Some(name) },
            Some(id) => {
                let mut attributes = BTreeMap::new();
                attributes.insert(sheet_model::PAGE_ATTRIBUTE.to_owned(), Some(name));
                Operation::NodePatch { id: id.clone(), patch: NodePatch::Element { tag: None, attributes, styles: Default::default() } }
            }
        };
        self.transact(db, Transaction::new("Rename page", vec![op]));
    }

    /// Sets the colour behind this page's frames; an empty field clears it.
    pub fn commit_stage(&mut self, db: &Db) {
        let raw = self.stage_edit.text.trim().to_owned();
        // The field shows hex without its `#`, as the reference does; accept it either way.
        let bare_hex = matches!(raw.len(), 3 | 4 | 6 | 8) && raw.chars().all(|c| c.is_ascii_hexdigit());
        let typed = if bare_hex { format!("#{raw}") } else { raw.clone() };
        let color = if raw.is_empty() {
            None
        } else if let Some(c) = sheet_css::color::parse_color(&typed) {
            // A colour typed without its own alpha keeps the opacity the page had.
            let c = c.resolve(sheet_css::Rgba::BLACK);
            let keep = if c.a >= 0.999 { self.stage_rgba().map_or(1.0, |old| old.a) } else { c.a };
            Some(c.with_alpha(keep).to_hex())
        } else {
            self.set_notice(notice!("“{{0}}” is not a colour. Use a CSS colour such as F4F1EA or #f4f1ea, or leave it empty for none.", raw));
            return;
        };
        if color.as_deref() != self.doc.stage_color(&self.page) {
            self.transact(db, Transaction::new("Page colour", vec![Operation::PageSetStage { page_id: self.page.clone(), color }]));
        }
        self.sync_stage_fields();
    }

    /// Adds a frame from the frame tool, beside what is on the page.
    pub fn add_frame(&mut self, db: &Db, w: f32, h: f32, name: &str) {
        if let Some(id) = self.insert_frame(db, w.into(), h.into(), name, None, None) {
            self.select(Some(id));
        }
    }

    pub fn add_preset_frame(&mut self, db: &Db, preset: FramePreset, devices: bool) {
        let device = if devices { preset.mockup() } else { None };
        if self.canvas_text.is_some() || !self.pen.is_empty() {
            if let Err(message) = self.check_preset(preset, device) {
                self.status = Some(message);
                return;
            }
            self.commit_canvas_text(db);
            if self.canvas_text.is_some() { return; }
            self.finish_pen(db, false);
            if !self.pen.is_empty() { return; }
        }
        if let Some(id) = self.insert_frame(db, preset.width, preset.height, preset.name, Some(preset), device) {
            self.tool = Tool::Select;
            self.select_media(id);
        }
    }

    /// Validate both inserts before finishing a draft. The path can consume
    /// the last slot on a page or the last two nodes even on an open canvas.
    /// Real saves stay separate so Undo removes just the frame.
    fn check_preset(&self, preset: FramePreset, device: Option<DeviceFrame>) -> Result<(), String> {
        let preview = if self.pen.len() >= 2 {
            let (_, path) = self.pen_transaction(false);
            self.doc.apply(&path).map_err(|e| e.to_string())?.document
        } else {
            (*self.doc).clone()
        };
        let (_, frame) = self.frame_transaction(&preview, preset.width, preset.height, preset.name, Some(preset), device)?;
        preview.apply_owned(&frame).map(|_| ()).map_err(|e| e.to_string())
    }

    fn insert_frame(&mut self, db: &Db, width: f64, height: f64, name: &str, preset: Option<FramePreset>, device: Option<DeviceFrame>) -> Option<NodeId> {
        // Recompute the position from the live layout after a successful draft save.
        let (id, tx) = match self.frame_transaction(&self.doc, width, height, name, preset, device) {
            Ok(frame) => frame,
            Err(message) => { self.status = Some(message); return None; }
        };
        self.transact(db, tx);
        self.doc.nodes.contains_key(&id).then_some(id)
    }

    fn frame_transaction(&self, doc: &Document, width: f64, height: f64, name: &str, preset: Option<FramePreset>, device: Option<DeviceFrame>) -> Result<(NodeId, Transaction), String> {
        use sheet_model::frames::{FrameSpec, frame_node_from_preset};
        let [side, upper, lower] = device.map_or([0.; 3], |d| d.outsets(width, height));
        let (left, top) = if let Some(page) = self.page.as_deref().filter(|_| doc.is_bounded_page(&self.page)) {
            let (x, y) = doc.bounded_frame_spot(page, width + 2. * side, height + upper + lower, None, None)?;
            (x + side, y + upper)
        } else {
            let gap = if device.is_some() { sheet_model::frames::FRAME_GAP } else { 80. };
            match self.page_artwork() {
                Some(([x, y, w, _], _)) => (f64::from(x + w) + gap + side, f64::from(y) + upper),
                None => sheet_model::frames::FIRST_FRAME_ORIGIN,
            }
        };
        let spec = FrameSpec { parent: self.page.clone(), order: doc.next_order(self.page.as_deref()), name, width, height, left, top };
        let node = frame_node_from_preset(spec, preset, device);
        let id = node.id().to_owned();
        Ok((id, Transaction::new("Add frame", vec![Operation::NodeInsert { node }])))
    }

    /// Where a layer drawn at page point `p` goes: the topmost free-positioned frame on the
    /// page under it, with its box's origin (its children are placed from there), else the
    /// page itself.
    pub(crate) fn draw_parent(&self, p: [f32; 2]) -> (Option<NodeId>, [f32; 2]) {
        if let Some(slot) = self.slot_at(p, &HashSet::new())
            && let Some([x, y, ..]) = self.slot_rect(&slot)
        {
            return (Some(slot), [x, y]);
        }
        let roots: Vec<NodeId> = match &self.page {
            Some(pg) => self.index.children(pg).to_vec(),
            None => self.doc.visible_roots(&None),
        };
        for id in roots.iter().rev() {
            let Some(Node::Element(e)) = self.doc.nodes.get(id) else { continue };
            if e.namespace != sheet_model::Namespace::Html || matches!(e.tag.as_str(), "img" | "input" | "textarea" | "video" | "canvas") || self.movable(id).is_none() {
                continue;
            }
            let Some(&i) = self.layout.by_node.get(id) else { continue };
            let [x, y, w, h] = self.layout.boxes[i].rect;
            if p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h {
                return (Some(id.clone()), [x, y]);
            }
        }
        let origin = self.page.as_ref().and_then(|pg| self.layout.by_node.get(pg)).map(|&i| [self.layout.boxes[i].rect[0], self.layout.boxes[i].rect[1]]).unwrap_or([0.0, 0.0]);
        (self.page.clone(), origin)
    }

    /// Inserts `d` free-positioned under whatever frame holds its top-left corner, selects it
    /// and returns its id.
    fn insert_drawn(&mut self, db: &Db, d: Drawn<'_>) -> Option<NodeId> {
        let (id, tx) = self.drawn_transaction(d);
        self.save_drawing(db, id, tx)
    }

    fn save_drawing(&mut self, db: &Db, id: NodeId, tx: Transaction) -> Option<NodeId> {
        self.transact(db, tx);
        if !self.doc.nodes.contains_key(&id) { return None; }
        self.select(Some(id.clone()));
        Some(id)
    }

    fn drawn_transaction(&self, d: Drawn<'_>) -> (NodeId, Transaction) {
        let Drawn { rect, size, name, namespace, tag, extra, attributes, children, label } = d;
        let (parent, origin) = self.draw_parent([rect[0], rect[1]]);
        let id = sheet_model::new_id("element");
        let mut styles = if parent.as_ref().is_some_and(|id| self.slots.contains(id)) {
            sheet_model::Props::new()
        } else {
            sheet_model::Props::from([
                ("position".into(), "absolute".to_owned()),
                ("left".into(), fmt_px((rect[0] - origin[0]).round())),
                ("top".into(), fmt_px((rect[1] - origin[1]).round())),
            ])
        };
        if size {
            styles.insert("width".into(), fmt_px(rect[2].round().max(MIN_SIZE)));
            styles.insert("height".into(), fmt_px(rect[3].round().max(MIN_SIZE)));
        }
        styles.extend(extra.iter().map(|(k, v)| ((*k).into(), v.clone())));
        let mut attributes = attributes;
        attributes.insert(sheet_model::NAME_ATTRIBUTE.into(), name.to_owned());
        let node = Node::Element(sheet_model::ElementNode { id: id.clone(), parent_id: parent.clone(), order: self.doc.next_order(parent.as_deref()), namespace, tag: tag.into(), attributes, styles });
        let mut ops = vec![Operation::NodeInsert { node }];
        ops.extend(children.into_iter().map(|mut c| {
            if let Node::Element(e) = &mut c {
                e.parent_id = Some(id.clone());
            }
            if let Node::Text(t) = &mut c {
                t.parent_id = Some(id.clone());
            }
            Operation::NodeInsert { node: c }
        }));
        (id, Transaction::new(label, ops))
    }

    /// The rectangle tool: a grey box over `rect` in page points; a click (a box under 2
    /// points) makes a 100 × 100 one there. The tool goes back to Select.
    pub fn add_rect(&mut self, db: &Db, rect: [f32; 4]) {
        let rect = if rect[2] < 2.0 && rect[3] < 2.0 { [rect[0], rect[1], 100.0, 100.0] } else { rect };
        self.insert_drawn(db, Drawn::html(rect, "Rectangle", &[("background", "#d9d9d9".to_owned())], "Add rectangle"));
        self.tool = Tool::Select;
    }

    /// The text tool: a text layer at `at` (page points), open for typing with its
    /// placeholder selected so the first key replaces it.
    pub fn add_text(&mut self, db: &Db, at: [f32; 2]) -> bool {
        self.tool = Tool::Select;
        let Some(id) = self.insert_text_layer(db, at, None) else { return false };
        if !self.begin_canvas_text(&id) {
            return false;
        }
        if let Some(ct) = &mut self.canvas_text {
            let n = ct.edit.text.len();
            ct.edit.set_selection(0, n);
        }
        true
    }

    /// Drops plain text at `at` (page points), or imports markup using the paste target.
    pub fn drop_text(&mut self, db: &Db, at: [f32; 2], text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.commit_canvas_text(db);
        if crate::code_clipboard::looks_like_html(text) {
            self.paste_html(db, text.trim());
        } else {
            self.insert_text_layer(db, at, Some(text));
        }
    }

    fn insert_text_layer(&mut self, db: &Db, at: [f32; 2], content: Option<&str>) -> Option<NodeId> {
        let text = Node::Text(sheet_model::TextNode {
            id: sheet_model::new_id("text"),
            parent_id: None,
            order: 0.0,
            text: content.unwrap_or("Text").to_owned(),
        });
        let mut styles = vec![("font-size", "16px".to_owned()), ("color", "#1c1c1c".to_owned()), ("line-height", "1.4".to_owned())];
        if content.is_some() {
            styles.push(("white-space", "pre-wrap".to_owned()));
        }
        let drawn = Drawn {
            size: false,
            children: vec![text],
            ..Drawn::html([at[0], at[1], 0.0, 0.0], "Text", &styles, "Add text")
        };
        self.insert_drawn(db, drawn)
    }

    /// The pen tool's press at `p` (page points): closes the path on its first point, else adds
    /// a point. `screen_tolerance` is how near (in page points) counts as on the first point.
    pub fn pen_press(&mut self, db: &Db, p: [f32; 2], tolerance: f32) {
        if self.pen.len() > 2
            && let Some(first) = self.pen.first()
            && (first.at[0] - p[0]).hypot(first.at[1] - p[1]) <= tolerance
        {
            self.finish_pen(db, true);
            return;
        }
        self.pen.push(crate::props::PenPoint { at: p, out: None });
    }

    /// The pen tool's drag from the last point: pulls out its handle, bending the curve.
    pub fn pen_bend(&mut self, to: [f32; 2]) {
        if let Some(last) = self.pen.last_mut() {
            let far = (last.at[0] - to[0]).hypot(last.at[1] - to[1]) > 1.0;
            last.out = far.then_some(to);
        }
    }

    /// Turns the pen path into an SVG layer (a stroke, filled when `closed`), or drops it when
    /// it has fewer than two points. The tool stays on the pen for the next path.
    pub fn finish_pen(&mut self, db: &Db, closed: bool) {
        if self.pen.len() >= 2 {
            let (id, tx) = self.pen_transaction(closed);
            if self.save_drawing(db, id, tx).is_none() { return; }
        }
        self.pen.clear();
        self.pen_hover = None;
    }

    fn pen_transaction(&self, closed: bool) -> (NodeId, Transaction) {
        let points = &self.pen;
        // The stroke is centred on the path: room for half of it on every side.
        const STROKE: f32 = 2.0;
        let [x, y, w, h] = crate::props::pen_bounds(points);
        let (x, y, w, h) = (x - STROKE, y - STROKE, w + 2.0 * STROKE, h + 2.0 * STROKE);
        let d = crate::props::pen_d(points, [x, y], closed);
        let attributes = sheet_model::Props::from([("viewBox".into(), format!("0 0 {} {}", w.round(), h.round())), ("fill".into(), "none".to_owned())]);
        let path = Node::Element(sheet_model::ElementNode {
            id: sheet_model::new_id("element"),
            parent_id: None,
            order: 0.0,
            namespace: sheet_model::Namespace::Svg,
            tag: "path".into(),
            attributes: sheet_model::Props::from([
                ("d".into(), d),
                ("fill".into(), if closed { "#d9d9d9".to_owned() } else { "none".to_owned() }),
                ("stroke".into(), "#1c1c1c".to_owned()),
                ("stroke-width".into(), format!("{STROKE}")),
                ("stroke-linecap".into(), "round".to_owned()),
                ("stroke-linejoin".into(), "round".to_owned()),
            ]),
            styles: Default::default(),
        });
        let extra = [("overflow", "visible".to_owned())];
        let drawn = Drawn {
            namespace: sheet_model::Namespace::Svg,
            tag: "svg",
            attributes,
            children: vec![path],
            ..Drawn::html([x, y, w, h], if closed { "Shape" } else { "Path" }, &extra, "Draw path")
        };
        self.drawn_transaction(drawn)
    }

    /// The inspector target's box and its parent's, when it is free-positioned inside a parent
    /// that has a box (so the align buttons have somewhere to align it).
    pub fn align_boxes(&self) -> Option<([f32; 4], [f32; 4])> {
        let id = self.style_target()?;
        self.movable(&id)?;
        let parent = self.doc.nodes.get(&id)?.parent_id()?;
        let own = self.layout.boxes[*self.layout.by_node.get(&id)?].rect;
        let outer = self.layout.boxes[*self.layout.by_node.get(parent)?].rect;
        Some((own, outer))
    }

    /// Puts the free-positioned target at the start, middle or end (`at` 0, 0.5 or 1) of its
    /// parent's box along one axis.
    pub fn align_in_parent(&mut self, db: &Db, horizontal: bool, at: f32) {
        let Some((own, outer)) = self.align_boxes() else { return };
        let (k, size) = if horizontal { (2, "left") } else { (3, "top") };
        let value = ((outer[k] - own[k]) * at).round();
        self.set_style(db, size, Some(fmt_px(value)));
    }

    /// Switches tool, finishing a pen path left open.
    pub fn set_tool(&mut self, db: &Db, tool: Tool) {
        self.leave_live_canvas();
        if tool != Tool::Select && matches!(self.gesture, Gesture::Selecting { .. }) {
            self.gesture = Gesture::Idle;
        }
        if self.tool == Tool::Pen && tool != Tool::Pen {
            self.finish_pen(db, false);
            if !self.pen.is_empty() { return; }
        }
        self.tool = tool;
    }

    /// Where something new that is not a frame goes: inside the selected box, centred, when it
    /// can hold children; otherwise top level beside what is there. Free-positioned either way.
    pub fn place_insert(&self, w: f64, h: f64) -> (Option<NodeId>, f64, f64) {
        if let Some(id) = &self.selected
            && let Some(Node::Element(e)) = self.doc.nodes.get(id)
            && e.namespace == sheet_model::Namespace::Html
            && (!self.in_instance.contains(id) || self.slots.contains(id))
            && !matches!(e.tag.as_str(), "img" | "input" | "textarea" | "video" | "canvas")
        {
            let size = |k: &str| e.styles.get(k).and_then(|v| v.trim().strip_suffix("px")).and_then(|v| v.parse::<f64>().ok());
            let x = size("width").map(|fw| ((fw - w) / 2.0).round().max(0.0)).unwrap_or(24.0);
            let y = size("height").map(|fh| ((fh - h) / 2.0).round().max(0.0)).unwrap_or(24.0);
            return (Some(id.clone()), x, y);
        }
        let (x, y) = self.doc.free_frame_spot(self.page.as_deref());
        (self.page.clone(), x, y)
    }

    /// Redraws the selected library icon in `variant`.
    pub fn set_icon_variant(&mut self, db: &Db, variant: sheet_icons::Variant) {
        let Some(id) = self.selected.clone() else { return };
        match sheet_icons::variant_operations(&self.doc, &id, variant) {
            Ok(ops) if ops.is_empty() => {}
            Ok(ops) => self.transact(db, Transaction::new("Change icon style", ops)),
            Err(error) => self.status = Some(error),
        }
    }

    pub fn insert_icon(&mut self, db: &Db, library: sheet_icons::Library, name: &str) {
        let variant = if library.has(self.icon_variant) { self.icon_variant } else { Default::default() };
        let Some(nodes) = sheet_icons::nodes(library, name, &sheet_icons::Options { variant, ..Default::default() }) else {
            self.status = Some(format!("The {} icon \"{name}\" could not be found. Nothing was inserted.", library.id()));
            return;
        };
        if self.insert_icon_nodes(db, name, nodes) {
            self.set_left(LeftTab::Layers);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(super) fn editor() -> (Db, Editor) {
        let Ok(db) = Db::in_memory() else { panic!("db") };
        let Ok(d) = db.create("Test") else { panic!("create") };
        let Ok(rec) = db.get(&d.id) else { panic!("get") };
        let ed = Editor::open(rec.summary, rec.document, sheet_shaders::Player::spawn(), sheet_render::Images::default());
        (db, ed)
    }

    #[test]
    fn agent_edits_survive_text_blur_undo_redo_and_late_writes() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 220.0, 180.0, "Poster");
        let frame = ed.selected.clone().expect("frame");
        ed.transact(&db, Transaction::new("Headline", vec![Operation::NodeInsert {
            node: Node::Text(sheet_model::TextNode { id: "title".into(), parent_id: Some(frame), order: 1.0, text: "Spring".into() }),
        }]));
        let agent = |ed: &Editor, value: &str| {
            let tx = Transaction::new("Agent edit", vec![Operation::NodePatch {
                id: "title".into(), patch: NodePatch::Text { text: value.into() },
            }]);
            assert!(matches!(db.apply(&ed.design.id, ed.revision(), &tx, "agent"), Ok(sheet_db::Applied::Applied { .. })));
        };
        let saved = |ed: &Editor| match db.get(&ed.design.id).expect("read").document.nodes.get("title").expect("headline") {
            Node::Text(t) => t.text.clone(),
            _ => panic!("expected a title"),
        };
        assert!(ed.begin_canvas_text("title"));
        ed.canvas_text.as_mut().expect("edit").edit = TextEdit::new("Fall");
        agent(&ed, "Summer");
        ed.reload(&db);
        ed.commit_canvas_text(&db);
        assert_eq!(saved(&ed), "Summer");
        assert_eq!(ed.canvas_text.take().expect("local draft").edit.text, "Fall");
        ed.set_text(&db, "title", "Autumn".into());
        agent(&ed, "Winter");
        ed.reload(&db);
        ed.undo(&db);
        assert_eq!(saved(&ed), "Autumn", "the newest edit is the agent's");
        ed.undo(&db);
        assert_eq!(saved(&ed), "Summer");
        agent(&ed, "Closed");
        // No poll between the agent write and the local Redo.
        ed.redo(&db);
        assert_eq!(saved(&ed), "Closed");
        ed.redo(&db);
        assert_eq!(saved(&ed), "Closed");
        ed.set_text(&db, "title", "Open".into());
        let tx = Transaction::new("Agent page name", vec![Operation::PageSetName { name: Some("Times".into()) }]);
        db.apply(&ed.design.id, ed.revision(), &tx, "agent").expect("other field");
        ed.reload(&db);
        ed.undo(&db);
        assert_eq!((saved(&ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Open", None));
        ed.undo(&db);
        assert_eq!(saved(&ed), "Closed");
    }

    /// A frame laid out as a flex column holding three 50px boxes, `a`, `b`, `c`.
    fn flow_frame(db: &Db, ed: &mut Editor) -> NodeId {
        ed.add_frame(db, 400.0, 400.0, "Flow");
        let frame = ed.selected.clone().unwrap_or_default();
        let mut styles = BTreeMap::new();
        styles.insert("display".into(), Some("flex".to_owned()));
        styles.insert("flex-direction".into(), Some("column".to_owned()));
        ed.patch_styles(db, &frame, styles, "Flow");
        let kid = |id: &str, order: f64| {
            Operation::NodeInsert {
                node: Node::Element(sheet_model::ElementNode {
                    id: id.into(),
                    parent_id: Some(frame.clone()),
                    order,
                    namespace: sheet_model::Namespace::Html,
                    tag: "div".into(),
                    attributes: Default::default(),
                    styles: [("height".into(), "50px".to_owned()), ("width".into(), "100px".to_owned())].into_iter().collect(),
                }),
            }
        };
        ed.transact(db, Transaction::new("Kids", vec![kid("a", 1.0), kid("b", 2.0), kid("c", 3.0)]));
        frame
    }

    #[test]
    fn flow_layers_reorder_where_they_are_dropped() {
        let (db, mut ed) = editor();
        let frame = flow_frame(&db, &mut ed);
        assert_eq!(ed.index.children(&frame), ["a", "b", "c"]);
        assert!(ed.movable("a").is_none(), "a flow box is not free-positioned");
        let c = ed.layout.boxes[ed.layout.by_node["c"]].rect;
        // Below the middle of `c`: after it.
        let drop = ed.plan_flow_drop("a", [c[0] + 10.0, c[1] + c[3] - 5.0]);
        let Some(drop) = drop else { panic!("a slot below c") };
        assert_eq!(drop.parent.as_deref(), Some(frame.as_str()));
        ed.commit_flow_drop(&db, "a", drop);
        assert_eq!(ed.index.children(&frame), ["b", "c", "a"]);
        // Where it already is: nothing to do.
        let a = ed.layout.boxes[ed.layout.by_node["a"]].rect;
        assert!(ed.plan_flow_drop("a", [a[0] + 10.0, a[1] + a[3] - 5.0]).is_none());
        ed.undo(&db);
        assert_eq!(ed.index.children(&frame), ["a", "b", "c"], "one undo puts it back");

        // ⌥-drag takes it out of the flow, where it was dropped, from the frame's corner.
        let b = ed.layout.boxes[ed.layout.by_node["b"]].rect;
        let f = ed.layout.boxes[ed.layout.by_node[&frame]].rect;
        ed.commit_free_drop(&db, "b", [30.0, 40.0]);
        assert_eq!(style(&ed, "b", "position").as_deref(), Some("absolute"));
        assert_eq!(style(&ed, "b", "left"), Some(fmt_px((b[0] + 30.0 - f[0]).round())));
        assert_eq!(style(&ed, "b", "top"), Some(fmt_px((b[1] + 40.0 - f[1]).round())));
        assert!(ed.movable("b").is_some(), "now it drags freely");
        // Its margins and the frame's border stay out of its place, as CSS adds them to it.
        ed.select(Some(frame.clone()));
        ed.set_style(&db, "border", Some("6px solid #000".into()));
        ed.select(Some("c".into()));
        ed.set_style(&db, "margin", Some("7px 11px 13px 17px".into()));
        let before = ed.layout.boxes[ed.layout.by_node["c"]].rect;
        ed.commit_free_drop(&db, "c", [30.0, 40.0]);
        assert_eq!(ed.layout.boxes[ed.layout.by_node["c"]].rect, [before[0] + 30.0, before[1] + 40.0, before[2], before[3]]);
    }

    /// A frame on the page has no layer around it, so its place is read from the page.
    #[test]
    fn a_frame_placed_by_percentages_or_math_drags_from_where_it_is() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200.0, 120.0, "Card");
        let id = ed.selected.clone().expect("frame");
        for (left, top) in [("min(10%, 90px)", "max(5%, 30px)"), ("10%", "calc(5% + 12px)"), ("40px", "30px")] {
            ed.set_style(&db, "left", Some(left.into()));
            ed.set_style(&db, "top", Some(top.into()));
            let [x, y, ..] = ed.layout.boxes[ed.layout.by_node[&id]].rect;
            assert!(x > 0.0 && y > 0.0, "{left} {top}: {x},{y}");
            assert_eq!(ed.movable(&id), Some((x.round(), y.round())), "{left} {top}");
        }
    }

    /// Layout puts a margin beside the inset, so an inset read from where a layer is laid out
    /// must not have it in it as well.
    #[test]
    fn a_nudge_moves_a_layer_with_margins_by_one_point() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200.0, 120.0, "Card");
        let card = ed.selected.clone().expect("frame");
        let at = |ed: &Editor, id: &str| ed.layout.boxes[ed.layout.by_node[id]].rect;
        let restyle = |ed: &mut Editor, id: &str, styles: &str| {
            let old: Vec<_> = ed.doc.element(id).expect("layer").styles.keys().map(|key| (key.to_string(), None)).collect();
            let new = styles.split(';').filter_map(|s| s.split_once(':')).map(|(key, value)| (key.to_owned(), Some(value.to_owned())));
            ed.patch_styles(&db, id, old.into_iter().chain(new).collect(), "Styles");
        };
        let nudged = |ed: &mut Editor, id: &str, styles: &str| {
            restyle(ed, id, styles);
            ed.select(Some(id.to_owned()));
            let before = at(ed, id);
            ed.nudge(&db, 1.0, 0.0);
            ed.nudge(&db, 0.0, 1.0);
            (before, at(ed, id))
        };
        let moved = |[x, y, w, h]: [f32; 4]| [x + 1.0, y + 1.0, w, h];

        let on_page = "position:absolute;width:200px;height:120px";
        let (before, after) = nudged(&mut ed, &card, &format!("{on_page};left:min(100%, 40px);margin-left:10px;top:max(1px, 30px - 0%);margin-top:-7px"));
        assert_eq!((before, after), ([50.0, 23.0, 200.0, 120.0], [51.0, 24.0, 200.0, 120.0]));
        for styles in [
            "left:min(100%, 40px);top:min(100%, 40px);margin:min(2%, 90px)",
            "left:min(100%, 40.4px);top:min(100%, 40.4px);margin:10.4px",
            "left:5%;top:5%;margin:calc(3px + 1%)",
            "left:40px;top:30px;margin:10px",
        ] {
            let (before, after) = nudged(&mut ed, &card, &format!("{on_page};{styles}"));
            assert_eq!(after, moved(before), "{styles}");
        }

        // In a frame the other sides count too, and all of them start inside its border.
        for border in ["", ";border:6px solid #000", ";border-width:3px 9px 1px 5px;border-style:solid"] {
            restyle(&mut ed, &card, &format!("position:absolute;left:40px;top:40px;width:300px;height:200px{border}"));
            if !ed.doc.nodes.contains_key("pinned") {
                let kid = sheet_model::ElementNode {
                    id: "pinned".into(), parent_id: Some(card.clone()), order: 1.0, namespace: sheet_model::Namespace::Html, tag: "div".into(),
                    attributes: Default::default(), styles: Default::default(),
                };
                ed.transact(&db, Transaction::new("Kid", vec![Operation::NodeInsert { node: Node::Element(kid) }]));
            }
            for styles in [
                "width:50px;height:40px;right:20px;bottom:10px",
                "width:50px;height:40px;right:20px;bottom:10px;margin:7px 11px 13px 17px",
                "width:50px;height:40px;right:min(20px, 90%);bottom:min(10px, 90%);margin:4%",
                "left:20px;right:30px;top:10px;bottom:12px;margin:7px 11px 13px 17px",
                "width:50px;height:40px;left:calc(50% + 3px);top:calc(50% - 9px);margin:7px 11px",
                "width:20%;height:20%;left:10%;top:10%;margin:6px",
                "width:50px;height:40px;left:min(20%, 90px);top:min(20%, 90px);margin:6px",
                "width:50px;height:40px;margin:7px 11px",
            ] {
                let (before, after) = nudged(&mut ed, "pinned", &format!("position:absolute;{styles}"));
                assert_eq!(after, moved(before), "{styles}{border}");
            }
        }
    }

    #[test]
    fn pinning_a_layer_with_margins_leaves_it_where_it_is() {
        use crate::constraints::{Axis, Pin};
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<main style='position:absolute;left:60px;top:40px;width:400px;height:300px;box-sizing:border-box;border:5px solid #000'><div style='position:absolute;left:30px;top:20px;width:50px;height:40px;margin:7px 11px 13px 17px'></div></main>"));
        let kid = ed.index.children(ed.selected.as_deref().expect("frame"))[0].clone();
        ed.select(Some(kid.clone()));
        let at = |ed: &Editor| ed.layout.boxes[ed.layout.by_node[&kid]].rect;
        let before = at(&ed);
        assert_eq!(before, [112.0, 72.0, 50.0, 40.0]);
        for pin in Pin::ALL.into_iter().chain([Pin::Start]) {
            for axis in [Axis::X, Axis::Y] {
                ed.set_constraint(&db, axis, pin);
                assert_eq!(ed.constraint(axis), Some(pin));
                assert_eq!(at(&ed), before, "{pin:?} {axis:?}: {:?}", ed.doc.element(&kid).map(|e| &e.styles));
            }
        }
    }

    #[test]
    fn nudge_fractional_margin_and_free_drop_basis_shift_stay_exact() {
        let (db, mut ed) = editor();
        // S4a: 250px frame with left:min(100%,40px);margin-left:5% (52.5 -> rounded 53).
        // A one-point nudge must land at 54, not 55.
        assert!(ed.paste_html(&db, "<main style='position:absolute;left:0;top:0;width:250px;height:200px'><div style='position:absolute;left:min(100%,40px);top:0;width:50px;height:40px;margin-left:5%'></div></main>"));
        let kid = ed.index.children(ed.selected.as_deref().expect("frame"))[0].clone();
        ed.select(Some(kid.clone()));
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 53.0);
        ed.nudge(&db, 1.0, 0.0);
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 54.0);

        // S4b: Alt-drag of a flow child in a 200px content-box flex frame with 20px padding
        // shifts margin-left:min(10%,30px) from 20px (flow) to 24px (absolute padding box).
        // Dragging 30px from x=40 must land at 70, not 74.
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<main style='position:absolute;left:0;top:0;display:flex;width:200px;height:200px;padding:20px;box-sizing:content-box'><div style='width:50px;height:40px;margin-left:min(10%,30px)'></div></main>"));
        let kid = ed.index.children(ed.selected.as_deref().expect("frame"))[0].clone();
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 40.0);
        ed.commit_free_drop(&db, &kid, [30.0, 0.0]);
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 70.0);

        // S4c: End-pinned fractional inset + fractional margin (244px frame, 51px child,
        // right:min(10%,30px);margin-left:min(10%,30px)). One-point nudge must land at 170, not 169.
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<main style='position:absolute;left:0;top:0;width:244px;height:200px'><div style='position:absolute;right:min(10%,30px);top:0;width:51px;height:40px;margin-left:min(10%,30px)'></div></main>"));
        let kid = ed.index.children(ed.selected.as_deref().expect("frame"))[0].clone();
        ed.select(Some(kid.clone()));
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 169.0);
        ed.nudge(&db, 1.0, 0.0);
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 170.0);

        // S4d: Centered flex child with fractional margin-left:min(10%,30px) in 244px frame
        // (108.7 -> 109). Alt-dragging 30px must land at 139, not 138.
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<main style='position:absolute;left:0;top:0;display:flex;justify-content:center;width:244px;height:200px'><div style='width:51px;height:40px;margin-left:min(10%,30px)'></div></main>"));
        let kid = ed.index.children(ed.selected.as_deref().expect("frame"))[0].clone();
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 109.0);
        ed.commit_free_drop(&db, &kid, [30.0, 0.0]);
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&kid]].rect[0], 139.0);
    }

    #[test]
    fn a_dimension_variable_previews_without_a_write_and_undoes_in_one_step() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200.0, 120.0, "Card");
        ed.set_variable(&db, "radius", "18px");
        ed.set_style(&db, "border-radius", Some("var(--radius)".into()));
        let rev = ed.revision();
        ed.preview_variable("radius", "24px".into());
        assert_eq!(ed.doc.variables().get("radius").map(String::as_str), Some("24px"));
        assert_eq!(ed.revision(), rev);
        ed.finish_variable_preview(&db, true);
        assert_eq!(ed.doc.variables().get("radius").map(String::as_str), Some("18px"));
        ed.preview_variable("radius", "30px".into());
        ed.finish_variable_preview(&db, false);
        assert_eq!(ed.revision(), rev + 1);
        ed.undo(&db);
        assert_eq!(ed.doc.variables().get("radius").map(String::as_str), Some("18px"));
    }

    #[test]
    fn converting_and_detaching_a_frame_are_each_one_undo_step() {
        let (db, mut ed) = editor();
        let frame = flow_frame(&db, &mut ed);
        ed.select(Some(frame.clone()));
        let revision = ed.revision();
        let at = ed.layout.boxes[ed.layout.by_node[&frame]].rect;
        ed.define_component(&db);
        let inst_root = ed.selected.clone().expect("new instance");
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.doc.roots, [inst_root.clone()]);
        assert_eq!(ed.layout.boxes[ed.layout.by_node[&inst_root]].rect, at);
        assert!(ed.in_instance.contains(&inst_root) && ed.doc.instances.len() == 1);
        let inner = ed.index.children(&inst_root).first().cloned().unwrap_or_default();
        assert!(ed.plan_flow_drop(&inner, [0.0, 0.0]).is_none() || ed.doc.bound_index().contains_key(&inner), "bound layers stay put");
        ed.select(Some(inner));
        ed.detach_instance(&db);
        assert!(ed.doc.instances.is_empty(), "{:?}", ed.status);
        assert_eq!(ed.doc.components.len(), 1, "the component stays");
        let root = ed.selected.clone().unwrap_or_default();
        assert!(!ed.in_instance.contains(&root));
        assert_eq!(ed.index.children(&root).len(), 3, "its three boxes came along");
        let first = ed.index.children(&root)[0].clone();
        let last = ed.layout.boxes[ed.layout.by_node[&ed.index.children(&root)[2]]].rect;
        assert!(ed.plan_flow_drop(&first, [last[0] + 5.0, last[1] + last[3] - 2.0]).is_some(), "and they reorder now");
        ed.undo(&db);
        assert_eq!(ed.doc.instances.len(), 1, "one undo makes it an instance again");
        ed.undo(&db);
        assert_eq!(ed.doc.roots, [frame]);
        assert!(ed.doc.components.is_empty() && ed.doc.instances.is_empty());
    }

    #[test]
    fn overview_folds_only_large_pages_and_respects_explicit_expand_all() {
        let (db, mut ed) = editor();
        let group = "<section><div><span>Title</span></div></section>";
        assert!(ed.paste_html(&db, &group.repeat(12)));
        ed.add_page(&db);
        let second = ed.page.clone();
        assert!(ed.paste_html(&db, group));
        ed.select(None);
        let revision = ed.revision();
        ed.load_collapsed(&db);
        assert_eq!(ed.rows.len(), 3);
        assert_eq!(ed.collapsed.len(), 12);
        ed.fold_page_layers(&db, true);
        assert_eq!(ed.rows.len(), 1);
        ed.set_page(None);
        assert_eq!(ed.rows.len(), 12);
        ed.fold_page_layers(&db, false);
        assert_eq!(ed.rows.len(), 36);
        ed.set_page(second);
        assert_eq!(ed.rows.len(), 1);
        ed.fold_page_layers(&db, false);
        assert_eq!(ed.rows.len(), 3);
        assert!(ed.finish_saves(&db).is_none());
        assert_eq!(db.saved_collapsed_layers(&ed.design.id).expect("folds"), Some(vec![]));
        ed.load_collapsed(&db);
        ed.set_page(None);
        assert_eq!(ed.rows.len(), 36);
        assert_eq!(ed.revision(), revision);
        ed.undo(&db);
        assert_eq!(ed.doc.pages().len(), 2);
        ed.set_page(ed.doc.pages()[1].id.clone());
        assert!(ed.rows.is_empty());
    }

    #[test]
    fn reopening_restores_the_camera_and_folded_layers() {
        let (db, mut ed) = editor();
        ed.viewport = [0.0, 0.0, 800.0, 600.0];
        ed.add_frame(&db, 200.0, 100.0, "Card");
        let frame = ed.selected.clone().expect("frame");
        ed.toggle_collapsed(&db, &frame, false);
        ed.fit();
        ed.set_camera([120.0, -40.0], 2.0);
        ed.save_cameras(&db);
        let Ok(rec) = db.get(&ed.design.id) else { panic!("get") };
        let mut again = Editor::open(rec.summary, rec.document, sheet_shaders::Player::spawn(), sheet_render::Images::default());
        again.viewport = [0.0, 0.0, 800.0, 600.0];
        again.load_collapsed(&db);
        again.load_cameras(&db);
        again.fit_or_restore();
        assert!(again.collapsed.contains(&frame));
        assert_eq!((again.pan, again.zoom), ([120.0, -40.0], 2.0), "{:?}", again.status);
        assert!(again.fitted);
    }

    #[test]
    fn copy_paste_duplicate_group_and_restack() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 120.0, 80.0, "A");
        let a = ed.selected.clone().unwrap_or_default();
        ed.add_frame(&db, 120.0, 80.0, "B");
        let b = ed.selected.clone().unwrap_or_default();
        ed.select(Some(a.clone()));
        let clip = ed.copy_selection();
        assert_eq!(clip.len(), 1);
        ed.paste(&db, &clip);
        assert_eq!(ed.doc.roots.len(), 3);
        let pasted = ed.selected.clone().unwrap_or_default();
        let left = |ed: &Editor, id: &str| ed.doc.element(id).and_then(|e| e.styles.get("left")).cloned();
        assert_ne!(left(&ed, &pasted), left(&ed, &a), "a paste is nudged");
        ed.duplicate(&db);
        assert_eq!(ed.doc.roots.len(), 4);

        ed.select(Some(b.clone()));
        let before = left(&ed, &b);
        ed.group(&db);
        let g = ed.selected.clone().unwrap_or_default();
        assert_eq!(ed.doc.nodes.get(&b).and_then(|n| n.parent_id().map(str::to_owned)), Some(g.clone()));
        assert_eq!(left(&ed, &g), before, "the group takes the box's place");
        ed.ungroup(&db);
        assert!(!ed.doc.nodes.contains_key(&g));
        assert_eq!(left(&ed, &b), before, "ungrouping puts it back");

        ed.select(Some(a.clone()));
        let order = |ed: &Editor| ed.doc.roots.iter().position(|r| *r == a);
        let was = order(&ed);
        ed.restack(&db, true);
        assert_eq!(order(&ed), was.map(|w| w + 1));
    }

    #[test]
    fn cycle_frame_walks_forward_backward_and_wraps() {
        let (db, mut ed) = editor();
        ed.select(None);
        ed.cycle_frame(false);
        assert!(ed.selected.is_none(), "empty page is a no-op");
        ed.cycle_frame(true);
        assert!(ed.selected.is_none());

        ed.add_frame(&db, 120.0, 80.0, "A");
        let a = ed.selected.clone().expect("A");
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(a.as_str()), "one frame wraps to itself");
        ed.cycle_frame(true);
        assert_eq!(ed.selected.as_deref(), Some(a.as_str()));

        ed.add_frame(&db, 120.0, 80.0, "B");
        let b = ed.selected.clone().expect("B");
        ed.add_frame(&db, 120.0, 80.0, "C");
        let c = ed.selected.clone().expect("C");
        assert_eq!(ed.page_frames().collect::<Vec<_>>(), [a.clone(), b.clone(), c.clone()]);

        ed.select(Some(a.clone()));
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(b.as_str()));
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(c.as_str()));
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(a.as_str()), "next wraps");

        ed.cycle_frame(true);
        assert_eq!(ed.selected.as_deref(), Some(c.as_str()), "prev wraps");
        ed.cycle_frame(true);
        assert_eq!(ed.selected.as_deref(), Some(b.as_str()));

        ed.select(None);
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(a.as_str()), "no selection starts at the first frame");
        ed.select(None);
        ed.cycle_frame(true);
        assert_eq!(ed.selected.as_deref(), Some(c.as_str()), "prev with no selection starts at the last frame");

        ed.toggle_layer_state(&db, &b, false);
        assert_eq!(ed.page_frames().collect::<Vec<_>>(), [a.clone(), c.clone()], "hidden frames are skipped");
        ed.select(Some(a.clone()));
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_deref(), Some(c.as_str()));
    }

    #[test]
    fn a_restore_confirmation_covers_one_commit_at_the_revision_on_screen() {
        let (db, mut ed) = editor();
        let main = Some("main".to_owned());
        let armed = |ed: &mut Editor| {
            ed.status = None;
            ed.withdraw_restore();
            assert_eq!(ed.press_restore("a", main.clone()), None, "the first press only asks");
            assert!(ed.confirming_restore("a") && !ed.confirming_restore("b"));
        };
        armed(&mut ed);
        assert_eq!(ed.press_restore("b", main.clone()), None, "another commit asks for itself");
        assert_eq!(
            ed.press_restore("b", main.clone()),
            Some(RestoreConfirmation { commit: "b".into(), revision: ed.revision(), branch: main.clone() }),
        );
        assert!(!ed.confirming_restore("b"), "a confirmation is used once");

        armed(&mut ed);
        assert_eq!(ed.press_restore("a", Some("other".into())), None, "a branch switch withdraws confirmation");
        assert!(!ed.confirming_restore("a"));
        assert_eq!(ed.status.as_deref(), Some(RESTORE_STALE));

        armed(&mut ed);
        ed.git.branch = Some("main".into());
        ed.withdraw_stale_branch();
        assert!(ed.confirming_restore("a") && ed.status.is_none(), "polling the already-confirmed branch keeps it armed");
        ed.git.branch = Some("other".into());
        ed.withdraw_stale_branch();
        assert!(!ed.confirming_restore("a") && ed.status.as_deref() == Some(RESTORE_STALE), "a polled switch reports why it withdrew");
        ed.status = None;
        ed.git.branch = Some("third".into());
        ed.withdraw_stale_branch();
        assert!(ed.status.is_none(), "a polled switch stays silent when nothing is armed");

        armed(&mut ed);
        ed.add_frame(&db, 120.0, 80.0, "Mine");
        assert!(!ed.confirming_restore("a") && ed.status.is_none(), "one's own edit needs no notice: {:?}", ed.status);

        armed(&mut ed);
        let agent = Transaction::new("Agent", vec![Operation::PageSetName { name: Some("Agent".into()) }]);
        db.apply(&ed.design.id, ed.revision(), &agent, "agent").expect("agent edit");
        assert!(ed.reload(&db));
        assert!(!ed.confirming_restore("a"));
        assert_eq!(ed.status.as_deref(), Some(RESTORE_STALE));
        assert_eq!(ed.press_restore("a", main.clone()), None, "the newer work is confirmed separately");

        armed(&mut ed);
        ed.park();
        ed.reactivated();
        assert!(!ed.confirming_restore("a"), "leaving the design withdraws it");
    }

    #[test]
    fn undo_reaches_older_edits_past_steps_whose_parent_a_browser_deleted() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 400.0, 400.0, "Page");
        let page = ed.selected.clone().expect("frame");
        let layer = |id: &str, parent: &str| Operation::NodeInsert { node: Node::Element(sheet_model::ElementNode {
            id: id.into(), parent_id: Some(parent.into()), order: 1.0, namespace: sheet_model::Namespace::Html,
            tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        }) };
        ed.transact(&db, Transaction::new("Card", vec![layer("card", &page), layer("badge", "card")]));
        ed.transact(&db, Transaction::new("Name", vec![Operation::PageSetName { name: Some("Local".into()) }]));
        ed.transact(&db, Transaction::new("Delete badge", vec![Operation::NodeDelete { id: "badge".into() }]));
        ed.transact(&db, Transaction::new("Delete card", vec![Operation::NodeDelete { id: "card".into() }]));
        let browser = Transaction::new("Browser", vec![Operation::NodeDelete { id: page }]);
        db.apply(&ed.design.id, ed.revision(), &browser, "guest:Browser").expect("a browser deletes the page frame");
        ed.reload(&db);
        for step in ["card", "badge"] {
            ed.undo(&db);
            assert!(ed.status.as_deref().is_some_and(|s| s.contains("superseded")), "{step}: {:?}", ed.status);
        }
        ed.undo(&db);
        assert_eq!(ed.doc.metadata.page_one_name, None, "older edits stay undoable: {:?}", ed.status);
        assert!(ed.doc.nodes.is_empty());
    }

    fn style(ed: &Editor, id: &str, k: &str) -> Option<String> {
        ed.doc.element(id).and_then(|e| e.styles.get(k)).cloned()
    }

    #[test]
    fn selecting_a_layer_reveals_it_once_without_refitting_or_stranding_the_handles() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 640., 360., "Night Shift");
        assert!(ed.paste_html(&db, "<div style='position:absolute;left:464px;top:90px;width:144px;height:144px' data-name='Grooves'></div>"));
        ed.viewport = [280., 48., 1125., 865.];
        ed.fit();
        let (start, zoom) = (ed.pan, ed.zoom);
        ed.reveal_selection();
        assert_eq!(ed.pan, start);
        ed.viewport[2] = 827.;
        ed.reveal_selection();
        let [x, _, w, _] = ed.selection_area().expect("selected disc");
        assert_eq!(ed.zoom, zoom);
        assert_eq!((x + w) * zoom + ed.pan[0], 807.);
        assert_eq!(ed.pan[1], start[1]);
        let visible = ed.pan;
        ed.reveal_selection();
        assert_eq!(ed.pan, visible);
        ed.gesture = Gesture::Panning { pan_at_press: visible };
        ed.set_camera([900., 90.], 2.);
        ed.reveal_selection();
        assert_eq!(ed.pan, [900., 90.]);
        ed.gesture = Gesture::Idle;
        ed.zoom_to_selection();
        assert!(ed.zoom > 1.);
        let [x, y, w, h] = ed.selection_area().expect("zoom");
        assert!(x * ed.zoom + ed.pan[0] > 0. && (x + w) * ed.zoom + ed.pan[0] < ed.viewport[2]);
        assert!(y * ed.zoom + ed.pan[1] > 0. && (y + h) * ed.zoom + ed.pan[1] < ed.viewport[3]);
    }

    #[test]
    fn locked_layers_stay_in_layers_not_canvas_hits_and_hidden_layers_restore_on_undo() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 300., 180., "Station");
        let frame = ed.selected.clone().expect("frame");
        assert!(ed.paste_html(&db, "<div data-name='Studio' style='width:90px;height:60px'>Studio 3</div>"));
        let layer = ed.selected.clone().expect("studio");
        let [x, y, ..] = ed.displayed_rect(&layer).expect("layer");
        assert_eq!(ed.hit([x + 4., y + 5.]), Some(layer.clone()));
        ed.toggle_layer_state(&db, &layer, true);
        let locked_at = ed.revision();
        assert!(!ed.can_move(&layer) && !ed.begin_canvas_text(&layer));
        assert_eq!(ed.hit([x + 4., y + 5.]), Some(frame));
        ed.set_style(&db, "color", Some("#f00".into()));
        assert_eq!(ed.revision(), locked_at);
        ed.toggle_layer_state(&db, &layer, true);
        ed.toggle_layer_state(&db, &layer, false);
        assert!(ed.displayed_rect(&layer).is_none());
        ed.layer_find = Some(TextEdit::new("studio 3"));
        assert_eq!(ed.find_layers(), [layer.clone()]);
        ed.undo(&db);
        assert_eq!(ed.hit([x + 4., y + 5.]), Some(layer.clone()));
        assert!(ed.begin_canvas_text(&layer));
    }

    #[test]
    fn mixed_styles_keep_token_identity_preview_the_scope_and_commit_as_one_undo() {
        let (db, mut ed) = editor();
        let html = "<style>:root{--signal:#2248e8;--ink:#121212;--edge:16px;--font-weight-bold:700}</style><section><div style='color:var(--signal)'>Time</div><div style='color:#2248e8'>Venue</div><div style='color:var(--signal)'>Other</div></section>";
        assert!(ed.paste_html(&db, html));
        let board = ed.selected.clone().expect("board");
        let kids = ed.index.children(&board).to_vec();
        ed.toggle_selection_colors();
        let list = ed.selection_colors.as_ref().expect("colours");
        assert_eq!(list.len(), 2);
        let uses = list.iter().position(|g| g.variable.as_deref() == Some("--signal")).expect("token");
        assert_eq!(list[uses].targets.len(), 2);
        ed.inspect_group(true, uses, "colors");
        ed.show_bindings();
        let names: Vec<_> = ed.property_editor.as_ref().and_then(|p| p.variables.as_ref()).expect("list").1.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["ink", "signal"]);
        ed.choose_binding("ink");
        let before = ed.revision();
        ed.submit_property(&db);
        assert_eq!(ed.revision(), before);
        assert_eq!(ed.property_editor.as_ref().and_then(|p| p.review.as_ref()).map(|p| p.affected), Some(2));
        ed.submit_property(&db);
        assert_eq!(ed.revision(), before + 1);
        assert_eq!(style(&ed, &kids[0], "color").as_deref(), Some("var(--ink)"));
        assert_eq!(style(&ed, &kids[1], "color").as_deref(), Some("#2248e8"));
        ed.undo(&db);
        assert_eq!(style(&ed, &kids[0], "color").as_deref(), Some("var(--signal)"));
        ed.select(Some(kids[0].clone()));
        ed.select_pointer(kids[1].clone(), true);
        assert_eq!(ed.common_styles[0].title, "Fill");
        assert!(ed.common_styles[0].value.is_none());
        ed.inspect_group(false, 0, "selection/style/fill");
        ed.property_editor.as_mut().expect("dialog").value = TextEdit::new("#d05020");
        ed.submit_property(&db);
        ed.submit_property(&db);
        assert_eq!(ed.revision(), before + 3);
        for id in &kids[..2] { assert_eq!(style(&ed, id, "color").as_deref(), Some("#d05020")); }
        assert_eq!(style(&ed, &kids[2], "color").as_deref(), Some("var(--signal)"));
        ed.undo(&db);
        assert_eq!(style(&ed, &kids[0], "color").as_deref(), Some("var(--signal)"));
        assert_eq!(style(&ed, &kids[1], "color").as_deref(), Some("#2248e8"));
    }

    #[test]
    fn selection_colours_skip_layers_inside_hidden_ancestors() {
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<section><div style='display:none'><div style='background:#f00;width:10px;height:10px'></div></div><div style='background:#00f;width:10px;height:10px'></div></section>"));
        let board = ed.selected.clone().expect("board");
        let kids = ed.index.children(&board).to_vec();
        let hidden = ed.index.children(&kids[0])[0].clone();
        ed.toggle_selection_colors();
        let list = ed.selection_colors.as_ref().expect("colours");
        assert!(list.iter().any(|g| g.targets.iter().any(|(id, _)| *id == kids[1])));
        assert!(!list.iter().any(|g| g.targets.iter().any(|(id, _)| *id == hidden)));
    }

    #[test]
    fn group_edits_accept_nested_variables_and_check_the_resolved_value() {
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<style>:root{--spacing:8px;--word:potato}</style><section><div style='display:flex'></div><div style='display:flex'></div></section>"));
        let board = ed.selected.clone().expect("board");
        let kids = ed.index.children(&board).to_vec();
        ed.select(Some(kids[0].clone()));
        ed.select_pointer(kids[1].clone(), true);
        let row = ed.common_styles.iter().position(|g| g.title == "Row gap").expect("row gap");
        let group = ed.common_styles[row].clone();
        let impact = ed.group_impact(&group, "calc(4px + var(--spacing))").expect("nested variable");
        assert_eq!(impact.affected, 2);
        assert!(ed.group_impact(&group, "calc(4px + var(--word))").is_err());
    }

    #[test]
    fn bind_variable_offers_mode_only_tokens() {
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<style>[data-theme=\"night\"]{--accent:#f00}</style><section data-theme='night'><div style='color:#123456'>Night</div></section>"));
        let board = ed.selected.clone().expect("board");
        let layer = ed.index.children(&board)[0].clone();
        ed.select(Some(layer));
        assert!(ed.variables.iter().all(|v| v.name != "accent"));
        assert!(ed.bindable("color"));
    }

    #[test]
    fn inspector_reads_the_cascade_without_rewriting_it_and_edits_locally() {
        let (db, mut ed) = editor();
        let html = r##"<style>
            :root{--display:Inter;--bold:700;--signal:#2248e8}
            .row{display:flex;gap:8px 20px;justify-content:space-between;font-family:var(--display);font-size:20px;font-weight:var(--bold);color:var(--signal) !important}
            .disc{background-color:var(--signal) !important}
        </style><div class="row"><div>Radio</div><div>Hall</div></div><div class="disc"></div><div class="disc"></div>"##;
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
        let (row, disc, other) = (plan.roots[0].clone(), plan.roots[1].clone(), plan.roots[2].clone());
        ed.transact(&db, Transaction::new("Poster", plan.operations));
        let initial = ed.revision();
        ed.select(Some(row.clone()));
        assert_eq!(ed.effective("flex-direction"), Some("row"));
        assert_eq!(ed.effective("justify-content"), Some("space-between"));
        assert_eq!(ed.quick.iter().find(|f| f.name == "gap").expect("gap").original, "20");
        ed.inspect_property("display", "flex/toggle");
        ed.commit_quick(&db, "gap");
        ed.select(Some(disc.clone()));
        assert_eq!(ed.fill_paint().expect("paint").hex, "2248E8");
        ed.inspect_property("background-color", "fill/toggle");
        ed.commit_quick(&db, "fill");
        assert_eq!(ed.revision(), initial);
        assert_eq!(ed.style("background"), None);
        ed.preview_styles([("background-color".into(), Some("#ffaa22".into()))].into());
        assert_eq!(ed.fill_paint().expect("preview").hex, "FFAA22");
        assert_eq!(ed.revision(), initial);
        ed.end_style_preview(&db, true, "Cancel");
        assert_eq!(ed.fill_paint().expect("reset").hex, "2248E8");
        ed.quick.iter_mut().find(|f| f.name == "fill").expect("field").edit = TextEdit::new("aa2200");
        ed.commit_quick(&db, "fill");
        assert_eq!(ed.revision(), initial + 1);
        assert_eq!(ed.style("background-color"), Some("#aa2200 !important"));
        assert_eq!(ed.fill_paint().expect("local").hex, "AA2200");
        assert_eq!(ed.styled.nodes[ed.styled.by_id[&other]].style.background_color.to_hex(), "#2248e8");
        ed.reset_local(&db, "background-color");
        assert_eq!(ed.fill_paint().expect("rule").hex, "2248E8");
        ed.undo(&db);
        assert_eq!(ed.fill_paint().expect("undo").hex, "AA2200");
        ed.undo(&db);
        ed.select(Some(ed.index.children(&row)[0].clone()));
        assert_eq!(ed.effective("font-family"), Some("Inter"));
        assert_eq!(ed.effective("font-weight"), Some("700"));
        assert_eq!(ed.inspection.sources["font-weight"].declaration.node, Some(row.clone()));
        ed.set_style(&db, "font-weight", Some("400".into()));
        assert_eq!(ed.effective("font-weight"), Some("400"));
        ed.reset_local(&db, "font-weight");
        ed.detach_variable(&db, "color");
        assert_eq!(ed.style("color"), Some("#2248e8"));
        ed.select(Some(row));
        ed.quick.iter_mut().find(|f| f.name == "gap").expect("gap").edit = TextEdit::new("24");
        ed.commit_quick(&db, "gap");
        assert_eq!(ed.effective("column-gap"), Some("24px"));
        assert_eq!(ed.effective("row-gap"), Some("8px"));
    }

    #[test]
    fn shared_impact_counts_rendered_changes_and_requires_a_fresh_preview() {
        let (db, mut ed) = editor();
        let html = "<style>.disc{background:#2248e8}</style><div class='disc'></div><div class='disc'></div><div class='disc' style='background-color:black'></div>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
        ed.transact(&db, Transaction::new("Three discs", plan.operations));
        ed.select(Some(plan.roots[0].clone()));
        let revision = ed.revision();
        let preview = |ed: &mut Editor| {
            ed.inspect_property("background-color", "fill/source");
            ed.edit_shared(ed.inspection.sources["background-color"].declaration.clone());
            ed.property_editor.as_mut().expect("source").value = TextEdit::new("#dd4400");
            ed.submit_property(&db);
            assert_eq!(ed.property_editor.as_ref().and_then(|p| p.review.as_ref()).map(|p| p.affected), Some(2));
        };
        preview(&mut ed);
        assert_eq!(ed.revision(), revision);
        assert_eq!(ed.fill_paint().expect("original").hex, "2248E8");
        ed.submit_property(&db);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.fill_paint().expect("new").hex, "DD4400");
        ed.undo(&db);
        assert_eq!(ed.fill_paint().expect("restored").hex, "2248E8");
        preview(&mut ed);
        let edit = Transaction::new("Elsewhere", vec![Operation::PageSetName { name: Some("New name".into()) }]);
        db.apply(&ed.design.id, ed.revision(), &edit, "agent").expect("external");
        ed.submit_property(&db);
        assert_eq!(ed.fill_paint().expect("stale").hex, "2248E8");
        assert_eq!(ed.doc.metadata.page_one_name.as_deref(), Some("New name"));
    }

    #[test]
    fn layered_fills_and_suppressed_shorthands_are_not_silently_replaced() {
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<div style='background:linear-gradient(red, blue) #111;display:flex;flex-flow:row wrap !important;gap:8px 20px'></div>"));
        let revision = ed.revision();
        assert!(ed.layered_fill() && ed.fill_paint().is_none());
        ed.set_style(&db, "background-color", Some("red".into()));
        assert_eq!(ed.revision(), revision);
        ed.set_style(&db, "flex-direction", Some("column".into()));
        assert_eq!(ed.revision(), revision);
        assert!(ed.status.as_deref().is_some_and(|s| s.contains("flex-flow")));
        ed.set_style(&db, "gap", Some("25px".into()));
        assert_eq!(ed.effective("column-gap"), Some("25px"));
        assert_eq!(ed.effective("row-gap"), Some("8px"));
        assert!(ed.style("background").is_some_and(|v| v.contains("linear-gradient")));
        ed.undo(&db);
        assert_eq!(ed.effective("column-gap"), Some("20px"));
    }

    #[test]
    fn an_all_none_image_list_keeps_the_solid_fill_editable() {
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<div style='background-image:none, none;background-color:#111;width:20px;height:20px'></div>"));
        assert!(!ed.layered_fill());
        let revision = ed.revision();
        ed.set_style(&db, "background-color", Some("#ff0000".into()));
        assert_eq!(ed.revision(), revision + 1, "{:?}", ed.status);
        assert!(ed.paste_html(&db, "<div style='background-image:none, linear-gradient(red, blue)'></div>"));
        assert!(ed.layered_fill());
    }

    #[test]
    fn a_reviewed_edit_that_goes_stale_reopens_for_a_fresh_review() {
        let (db, mut ed) = editor();
        let html = "<style>:root{--signal:#2248e8}</style><section><div style='color:var(--signal)'>Time</div><div style='color:var(--signal)'>Venue</div></section>";
        assert!(ed.paste_html(&db, html));
        ed.toggle_selection_colors();
        ed.inspect_group(true, 0, "colors");
        ed.property_editor.as_mut().expect("dialog").value = TextEdit::new("#d05020");
        ed.submit_property(&db);
        assert!(ed.property_editor.as_ref().and_then(|p| p.review.as_ref()).is_some());
        let revision = ed.revision();
        let other = Transaction::new("Agent", ed.doc.variable_ops(&[("other".into(), Some("1px".into()))].into()).expect("ops"));
        assert!(matches!(db.apply(&ed.design.id, revision, &other, "agent"), Ok(sheet_db::Applied::Applied { .. })));
        ed.submit_property(&db);
        let panel = ed.property_editor.as_ref().expect("panel stays open");
        assert_eq!(panel.value.text, "#d05020");
        assert!(panel.review.is_none());
        assert!(panel.error.is_some());
        assert_eq!(ed.revision(), revision + 1);
        ed.submit_property(&db);
        assert!(ed.property_editor.as_ref().and_then(|p| p.review.as_ref()).is_some());
        ed.submit_property(&db);
        assert!(ed.property_editor.is_none());
        assert_eq!(ed.revision(), revision + 2);
    }

    #[test]
    fn phone_instance_status_edits_keep_placement_and_undo_in_one_step() {
        use sheet_model::frames::{PIXEL_11, status};
        let (db, mut ed) = editor();
        ed.add_preset_frame(&db, PIXEL_11, true);
        ed.define_component(&db);
        let id = ed.selected.clone().expect("instance");
        ed.set_style(&db, "opacity", Some("0.8".into()));
        let before = ed.doc.element(&id).expect("phone").clone();
        let instance = ed.selected_instance().expect("bound phone").0.clone();
        assert!(matches!(instance.overrides[&id], sheet_model::Override::CustomProperties { .. }));
        let rev = ed.revision();
        ed.edit_status_bar(&db, status::TIME, "12:04");
        assert_eq!(ed.revision(), rev + 1);
        assert_eq!(ed.doc.element(&id).unwrap().attributes[status::TIME], "12:04");
        ed.undo(&db);
        assert_eq!(ed.doc.instances[&instance.id], instance);
        assert_eq!(ed.doc.element(&id), Some(&before));
        ed.redo(&db);
        for (key, value) in [(status::WIFI, "off"), (status::BATTERY, "23"), (status::TONE, "dark"), (status::SIGNAL, "2")] {
            ed.edit_status_bar(&db, key, value);
        }
        let phone = ed.doc.element(&id).unwrap();
        assert_eq!(phone.styles, before.styles);
        assert_eq!(PIXEL_11.device().unwrap().status_bar(&phone.attributes),
            status::Bar { time: "12:04", battery: 23, signal: 2, wifi: false, tone: "dark" });
        assert!(!ed.doc.element(&instance.bindings[&id]).unwrap().attributes.contains_key(status::TIME));
    }

    #[test]
    fn design_material_blur_slider_edits_valid_filter_lists() {
        for (decl, expected) in [
            ("initial", "blur(20px)"), ("unset", "blur(20px)"), ("revert", "blur(20px)"),
            ("none", "blur(20px)"), ("inherit", "blur(20px) saturate(1.65)"),
            ("brightness(2) blur(4px) contrast(.8) blur(3px)", "brightness(2) blur(20px) contrast(.8) blur(3px)"),
        ] {
            let (db, mut ed) = editor();
            assert!(ed.paste_html(&db, &format!("<style>.bar{{-sheet-material:liquid-glass;backdrop-filter:{decl}}}</style>\
                <main style='-sheet-material:vibrancy'><nav class='bar' style='width:180px;height:48px'>Library</nav></main>")));
            let bar = ed.doc.nodes.values().filter_map(Node::as_element).find(|e| e.tag == "nav").expect("bar");
            ed.select(Some(bar.id.clone()));
            let (value, amount) = ed.backdrop_input();
            assert_eq!(amount, match decl { "inherit" => 28., d if d.starts_with("brightness") => 4., _ => 6. });
            let next = crate::props::with_filter(&value, "blur", Some("20px"));
            assert_eq!(next.as_deref(), Some(expected), "{decl}");
            ed.set_style(&db, "backdrop-filter", next);
            assert_eq!(ed.target_style().expect("bar").backdrop_blur(), 20., "{decl}");
        }
    }

    #[test]
    fn design_material_blur_slider_reads_the_first_of_adjacent_blurs() {
        for (property, first, px) in [("backdrop-filter", "4px", 4.), ("-webkit-backdrop-filter", ".5em", 10.), ("backdrop-filter", "0px", 0.)] {
            let (db, mut ed) = editor();
            assert!(ed.paste_html(&db, &format!("<nav style='font-size:20px;-sheet-material:liquid-glass;{property}:blur({first}) blur(30px)'>Library</nav>")));
            let (value, amount) = ed.backdrop_input();
            assert_eq!(amount, px);
            ed.set_style(&db, property, crate::props::with_filter(&value, "blur", Some("20px")));
            assert_eq!(ed.backdrop_input(), ("blur(20px) blur(30px)".to_owned(), 20.));
            assert_eq!(ed.target_style().expect("bar").backdrop_blur(), 20f32.hypot(30.));
        }
    }

    #[test]
    fn design_material_edits_override_rules_undo_and_reset_without_changing_the_fill() {
        use sheet_model::material::PROPERTY;
        let (db, mut ed) = editor();
        assert!(ed.paste_html(&db, "<style>.bar{-sheet-material:vibrancy-sidebar dark!important}</style>\
            <nav class='bar' style='width:180px;height:48px;background-color:white'>Library</nav>"));
        let original = ed.style_target().expect("selected box");
        let before = ed.doc.element(&original).expect("box").styles.clone();
        assert_eq!(ed.effective(PROPERTY), Some("vibrancy-sidebar dark"));
        ed.set_style(&db, PROPERTY, Some("liquid-glass".into()));
        assert_eq!(ed.effective(PROPERTY), Some("liquid-glass"));
        assert!(ed.has_local(PROPERTY));
        ed.set_style(&db, PROPERTY, Some("none".into()));
        assert_eq!(ed.target_style().expect("box").material(), None);
        assert_eq!(ed.style("background-color"), Some("white"));
        ed.undo(&db);
        assert_eq!(ed.effective(PROPERTY), Some("liquid-glass"));
        ed.reset_local(&db, PROPERTY);
        assert_eq!(ed.effective(PROPERTY), Some("vibrancy-sidebar dark"));
        assert_eq!(ed.doc.element(&original).expect("box").styles, before);
    }

    #[test]
    fn resetting_one_instance_style_preserves_placement_and_other_overrides() {
        let (db, mut ed) = editor();
        let frame = flow_frame(&db, &mut ed);
        ed.select(Some(frame));
        ed.set_style(&db, "background-color", Some("#2248e8".into()));
        ed.define_component(&db);
        let id = ed.style_target().expect("instance");
        let before = ed.doc.element(&id).expect("element").styles.clone();
        ed.set_style(&db, "opacity", Some("0.5".into()));
        ed.set_style(&db, "background-color", Some("#cc5500".into()));
        assert!(matches!(ed.inspection.sources["background-color"].declaration.origin, sheet_css::cascade::Origin::Override { .. }));
        ed.reset_local(&db, "background-color");
        assert_eq!(ed.style("opacity"), Some("0.5"));
        assert_eq!(ed.style("background-color"), Some("#2248e8"));
        assert_eq!(ed.style("left"), before.get("left").map(String::as_str));
        assert!(matches!(ed.inspection.sources["background-color"].declaration.origin, sheet_css::cascade::Origin::Template { .. }));
        ed.undo(&db);
        assert_eq!(ed.style("background-color"), Some("#cc5500"));
    }

    #[test]
    fn a_motion_scrub_uses_authored_styles_even_during_playback() {
        let (db, mut ed) = editor();
        let html = r#"<style>@keyframes glow{from{opacity:0}to{opacity:1}}.badge{animation:glow 1s linear infinite;transition-duration:75ms}</style><span class="badge" style="transition-property: opacity;transition-duration: 200ms">New</span>"#;
        assert!(ed.paste_html(&db, html));
        let id = ed.style_target().unwrap();
        ed.play_motion(0.0);
        assert!(ed.step_motion(0.5));
        assert!(ed.gesture.is_idle());
        assert_eq!(style(&ed, &id, "opacity"), None);
        ed.begin_scrub("transition/duration");
        ed.end_scrub(&db, false);
        assert_eq!(style(&ed, &id, "opacity"), None);
        ed.play_motion(0.0);
        ed.step_motion(0.5);
        ed.begin_scrub("transition/duration");
        ed.scrub_to(10.0);
        assert!(!ed.step_motion(0.65));
        ed.scrub_to(15.0);
        ed.end_scrub(&db, false);
        assert_eq!(style(&ed, &id, "transition").as_deref(), Some("opacity 350ms"));
        assert_eq!(style(&ed, &id, "transition-duration"), None);
        assert_eq!(style(&ed, &id, "transition-property"), None);
        assert_eq!(ed.motion_layer(Motion::Transition).unwrap().parts[1], "350ms");
        ed.clear_motion(&db, Motion::Animation);
        assert!(ed.motion_layer(Motion::Animation).is_none());
    }

    #[test]
    fn a_live_resize_lays_out_one_frame_and_the_release_saves_it() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200.0, 100.0, "A");
        ed.add_frame(&db, 120.0, 80.0, "B");
        let b = ed.selected.clone().unwrap_or_default();
        let before = ed.canvas_gen;
        let revision = ed.revision();
        ed.begin_resize([1, 1]);
        ed.preview_resize([30.0, 20.0], false);
        assert_eq!(ed.revision(), revision);
        assert_eq!(ed.live_root.as_deref(), Some(b.as_str()), "only the resized frame is laid out again");
        assert_eq!(ed.canvas_gen, before, "the other frames keep their drawing");
        let live = ed.layout.by_node.get(&b).map(|&i| ed.layout.boxes[i].rect);
        ed.end_resize(&db, false);
        assert_eq!(ed.revision(), revision + 1);
        assert!(ed.live_root.is_none() && ed.canvas_gen == before, "the release lays out and repaints that frame alone");
        assert!(ed.frame_gens.contains_key(&b), "the canvas repaints the saved frame");
        assert_eq!(ed.layout.by_node.get(&b).map(|&i| ed.layout.boxes[i].rect), live, "the preview matched the saved layout");
        assert_eq!(style(&ed, &b, "width").as_deref(), Some("150px"));
        assert_same_as_full_layout(&ed);
    }

    /// The editor's layout (spliced or not) is what laying the page out from scratch gives.
    fn assert_same_as_full_layout(ed: &Editor) {
        let (styled, layout) = lay_out(&ed.doc, &ed.page, &ed.images);
        let boxes = |l: &Layout, s: &StyledTree| l.boxes.iter().map(|b| format!("{:?} {:?} {:?} {:?}", b.rect, b.children, b.anonymous, s.nodes[b.styled].node_id())).collect::<Vec<_>>();
        assert_eq!(boxes(&ed.layout, &ed.styled), boxes(&layout, &styled));
        let nodes = |s: &StyledTree| s.nodes.iter().map(|n| format!("{:?} {:?} {:?} {:?}", n.node_id(), n.parent, n.children, n.style)).collect::<Vec<_>>();
        assert_eq!(nodes(&ed.styled), nodes(&styled));
        let mut a: Vec<_> = ed.layout.by_node.iter().collect();
        let mut b: Vec<_> = layout.by_node.iter().collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }

    #[test]
    fn an_edit_across_several_placed_frames_lays_out_only_those_frames() {
        let (db, mut ed) = editor();
        let mut ids = Vec::new();
        for (i, name) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
            ed.add_frame(&db, 100.0 + i as f32 * 10.0, 80.0, name);
            ids.push(ed.selected.clone().unwrap_or_default());
        }
        let before = ed.doc.clone();
        let layout = ed.layout.clone();
        let ops = [(&ids[1], "260px"), (&ids[3], "40px")].into_iter()
            .filter_map(|(id, w)| style_operation(&ed.doc, id, BTreeMap::from([("width".into(), Some(w.to_owned()))])))
            .collect();
        ed.transact(&db, Transaction::new("Resize two", ops));
        let mut touched = sheet_render::changed_frames(&before, &ed.doc, &ed.page, &layout).unwrap_or_default();
        touched.sort();
        let mut want = vec![ids[1].clone(), ids[3].clone()];
        want.sort();
        assert_eq!(touched, want);
        assert_same_as_full_layout(&ed);
        // Most of the frames at once: one layout of the page instead.
        let ops = ids.iter().take(3).filter_map(|id| style_operation(&ed.doc, id, BTreeMap::from([("height".into(), Some("90px".to_owned()))]))).collect();
        let (before, layout) = (ed.doc.clone(), ed.layout.clone());
        ed.transact(&db, Transaction::new("Resize three", ops));
        assert_eq!(sheet_render::changed_frames(&before, &ed.doc, &ed.page, &layout), None);
        assert_same_as_full_layout(&ed);
    }

    #[test]
    fn a_commit_never_splices_into_a_preview_layout_or_an_unplaced_frame() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200.0, 100.0, "A");
        let a = ed.selected.clone().unwrap_or_default();
        ed.add_frame(&db, 120.0, 80.0, "B");
        let b = ed.selected.clone().unwrap_or_default();
        // A preview's layout left showing after its document was put back (a failed save).
        let base = ed.doc.clone();
        let Some(op) = style_operation(&base, &a, BTreeMap::from([("width".into(), Some("300px".to_owned()))])) else { panic!("a style op") };
        let Ok(preview) = base.apply(&Transaction::new("Preview", vec![op])) else { panic!("preview") };
        ed.layout = Arc::new(lay_out(&preview.document, &ed.page, &ed.images).1);
        ed.doc = base;
        ed.patch_styles(&db, &b, BTreeMap::from([("width".into(), Some("130px".to_owned()))]), "Resize");
        assert_same_as_full_layout(&ed);
        // A frame with no insets sits after the flow before it, which it can't see alone.
        ed.patch_styles(&db, &a, BTreeMap::from([("position".into(), Some("relative".to_owned()))]), "Flow");
        ed.patch_styles(&db, &b, BTreeMap::from([("left".into(), None), ("top".into(), None)]), "Unplace");
        ed.patch_styles(&db, &b, BTreeMap::from([("background".into(), Some("#ff0000".to_owned()))]), "Fill");
        assert_same_as_full_layout(&ed);
    }

    #[test]
    fn large_page_queries_keep_stacking_nearest_frames_and_new_layouts() {
        let (db, mut ed) = editor();
        ed.add_page(&db);
        ed.viewport = [0., 0., 800., 600.];
        ed.set_camera([0., 0.], 1.);
        let mut html: String = (0..1100).map(|i| format!(
            "<main style='position:absolute;left:{}px;top:50px;width:200px;height:120px'></main>", i * 320
        )).collect();
        html.push_str("<main style='position:absolute;left:40px;top:60px;width:80px;height:80px;z-index:2'></main>");
        let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("frames");
        let roots = plan.roots;
        ed.transact(&db, Transaction::new("Screens", plan.operations));
        let page = ed.layout.by_node[ed.page.as_deref().expect("page")];
        let near = ed.frame_candidates(page, [0., 0., 800., 600.]).expect("skipped blocks");
        assert!(near.len() < 200);
        assert_eq!(ed.hit([80., 80.]).as_ref(), roots.last());
        for point in [[80., 80.], [260., 80.], [80_000., 100.], [500_000., 300.]] {
            let all = &ed.layout.boxes[page].children;
            assert_eq!(ed.zoom_limit_at(point), ed.nearest_zoom_limit(point, all).1);
        }
        // A previously omitted block must reappear after an edit.
        ed.patch_styles(&db, &roots[800], [
            ("left".into(), Some("50px".into())), ("z-index".into(), Some("3".into())),
        ].into(), "Move screen");
        assert_eq!(ed.hit([80., 80.]).as_ref(), Some(&roots[800]));
        assert_eq!(ed.zoom_limit_at([80., 80.]), 5.);
    }

    #[test]
    fn smooth_wheel_zoom_uses_the_physical_direction_even_with_shift() {
        let forward = rune::WheelEvent::new(0., 20.).precise(true).inverted(Some(false));
        assert_eq!(wheel_zoom_factor(&forward), 1.1);
        let shifted = rune::WheelEvent::new(-20., 0.).precise(true).unrouted_dy(Some(-20.));
        assert_eq!(wheel_zoom_factor(&shifted.inverted(Some(false))), 0.9);
        assert_eq!(wheel_zoom_factor(&shifted.inverted(Some(true))), 1.1);
        assert_eq!(wheel_zoom_factor(&shifted), 1.1, "keep the fallback when the OS does not say");
    }

    #[test]
    fn zoom_stops_at_the_frame_under_the_pointer_and_keeps_the_anchor() {
        let (db, mut ed) = editor();
        ed.viewport = [276., 8., 1000., 900.];
        ed.add_page(&db);
        ed.add_rect(&db, [5120., 5120., 440., 384.]);
        ed.add_rect(&db, [5220., 5220., 20., 20.]); // A small child is not a separate frame.
        ed.add_rect(&db, [5600., 5120., 200., 200.]);
        ed.add_rect(&db, [6000., 5120., 1440., 1200.]);
        ed.select(None);

        for (x, limit) in [(5230., 900. / 384.), (5570., 900. / 384.), (5700., 5.), (6100., 1.)] {
            let anchor = [153., 276.];
            ed.set_camera([anchor[0] - x, anchor[1] - 5230.], 1.);
            ed.zoom_about(anchor, 32.);
            assert_eq!(ed.zoom, limit);
            assert_eq!(ed.to_page(anchor), [x, 5230.]);
            let pan = ed.pan;
            ed.zoom_about(anchor, ZOOM_STEP);
            assert_eq!((ed.zoom, ed.pan), (limit, pan));
            ed.zoom_about(anchor, 0.5);
            assert_eq!(ed.zoom, limit / 2.);
        }
    }

    #[test]
    fn marquee_zoom_fits_the_rect_without_touching_document_or_undo() {
        let (pan, zoom) = camera_fitting_rect([0., 0., 800., 600.], [100., 200., 400., 300.], 16., [64., 64.])
            .expect("camera");
        let expect = ((800.0_f32 - 64.0) / 400.0).min((600.0 - 64.0) / 300.0);
        assert!((zoom - expect).abs() < 1e-4);
        assert!((pan[0] - ((800.0 - 400.0 * zoom) * 0.5 - 100.0 * zoom)).abs() < 1e-3);
        assert!((pan[1] - ((600.0 - 300.0 * zoom) * 0.5 - 200.0 * zoom)).abs() < 1e-3);
        assert!(camera_fitting_rect([0., 0., 0., 600.], [0., 0., 10., 10.], 4., [0., 0.]).is_none());

        let (db, mut ed) = editor();
        ed.viewport = [0., 0., 800., 600.];
        ed.add_rect(&db, [0., 0., 200., 100.]);
        let rev = ed.revision();
        let doc = ed.doc.clone();
        let undo_len = ed.undo.len();
        let redo_len = ed.redo.len();
        ed.zoom_to_rect([100., 50., 200., 150.]);
        assert_eq!(ed.revision(), rev);
        assert!(Arc::ptr_eq(&ed.doc, &doc) || *ed.doc == *doc);
        assert_eq!((ed.undo.len(), ed.redo.len()), (undo_len, redo_len));
        let expect = ((800.0_f32 - 64.0) / 200.0).min((600.0 - 64.0) / 150.0);
        assert!((ed.zoom - expect).abs() < 1e-3);
        ed.gesture = Gesture::ZoomMarquee { start: [0., 0.], now: [40., 30.] };
        ed.cancel_zoom_marquee();
        assert!(matches!(ed.gesture, Gesture::Idle));
        assert_eq!(ed.revision(), rev);
        assert_eq!((ed.undo.len(), ed.redo.len()), (undo_len, redo_len));
    }

    #[test]
    fn page_cache_evicts_by_size_and_skips_oversized_layouts() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 200., 200., "First");
        ed.add_page(&db);
        ed.add_frame(&db, 300., 200., "Second");
        ed.set_page(None);
        assert_eq!(ed.page_layouts.len(), 1);
        let bytes = layout_bytes(&ed.styled, &ed.layout);
        ed.cache_current_page_layout(bytes - 1);
        assert_eq!(ed.page_layouts.len(), 1, "an oversized page should not evict other pages");
        assert!(ed.page_layouts[0].0.is_some());
        ed.cache_current_page_layout(bytes);
        assert_eq!(ed.page_layouts.len(), 1);
        assert!(ed.page_layouts[0].0.is_none(), "evict the older layout to fit the newer one");
    }

    #[test]
    fn page_switching_reuses_cached_layouts_and_zoom_reaches_zero_percent() {
        let (db, mut ed) = editor();
        ed.add_frame(&db, 400.0, 300.0, "Home");
        ed.add_page(&db);
        let page2 = ed.page.clone();
        ed.add_frame(&db, 600.0, 400.0, "Second");
        let page2_layout = ed.layout.clone();
        let page2_gen = ed.canvas_gen;

        let rasters = ed.frame_cache.generation();
        ed.set_page(None);
        assert!(ed.frame_cache.generation() > rasters, "a cold page switch releases the old frame cache");
        let page1_layout = ed.layout.clone();
        let page1_gen = ed.canvas_gen;
        let rasters = ed.frame_cache.generation();
        ed.set_page(page2.clone());
        assert!(ed.frame_cache.generation() > rasters, "a restored generation drops the frame rasters");
        assert!(Arc::ptr_eq(&ed.layout, &page2_layout), "page 2 should reuse its cached layout");
        assert_eq!(ed.canvas_gen, page2_gen, "page 2 should keep its canvas_gen for memo hits");
        ed.set_page(None);
        assert!(Arc::ptr_eq(&ed.layout, &page1_layout), "page 1 should reuse its cached layout");
        assert_eq!(ed.canvas_gen, page1_gen);

        ed.add_frame(&db, 200.0, 200.0, "Edited");
        assert_eq!(ed.page_layouts.len(), 1, "an edit on page 1 leaves page 2 as it was");
        ed.set_page(page2.clone());
        assert!(Arc::ptr_eq(&ed.layout, &page2_layout));
        let id = ed.index.children(page2.as_deref().expect("page")).first().expect("frame").clone();
        ed.set_page(None);
        ed.set_page(page2.clone());
        ed.select(Some(id.clone()));
        ed.delete_selected(&db);
        assert!(ed.doc.element(&id).is_none());
        assert_eq!(ed.page_layouts.len(), 1, "page 1 is kept too");
        ed.set_page(None);
        ed.undo(&db);
        assert!(ed.page_layouts.is_empty(), "drop layouts an edit reached from elsewhere");
        ed.set_page(page2);
        assert!(ed.layout.by_node.contains_key(&id));

        ed.set_camera([0.0, 0.0], 0.0);
        assert_eq!(ed.zoom, MIN_ZOOM);
        assert_eq!((ed.zoom * 100.0).round() as i32, 0);
        let p = ed.to_page([100.0, 100.0]);
        assert!(p[0].is_finite() && p[1].is_finite());
        assert!(crate::editor_view::ruler_step(ed.zoom) * ed.zoom >= 50.0);
    }
}
