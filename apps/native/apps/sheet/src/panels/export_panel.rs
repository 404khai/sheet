//! One file, its format and its destination. The file illustration is a
//! static Rune icon. Only a press on Preview asks for pixels or source.

use rune::{Color, El, Icon, ScrollSpec, TextStyle, Tx, col, el, row};

use super::{export_check, preview_image};
use crate::App;
use crate::editor::{Editor, ExportFormat as Format, slug};
use crate::export::{Scope, Source};
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{self, Felt, label};

static IMAGE: Icon = Icon::svg("export/image", include_str!("../../icons/export/image.svg"));
static CODE: Icon = Icon::svg("export/code", include_str!("../../icons/export/code.svg"));
static MOBILE: Icon = Icon::svg("export/mobile", include_str!("../../icons/export/mobile.svg"));
static VECTOR: Icon = Icon::svg("export/vector", include_str!("../../icons/export/vector.svg"));
static DOCUMENT: Icon = Icon::svg("export/document", include_str!("../../icons/export/document.svg"));
static SCENE: Icon = Icon::svg("export/scene", include_str!("../../icons/export/scene.svg"));
static DOWNLOAD: Icon = Icon::svg("export/download", r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v10m-4-4 4 4 4-4M3 12.5V15q0 2 2 2h10q2 0 2-2v-2.5"/></svg>"#);

fn rule(t: &Theme) -> El { el().w_full().h(1.).fill(t.edge).inert() }

fn hint(t: &Theme, message: impl rune::IntoTextStr) -> El {
    label(message, ty::XS, t.muted_fg).w_full().wrap()
}

/// A file on the same dot grid as the empty canvas. The preview, when
/// requested, takes the place of the illustration and keeps the file name.
fn artwork(t: &Theme, format: Format, compact: bool) -> El {
    let (key, art) = match format {
        Format::Expo | Format::ExpoTsx => ("mobile", &MOBILE),
        Format::Svg => ("vector", &VECTOR),
        Format::Pdf => ("document", &DOCUMENT),
        Format::Three => ("scene", &SCENE),
        Format::Png | Format::Jpg | Format::Webp => ("image", &IMAGE),
        _ => ("code", &CODE),
    };
    let marks = || {
        let mark = || icon("plus", 10., t.ink.alpha(0.35));
        row().w_full().justify_between().child(mark()).child(mark())
    };
    let height = if compact { 94. } else { 132. };
    el().key("export/art").w_full().h(height).radius(13.).clip_rounded(13.).center().inert().a11y_hidden()
        .child(widgets::blank_canvas(t).absolute(0., 0.).opacity(if t.dark { 0.62 } else { 0.78 }))
        .child(col().absolute(0., 0.).w_full().h_full().padding(9.).justify_between().child(marks()).child(marks()))
        .child(rune::icon(art, height - 8.).key(key)
            .transition(rune::Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT))
}

fn close_preview(t: &Theme) -> El {
    widgets::icon_button(t, "export/close-preview", "close", tr!("Close preview"))
        .label(tr!("Close preview")).on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() { ed.close_export_preview(); }
        })
}

fn preview(t: &Theme, ed: &Editor, f: Format, compact: bool) -> El {
    let heading = |title| row().w_full().items_center().justify_between().pl(6.)
        .child(label(title, ty::LABEL, t.muted_fg).key("export/preview-label"))
        .child(close_preview(t));
    if let Some(preview) = ed.export_preview.as_ref().filter(|p| p.current(ed)) {
        let svg = f == Format::Svg;
        let title = if svg { tr!("SVG preview") } else { tr!("Canvas preview") };
        let mut frame = col().w_full().gap(6.).child(heading(title))
            .child(el().key("export/image-preview").w_full().h(170.).radius(11.).clip_rounded(11.).fill(t.well)
                .pixels_fit(&preview.pixels, rune::SurfaceFit::Fit));
        if let Some(note) = preview.images.note(tr!("Click Preview")) {
            frame = frame.child(hint(t, note).key("export/preview-note"));
        }
        return frame;
    }
    if let Some(preview) = ed.export_code_preview.as_ref().filter(|p| p.current(ed)) {
        let mut text = preview.text.clone();
        if preview.omitted > 0 { text.push_str(&tr!("\n… {{0}} more lines in the file", preview.omitted)); }
        use rune_kit_core::syntax::{Highlighter, SyntaxTheme};
        let lang = if f.is_mobile() { "tsx" } else { f.ext() };
        let highlights = Highlighter::builtin().highlight(Some(lang), &text);
        let spans = SyntaxTheme::neutral(t.dark).spans(&highlights, 0);
        let code = label(text, TextStyle { line_height: 16., ..ty::MONO_XS }, t.ink)
            .spans(spans).nowrap().selectable(true);
        return col().w_full().gap(6.).child(heading(if f.is_mobile() { "App.tsx" } else { tr!("Code preview") }))
            .child(col().key("export/code-preview-box").w_full().h(192.).padding(10.).radius(11.).fill(t.well)
                .scroll_xy().scroll_edge_fade(8.).label(tr!("Code preview")).child(code));
    }
    artwork(t, f, compact)
}

fn file(t: &Theme, ed: &Editor, format: Format, scope: &Scope, compact: bool) -> El {
    let base = match scope {
        Scope::Selection { first, rest } if rest.is_empty() && format != Format::Json => ed.layer_file_base(first),
        _ => slug(&ed.design.name),
    };
    let extension = format!(".{}", format.ext());
    let name = format!("{base}{extension}");
    let title = TextStyle { size: 15., weight: 580., ..ty::TITLE };
    let filename = row().key("export/filename").w_full().items_center().justify_center().label(name.clone())
        .child(label(base, title, t.ink).min_w(0.).shrink().truncate().help_when_truncated(&name))
        .child(label(extension, TextStyle { weight: 460., ..title }, t.muted_fg));
    let description = match scope {
        _ if format == Format::Three => format!("{} · TypeScript", detail(format)),
        _ if format == Format::Json => tr!("All pages").to_owned(),
        Scope::Selection { rest, .. } if !rest.is_empty() => tr!("{{0}} layers", rest.len() + 1),
        Scope::Selection { first, .. } if format.is_image() && format != Format::Svg => {
            ed.layout.by_node.get(first).map(|&i| {
                let [_, _, w, h] = ed.layout.boxes[i].rect;
                format!("{:.0} × {:.0} px", w * ed.export_scale, h * ed.export_scale)
            }).unwrap_or_else(|| tr!("Selection").to_owned())
        }
        Scope::Selection { .. } if format.is_mobile() => tr!("This frame and linked screens").into(),
        Scope::Page(_) if format.is_mobile() => tr!("Mobile frames on this page").into(),
        Scope::Page(_) => tr!("Current page").into(),
        _ => tr!("Selection").into(),
    };
    let subtitle = label(description, ty::XS, t.muted_fg).truncate();
    let subtitle = match format {
        Format::Three => subtitle.key("export/format/three").help(tr!("Export one scene as TypeScript. Install three and call mount(canvas).")),
        _ if format.is_mobile() => subtitle.key("export/expo-note"),
        _ => subtitle.key("export/scope-label"),
    };
    col().key("export/file").w_full().gap(10.).items_center()
        .child(preview(t, ed, format, compact))
        .child(col().w_full().gap(3.).items_center().child(filename).child(subtitle))
}

fn categories(t: &Theme, image: bool) -> El {
    let tab = |id: &'static str, name: &'static str, glyph, on| {
        let ink = if on { t.ink } else { t.muted_fg };
        let mut content = col().key(format!("export/group/{id}")).role("tab").label(name)
            .w(0.).grow(1.).min_w(0.).h(36.).focusable(true).focus_selected(on).a11y_selected(on).felt().hover_group_pointer()
            .child(row().w_full().grow(1.).items_center().justify_center().gap(6.)
                .child(icon(glyph, 14., ink).group_color(t.ink))
                .child(label(name, ty::MEDIUM, ink).group_color(t.ink)));
        if on {
            content = content.child(el().key("export/group/line").w_full().h(2.).radius(1.).fill(t.accent)
                .matched("export/group/line").matched_in_place().matched_motion(mo::ENTER));
        } else {
            content = content.child(el().w_full().h(2.).fill(t.edge));
        }
        content.on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() && (id == "image") != e.panel_format().is_image() {
                e.export_format = if id == "image" { Format::Png } else { Format::Html };
            }
        })
    };
    row().key("export/group").w_full().focus_group().role("tablist").label(tr!("Export format"))
        .child(tab("image", tr!("Image"), "image", image))
        .child(tab("code", tr!("Code"), "code-xml", !image))
}

fn detail(f: Format) -> &'static str {
    match f {
        Format::Png => tr!("Lossless"),
        Format::Jpg => tr!("Photo"),
        Format::Webp => tr!("Web image"),
        Format::Svg => tr!("Vector"),
        Format::Pdf => tr!("Single page"),
        Format::Html => tr!("Web page"),
        Format::Tsx => "TSX",
        Format::EffectUi => "TypeScript",
        Format::Three => tr!("3D scene"),
        Format::Json => tr!("All pages"),
        Format::Expo | Format::ExpoTsx => "React Native",
    }
}

fn formats(t: &Theme, selected: Format, mobile: bool, compact: bool) -> El {
    let options = Format::ALL.into_iter().filter(|f| *f != Format::Three && f.is_image() == selected.is_image() && (!f.is_mobile() || mobile));
    col().key("export/format").w_full().gap(2.).role("radiogroup").label(tr!("Export format")).focus_group()
        .children(options.map(|f| {
            let on = selected == f;
            let name = if f == Format::Webp { "WebP" } else { f.label() };
            let help = match f {
                Format::Expo => tr!("Expo / React Native"),
                Format::Json => tr!("The full document, including every page. Local assets remain references."),
                Format::Webp => tr!("WebP keeps transparency, like PNG. JPG flattens alpha over white."),
                Format::Svg => tr!("SVG 1.1 keeps text editable unless outlined. Shader stills and smooth conic gradients use the raster scale (2× minimum)."),
                Format::Pdf => tr!("One PDF page at the chosen scale, as a flattened image. Use SVG for editable vectors."),
                _ => "",
            };
            let mut item = row().key(format!("export/format/{}", f.key())).w_full().h(if compact { 30. } else { 34. }).px(10.).gap(9.).items_center()
                .focusable(true).focus_selected(on).role("radio").a11y_selected(on).felt().label(format!("{name} · {}", detail(f)))
                .radius(9.).continuous_corners().motion(mo::HOVER).press_scale(0.985)
                .fill(if on { t.accent.alpha(if t.dark { 0.12 } else { 0.075 }) } else { Color::TRANSPARENT })
                .hover(if on { t.accent.alpha(0.12) } else { t.hover })
                .child(label(name, TextStyle { weight: if on { 580. } else { 490. }, ..ty::MEDIUM }, t.ink).w(66.))
                .child(label(detail(f), ty::SM, if on { t.ink.alpha(0.80) } else { t.muted_fg }).grow(1.).min_w(0.).truncate());
            if !on && !help.is_empty() { item = item.help(help); }
            if on { item = item.child(icon("check", 15., t.accent)); }
            item.on_press(move |s: &mut App| if let Some(ed) = s.editor_mut() { ed.export_format = f; })
        }))
}

fn setting(t: &Theme, key: &str, title: &'static str, value: El) -> El {
    row().key(key.to_owned()).w_full().h(36.).gap(6.).items_center().justify_between()
        .child(label(title, ty::SM, t.muted_fg).min_w(0.).truncate().help_when_truncated(title))
        .child(value)
}

fn options(t: &Theme, ed: &Editor, f: Format) -> El {
    let mut list = col().key("export/options").w_full().gap(3.);
    if f == Format::Json { return list; }
    let selected = if ed.export_selection { "selection" } else { "page" };
    let choices = [("page", tr!("Page")), ("selection", tr!("Selection"))];
    let area = widgets::segmented(t, "export/what", segments(&choices), selected, |s, id, _| {
        if let Some(e) = s.editor_mut() { e.export_selection = id == "selection"; }
    }).w(149.);
    list = list.child(setting(t, "export/area-label", tr!("Export area"), area));
    if f.is_image() {
        let scales = widgets::segmented(t, "export/scale", segments(&[("1", "1×"), ("2", "2×"), ("3", "3×")]), &ed.export_scale.to_string(), |s, id, _| {
            if let (Some(e), Ok(scale)) = (s.editor_mut(), id.parse()) { e.export_scale = scale; }
        }).w(149.);
        list = list.child(setting(t, "export/scale-label", if f == Format::Svg { tr!("Raster scale") } else { tr!("Scale") }, scales));
    }
    if f == Format::Svg {
        let toggle = widgets::switch(t, "export/outline-text", tr!("Outline text"), ed.export_outline_text, |s, on, _| {
            if let Some(e) = s.editor_mut() { e.export_outline_text = on; }
        });
        list = list.child(setting(t, "export/outline-text-row", tr!("Outline text"), toggle)
            .help(tr!("Convert text to paths in SVG files, presets and Copy as SVG. Leave off to keep text editable.")));
    }
    if f == Format::Html {
        let toggle = widgets::switch(t, "export/embed-fonts", tr!("Embed licensed fonts"), ed.export_embed_fonts, |s, on, _| {
            if let Some(e) = s.editor_mut() { e.export_embed_fonts = on; }
        });
        list = list.child(setting(t, "export/embed-fonts-row", tr!("Embed licensed fonts"), toggle)
            .help(tr!("Package supported Inter, IBM Plex Mono and Space Mono faces with their licenses. System fonts are never copied.")));
    }
    list
}

fn segments(options: &[(&str, &str)]) -> Vec<widgets::Seg> {
    options.iter().map(|(id, text)| widgets::Seg { id: (*id).into(), icon: None, label: (*text).into(), help: None }).collect()
}

pub(crate) fn save_button(t: &Theme, key: &'static str, text: impl Into<String>) -> El {
    let text = text.into();
    row().key(key).w_full().h(38.).gap(7.).radius(11.).continuous_corners().items_center().justify_center()
        .focusable(true).felt().press_scale(0.98).motion(mo::HOVER).label(text.clone())
        .fill(t.accent_fill).hover_brightness(if t.dark { 1.07 } else { 1.16 }).press_brightness(0.94)
        .child(rune::icon(&DOWNLOAD, 16.).color(t.accent_fg))
        .child(label(text, TextStyle { weight: 580., ..ty::MEDIUM }, t.accent_fg).truncate())
}

fn action(t: &Theme, key: &'static str, glyph: &'static str, name: &'static str) -> El {
    row().key(key).grow(1.).min_w(0.).h(32.).gap(6.).items_center().justify_center().radius(8.).label(name)
        .focusable(true).felt().press_scale(mo::PRESS).hover(t.hover).hover_group_pointer().motion(mo::HOVER)
        .child(icon(glyph, 14., t.muted_fg).group_color(t.ink))
        .child(label(name, ty::SM, t.ink).group_color(t.ink).truncate().help_when_truncated(name))
}

fn actions(t: &Theme, f: Format, scope: &Scope) -> El {
    let title = match f {
        Format::Expo => tr!("Export ZIP…").to_owned(),
        Format::Webp => tr!("Export {{0}}…", "WebP"),
        _ => tr!("Export {{0}}…", f.label()),
    };
    let mut save = save_button(t, "export/save", title).on_press(App::save_export);
    if f == Format::Expo {
        save = save.help(match scope {
            Scope::Selection { .. } => tr!("Export this frame and its linked mobile screens on this page."),
            Scope::Page(_) => tr!("Export only the phone and tablet frames on this page."),
        });
    }
    let show = if f.is_image() {
        action(t, "export/preview", "eye", tr!("Preview")).on_press(preview_image)
    } else {
        action(t, "export/code-preview", "eye", tr!("Preview")).on_press(App::preview_code)
    };
    let copy = match f {
        Format::Expo => Some(action(t, "export/copy", "copy", tr!("Copy TSX")).on_press(App::copy_tsx)
            .help(tr!("The ZIP includes App.tsx and local artwork. Copy TSX embeds the images in the code."))),
        Format::Tsx => Some(action(t, "export/copy", "copy", tr!("Copy TSX")).on_press(App::copy_tsx)),
        Format::Png => Some(action(t, "export/copy", "copy", tr!("Copy PNG")).on_press(App::copy_png)),
        Format::Svg => Some(action(t, "export/copy", "copy", tr!("Copy SVG"))
            .on_press(|s: &mut App, tx: &mut Tx| s.copy_svg(Source::Panel, tx))),
        _ => None,
    };
    let mut secondary = row().w_full().items_center().gap(4.).child(show);
    if let Some(copy) = copy {
        secondary = secondary.child(el().w(1.).h(13.).fill(t.edge)).child(copy);
    }
    col().key("export/actions").w_full().px(14.).pt(10.).pb(9.).gap(5.).child(save).child(secondary)
}

fn notes(t: &Theme, ed: &Editor, f: Format, scope: &Scope) -> Option<El> {
    let mut notes = Vec::new();
    if let Ok(root) = scope.single() {
        let web = matches!(f, Format::Html | Format::Tsx | Format::EffectUi);
        if web {
            if let Scope::Selection { first, .. } = scope
                && ed.doc.nodes.get(first).and_then(sheet_model::Node::parent_id).is_some()
            {
                notes.push(hint(t, tr!("The parent isn’t included. Check inherited styles and layout in the destination.")).key("export/parent-note"));
            }
            notes.push(hint(t, tr!("{{0}} Local images are embedded.", match scope {
                Scope::Selection { .. } => tr!("Only the selected layer and its contents.").to_owned(),
                Scope::Page(page) => tr!("Only {{0}}.", ed.lists().pages.iter().find(|p| p.id == *page).map_or("", |p| p.name.as_str())),
            })));
        }
        if (f.is_image() || web) && let Some(check) = export_check(t, ed, root, web) {
            notes.push(check);
        }
    } else if f == Format::Svg && let Scope::Selection { rest, .. } = scope {
        notes.push(hint(t, tr!("{{0}} layers in one SVG, without the stage background.", rest.len() + 1)).key("export/multi"));
    }
    if f == Format::Svg && !ed.exports.last_svg_notes.is_empty() {
        let mut lines = col().key("export/svg-notes").w_full().gap(5.).child(label(tr!("Last SVG export"), ty::MEDIUM, t.ink));
        for (i, line) in ed.exports.last_svg_notes.iter().enumerate() {
            lines = lines.child(hint(t, line.shown()).key(format!("export/svg-note/{i}")));
        }
        notes.push(lines);
    }
    (!notes.is_empty()).then(|| col().key("export/notes").w_full().gap(8.).px(4.).child(rule(t)).children(notes))
}

pub fn view(t: &Theme, ed: &Editor) -> El {
    let f = ed.panel_format();
    let scope = ed.export_scope(Source::Panel);
    let compact = ed.viewport[3] > 0. && ed.viewport[3] < 710.;
    if f == Format::Three {
        // A single scene is always its own TypeScript module. Keep its two
        // actions next to the file, without a format picker or page controls.
        return col().key("export").w_full().min_h(0.)
            .child(col().key("export/settings").w_full().min_h(0.).shrink().px(14.).pt(12.).pb(6.)
                .scroll(ScrollSpec::default()).scroll_edge_fade(9.).child(file(t, ed, f, &scope, compact)))
            .child(actions(t, f, &scope));
    }
    let mobile = !f.is_image() && ed.expo_available(&scope);
    let unavailable = f.is_mobile() && !mobile;
    let multiple = scope.single().is_err() && !matches!(f, Format::Svg | Format::Json);
    let mut body = col().key("export/body").w_full().gap(if compact { 8. } else { 12. }).px(14.).py(12.);
    if !unavailable && !multiple {
        body = body.child(file(t, ed, f, &scope, compact));
    }
    body = body.child(col().w_full().gap(8.).child(categories(t, f.is_image())).child(formats(t, f, mobile, compact)));
    if f != Format::Json {
        body = body.child(rule(t)).child(options(t, ed, f));
    }
    if unavailable {
        // Scope changed. Never save a different scope or file type silently.
        body = body.child(hint(t, tr!("Select a phone or tablet frame, or choose a page with mobile frames.")).key("export/mobile-unavailable"));
    } else if let Err(message) = scope.single() && multiple {
        body = body.child(hint(t, message).key("export/group-note"))
            .child(widgets::ghost(t, "export/group-layers", tr!("Group selection")).on_press(|a: &mut App| a.with_editor(|e, db| e.group(db))));
    } else {
        body = body.children(notes(t, ed, f, &scope));
    }
    if ed.figma_report.is_some() {
        body = body.child(rule(t)).child(crate::figma_import::controls(t, ed.figma_report.as_ref()).key("export/import-report"));
    }
    let scroll = col().key("export/settings").w_full().grow(1.).min_h(0.).scroll(ScrollSpec::default()).scroll_edge_fade(9.).child(body);
    col().key("export").w_full().grow(1.).min_h(0.).child(scroll)
        .children((!unavailable && !multiple).then(|| actions(t, f, &scope)))
}
