//! The right panel's other tabs: comments pinned to layers, and export.

use rune::{Color, El, ScrollSpec, col, el, row};

use crate::App;
use crate::editor::{Editor, ExportFormat};
use crate::export::{Scope, Source};
use crate::theme::{Theme, ty};
use crate::widgets::{ghost, label};

mod export_panel;
pub use export_panel::view as export;
pub(crate) use export_panel::save_button;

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
    pub(crate) text: String,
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
    measured: Option<(u64, u64)>,
    issues: Vec<sheet_render::capture::SkippedImage>,
    expanded: bool,
}

pub(crate) fn export_check(t: &Theme, ed: &Editor, root: Option<&str>, web: bool) -> Option<El> {
    let embed = web && ed.export_format == ExportFormat::Html && ed.export_embed_fonts;
    let doc = std::sync::Arc::downgrade(&ed.doc);
    let mut cache = ed.export_check.borrow_mut();
    if cache.as_ref().is_none_or(|c| !c.doc.ptr_eq(&doc) || c.root.as_deref() != root || c.embed != embed) {
        *cache = Some(ExportCheck {
            doc, root: root.map(str::to_owned), embed,
            fonts: sheet_server::web_export::font_requirements(&ed.doc, root, embed),
            measured: None, issues: Vec::new(), expanded: false,
        });
    }
    let check = cache.as_mut()?;
    let measured = (ed.version, ed.images.generation());
    if check.measured != Some(measured) {
        check.issues = sheet_render::capture::export_image_issues(&ed.styled, &ed.layout, &ed.images, root);
        check.measured = Some(measured);
    }
    let fonts = check.fonts.as_ref();
    let count = check.issues.len() + fonts.map_or(1, |list| list.iter().filter(|f| web || f.fallback).count());
    if count == 0 { return None; }
    let substitutions = fonts.is_ok_and(|list| list.iter().any(|f| f.fallback));
    let missing = !check.issues.is_empty() || fonts.is_err();
    let title = if missing { tr!("Export checks") } else if substitutions { tr!("Font substitutions") } else { tr!("Fonts") };
    let arrow = if check.expanded { "chevron-down" } else { "chevron-right" };
    let status = if missing { "warning-triangle" } else if substitutions { "type" } else { "info" };
    let mut info = col().key("export/check").w_full().gap(5.)
        .child(row().key("export/check-toggle").w_full().h(28.).items_center().gap(7.).px(4.).radius(6.)
            .hover(t.hover).focusable(true).label(title)
            .child(crate::icons::icon(status, 14., if missing { t.destructive } else { t.muted_fg }))
            .child(label(title, ty::SM, t.ink).grow(1.).min_w(0.).truncate())
            .child(label(count.to_string(), ty::MONO_XS, t.muted_fg))
            .child(crate::icons::icon(arrow, 12., t.muted_fg))
            .on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() && let Some(check) = ed.export_check.get_mut() {
                    check.expanded = !check.expanded;
                }
            }));
    if !check.issues.is_empty() {
        info = info.child(label(tr!("Affected images may be missing. Check the source before sharing."), ty::XS, t.ink).wrap().w_full());
    }
    if !check.expanded { return Some(info); }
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
    for issue in &check.issues {
        rows.push((tr!("{{0}} · image {{1}}", ed.doc.layer_name(&issue.node_id), crate::i18n::text(issue.reason)), true));
    }
    let mut details = col().key("export/requirements").w_full().max_h(125.).gap(6.).pl(24.).scroll(ScrollSpec::default());
    for (i, (message, warning)) in rows.into_iter().enumerate() {
        let color = if warning { t.ink } else { t.muted_fg };
        details = details.child(label(message, ty::XS, color).key(format!("export/requirement/{i}")).wrap().w_full());
    }
    Some(info.child(details))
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
