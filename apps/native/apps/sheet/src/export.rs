//! Snapshot at the press. The desktop can wait for remote images and the GPU on a
//! worker; the browser asks the desktop or draws its own copy. Only the active
//! editor can deliver the result to a dialog, preview or clipboard.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use rune::Tx;
use sheet_model::{Document, Node, NodeId, PageId};
use sheet_server::export::SvgSettings;

use crate::App;
use crate::editor::{Editor, ExportFormat, Request};
use crate::files::Made;
use crate::i18n::Message;
use crate::panels::{CodePreview, ExportPreview, ImagesShown};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source { Panel, Layers }

#[derive(Clone, PartialEq, Eq)]
pub enum Scope {
    Page(PageId),
    Selection { first: NodeId, rest: Vec<NodeId> },
}

impl Scope {
    pub fn single(&self) -> Result<Option<&str>, &'static str> {
        match self {
            Self::Page(page) => Ok(page.as_deref()),
            Self::Selection { first, rest } if rest.is_empty() => Ok(Some(first)),
            Self::Selection { .. } => Err(tr!("Group the selected layers to export them together, or choose Page.")),
        }
    }

    pub fn request(self, format: ExportFormat, scale: f32, embed_fonts: bool, outline_text: bool) -> Request {
        let (root, additional_roots) = match self {
            Self::Page(page) => (page, Vec::new()),
            Self::Selection { first, rest } => (Some(first), rest),
        };
        let svg = (format == ExportFormat::Svg).then_some(SvgSettings { additional_roots, outline_text });
        Request { format, root, scale, embed_fonts: format == ExportFormat::Html && embed_fonts, svg }
    }
}

/// Keep each note separate so changing languages translates them without parsing file names.
#[derive(Default)]
pub struct Notes {
    pub svg: bool,
    code_error: Option<Message>,
    pub lines: Vec<String>,
    pub images_missing: bool,
    pub images_pending: bool,
}

impl Notes {
    fn messages(self) -> Vec<Message> {
        let mut lines: Vec<_> = self.lines.into_iter().map(Message::Plain).collect();
        if self.images_missing || self.images_pending {
            lines.push(notice!("Some pictures could not be loaded and are missing from the export."));
        }
        lines
    }

    fn failure(self, message: Message) -> Message {
        Message::Series(std::iter::once(message).chain(self.messages()).collect())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Copy, Save, Preview }

enum Output {
    #[cfg(target_arch = "wasm32")]
    WebSvg(String, Notes),
    Clipboard { content: rune::ClipboardContent, success: Option<Message>, notes: Notes },
    File(String, Vec<u8>, Notes),
    Folder(Made),
    Preview(ExportPreview, Notes),
    Code(CodePreview),
}

type ResultOfJob = Result<Output, Message>;

struct PreviewTarget {
    doc: std::sync::Weak<sheet_model::Document>,
    scope: Scope,
    format: ExportFormat,
    svg: Option<(f32, bool)>,
    embed_fonts: bool,
}

impl PreviewTarget {
    fn of(ed: &Editor) -> Self {
        let format = ed.panel_format();
        Self {
            doc: Arc::downgrade(&ed.doc),
            scope: ed.export_scope(Source::Panel),
            format,
            svg: (format == ExportFormat::Svg).then_some((ed.export_scale, ed.export_outline_text)),
            embed_fonts: format == ExportFormat::Html && ed.export_embed_fonts,
        }
    }

    fn current(&self, ed: &Editor) -> bool {
        self.doc.ptr_eq(&Arc::downgrade(&ed.doc))
            && self.scope == ed.export_scope(Source::Panel)
            && self.format == ed.panel_format()
            && self.svg == (self.format == ExportFormat::Svg).then_some((ed.export_scale, ed.export_outline_text))
            && self.embed_fonts == (self.format == ExportFormat::Html && ed.export_embed_fonts)
    }
}

struct Job {
    generation: u64,
    kind: Kind,
    preview: Option<PreviewTarget>,
    done: mpsc::Receiver<ResultOfJob>,
}

/// Parked tabs drop copy and preview jobs while keeping file saves. A newer copy also invalidates a write that
/// already reached Rune, whose acknowledgement arrives on a later frame.
#[derive(Default)]
pub struct Jobs {
    pending: Vec<Job>,
    copy: Option<u64>,
    pub last_svg_notes: Vec<Message>,
    /// A page with many desktop frames only needs one scan per layout.
    mobile_page: std::cell::Cell<Option<(u64, bool)>>,
    /// Keep scene validation out of the per-frame inspector paint.
    scene: std::cell::RefCell<Option<(std::sync::Weak<Document>, NodeId, bool)>>,
}

/// Follow wrappers around a scene, but never silently discard the rest of a
/// web or mobile design just because one of its illustrations is a 3D layer.
fn scene_only(doc: &Document, root: &str) -> bool {
    let index = doc.index();
    let mut id = root;
    while let Some(element) = doc.element(id) {
        if element.attributes.contains_key(sheet_model::three::ATTRIBUTE) {
            return doc.three_scene(Some(id)).is_ok();
        }
        let mut children = index.children(id).iter().filter(|child| {
            !doc.layer_state(child).hidden && !matches!(doc.nodes.get(child), Some(Node::Text(t)) if t.text.trim().is_empty())
        });
        let Some(only) = children.next() else { return false };
        if children.next().is_some() { return false; }
        id = only;
    }
    false
}

impl Editor {
    pub(crate) fn can_export_selection(&self) -> bool {
        self.selected.as_ref().is_some_and(|id| self.doc.nodes.contains_key(id) && !self.doc.is_page_node(id))
    }

    /// Only the selected layer can opt into Three.js. A scene elsewhere on the
    /// page must never take over a web export, even with Page selected.
    pub(crate) fn scene_selection(&self) -> bool {
        let Some(id) = self.selected.as_ref() else { return false };
        if !self.additional_selection.is_empty() { return false; }
        let mut cache = self.exports.scene.borrow_mut();
        if let Some((doc, layer, scene)) = &*cache && layer == id && doc.as_ptr() == Arc::as_ptr(&self.doc) {
            return *scene;
        }
        let scene = scene_only(&self.doc, id);
        *cache = Some((Arc::downgrade(&self.doc), id.clone(), scene));
        scene
    }

    pub(crate) fn panel_format(&self) -> ExportFormat {
        if self.scene_selection() { return ExportFormat::Three; }
        if self.export_format == ExportFormat::Three { return ExportFormat::Html; }
        self.export_format
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn has_pending_export(&self) -> bool {
        !self.exports.pending.is_empty()
    }

    pub fn expo_available(&self, scope: &Scope) -> bool {
        let Ok(root) = scope.single() else { return false };
        let available = || sheet_server::mobile::available(&self.doc, &self.styled, &self.layout, root);
        if let Scope::Page(page) = scope {
            if page != &self.page { return false; }
            if let Some((version, has_mobile)) = self.exports.mobile_page.get() && version == self.version {
                return has_mobile;
            }
            let has_mobile = available();
            self.exports.mobile_page.set(Some((self.version, has_mobile)));
            return has_mobile;
        }
        available()
    }

    pub fn export_notice(&mut self, message: Option<Message>, notes: Notes) {
        let svg = notes.svg;
        let lines = notes.messages();
        if svg { self.exports.last_svg_notes = lines.clone(); }
        if !lines.is_empty() {
            self.set_notice(Message::Series(message.into_iter().chain(lines).collect()));
        } else if let Some(message) = message {
            self.set_notice(message);
        }
    }

    pub fn export_in_progress(&self, status: &str) -> bool {
        !self.exports.pending.is_empty() && status == "Preparing export…"
    }

    fn clear_export_progress(&mut self) {
        if self.exports.pending.is_empty() && self.status.as_deref() == Some("Preparing export…") {
            self.set_notice(None);
        }
    }

    pub fn park_exports(&mut self) {
        self.exports.pending.retain(|job| job.kind == Kind::Save);
        self.exports.copy = None;
        self.clear_export_progress();
    }

    pub fn close_export_preview(&mut self) {
        self.exports.pending.retain(|job| job.kind != Kind::Preview);
        self.export_preview = None;
        self.export_code_preview = None;
        self.clear_export_progress();
    }

    fn cancel_pending_copy(&mut self) {
        self.exports.copy = None;
        self.exports.pending.retain(|job| job.kind != Kind::Copy);
        self.clear_export_progress();
    }

    pub fn copy_now(&mut self, tx: &mut Tx, content: rune::ClipboardContent) {
        self.cancel_pending_copy();
        tx.copy_rich(content);
    }
}

impl App {
    pub fn cancel_pending_copy(&mut self) {
        if let Some(ed) = self.editor_mut() { ed.cancel_pending_copy(); }
    }

    fn prepare(&mut self, kind: Kind, tx: &mut Tx, files: Vec<(String, Request)>, finish: impl FnOnce(Made) -> ResultOfJob + Send + 'static) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let (send, done) = mpsc::channel();
        let Some(ed) = self.editor_mut() else { return };
        if kind != Kind::Save {
            ed.exports.pending.retain(|job| job.kind != kind);
        }
        if kind == Kind::Copy { ed.exports.copy = Some(generation); }
        let preview = (kind == Kind::Preview).then(|| PreviewTarget::of(ed));
        ed.exports.pending.push(Job { generation, kind, preview, done });
        ed.set_notice(notice!("Preparing export…"));
        tx.wake_after(Duration::from_millis(16));

        #[cfg(target_arch = "wasm32")]
        crate::web::export(self, files, move |result| {
            let _ = send.send(result.map_err(Message::Plain).and_then(finish));
        });

        #[cfg(not(target_arch = "wasm32"))]
        {
            let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
            let doc = match ed.export_document(db) {
                Ok(doc) => doc,
                Err(err) => { let _ = send.send(Err(Message::Plain(err))); return; }
            };
            // Expo packages are built on the existing worker pool. A mobile export
            // only needs the asset resolver, not the editor's decoded full-size images.
            let mobile = matches!(files.as_slice(), [(_, req)] if req.format.is_mobile());
            if let [(name, request)] = files.as_slice() && !request.format.is_image() && !mobile {
                let result = request.run(db, &doc, &ed.images).map_err(Message::Plain).and_then(|file| {
                    let mut made = Made::default();
                    made.push(name.clone(), file);
                    finish(made)
                });
                let _ = send.send(result);
                return;
            }
            let layout = if mobile { ed.mobile_layout() } else { None };
            let images = ed.images.clone();
            let wake = self.save_wake.clone();
            let worker = send.clone();
            if let Err(e) = sheet_render::workers::spawn_background(move || {
                let images = if mobile { images } else { images.synchronous() };
                let measured = layout.as_ref().map(|(s, l)| (s.as_ref(), l.as_ref()));
                let mut made = Made::default();
                let many = files.len() > 1;
                let ((result, pending), missing) = sheet_render::Images::failing(|| sheet_render::Images::awaiting(|| {
                    files.into_iter().try_for_each(|(name, request)| {
                        let file = if mobile { request.mobile(&doc, &images, measured) } else { request.image(&doc, &images) }.map_err(|e| if many {
                            notice!("{{0}} failed ({{1}}). Nothing was saved.", name, e)
                        } else { Message::Plain(e) })?;
                        made.push(name, file);
                        Ok(())
                    })
                }));
                made.notes.images_pending |= pending;
                made.notes.images_missing |= missing;
                let _ = worker.send(match result {
                    Ok(()) => finish(made),
                    Err(message) => Err(made.notes.failure(message)),
                });
                if let Some(wake) = wake { wake(); }
            }) {
                let _ = send.send(Err(notice!("Could not start the export ({{0}}). Try again.", e)));
            }
        }
    }

    fn prepare_one(&mut self, kind: Kind, tx: &mut Tx, file: (String, Request), finish: impl FnOnce(String, Vec<u8>, Notes) -> ResultOfJob + Send + 'static) {
        self.prepare(kind, tx, vec![file], move |mut made| {
            let (name, bytes) = made.files.pop().ok_or_else(|| notice!("The export stopped unexpectedly. Try again."))?;
            finish(name, bytes, made.notes)
        });
    }

    pub fn copy_svg(&mut self, source: Source, tx: &mut Tx) {
        let Some(ed) = self.editor() else { return };
        let file = ("copy.svg".into(), ed.svg_request(source));
        self.prepare_one(Kind::Copy, tx, file, |_, bytes, notes| {
            let svg = String::from_utf8(bytes).map_err(|_| notice!("Could not copy as SVG."))?;
            #[cfg(target_arch = "wasm32")]
            { Ok(Output::WebSvg(svg, notes)) }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (content, success) = crate::code_clipboard::svg_content(svg);
                Ok(Output::Clipboard { content, success: Some(success), notes })
            }
        });
    }

    pub fn preview_svg(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor() else { return };
        let scope = ed.export_scope(Source::Panel);
        let (doc, scale, outline) = (Arc::downgrade(&ed.doc), ed.export_scale, ed.export_outline_text);
        let file = ("preview.svg".into(), ed.svg_request(Source::Panel));
        self.prepare_one(Kind::Preview, tx, file, move |_, bytes, mut notes| {
            let pixels = match sheet_render::images::svg_pixels(&bytes, 640) {
                Ok(image) => image,
                Err(e) => return Err(notes.failure(notice!("Could not preview the SVG ({{0}}).", e))),
            };
            let images = ImagesShown::of(notes.images_pending, notes.images_missing);
            notes.images_pending = false;
            Ok(Output::Preview(ExportPreview { doc, scope, svg: Some((scale, outline)), pixels, images }, notes))
        });
    }

    pub fn preview_canvas(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor() else { return };
        let scope = ed.export_scope(Source::Panel);
        if scope.single().is_err() { return; }
        let doc = Arc::downgrade(&ed.doc);
        let file = ("preview.png".into(), scope.clone().request(ExportFormat::Png, 1., false, false));
        self.prepare_one(Kind::Preview, tx, file, move |_, bytes, mut notes| {
            let pixels = sheet_render::capture::decode_png(&bytes).map_err(|e| notice!("Could not preview the image ({{0}}).", e))?;
            let images = ImagesShown::of(notes.images_pending, notes.images_missing);
            notes.images_pending = false;
            Ok(Output::Preview(ExportPreview { doc, scope, svg: None, pixels, images }, notes))
        });
    }

    pub fn save_export(&mut self, tx: &mut Tx) {
        let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
        if !ed.can_export_selection() { return; }
        self.save_request(tx, ed.export_request(db));
    }

    /// The explicit PNG shortcut always captures pixels, independent of the inspector.
    pub fn export_png(&mut self, tx: &mut Tx) {
        let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
        self.save_request(tx, ed.export_request_for(db, ExportFormat::Png, Source::Layers));
    }

    fn save_request(&mut self, tx: &mut Tx, file: Result<(String, Request), String>) {
        match file {
            Ok(file) => self.prepare_one(Kind::Save, tx, file, |name, bytes, notes| Ok(Output::File(name, bytes, notes))),
            Err(err) => self.show_error(notice!("The export could not be made ({{0}}). The design is unchanged.", err).english()),
        }
    }

    pub fn save_presets(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor() else { return };
        match ed.layer_export_requests() {
            Ok(files) => self.prepare(Kind::Save, tx, files, |made| Ok(Output::Folder(made))),
            Err(err) => self.show_error(notice!("The layer could not be exported: {{0}} The design is unchanged.", err).english()),
        }
    }

    pub fn copy_png(&mut self, tx: &mut Tx) {
        let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
        if !ed.can_export_selection() || ed.panel_format() != ExportFormat::Png { return; }
        let file = match ed.export_request(db) {
            Ok(file) => file,
            Err(err) => return self.show_error(err),
        };
        self.prepare_one(Kind::Copy, tx, file, |_, bytes, notes| {
            let img = rune::ClipboardImage::from_png(bytes).ok_or_else(|| notice!("The image could not be copied (too large for the clipboard, or it could not render). Try 1× or Export…."))?;
            let success = notes.images_missing.then(|| notice!("Copied the image."));
            Ok(Output::Clipboard { content: rune::ClipboardContent::default().with_image(img), success, notes })
        });
    }

    pub fn preview_code(&mut self, tx: &mut Tx) {
        let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
        if !ed.can_export_selection() || ed.panel_format().is_image() { return; }
        let preview = CodePreview::blank(ed);
        match ed.export_request(db) {
            Ok((name, mut request)) => {
                // Never pass a binary ZIP through the text preview.
                if request.format == ExportFormat::Expo { request.format = ExportFormat::ExpoTsx; }
                self.prepare_one(Kind::Preview, tx, (name, request), move |_, bytes, _| Ok(Output::Code(preview.with(&bytes))));
            }
            Err(err) => self.show_error(err),
        }
    }

    pub fn copy_tsx(&mut self, tx: &mut Tx) {
        let (Some(ed), Ok(db)) = (self.editor(), &self.db) else { return };
        if !ed.can_export_selection() { return; }
        let (format, success, failure) = match ed.panel_format() {
            ExportFormat::Expo => (ExportFormat::ExpoTsx, notice!("Copied React Native code."), notice!("Could not copy the React Native code.")),
            ExportFormat::Tsx => (ExportFormat::Tsx, notice!("Copied React code."), notice!("Could not copy the React code.")),
            _ => return,
        };
        let file = match ed.export_request_for(db, format, Source::Panel) {
            Ok(file) => file,
            Err(error) => return self.show_error(error),
        };
        self.prepare_one(Kind::Copy, tx, file, move |_, bytes, mut notes| {
            let text = String::from_utf8(bytes).map_err(|_| failure.clone())?;
            notes.code_error = Some(failure);
            Ok(Output::Clipboard { content: rune::ClipboardContent::new(text), success: Some(success), notes })
        });
    }
}

fn copied(app: &mut App, generation: u64, ok: bool, success: Option<Message>, notes: Notes) {
    let Some(ed) = app.editor_mut().filter(|ed| ed.exports.copy == Some(generation)) else { return };
    ed.exports.copy = None;
    let message = if ok { success } else if notes.svg {
        Some(notice!("Could not copy as SVG."))
    } else if let Some(message) = &notes.code_error { Some(message.clone()) }
    else { Some(notice!("Could not copy the image. Check clipboard access.")) };
    ed.export_notice(message, notes);
}

#[cfg(target_arch = "wasm32")]
fn copy_web_svg(app: &App, generation: u64, svg: String, notes: Notes) {
    use crate::web::Change;
    let Some(handle) = app.page.as_ref().map(|p| p.handle.clone()) else { return };
    wasm_bindgen_futures::spawn_local(async move {
        let rich = sheet_web::copy_svg(&svg).await.is_ok();
        handle.change(move |app, tx| {
            if rich {
                copied(app, generation, true, Some(notice!("Copied as SVG.")), notes);
            } else if app.editor().is_some_and(|ed| ed.exports.copy == Some(generation)) {
                // A browser may accept plain text but not image/svg+xml. Never
                // retry a write superseded by another copy or a tab change.
                tx.copy_then(svg, move |app: &mut App, result, _| {
                    copied(app, generation, result.is_ok(), Some(notice!("The browser copied the SVG as plain text only.")), notes);
                });
            }
        });
    });
}

#[cfg(target_arch = "wasm32")]
fn poll_background(app: &mut App) -> bool {
    let mut changed = false;
    for ed in &mut app.background {
        let mut ed_changed = false;
        for job in std::mem::take(&mut ed.exports.pending) {
            if job.kind != Kind::Save { continue; }
            let result = match job.done.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    ed.exports.pending.push(job);
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => Err(notice!("The export stopped unexpectedly. Try again.")),
            };
            ed_changed = true;
            match result {
                Err(e) => ed.set_notice(Message::Series(vec![notice!("Could not prepare the export."), e])),
                Ok(Output::File(name, bytes, notes)) => crate::files::download(ed, vec![(name, bytes)], notes),
                Ok(Output::Folder(made)) => crate::files::download(ed, made.files, made.notes),
                _ => {}
            }
        }
        if ed_changed {
            ed.clear_export_progress();
            changed = true;
        }
    }
    changed
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    #[cfg(target_arch = "wasm32")]
    let mut changed = poll_background(app);
    #[cfg(not(target_arch = "wasm32"))]
    let mut changed = false;
    let Some(ed) = app.editor_mut() else { return changed };
    for job in std::mem::take(&mut ed.exports.pending) {
        #[cfg(not(target_arch = "wasm32"))]
        if job.kind == Kind::Save && app.save_dialog_open {
            if let Some(ed) = app.editor_mut() { ed.exports.pending.push(job); }
            continue;
        }
        let result = match job.done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(ed) = app.editor_mut() { ed.exports.pending.push(job); }
                tx.wake_after(Duration::from_millis(40));
                continue;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(notice!("The export stopped unexpectedly. Try again.")),
        };
        changed = true;
        let Some(ed) = app.editor_mut() else { break };
        match result {
            Err(e) => {
                if job.kind == Kind::Copy { ed.exports.copy = None; }
                if job.preview.as_ref().is_none_or(|target| target.current(ed)) {
                    ed.set_notice(Message::Series(vec![notice!("Could not prepare the export."), e]));
                }
            }
            #[cfg(target_arch = "wasm32")]
            Ok(Output::WebSvg(svg, notes)) => copy_web_svg(app, job.generation, svg, notes),
            Ok(Output::Clipboard { content, success, notes }) => {
                tx.copy_rich_then(content, move |s: &mut App, result, _| copied(s, job.generation, result.is_ok(), success, notes));
            }
            Ok(Output::File(name, bytes, notes)) => crate::files::save(app, tx, name, bytes, notes),
            Ok(Output::Folder(made)) => crate::files::save_all(app, tx, made),
            Ok(Output::Preview(preview, notes)) => {
                if preview.current(ed) {
                    ed.export_preview = Some(preview);
                    ed.export_notice(None, notes);
                }
            }
            Ok(Output::Code(preview)) => {
                if preview.current(ed) { ed.export_code_preview = Some(preview); }
            }
        }
    }
    if changed && let Some(ed) = app.editor_mut() { ed.clear_export_progress(); }
    changed
}
