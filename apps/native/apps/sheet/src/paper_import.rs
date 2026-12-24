//! Layers copied in Paper. The clipboard only names their pictures, so a worker fetches those
//! first; the layers and the pictures then land in one undo step.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;
use rune::time::Instant;

use rune::Tx;

use crate::figma_import::Target;
use crate::{App, Screen};

/// Pictures fetched at once.
const FETCHERS: usize = 8;
/// After this long no further picture is started, and the layers land with what there is.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Picture {
    pub src: String,
    pub media: &'static str,
    pub bytes: Vec<u8>,
}

pub struct Job {
    target: Target,
    html: String,
    parent: Option<String>,
    receiver: Receiver<Vec<Picture>>,
}

fn media(bytes: &[u8]) -> Option<&'static str> {
    sheet_figma::image_media(bytes)
        .or_else(|| std::str::from_utf8(bytes).is_ok_and(sheet_icons::svg::looks_like_svg).then_some("image/svg+xml"))
}

fn fetch(sources: &[String], get: impl Fn(&str) -> Option<Vec<u8>> + Sync) -> Vec<Picture> {
    let (next, started) = (AtomicUsize::new(0), Instant::now());
    let fetcher = || {
        let mut found = Vec::new();
        while started.elapsed() < PATIENCE && let Some(src) = sources.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Some(bytes) = get(src) && let Some(media) = media(&bytes) {
                found.push(Picture { src: src.clone(), media, bytes });
            }
        }
        found
    };
    std::thread::scope(|scope| {
        let fetchers: Vec<_> = (0..FETCHERS.min(sources.len())).map(|_| scope.spawn(fetcher)).collect();
        fetchers.into_iter().filter_map(|f| f.join().ok()).flatten().collect()
    })
}

impl App {
    /// Pastes layers copied in Paper, once their pictures are here.
    pub fn paste_paper(&mut self, html: String, tx: &mut Tx) {
        let Some(editor) = self.editor() else { return };
        let sources = sheet_paper::from_clipboard(&html, &editor.doc.variables(), None).map(|import| import.pictures).unwrap_or_default();
        let parent = editor.paste_parent();
        let (target, count) = (Target::of(editor), sources.len());
        let (sender, receiver) = mpsc::sync_channel(1);
        let fetching = count > 0 && std::thread::Builder::new().name("sheet-paper-pictures".into()).spawn(move || {
            sheet_render::workers::background_thread();
            let _ = sender.send(fetch(&sources, sheet_render::images::download));
        }).is_ok();
        if !fetching {
            self.with_editor(|e, db| { e.paste_paper(db, &html, parent, &[]); });
            return;
        }
        self.paper_imports.push(Job { target, html, parent, receiver });
        self.with_editor(|e, _| e.status = Some(format!("Getting {count} picture{} from Paper…", if count == 1 { "" } else { "s" })));
        tx.wake_after(Duration::from_millis(80));
    }

    pub fn poll_paper_imports(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        for job in std::mem::take(&mut self.paper_imports) {
            let busy = matches!(&self.screen, Screen::Editor(e) if job.target.is(e) && !e.gesture.is_idle());
            let pictures = match if busy { Err(TryRecvError::Empty) } else { job.receiver.try_recv() } {
                Err(TryRecvError::Empty) => {
                    self.paper_imports.push(job);
                    tx.wake_after(Duration::from_millis(80));
                    continue;
                }
                Err(TryRecvError::Disconnected) => Vec::new(),
                Ok(pictures) => pictures,
            };
            changed = true;
            let editor = match &mut self.screen {
                Screen::Editor(e) if job.target.is(e) => Some(e.as_mut()),
                _ => self.background.iter_mut().find(|e| job.target.is(e)).map(Box::as_mut),
            };
            match (&self.db, editor) {
                (Ok(db), Some(e)) => { e.paste_paper(db, &job.html, job.parent, &pictures); }
                _ => self.with_editor(|e, _| e.status = Some("The design you pasted Paper layers into was closed. Reopen it and paste again.".into())),
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../crates/sheet-paper/fixtures/sample.html");
    const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[test]
    fn every_picture_is_asked_for_once_and_only_pictures_are_kept() {
        let sources: Vec<String> = (0..40).map(|i| format!("p{i}")).collect();
        let asked = AtomicUsize::new(0);
        let mut found = fetch(&sources, |src| {
            asked.fetch_add(1, Ordering::Relaxed);
            match src {
                "p0" => None,
                "p1" => Some(b"<html>Not found</html>".to_vec()),
                "p2" => Some(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec()),
                _ => Some(PIXEL.to_vec()),
            }
        });
        found.sort_by(|a, b| a.src.cmp(&b.src));
        assert_eq!((asked.into_inner(), found.len()), (40, 38));
        assert_eq!(found.iter().filter(|p| p.media == "image/svg+xml").map(|p| p.src.as_str()).collect::<Vec<_>>(), ["p2"]);
        assert!(fetch(&[], |_| None).is_empty());
    }

    #[test]
    fn layers_pasted_on_page_one_land_there_after_the_selection_moves() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            assert!(ed.paste_html(db, "<div><p>Elsewhere</p></div>"));
            let elsewhere = ed.selected.clone().expect("selected");
            let roots = ed.doc.roots.len();
            assert!(ed.paste_paper(db, SAMPLE, None, &[]));
            assert!(ed.doc.roots.len() > roots, "on the page, not in the selected layer");
            assert!(ed.doc.index().children(&elsewhere).len() == 1);
        });
    }

    #[test]
    fn layers_wait_for_their_pictures_and_land_with_them_in_one_undo_step() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        let before = rt.state.editor().expect("editor").doc.clone();
        let src = sheet_paper::from_clipboard(SAMPLE, &Default::default(), None).expect("layers").pictures.remove(0);
        let (sender, receiver) = mpsc::sync_channel(1);
        let target = Target::of(rt.state.editor().expect("editor"));
        rt.state.paper_imports.push(Job { target, html: SAMPLE.into(), parent: None, receiver });
        rt.update(|app, tx| assert!(!app.poll_paper_imports(tx) && app.paper_imports.len() == 1));
        assert_eq!(rt.state.editor().expect("editor").doc.nodes.len(), before.nodes.len());

        sender.send(vec![Picture { src: src.clone(), media: "image/png", bytes: PIXEL.to_vec() }]).expect("send");
        rt.update(|app, tx| assert!(app.poll_paper_imports(tx) && app.paper_imports.is_empty()));
        rt.state.with_editor(|ed, db| {
            let html = ed.doc.portable_node_html(ed.selected.as_deref().expect("pasted"));
            assert!(html.contains("/api/asset/") && !html.contains(&src), "{html}");
            assert_eq!(ed.assets.len(), 1);
            ed.undo(db);
            assert_eq!(ed.doc.nodes, before.nodes);
        });
    }
}
