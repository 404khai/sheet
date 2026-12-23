//! The right panel's other tabs: comments pinned to layers, saved versions, and export.

use rune::{Color, El, ScrollSpec, col, el, row, text_input};

use crate::App;
use crate::editor::{Editor, ExportFormat};
use crate::theme::{Theme, ty};
use crate::icons::icon;
use crate::widgets::{Seg, field_input, ghost, label, primary, segmented};

pub fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn card(t: &Theme) -> El {
    col().w_full().gap(6.0).padding(10.0).radius(8.0).fill(t.well)
}

pub fn history(t: &Theme, ed: &Editor) -> El {
    let input = text_input(&ed.version_name, ty::SM)
        .key("version-name")
        .label("Version name")
        .w_full()
        .color(t.ink)
        .placeholder("Version name", t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.version_name)))
        .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.save_version(db)));
    let target = ed.target_name();
    let versions = if ed.versions.len() == 1 { "1 version".to_owned() } else { format!("{} versions", ed.versions.len()) };
    let mut body = col().w_full().gap(8.0).px(12.0).py(10.0)
        .child(row().w_full().gap(6.0).items_center()
            .child(icon("branch", 13.0, t.muted_fg))
            .child(label(target.clone(), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
            .child(label(versions, ty::XS, t.muted_fg)))
        .child(field_input(t, input, "version-name"))
        .child(if ed.dirty {
            primary(t, "version/save", format!("Save version of {target}")).on_press(|s: &mut App| s.with_editor(|e, db| e.save_version(db)))
        } else {
            row().key("version/save").h(28.0).px(12.0).radius(8.0).items_center().justify_center().fill(t.well).child(label("No changes to commit", ty::MEDIUM, t.muted_fg.alpha(0.7)))
        });
    body = body.child(crate::repository::connection(t, ed));
    body = body.child(row().w_full().items_center()
        .child(label("Drafts", ty::MEDIUM, t.ink).grow(1.0))
        .child(ghost(t, "draft/new", "New draft").on_press(|a: &mut App| a.with_editor(|e, db| e.create_branch(db)))));
    for draft in &ed.branches {
        let current = ed.branch.as_ref().is_some_and(|b| b.id == draft.id);
        let proposed = draft.status == sheet_db::branches::Status::Proposed;
        let open = draft.id.clone();
        let review = open.clone();
        body = body.child(card(t)
            .child(label(draft.name.clone(), ty::MEDIUM, t.ink).wrap().w_full())
            .child(label(if proposed { "Proposed" } else { "In progress" }, ty::XS, if proposed { t.accent } else { t.muted_fg }))
            .children((!draft.description.is_empty()).then(|| label(draft.description.clone(), ty::SM, t.muted_fg).wrap().w_full()))
            .child(row().w_full().gap(4.0).items_center()
                .child(ghost(t, &format!("draft/open/{open}"), if current { "Back to Main" } else { "Open" })
                    .on_press(move |a: &mut App| a.with_editor(|e, db| e.switch_branch(db, (!current).then_some(open.as_str())))))
                .child(ghost(t, &format!("draft/review/{review}"), "Review")
                    .on_press(move |a: &mut App| a.with_editor(|e, db| e.review_branch(db, &review, None))))
                .child(el().grow(1.0))
                .child(crate::repository::compare_draft(t, draft))));
    }
    body = body.child(label("Versions", ty::MEDIUM, t.ink));
    if ed.versions.is_empty() {
        let hint = if ed.branch.is_some() { "No saved versions in this draft yet. Save one to keep a point you can go back to." } else { "No saved versions yet. Save one to keep a point you can go back to; applying a draft saves one too." };
        body = body.child(label(hint, ty::XS, t.muted_fg).wrap().w_full());
    }
    // A timeline: a dot per commit on a rail, newest at the top.
    let last = ed.versions.len().saturating_sub(1);
    for (k, v) in ed.versions.iter().enumerate() {
        let id = v.id.clone();
        let confirming = ed.confirm_restore.as_deref() == Some(v.id.as_str());
        let rail = col().w(14.0).h_full().items_center()
            .child(el().w(1.5).h(10.0).fill(if k == 0 { Color::TRANSPARENT } else { t.line }))
            .child(el().size(9.0, 9.0).radius(5.0).fill(if k == 0 { t.accent } else { t.surface }).border(1.5, if k == 0 { t.accent } else { t.muted_fg.alpha(0.6) }))
            .child(el().w(1.5).grow(1.0).fill(if k == last { Color::TRANSPARENT } else { t.line }));
        let mut entry = col().grow(1.0).min_w(0.0).gap(4.0).py(6.0)
            .child(row().w_full().items_center().gap(6.0)
                .child(label(v.message.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
                .child(label(ago(v.created_at), ty::XS, t.muted_fg)))
            .child(row().w_full().items_center().gap(8.0)
                .child(label(format!("+{}", v.added), ty::MONO_XS, t.success))
                .child(label(format!("−{}", v.removed), ty::MONO_XS, t.destructive))
                .child(label(format!("~{}", v.changed), ty::MONO_XS, t.muted_fg))
                .child(el().grow(1.0))
                .child(crate::repository::compare_version(t, ed, k))
                .child(ghost(t, &format!("version/restore/{}", v.id), if confirming { "Check out now?" } else { "Check out" })
                    .help("Put the design back as it was in this version. Save a version first to keep what is there now.")
                    .fill(if confirming { t.destructive.alpha(0.15) } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.restore_version(db, &id)))));
        for comment in ed.comments.iter().filter(|c| matches!(
            &c.status, sheet_db::comments::Status::Resolved { version_id: Some(version), .. } if version == &v.id
        )) {
            let comment_id = comment.id.clone();
            entry = entry.child(ghost(t, &format!("version/comment/{comment_id}"), format!("Resolved · {}", comment.node_label))
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.open_comment(db, &comment_id))));
        }
        body = body.child(row().key(format!("version/{}", v.id)).w_full().gap(8.0).child(rail).child(entry));
    }
    col().key("history").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

/// Text-only options for a segmented control.
fn segs(options: &[(&str, &str)]) -> Vec<Seg> {
    options.iter().map(|(id, text)| Seg { id: (*id).to_owned(), icon: None, label: (*text).to_owned(), help: None }).collect()
}

pub struct ExportPreview {
    doc: std::sync::Weak<sheet_model::Document>,
    root: Option<String>,
    pub(crate) pixels: rune::Pixels,
    /// Whether it shows every image; one still loading redraws it when it arrives.
    pub(crate) images: ImagesShown,
}

/// The start of the code the Export tab would write, for the settings it was made with.
pub struct CodePreview {
    doc: std::sync::Weak<sheet_model::Document>,
    root: Option<String>,
    format: ExportFormat,
    tailwind: bool,
    embed_fonts: bool,
    text: String,
}

/// Lines of code the preview shows; the file holds all of it.
const CODE_PREVIEW_LINES: usize = 60;
const CODE_PREVIEW_COLUMNS: usize = 512;

impl CodePreview {
    fn of(ed: &Editor, db: &sheet_db::Db) -> Result<CodePreview, String> {
        let (bytes, _) = ed.export_file(db)?;
        let text = String::from_utf8_lossy(&bytes);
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
        if total > CODE_PREVIEW_LINES {
            shown.push_str(&format!("\n… {} more lines in the file", total - CODE_PREVIEW_LINES));
        }
        Ok(CodePreview {
            doc: std::sync::Arc::downgrade(&ed.doc), root: export_root(ed), format: ed.export_format,
            tailwind: ed.export_tailwind, embed_fonts: ed.export_embed_fonts, text: shown,
        })
    }

    fn current(&self, ed: &Editor) -> bool {
        self.format == ed.export_format
            && self.tailwind == ed.export_tailwind
            && self.embed_fonts == ed.export_embed_fonts
            && self.root == export_root(ed)
            && std::sync::Weak::ptr_eq(&self.doc, &std::sync::Arc::downgrade(&ed.doc))
    }
}

fn export_root(ed: &Editor) -> Option<String> {
    if ed.export_selection { ed.selected.clone().or_else(|| ed.page.clone()) } else { ed.page.clone() }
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
                let style = if f.style == "italic" { " italic" } else { "" };
                let mut line = format!("{family} {}{style}", f.weight);
                if f.fallback { line.push_str(&format!(" → {}", f.rendered.join(", "))); }
                if web { line.push_str(if f.embedded { " · embedded" } else { " · required" }); }
                rows.push((line, f.fallback || embed && !f.embedded));
            }
        }
    }
    let issues = sheet_render::capture::export_image_issues(&ed.styled, &ed.layout, &ed.images, root);
    for issue in &issues {
        rows.push((format!("{} · image {}", ed.doc.layer_name(&issue.node_id), issue.reason), true));
    }
    if rows.is_empty() { return None; }
    let mut info = col().key("export/check").w_full().gap(5.0).padding(9.0).radius(8.0).fill(t.field)
        .child(label(if issues.is_empty() { "Fonts" } else { "Export checks" }, ty::MEDIUM, t.ink));
    let mut details = col().key("export/requirements").w_full().max_h(125.0).gap(5.0).scroll(ScrollSpec::default());
    for (i, (message, warning)) in rows.into_iter().enumerate() {
        details = details.child(label(message, ty::XS, if warning { t.destructive } else { t.muted_fg }).key(format!("export/requirement/{i}")).wrap().w_full());
    }
    info = info.child(details);
    if !issues.is_empty() {
        info = info.child(label("Affected images may be missing. Check the source before sharing.", ty::XS, t.ink).wrap().w_full());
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
            ImagesShown::Loading => Some("Some images are still loading; they appear here when they arrive.".into()),
            ImagesShown::Failed => Some(format!("Some images could not load. {again} to try them again.")),
        }
    }
}

/// Draws the canvas preview of `root`. Remote images still loading are left out and drawn
/// in when they arrive ([`refresh_awaiting_export_preview`]); the UI never waits on them.
pub(crate) fn draw_export_preview(ed: &mut Editor, root: Option<String>) {
    let ((preview, awaiting), failed) = sheet_render::Images::failing(|| sheet_render::Images::awaiting(|| image_preview(ed, root.as_deref())));
    match preview {
        Ok(pixels) => ed.export_preview = Some(ExportPreview { doc: std::sync::Arc::downgrade(&ed.doc), root, pixels, images: ImagesShown::of(awaiting, failed) }),
        Err(err) => ed.status = Some(format!("Could not preview the image ({err}).")),
    }
}

/// Redraws a canvas preview drawn while images were loading, if it still shows the design.
pub fn refresh_awaiting_export_preview(ed: &mut Editor) {
    let Some(preview) = ed.export_preview.as_ref().filter(|p| p.images == ImagesShown::Loading) else { return };
    if std::sync::Weak::ptr_eq(&preview.doc, &std::sync::Arc::downgrade(&ed.doc)) {
        let root = preview.root.clone();
        draw_export_preview(ed, root);
    }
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
    save_export(s, tx);
    if let Some(e) = s.editor_mut() { (e.export_format, e.export_selection) = before; }
}

fn save_export(s: &mut App, tx: &mut rune::Tx) {
    let Some(e) = s.editor() else { return };
    let Ok(db) = &s.db else { return };
    let (bytes, name) = match e.export_file(db) {
        Ok(export) => export,
        Err(err) => {
            if let Some(e) = s.editor_mut() {
                e.status = Some(format!("The export could not be made ({err}). The design is unchanged."));
            }
            return;
        }
    };
    let options = rune::FileDialogOptions { title: "Export".into(), file_name: Some(name), ..Default::default() };
    tx.save_file(options, move |s: &mut App, result, _| {
        let message = match result {
            Ok(Some(path)) => Some(match std::fs::write(&path, &bytes) {
                Ok(()) => format!("Exported {}.", path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()),
                Err(e) => format!("Could not write {} ({e}).", path.display()),
            }),
            Ok(None) => None,
            Err(err) => Some(format!("The save dialog could not open ({err}).")),
        };
        if let Some(e) = s.editor_mut() {
            e.status = message;
        }
    });
}

pub fn export(t: &Theme, ed: &Editor) -> El {
    let image = ed.export_format.is_image();
    let code = matches!(ed.export_format, ExportFormat::Tsx | ExportFormat::Jsx);
    let group = segmented(t, "export/group", segs(&[("image", "Image"), ("code", "Code")]),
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
        .map(|f| Seg { id: f.ext().to_owned(), icon: None, label: f.ext().to_uppercase(), help: None })
        .collect();
    let formats = segmented(t, "export/format", formats, ed.export_format.ext(), |s: &mut App, id, _| {
        if let (Some(e), Some(f)) = (s.editor_mut(), ExportFormat::ALL.into_iter().find(|f| f.ext() == id)) {
            e.export_format = f;
        }
    });
    let mut body = col().key("export/body").w_full().gap(10.0).px(12.0).py(10.0).child(group).child(formats);
    if matches!(ed.export_format, ExportFormat::Html | ExportFormat::Tsx | ExportFormat::Jsx) {
        let styling = segmented(t, "export/styling", segs(&[("css", "CSS"), ("tailwind", "Tailwind")]), if ed.export_tailwind { "tailwind" } else { "css" }, |s: &mut App, id, _| {
            if let Some(e) = s.editor_mut() {
                e.export_tailwind = id == "tailwind";
            }
        });
        body = body.child(label("Styling", ty::LABEL, t.muted_fg).key("export/styling-label")).child(styling);
    }
    if image || code || ed.export_format == ExportFormat::Html {
        let what = segmented(t, "export/what", segs(&[("page", "Page"), ("selection", "Selection")]), if ed.export_selection { "selection" } else { "page" }, |s: &mut App, id, _| {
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
            body = body.child(label("Scale", ty::LABEL, t.muted_fg).key("export/scale-label")).child(scales);
        }
        body = if ed.selected.is_some() {
            body.child(label("Export area", ty::LABEL, t.muted_fg).key("export/area-label")).child(what)
        } else {
            body.child(label("Current page", ty::SM, t.ink).key("export/current-page-label"))
        };
        if ed.export_selection && !ed.additional_selection.is_empty() {
            body = body.child(label("Group the selected layers to export them together, or choose Page.", ty::SM, t.ink).key("export/group-note").wrap().w_full())
                .child(ghost(t, "export/group-layers", "Group selection").on_press(|a: &mut App| a.with_editor(|e, db| e.group(db))));
            return col().key("export").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body);
        }
        if !image {
            let scope = if ed.export_selection && ed.selected.is_some() {
                "Only the selected layer and its contents.".to_owned()
            } else {
                let page = ed.doc.pages().into_iter().find(|p| p.id == ed.page).map(|p| p.name).unwrap_or_default();
                format!("Only {page}.")
            };
            body = body.child(label(format!("{scope} Local images are embedded."), ty::XS, t.muted_fg).key("export/scope-label").wrap().w_full());
            if code {
                body = body.child(label("React components keep their props. TSX includes types.", ty::XS, t.muted_fg).key("export/code-note").wrap().w_full());
            } else {
                body = body.child(crate::inspector::checkbox(t, "export/embed-fonts", "Embed licensed fonts", ed.export_embed_fonts, |s, on| {
                    if let Some(e) = s.editor_mut() { e.export_embed_fonts = on; }
                }).key("export/embed-fonts-row").help("Package supported Inter, IBM Plex Mono and Space Mono faces with their licenses. System fonts are never copied."));
                if ed.export_tailwind {
                    body = body.child(label("The Tailwind browser script needs an internet connection.", ty::XS, t.muted_fg).key("export/tailwind-note").wrap().w_full());
                }
            }
            if ed.export_selection && ed.selected.as_deref().and_then(|id| ed.doc.nodes.get(id)).and_then(sheet_model::Node::parent_id).is_some() {
                body = body.child(label("The parent isn’t included. Check inherited styles and layout in the destination.", ty::XS, t.muted_fg).key("export/parent-note").wrap().w_full());
            }
        }
        body = body.children(export_check(t, ed, export_root(ed).as_deref(), !image));
    } else {
        body = body.child(label("The full document, including every page. Local assets remain references.", ty::XS, t.muted_fg).key("export/full-document-label").wrap().w_full());
    }
    let save = primary(t, "export/save", "Export…").on_press(save_export);
    let mut actions = row().key("export/actions").gap(6.0).flex_wrap().child(save);
    if ed.export_format == ExportFormat::Png {
        actions = actions.child(ghost(t, "export/copy", "Copy PNG").on_press(|s: &mut App, tx: &mut rune::Tx| {
            s.with_editor(|e, db| match e.export_file(db).ok().and_then(|(bytes, _)| rune::ClipboardImage::from_png(bytes)) {
                Some(img) => tx.copy_rich(rune::ClipboardContent::default().with_image(img)),
                None => e.status = Some("The image could not be copied (too large for the clipboard, or it could not render). Try 1× or Export….".into()),
            });
        }));
    }
    if image {
        let root = if ed.export_selection { ed.selected.as_ref().or(ed.page.as_ref()) } else { ed.page.as_ref() };
        actions = actions.child(ghost(t, "export/preview", "Canvas preview").on_press(|s: &mut App| {
            let Some(ed) = s.editor_mut() else { return };
            let root = if ed.export_selection { ed.selected.clone().or_else(|| ed.page.clone()) } else { ed.page.clone() };
            // Preview again is how a failed image is retried; it fetches in the background.
            ed.images.retry_failed();
            draw_export_preview(ed, root);
        }));
        if let Some(preview) = ed.export_preview.as_ref().filter(|preview| {
            preview.root.as_ref() == root && std::sync::Weak::ptr_eq(&preview.doc, &std::sync::Arc::downgrade(&ed.doc))
        }) {
            body = body.child(label("Canvas preview", ty::XS, t.muted_fg).key("export/preview-label")).child(el().key("export/image-preview").w_full().h(144.0)
                .fill(t.well).pixels_fit(&preview.pixels, rune::SurfaceFit::Fit));
            if let Some(note) = preview.images.note("Click Canvas preview") {
                body = body.child(label(note, ty::XS, t.muted_fg).key("export/preview-note").wrap().w_full());
            }
        }
        match ed.export_format {
            ExportFormat::Webp => body = body.child(label("WebP keeps transparency, like PNG. JPG flattens alpha over white.", ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            ExportFormat::Svg => body = body.child(label("Vector SVG: boxes, borders, gradients, icons, images and text stay editable. Shaders and blur need PNG.", ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            ExportFormat::Pdf => body = body.child(label("One PDF page at the chosen scale, as a flattened image. Use SVG for editable vectors.", ty::XS, t.muted_fg).key("export/format-note").wrap().w_full()),
            _ => {}
        }
    } else {
        actions = actions.child(ghost(t, "export/code-preview", "Preview").on_press(|s: &mut App| {
            s.with_editor(|ed, db| match CodePreview::of(ed, db) {
                Ok(preview) => ed.export_code_preview = Some(preview),
                Err(err) => ed.status = Some(format!("Could not preview the code ({err}). The design is unchanged.")),
            });
        }));
        if let Some(preview) = ed.export_code_preview.as_ref().filter(|p| p.current(ed)) {
            body = body.child(
                col().key("export/code-preview-box").w_full().h(220.0).padding(8.0).radius(8.0).fill(t.well)
                    .scroll(ScrollSpec::default())
                    .label("Code preview")
                    .child(label(preview.text.clone(), ty::MONO_XS, t.ink).wrap().w_full()),
            );
        }
    }
    body = body.child(actions).child(crate::figma_import::controls(t, ed.figma_report.as_ref()).key("export/import-report"));
    col().key("export").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

fn short_value(v: Option<&serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => "removed".into(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => {
            let t = other.to_string();
            if t.chars().count() > 80 { format!("{}…", t.chars().take(79).collect::<String>()) } else { t }
        }
    }
}

/// The shared modal supplies the backdrop. Its child needs a definite height
/// so the list can scroll without displacing the decision buttons.
pub fn review(t: &Theme, ed: &Editor, window: (f32, f32)) -> Option<El> {
    use crate::review::{PAGE_SIZE, summary};
    use sheet_model::merge::Side;
    let r = ed.review.as_ref()?;
    let open = r.comparison.unresolved.iter().filter(|id| !r.picks.contains_key(*id)).count();
    let mut list = col().w_full().gap(8.0);
    for c in r.comparison.conflicts.iter().filter(|c| r.comparison.unresolved.contains(&c.id)) {
        let picked = r.picks.get(&c.id).copied();
        let what = if ed.doc.nodes.contains_key(&c.target_id) { ed.doc.layer_name(&c.target_id) } else { c.target_id.clone() };
        let side = |key: &str, name: &str, value: String, s: Side| {
            let id = c.id.clone();
            col().key(format!("review/{key}/{}", c.id)).grow(1.0).min_w(0.0).gap(4.0).padding(8.0).radius(6.0).focusable(true)
                .role("button").label(format!("{name} · {value}")).a11y_selected(picked == Some(s))
                .fill(if picked == Some(s) { t.accent.alpha(0.14) } else { t.surface })
                .border(1.0, if picked == Some(s) { t.accent } else { t.line })
                .child(label(if picked == Some(s) { format!("✓ {name}") } else { name.to_owned() }, ty::XS, t.muted_fg))
                .child(label(value, ty::SM, t.ink).wrap().w_full())
                .on_press(move |a: &mut App| {
                    if let Some(e) = a.editor_mut() {
                        e.pick_side(Some(&id), s);
                    }
                })
        };
        list = list.child(
            card(t)
                .child(label(format!("{what} · {}", c.path), ty::XS, t.muted_fg).truncate().w_full())
                .child(row().w_full().gap(6.0)
                    .child(side("main", "Main design", short_value(c.main.as_ref()), Side::Main))
                    .child(side("branch", "This draft", short_value(c.draft.as_ref()), Side::Branch))),
        );
    }
    let conflicts = r.comparison.unresolved.len();
    let pages = r.changes.len().div_ceil(PAGE_SIZE);
    list = list.child(label("All proposed changes", ty::MEDIUM, t.ink));
    for change in r.changes.iter().skip(r.page * PAGE_SIZE).take(PAGE_SIZE) {
        list = list.child(card(t)
            .child(label(change.location.clone(), ty::XS, t.muted_fg).wrap().w_full())
            .child(label(change.detail.clone(), ty::SM, t.ink).wrap().w_full()));
    }
    let dismiss = |a: &mut App| {
        if let Some(e) = a.editor_mut() { e.review = None; }
    };
    let heading = format!("Review {}", r.comparison.draft.name);
    let mut panel = col().size((window.0 - 32.0).clamp(300.0, 640.0), (window.1 - 32.0).clamp(280.0, 620.0))
        .key("review/content").role("dialog").label(heading.clone()).modal(true, dismiss)
        .padding(18.0).gap(10.0)
        .child(label(heading, ty::TITLE, t.ink).truncate().w_full())
        .child(label(format!("{} · Applying merges the whole draft into Main.", summary(&r.changes)), ty::SM, t.muted_fg).wrap().w_full());
    if conflicts > 0 {
        panel = panel.child(row().w_full().gap(6.0).items_center()
            .child(ghost(t, "review/all-main", "Keep all Main").on_press(|a: &mut App| {
                if let Some(e) = a.editor_mut() { e.pick_side(None, Side::Main); }
            }))
            .child(ghost(t, "review/all-branch", "Use all draft").on_press(|a: &mut App| {
                if let Some(e) = a.editor_mut() { e.pick_side(None, Side::Branch); }
            }))
            .child(label(format!("{open} of {conflicts} unresolved"), ty::XS, t.muted_fg)));
    }
    panel = panel.child(col().key(format!("review-list/{}", r.page)).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list));
    if pages > 1 {
        let mut nav = row().w_full().gap(6.0).items_center();
        for (text, target) in [("Previous", r.page.checked_sub(1)), ("Next", (r.page + 1 < pages).then_some(r.page + 1))] {
            if let Some(page) = target {
                nav = nav.child(ghost(t, &format!("review/{text}"), text).on_press(move |a: &mut App| {
                    if let Some(r) = a.editor_mut().and_then(|e| e.review.as_mut()) { r.page = page; }
                }));
            }
        }
        panel = panel.child(nav.child(label(format!("Page {} of {pages}", r.page + 1), ty::XS, t.muted_fg)));
    }
    let mut actions = row().w_full().gap(6.0).items_center()
        .child(ghost(t, "review/discard", if r.confirm_discard { "Confirm discard" } else { "Discard draft" })
            .on_press(|a: &mut App| a.with_editor(|e, db| e.close_branch(db))))
        .child(el().grow(1.0))
        .child(ghost(t, "review/cancel", "Cancel").on_press(dismiss));
    if open == 0 {
        actions = actions.child(primary(t, "review/apply", "Apply draft to Main").on_press(|a: &mut App| a.with_editor(|e, db| e.apply_branch(db))));
    } else {
        actions = actions.child(label("Resolve conflicts to apply", ty::XS, t.muted_fg));
    }
    Some(panel.child(actions))
}
