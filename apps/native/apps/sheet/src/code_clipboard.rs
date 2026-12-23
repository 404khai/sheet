//! Code through the clipboard: HTML pasted from anywhere lands as editable layers, and the
//! selection copies out as HTML or React.

use sheet_db::{Db, ImportAsset};
use sheet_model::code::Styling;
use sheet_model::html::{CssScope, Target};
use sheet_model::{Node, Transaction};

use crate::editor::Editor;
use crate::paper_import::Picture;

/// Tags HTML is pasted into when selected; anything else gets it beside.
const CONTAINERS: &[&str] = &["div", "section", "main", "header", "footer", "nav", "article", "aside", "ul", "ol", "form", "figure", "body"];

/// Whether clipboard text is HTML markup to import rather than plain words.
pub fn looks_like_html(text: &str) -> bool {
    let t = text.trim();
    t.starts_with('<') && t.ends_with('>') && !t.starts_with("<?")
}

fn standalone_svg(text: &str) -> Option<sheet_icons::svg::SvgElement> {
    let text = text.trim();
    if !text.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("<svg")) && !text.starts_with("<?xml") {
        return None;
    }
    let root = sheet_icons::svg::parse(text).ok()?;
    (!["left", "right", "top", "bottom", "inset"].iter().any(|k| root.styles.contains_key(*k))).then_some(root)
}

impl Editor {
    /// Imports `html` as layers: inside the selected container, else beside the selection,
    /// else on the page. Returns whether anything was added.
    pub fn paste_html(&mut self, db: &Db, html: &str) -> bool {
        self.paste_html_with_scope(db, html, CssScope::Global)
    }

    /// Where pasted markup goes: into the selected container, else beside the selection.
    pub(crate) fn paste_parent(&self) -> Option<String> {
        let selected = self.selected.as_deref().and_then(|s| self.doc.nodes.get(s));
        match selected {
            Some(n) if self.page.as_deref() == Some(n.id()) || self.slots.contains(n.id()) => Some(n.id().to_owned()),
            Some(Node::Element(e)) if CONTAINERS.contains(&e.tag.as_str()) && self.doc.accepts_children(&e.id) => Some(e.id.clone()),
            Some(n) => n.parent_id().map(str::to_owned),
            None => self.page.clone(),
        }
    }

    fn paste_html_with_scope(&mut self, db: &Db, html: &str, scope: CssScope) -> bool {
        self.paste_markup(db, html, scope, "HTML", self.paste_parent(), None)
    }

    /// Imports layers copied in Paper, and the pictures fetched for them, as one undo step.
    pub fn paste_paper(&mut self, db: &Db, html: &str, parent: Option<String>, pictures: &[Picture]) -> bool {
        // No parent is Page 1 itself; only a parent that is gone by now needs another place.
        let parent = if parent.as_ref().is_some_and(|p| !self.doc.nodes.contains_key(p)) { self.paste_parent() } else { parent };
        let on_page = parent.as_deref().is_none_or(|p| self.doc.is_page_node(p));
        let origin = on_page.then(|| self.doc.free_frame_spot(parent.as_deref()));
        match sheet_paper::from_clipboard_as(html, &self.doc.variables(), origin, &format!("{}-", sheet_model::new_id("paper"))) {
            Ok(mut import) => {
                let mut assets = Vec::new();
                for Picture { src, media, bytes } in pictures {
                    let name = src.rsplit('/').next().unwrap_or(src);
                    let asset = ImportAsset::new(format!("Paper {name}"), media, bytes);
                    import.html = import.html.replace(src.as_str(), &format!("/api/asset/{}", asset.id()));
                    assets.push(asset);
                }
                match import.pictures.len().saturating_sub(assets.len()) {
                    0 => {}
                    1 => import.warnings.push("One picture couldn't be saved in the design. It still loads from Paper.".into()),
                    n => import.warnings.push(format!("{n} pictures couldn't be saved in the design. They still load from Paper.")),
                }
                self.paste_markup(db, &import.html, CssScope::Global, "Paper", parent, Some((import.warnings, assets)))
            }
            Err(reason) => {
                self.status = Some(reason);
                false
            }
        }
    }

    /// Adds `html` as layers. `source` names it in the history and the status. Markup converted
    /// from another app brings notes and pictures; what it left out goes to the import report.
    fn paste_markup(&mut self, db: &Db, html: &str, scope: CssScope, source: &str, parent: Option<String>, converted: Option<(Vec<String>, Vec<ImportAsset<'_>>)>) -> bool {
        if parent.as_deref().is_some_and(|p| !self.doc.accepts_children(p)) {
            self.status = Some(format!("{source} can't be pasted into a component instance outside its slots; paste beside it, or into a slot."));
            return false;
        }
        let plan = match self.doc.import_html_with_scope(html, Target::Append { parent: parent.as_deref() }, scope) {
            Ok(plan) => plan,
            Err(e) => {
                self.status = Some(format!("The pasted {source} was not added: {e}"));
                return false;
            }
        };
        if plan.operations.is_empty() {
            self.status = Some(format!("The pasted {source} had no elements or text to add."));
            return false;
        }
        let (notes, assets) = converted.unzip();
        let assets = assets.unwrap_or_default();
        if let Some(inverse) = self.commit_with_assets(db, &Transaction::new(format!("Paste {source}"), plan.operations), &assets, true) {
            self.record_undo(inverse);
        }
        if !assets.is_empty() {
            self.refresh_assets(db);
        }
        let Some(root) = plan.roots.first().filter(|r| self.doc.nodes.contains_key(*r)).cloned() else { return false };
        self.select(Some(root));
        let skipped = if plan.warnings.is_empty() { String::new() } else { format!(" {}", plan.warnings.join(" ")) };
        if let Some(mut details) = notes {
            details.extend(plan.warnings);
            let summary = format!("Pasted {} layers from {source}.", plan.node_count);
            self.status = Some(if details.is_empty() { summary.clone() } else { format!("{summary} See the import report in Export.") });
            self.figma_report = (!details.is_empty()).then_some(crate::figma_import::Report { summary, details, ..Default::default() });
            return true;
        }
        let local = if scope == CssScope::Local && plan.rule_count > 0 { " with local CSS" } else { "" };
        self.status = Some(format!("Pasted {} layers from {source}{local}.{skipped}", plan.node_count));
        true
    }

    /// The selection as portable HTML, for the system clipboard.
    pub fn selection_html(&self) -> Option<String> {
        let ids = self.copy_roots();
        (!ids.is_empty()).then(|| ids.iter().map(|id| self.doc.portable_node_html(id)).collect())
    }

    /// The selection (or the whole page with nothing selected) as a React module.
    pub fn selection_code(&self, db: &Db, styling: Styling) -> Result<String, String> {
        if !self.additional_selection.is_empty() {
            return Err("Group the selected layers to copy them as one React component.".into());
        }
        let root = self.selected.as_deref().or(self.page.as_deref());
        sheet_server::web_export::code(db, &self.doc, root, styling, Some(sheet_model::code::Lang::Tsx))
    }
}

impl crate::App {
    /// ⌘C: keeps the layers for a lossless paste here and puts their HTML on the system
    /// clipboard for code editors and other apps.
    pub fn copy_layers(&mut self, tx: &mut rune::Tx) {
        let Some(e) = self.editor_mut() else { return };
        let (copied, html) = (e.copy_selection(), e.selection_html());
        if copied.is_empty() {
            return;
        }
        self.clipboard = copied;
        if let Some(html) = html {
            tx.copy_rich(rune::ClipboardContent::new(html.clone()).with_html(html.clone()));
            self.clipboard_html = html;
        }
    }

    /// ⌘V: paste Sheet layers, layers copied in Figma or Paper, HTML, or an image.
    pub fn paste_layers(&mut self, tx: &mut rune::Tx) {
        tx.read_clipboard::<crate::App>(|s, content, tx| {
            let foreign = content.html().is_some_and(|html| !sheet_figma::is_clipboard(html)) && !s.copied_here(content);
            if !foreign {
                s.paste_content(content);
                return;
            }
            // Paper keeps its layers in an HTML comment, which Rune strips from `html()`.
            let content = content.clone();
            tx.read_clipboard_format("text/html", move |s: &mut crate::App, raw, tx| {
                match raw.as_deref().map(String::from_utf8_lossy).filter(|html| sheet_paper::is_clipboard(html)) {
                    Some(html) => s.paste_paper(html.into_owned(), tx),
                    None => s.paste_content(&content),
                }
            });
        });
    }

    /// Whether the clipboard still holds what `copy_layers` put there.
    fn copied_here(&self, content: &rune::ClipboardContent) -> bool {
        let copied = self.clipboard_html.trim();
        !self.clipboard.is_empty() && !copied.is_empty()
            && (content.text().trim() == copied || content.html().is_some_and(|html| html.trim() == copied))
    }

    fn paste_content(&mut self, content: &rune::ClipboardContent) {
        let text = content.text().trim();
        if let Some(figma) = content.html().into_iter().chain([text]).find(|markup| sheet_figma::is_clipboard(markup)) {
            self.paste_figma(figma.to_owned());
            return;
        }
        let into_slot = self.editor().is_some_and(|ed| ed.selected.as_ref().is_some_and(|id| ed.slots.contains(id)));
        let markup = [text].into_iter().chain(content.html()).find(|html| looks_like_html(html) || sheet_icons::svg::looks_like_svg(html));
        if self.copied_here(content) {
            let clip = self.clipboard.clone();
            self.with_editor(|e, db| e.paste(db, &clip));
        } else if !into_slot && let Some(root) = standalone_svg(text).or_else(|| content.html().and_then(standalone_svg)) {
            self.with_editor(|e, db| { e.insert_svg_root(db, &root, ""); });
        } else if let Some(markup) = markup {
            self.with_editor(|e, db| { e.paste_html(db, markup); });
        } else if let Some(image) = content.image() {
            self.with_editor(|e, db| e.paste_image(db, image));
        } else if !text.is_empty() && into_slot {
            self.with_editor(|e, db| {
                e.paste_html(db, &text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"));
            });
        }
    }

    pub fn paste_local_html(&mut self, tx: &mut rune::Tx) {
        tx.read_clipboard::<crate::App>(|s, content, _| {
            let markup = [content.text()].into_iter().chain(content.html()).find(|html| looks_like_html(html) && !sheet_figma::is_clipboard(html));
            s.with_editor(|e, db| match markup {
                Some(html) => { e.paste_html_with_scope(db, html.trim(), CssScope::Local); }
                None => e.status = Some("Copy HTML first, or use Paste for layers, images and Figma content.".into()),
            });
        });
    }

    /// Copies the selection (or the page) as a React module with inline styles or Tailwind.
    pub fn copy_code(&mut self, styling: Styling, tx: &mut rune::Tx) {
        let what = if matches!(styling, Styling::Tailwind) { "React with Tailwind" } else { "React" };
        self.with_editor(|e, db| match e.selection_code(db, styling) {
            Ok(code) => {
                tx.copy_rich(rune::ClipboardContent::new(code));
                e.status = Some(format!("Copied as {what}."));
            }
            Err(err) => e.status = Some(format!("Could not copy as {what}. {err}")),
        });
    }
}

impl Editor {
    /// Opens HTML files onto the canvas, one import (and undo step) each.
    pub fn open_html(&mut self, db: &Db, paths: &[std::path::PathBuf]) {
        let mut problems = Vec::new();
        let mut opened = 0;
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let code = match std::fs::read_to_string(path) {
                Ok(c) => c,
                Err(e) => {
                    problems.push(format!("{name} could not be read ({e})"));
                    continue;
                }
            };
            if self.paste_html(db, &code) {
                opened += 1;
            } else if let Some(s) = self.status.take() {
                problems.push(format!("{name}: {s}"));
            }
        }
        if !problems.is_empty() {
            self.status = Some(format!("{}. {} other file(s) opened.", problems.join("; "), opened));
        }
    }
}

#[cfg(test)]
#[test]
fn svg_clipboard_rejects_multibyte_xml_and_accepts_an_svg_with_a_prolog() {
    for text in ["<?xml version=\"1.0\"?><αβ/>", "<?xml version=\"1.0\"?><abcdefgβ/>"] {
        assert!(standalone_svg(text).is_none());
        assert!(!sheet_icons::svg::looks_like_svg(text));
    }
    assert!(standalone_svg("<?xml version=\"1.0\"?><svg viewBox='0 0 24 24'/>").is_some());
}

#[cfg(test)]
#[test]
fn local_html_paste_does_not_restyle_existing_layers_and_undo_removes_the_rules() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    let mut first = String::new();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>.kicker{color:#2248e8}</style><div class='kicker'>Radio</div>"));
        first = ed.selected.clone().expect("original");
        ed.select(None);
    });
    let board = rune::clipboard::memory();
    board.set_text("<style>.kicker{color:#d05020}</style><div class='kicker'>Hall</div>");
    let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
    rt.use_clipboard(&board);
    rt.frame(0.0);
    let mut before = (*rt.state.editor().expect("editor").doc).clone();
    rt.update(|app, tx| app.layer_action("paste-local", tx));
    rt.frame(0.016);
    rt.frame(0.032);
    rt.state.with_editor(|ed, db| {
        assert_eq!(ed.effective("color"), Some("#d05020"));
        ed.select(Some(first));
        assert_eq!(ed.effective("color"), Some("#2248e8"));
        ed.undo(db);
        before.metadata.updated_at = ed.doc.metadata.updated_at;
        assert_eq!(ed.doc.as_ref(), &before);
    });
}

#[cfg(test)]
#[test]
fn layers_copied_in_paper_paste_as_editable_layers_in_one_undo_step() {
    use rune::{ClipboardContent, Env, Key, KeyEvent, Mods, Runtime};

    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    let board = rune::clipboard::memory();
    // Paper's plain text is only the layer's id; the layers are in the HTML.
    board.set_content(ClipboardContent::new("Node IDs: A1-0").with_html(include_str!("../../../crates/sheet-paper/fixtures/phone.html")));
    let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), Env::default());
    rt.use_clipboard(&board);
    rt.frame(0.0);
    let mut before = (*rt.state.editor().expect("editor").doc).clone();
    rt.update(|app, tx| {
        assert!(crate::on_key(app, &KeyEvent { key: Key::Command('v'), mods: Mods { cmd: true, ..Default::default() } }, tx));
    });
    for frame in 1..5 {
        rt.frame(f64::from(frame) * 0.016);
    }
    rt.state.with_editor(|ed, db| {
        let root = ed.selected.clone().expect("pasted artboard");
        assert_eq!(ed.doc.layer_name(&root), "Phone");
        assert_eq!(ed.doc.element(&root).and_then(|e| e.styles.get("width")).map(String::as_str), Some("390px"));
        assert_eq!(ed.doc.variables().get("ink").map(String::as_str), Some("#161917"));
        assert!(ed.status.as_deref().is_some_and(|s| s.starts_with("Pasted ") && s.contains("from Paper.")), "{:?}", ed.status);
        ed.undo(db);
        before.metadata.updated_at = ed.doc.metadata.updated_at;
        assert_eq!(ed.doc.as_ref(), &before);
    });
}

#[cfg(test)]
#[test]
fn what_a_paper_paste_leaves_out_goes_to_the_import_report() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_paper(db, include_str!("../../../crates/sheet-paper/fixtures/sample.html"), None, &[]));
        let status = ed.status.clone().expect("status");
        assert!(status.starts_with("Pasted ") && status.ends_with(" layers from Paper. See the import report in Export."), "{status}");
        assert_eq!(crate::widgets::Notice::of(&status), crate::widgets::Notice::Info);
        let report = ed.figma_report.as_ref().expect("report");
        assert!(status.starts_with(&report.summary));
        assert!(report.details.iter().any(|d| d.contains("still load")), "{:?}", report.details);
        assert!(report.details.iter().any(|d| d.contains("components came over as plain layers")), "{:?}", report.details);
    });
}

#[cfg(test)]
#[test]
fn canvas_paste_converts_images_to_undoable_assets() {
    use rune::{ClipboardContent, ClipboardImage, Env, Key, KeyEvent, Mods, Runtime};

    for draft in [false, true] {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut frame = String::new();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 400.0, 300.0, "Frame");
            frame = ed.selected.clone().expect("frame");
            if draft {
                ed.create_branch(db);
                assert!(ed.branch.is_some());
                ed.select(Some(frame.clone()));
            }
        });
        let board = rune::clipboard::memory();
        let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), Env::default());
        rt.use_clipboard(&board);
        rt.frame(0.0);
        let command = |rt: &mut Runtime<crate::App>, key| {
            rt.update(|app, tx| {
                assert!(crate::on_key(app, &KeyEvent { key: Key::Command(key), mods: Mods { cmd: true, ..Default::default() } }, tx));
            });
            rt.frame(0.016);
            rt.frame(0.032);
        };

        command(&mut rt, 'c');
        assert!(!rt.state.clipboard.is_empty());
        board.set_text("text copied in another app");
        command(&mut rt, 'v');
        assert_eq!(rt.state.editor().expect("editor").doc.nodes.len(), 1, "external text must not paste the previous layer copy");

        let image = ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).expect("PNG");
        board.set_content(ClipboardContent::default().with_image(image.clone()));
        command(&mut rt, 'v');
        let ed = rt.state.editor().expect("editor");
        let id = ed.selected.clone().expect("selected pasted image");
        let element = ed.doc.element(&id).expect("inserted image layer");
        assert_eq!(element.tag, "img");
        assert_eq!(element.parent_id.as_deref(), Some(frame.as_str()));
        assert_eq!((&element.styles["width"][..], &element.styles["height"][..]), ("2px", "1px"));
        let asset = element.attributes["src"].strip_prefix("/api/asset/").expect("asset URL");
        let db = rt.state.db.as_ref().expect("database");
        let (media, bytes) = db.asset_bytes(asset).expect("asset read").expect("stored asset");
        assert_eq!(media, "image/png");
        assert_eq!(bytes, image.png());
        if draft {
            assert!(db.get(&ed.design.id).expect("main").document.element(&id).is_none());
        }
        rt.state.with_editor(|ed, db| {
            ed.undo(db);
            assert!(ed.doc.element(&id).is_none());
            ed.redo(db);
            assert!(ed.doc.element(&id).is_some());
        });
    }
}
