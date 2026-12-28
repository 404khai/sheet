//! The right panel's other tabs: comments pinned to layers, and export.

use rune::{Color, El, ScrollSpec, col, el, row};

use crate::App;
use crate::editor::{Editor, ExportFormat};
use crate::export::{Scope, Source};
use crate::theme::{Theme, ty};
use crate::widgets::{Seg, ghost, label, primary, segmented};

pub fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    match secs {
        0..=59 => tr!("just now").into(),
        60..=3599 => tr!("{{0}}m ago", secs / 60),
        3600..=86_399 => tr!("{{0}}h ago", secs / 3600),
        _ => tr!("{{0}}d ago", secs / 86_400),
    }
}

fn rule(t: &Theme) -> El {
    el().w_full().h(1.0).my(4.0).fill(t.line)
}

fn note(t: &Theme, text: &str) -> El {
    label(text.to_owned(), ty::XS, t.muted_fg).wrap().w_full()
}

/// Git's view of the design: what is uncommitted, then the commits that touched it.
pub fn history(t: &Theme, ed: &Editor) -> El {
    let body = col().w_full().gap(8.0).px(12.0).py(10.0);
    if crate::LINKED {
        let body = body.child(if ed.git.read.is_some() { commits(t, ed) } else {
            label("This design isn’t in a Git project on your computer.", ty::SM, t.muted_fg).wrap().w_full()
        });
        return col().key("history").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body);
    }
    let body = match &ed.files {
        None => body.child(crate::projects::library_only(t, ed)),
        Some(files) => {
            let place = crate::projects::connection(t, ed, files);
            if files.missing || (files.folder.is_none() && files.error.is_none()) {
                body.child(place)
            } else if files.error.is_some() {
                body.child(place).child(rule(t)).child(commits(t, ed))
            } else {
                body.child(commits(t, ed)).child(rule(t)).child(place)
            }
        }
    };
    col().key("history").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

/// The dot and line that join one row of the timeline to the next.
fn rail(t: &Theme, dot: El, first: bool, last: bool) -> El {
    let line = |hidden: bool| if hidden { Color::TRANSPARENT } else { t.line };
    col().w(14.0).h_full().items_center()
        .child(el().w(1.5).h(10.0).fill(line(first)))
        .child(dot.size(9.0, 9.0).radius(5.0))
        .child(el().w(1.5).grow(1.0).fill(line(last)))
}

fn commits(t: &Theme, ed: &Editor) -> El {
    use sheet_db::repository::history::Changes;
    let log = match &ed.git.read {
        Some(Ok(Some(log))) => log,
        Some(Ok(None)) => return note(t, tr!("Not a Git repository")),
        Some(Err(error)) => return label(error.clone(), ty::XS, t.destructive).wrap().w_full(),
        None => return note(t, tr!("Reading Git…")),
    };
    let (now, colour) = match log.changes {
        Changes::Uncommitted => (tr!("Uncommitted changes"), t.accent),
        Changes::None => (tr!("Everything is committed"), t.muted_fg.alpha(0.6)),
        Changes::Ignored => (tr!("Ignored by .gitignore"), t.destructive),
    };
    let on = log.branch.as_ref().map_or_else(|| tr!("No branch checked out").to_owned(), |b| tr!("On {{0}}", b));
    let mut top = row().grow(1.0).min_w(0.0).items_center().gap(6.0).py(4.0)
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(label(now, ty::MEDIUM, t.ink))
            .child(label(on.clone(), ty::XS, t.muted_fg).truncate().help_when_truncated(&on)));
    if let Some(last) = log.commits.first().filter(|_| log.changes == Changes::Uncommitted && !crate::LINKED).cloned() {
        top = top.child(crate::widgets::icon_button(t, "history/compare-now", "split-diff", tr!("See what changed since the last commit"))
            .label(tr!("See uncommitted changes"))
            .on_press(move |s: &mut App| crate::repository::compare_now(s, last.clone())));
    }
    let mut body = col().w_full().gap(8.0)
        .child(row().key("history/now").w_full().gap(8.0).child(rail(t, el().fill(colour), true, log.commits.is_empty())).child(top));
    let last = log.commits.len().saturating_sub(1);
    for (k, commit) in log.commits.iter().enumerate() {
        let confirming = ed.confirming_restore(&commit.hash);
        let (shown, before, restored) = (commit.clone(), log.commits.get(k + 1).cloned(), commit.clone());
        let short: String = commit.hash.chars().take(7).collect();
        let entry = col().grow(1.0).min_w(0.0).gap(4.0).py(6.0)
            .child(row().w_full().items_center().gap(6.0)
                .child(label(commit.subject.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0).help_when_truncated(&commit.subject))
                .child(label(ago(commit.at_ms), ty::XS, t.muted_fg)))
            .child(row().w_full().items_center().gap(8.0)
                .child(label(format!("{short} · {}", commit.author), ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
                // The files a commit holds stay on the desktop.
                .children((!crate::LINKED).then(|| crate::widgets::icon_button(t, &format!("history/compare/{}", commit.hash), "split-diff", tr!("See what this commit changed"))
                    .label(tr!("See what this commit changed"))
                    .on_press(move |s: &mut App| crate::repository::compare_commit(s, shown.clone(), before.clone()))))
                .children((!crate::LINKED).then(|| ghost(t, &format!("history/restore/{}", commit.hash), if confirming { tr!("Restore now?") } else { tr!("Restore") })
                    .help(tr!("Put the design back as it was in this commit. Nothing is committed."))
                    .fill(if confirming { t.destructive.alpha(0.15) } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut App| crate::repository::restore(s, restored.clone())))));
        let dot = el().fill(t.surface).border(1.5, t.muted_fg.alpha(0.6));
        body = body.child(row().key(format!("history/{}", commit.hash)).w_full().gap(8.0).child(rail(t, dot, false, k == last)).child(entry));
    }
    body
}

/// Text-only options for a segmented control.
fn segs(options: &[(&str, &str)]) -> Vec<Seg> {
    options.iter().map(|(id, text)| Seg { id: (*id).to_owned(), icon: None, label: (*text).to_owned(), help: None }).collect()
}

pub struct ExportPreview {
    pub(crate) doc: std::sync::Weak<sheet_model::Document>,
    pub(crate) scope: Scope,
    pub(crate) svg: Option<(f32, bool)>,
    pub(crate) pixels: rune::Pixels,
    /// Whether it shows every image; one still loading redraws it when it arrives.
    pub(crate) images: ImagesShown,
}

impl ExportPreview {
    pub(crate) fn shows(&self, doc: &std::sync::Arc<sheet_model::Document>) -> bool {
        std::ptr::eq(self.doc.as_ptr(), std::sync::Arc::as_ptr(doc))
    }

    pub fn current(&self, ed: &Editor) -> bool {
        ed.export_format.is_image()
            && self.doc.ptr_eq(&std::sync::Arc::downgrade(&ed.doc))
            && self.svg == (ed.export_format == ExportFormat::Svg).then_some((ed.export_scale, ed.export_outline_text))
            && self.scope == ed.export_scope(Source::Panel)
    }
}

/// The start of the code the Export tab would write, for the settings it was made with.
pub struct CodePreview {
    doc: std::sync::Weak<sheet_model::Document>,
    scope: Scope,
    format: ExportFormat,
    embed_fonts: bool,
    text: String,
    omitted: usize,
}

/// Lines of code the preview shows; the file holds all of it.
const CODE_PREVIEW_LINES: usize = 60;
const CODE_PREVIEW_COLUMNS: usize = 512;

impl CodePreview {
    pub(crate) fn shows(&self, doc: &std::sync::Arc<sheet_model::Document>) -> bool {
        std::ptr::eq(self.doc.as_ptr(), std::sync::Arc::as_ptr(doc))
    }

    pub(crate) fn rebind(&mut self, doc: std::sync::Weak<sheet_model::Document>) {
        self.doc = doc;
    }

    /// For the design and settings as they are now.
    pub(crate) fn blank(ed: &Editor) -> CodePreview {
        CodePreview {
            doc: std::sync::Arc::downgrade(&ed.doc), scope: ed.export_scope(Source::Panel), format: ed.export_format,
            embed_fonts: ed.export_embed_fonts, text: String::new(), omitted: 0,
        }
    }

    pub(crate) fn with(self, bytes: &[u8]) -> CodePreview {
        let text = String::from_utf8_lossy(bytes);
        let total = text.lines().count();
        // A single embedded image can be megabytes of Base64 on one line. Only
        // shape a bounded preview, while Save and Copy keep the full output.
        let mut shown = String::new();
        for (n, line) in text.lines().take(CODE_PREVIEW_LINES).enumerate() {
            if n != 0 { shown.push('\n'); }
            if let Some((end, _)) = line.char_indices().nth(CODE_PREVIEW_COLUMNS) {
                shown.push_str(&line[..end]);
                shown.push('…');
            } else {
                shown.push_str(line);
            }
        }
        CodePreview { text: shown, omitted: total.saturating_sub(CODE_PREVIEW_LINES), ..self }
    }

    pub(crate) fn current(&self, ed: &Editor) -> bool {
        self.format == ed.export_format
            && self.embed_fonts == ed.export_embed_fonts
            && self.scope == ed.export_scope(Source::Panel)
            && std::sync::Weak::ptr_eq(&self.doc, &std::sync::Arc::downgrade(&ed.doc))
    }
}

pub struct ExportCheck {
    doc: std::sync::Weak<sheet_model::Document>,
    root: Option<String>,
    embed: bool,
    fonts: Result<Vec<sheet_server::web_export::FontRequirement>, String>,
}

pub(crate) fn export_check(t: &Theme, ed: &Editor, root: Option<&str>, web: bool) -> Option<El> {
    let embed = web && ed.export_format == ExportFormat::Html && ed.export_embed_fonts;
    let doc = std::sync::Arc::downgrade(&ed.doc);
    let mut cache = ed.export_check.borrow_mut();
    if cache.as_ref().is_none_or(|c| !c.doc.ptr_eq(&doc) || c.root.as_deref() != root || c.embed != embed) {
        *cache = Some(ExportCheck {
            doc, root: root.map(str::to_owned), embed,
            fonts: sheet_server::web_export::font_requirements(&ed.doc, root, embed),
        });
    }
    let check = cache.as_ref()?;
    let mut rows = Vec::new();
    match &check.fonts {
        Err(e) => rows.push((e.clone(), true)),
        Ok(fonts) => {
            for f in fonts.iter().filter(|f| web || f.fallback) {
                let family = f.family.split(',').next().unwrap_or_default().trim().trim_matches(['"', '\'']);
                let mut line = format!("{family} {}", f.weight);
                if f.style == "italic" { line.push_str(tr!(" italic")); }
                if f.fallback { line.push_str(&format!(" → {}", f.rendered.join(", "))); }
                if web { line.push_str(if f.embedded { tr!(" · embedded") } else { tr!(" · required") }); }
                rows.push((line, f.fallback || embed && !f.embedded));
            }
        }
    }
    let issues = sheet_render::capture::export_image_issues(&ed.styled, &ed.layout, &ed.images, root);
    for issue in &issues {
        rows.push((tr!("{{0}} · image {{1}}", ed.doc.layer_name(&issue.node_id), crate::i18n::text(issue.reason)), true));
    }
    if rows.is_empty() { return None; }
    let mut info = col().key("export/check").w_full().gap(5.0).padding(9.0).radius(8.0).fill(t.field)
        .child(label(if issues.is_empty() { tr!("Fonts") } else { tr!("Export checks") }, ty::MEDIUM, t.ink));
    let mut details = col().key("export/requirements").w_full().max_h(125.0).gap(5.0).scroll(ScrollSpec::default());
    for (i, (message, warning)) in rows.into_iter().enumerate() {
        details = details.child(label(message, ty::XS, if warning { t.destructive } else { t.muted_fg }).key(format!("export/requirement/{i}")).wrap().w_full());
    }
    info = info.child(details);
    if !issues.is_empty() {
        info = info.child(label(tr!("Affected images may be missing. Check the source before sharing."), ty::XS, t.ink).wrap().w_full());
    }
    Some(info)
}

/// Whether a preview shows every image it names. Kept with the preview, so its note stays
/// as long as the pixels it describes and goes when a complete one replaces them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImagesShown {
    All,
    /// Some remote image was still loading; the preview redraws when one arrives.
    Loading,
    /// Some image could not load; drawing the preview again retries it.
    Failed,
}

impl ImagesShown {
    /// What `awaiting` and `failed` (from [`sheet_render::Images`]) say about a drawing.
    pub fn of(awaiting: bool, failed: bool) -> ImagesShown {
        if awaiting { ImagesShown::Loading } else if failed { ImagesShown::Failed } else { ImagesShown::All }
    }

    /// The line shown under the preview, if any.
    pub fn note(self, again: &str) -> Option<String> {
        match self {
            ImagesShown::All => None,
            ImagesShown::Loading => Some(tr!("Some images are still loading; they appear here when they arrive.").into()),
            ImagesShown::Failed => Some(tr!("Some images could not load. {{0}} to try them again.", again)),
        }
    }
}

/// Draws a canvas preview. Remote images still loading are left out and drawn
/// in when they arrive ([`refresh_awaiting_export_preview`]); the UI never waits on them.
fn draw_export_preview(ed: &mut Editor) {
    let scope = ed.export_scope(Source::Panel);
    let Ok(root) = scope.single() else { return };
    let ((preview, awaiting), failed) = sheet_render::Images::failing(|| sheet_render::Images::awaiting(|| image_preview(ed, root)));
    match preview {
        Ok(pixels) => ed.export_preview = Some(ExportPreview { doc: std::sync::Arc::downgrade(&ed.doc), scope, svg: None, pixels, images: ImagesShown::of(awaiting, failed) }),
        Err(err) => ed.status = Some(format!("Could not preview the image ({err}).")),
    }
}

/// Redraws a canvas preview drawn while images were loading, if it still shows the design.
/// Returns `true` when an async preview (SVG or linked canvas) must be requested again.
pub fn refresh_awaiting_export_preview(ed: &mut Editor) -> bool {
    let Some(preview) = ed.export_preview.as_ref().filter(|p| p.images == ImagesShown::Loading) else { return false };
    if !preview.current(ed) {
        ed.export_preview = None;
        return false;
    }
    if preview.svg.is_some() || crate::LINKED {
        return true;
    }
    draw_export_preview(ed);
    false
}

fn image_preview(ed: &Editor, root: Option<&str>) -> Result<rune::Pixels, String> {
    let opts = sheet_render::CaptureOptions {
        root,
        width: 1440.0,
        pixel_ratio: 1.0,
        format: sheet_render::ImageFormat::Png,
        images: &ed.images.preview(),
    };
    let capture = sheet_render::capture(ed.doc.clone(), &opts).map_err(|e| e.to_string())?;
    let rgba = image::load_from_memory(&capture.bytes).map_err(|e| e.to_string())?.into_rgba8();
    Ok(rune::Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Exports the selection, or the page when nothing is selected, as a PNG.
pub fn export_png(s: &mut App, tx: &mut rune::Tx) {
    let Some(e) = s.editor_mut() else { return };
    let before = (e.export_format, e.export_selection);
    (e.export_format, e.export_selection) = (ExportFormat::Png, true);
    s.save_export(tx);
    if let Some(e) = s.editor_mut() { (e.export_format, e.export_selection) = before; }
}

fn preview_image(s: &mut App, tx: &mut rune::Tx) {
    let Some(ed) = s.editor_mut() else { return };
    ed.images.retry_failed();
    if ed.export_format == ExportFormat::Svg { s.preview_svg(tx); }
    else if crate::LINKED { s.preview_canvas(tx); }
    else { draw_export_preview(ed); }
}

pub fn export(t: &Theme, ed: &Editor) -> El {
    let image = ed.export_format.is_image();
    let svg = ed.export_format == ExportFormat::Svg;
    let scope = ed.export_scope(Source::Panel);
    let group = segmented(t, "export/group", segs(&[("image", tr!("Image")), ("code", tr!("Code"))]),
        if image { "image" } else { "code" }, |s: &mut App, id, _| {
            if let Some(e) = s.editor_mut() {
                let was_image = e.export_format.is_image();
                if (id == "image") != was_image {
                    e.export_format = if id == "image" { ExportFormat::Png } else { ExportFormat::Html };
                }
            }
        });
    let formats: Vec<_> = ExportFormat::ALL.into_iter()
        .filter(|f| f.is_image() == image)
        .map(|f| Seg { id: f.key().to_owned(), icon: None, label: f.label().to_owned(), help: None })
        .collect();
    let formats = segmented(t, "export/format", formats, ed.export_format.key(), |s: &mut App, id, _| {
        if let (Some(e), Some(f)) = (s.editor_mut(), ExportFormat::ALL.into_iter().find(|f| f.key() == id)) {
            e.export_format = f;
        }
    });
    let mut body = col().key("export/body").w_full().gap(10.0).px(12.0).py(10.0).child(group).child(formats);
    let three = ed.export_format == ExportFormat::Three;
    if ed.export_format != ExportFormat::Json {
        let what = segmented(t, "export/what", segs(&[("page", tr!("Page")), ("selection", tr!("Selection"))]), if ed.export_selection { "selection" } else { "page" }, |s: &mut App, id, _| {
            if let Some(e) = s.editor_mut() {
                e.export_selection = id == "selection";
            }
        });
        if image {
            let scale = ed.export_scale.to_string();
            let scales = segmented(t, "export/scale", segs(&[("1", "1×"), ("2", "2×"), ("3", "3×")]), &scale, |s: &mut App, id, _| {
                if let (Some(e), Ok(scale)) = (s.editor_mut(), id.parse()) {
                    e.export_scale = scale;
                }
            });
            let title = if svg { tr!("Raster scale") } else { tr!("Scale") };
            body = body.child(label(title, ty::LABEL, t.muted_fg).key("export/scale-label")).child(scales);
            if svg {
                body = body.child(crate::inspector::checkbox(t, "export/outline-text", tr!("Outline text"), ed.export_outline_text, |s, on| {
                    if let Some(e) = s.editor_mut() { e.export_outline_text = on; }
                }).key("export/outline-text-row").help(tr!("Convert text to paths in SVG files, presets and Copy as SVG. Leave off to keep text editable.")));
            }
        }
        body = if ed.selected.is_some() {
            body.child(label(tr!("Export area"), ty::LABEL, t.muted_fg).key("export/area-label")).child(what)
        } else {
            body.child(label(tr!("Current page"), ty::SM, t.ink).key("export/current-page-label"))
        };
        if let Err(message) = scope.single() && !svg {
            body = body.child(label(message, ty::SM, t.ink).key("export/group-note").wrap().w_full())
                .child(ghost(t, "export/group-layers", tr!("Group selection")).on_press(|a: &mut App| a.with_editor(|e, db| e.group(db))));
            return col().key("export").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body);
        }
        if three {
            body = body.child(label(tr!("Export one scene as TypeScript. Install three and call mount(canvas)."), ty::XS, t.muted_fg).key("export/three-note").wrap().w_full());
        } else if !image {
            let description = match &scope {
                Scope::Selection { .. } => tr!("Only the selected layer and its contents.").to_owned(),
                Scope::Page(id) => {
                    let page = ed.doc.pages().into_iter().find(|p| p.id == *id).map(|p| p.name).unwrap_or_default();
                    tr!("Only {{0}}.", page)
                }
            };
            body = body.child(label(tr!("{{0}} Local images are embedded.", description), ty::XS, t.muted_fg).key("export/scope-label").wrap().w_full());
            if ed.export_format == ExportFormat::Html {
                body = body.child(crate::inspector::checkbox(t, "export/embed-fonts", tr!("Embed licensed fonts"), ed.export_embed_fonts, |s, on| {
                    if let Some(e) = s.editor_mut() { e.export_embed_fonts = on; }
                }).key("export/embed-fonts-row").help(tr!("Package supported Inter, IBM Plex Mono and Space Mono faces with their licenses. System fonts are never copied.")));
            }
            if let Scope::Selection { first, .. } = &scope && ed.doc.nodes.get(first).and_then(sheet_model::Node::parent_id).is_some() {
                body = body.child(label(tr!("The parent isn’t included. Check inherited styles and layout in the destination."), ty::XS, t.muted_fg).key("export/parent-note").wrap().w_full());
            }
        }
        if let Ok(root) = scope.single() {
            if !three { body = body.children(export_check(t, ed, root, !image)); }
        } else if let Scope::Selection { rest, .. } = &scope {
            body = body.child(label(tr!("{{0}} layers in one SVG, without the stage background.", rest.len() + 1), ty::SM, t.ink).key("export/multi").wrap().w_full());
        }
    } else {
        body = body.child(label(tr!("The full document, including every page. Local assets remain references."), ty::XS, t.muted_fg).key("export/full-document-label").wrap().w_full());
    }
    let save = primary(t, "export/save", tr!("Export…")).on_press(App::save_export);
    let mut actions = row().key("export/actions").gap(6.0).flex_wrap().child(save);
    if svg {
        actions = actions.child(ghost(t, "export/copy", tr!("Copy SVG")).on_press(|s: &mut App, tx: &mut rune::Tx| s.copy_svg(Source::Panel, tx)));
    } else if ed.export_format == ExportFormat::Png {
        actions = actions.child(ghost(t, "export/copy", tr!("Copy PNG")).on_press(App::copy_png));
    }
    if image {
        let title = if svg { tr!("SVG preview") } else { tr!("Canvas preview") };
        actions = actions.child(ghost(t, "export/preview", title).on_press(preview_image));
        if let Some(preview) = ed.export_preview.as_ref().filter(|preview| preview.current(ed)) {
            body = body.child(label(title, ty::XS, t.muted_fg).key("export/preview-label")).child(el().key("export/image-preview").w_full().h(144.0)
                .fill(t.well).pixels_fit(&preview.pixels, rune::SurfaceFit::Fit));
            let retry = if svg { tr!("Click SVG preview") } else { tr!("Click Canvas preview") };
            if let Some(note) = preview.images.note(retry) {
                body = body.child(label(note, ty::XS, t.muted_fg).key("export/preview-note").wrap().w_full());
            }
        }
        match ed.export_format {
            ExportFormat::Webp => body = body.child(label(tr!("WebP keeps transparency, like PNG. JPG flattens alpha over white."), ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            ExportFormat::Svg => body = body.child(label(tr!("SVG 1.1 keeps text editable unless outlined. Shader stills and smooth conic gradients use the raster scale (2× minimum)."), ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            ExportFormat::Pdf => body = body.child(label(tr!("One PDF page at the chosen scale, as a flattened image. Use SVG for editable vectors."), ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            _ => {}
        }
    } else {
        actions = actions.child(ghost(t, "export/code-preview", tr!("Preview")).on_press(App::preview_code));
        if let Some(preview) = ed.export_code_preview.as_ref().filter(|p| p.current(ed)) {
            let mut text = preview.text.clone();
            if preview.omitted > 0 { text.push_str(&tr!("\n… {{0}} more lines in the file", preview.omitted)); }
            body = body.child(
                col().key("export/code-preview-box").w_full().h(220.0).padding(8.0).radius(8.0).fill(t.well)
                    .scroll(ScrollSpec::default())
                    .label(tr!("Code preview"))
                    .child(label(text, ty::MONO_XS, t.ink).wrap().w_full()),
            );
        }
    }
    body = body.child(actions);
    if svg && !ed.exports.last_svg_notes.is_empty() {
        let mut notes = col().key("export/svg-notes").w_full().gap(5.0).padding(9.0).radius(8.0).fill(t.field)
            .child(label(tr!("Last SVG export"), ty::MEDIUM, t.ink));
        for (i, line) in ed.exports.last_svg_notes.iter().enumerate() {
            notes = notes.child(label(line.shown(), ty::XS, t.ink).key(format!("export/svg-note/{i}")).wrap().w_full());
        }
        body = body.child(notes);
    }
    body = body.child(crate::figma_import::controls(t, ed.figma_report.as_ref()).key("export/import-report"));
    col().key("export").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}
