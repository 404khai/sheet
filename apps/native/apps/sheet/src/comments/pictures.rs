//! Reference pictures travel with their message. They never enter the canvas
//! asset library, and file paths and camera metadata stay on the sender's device.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Weak};
use std::time::Duration;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use rune::{ClipboardContent, El, FileHandle, Pixels, SurfaceFit, Tx, col, el, row};
use sheet_db::{
    Comment, Db,
    comments::{Attachment, IMAGE_EDGE, ImageSize, MAX_IMAGES, NewImage},
};

use super::{App, Editor, Theme, label, mo, ty};
use crate::files::DropFiles;
use crate::i18n::Message;
use crate::icons::icon;
use crate::widgets::{field_well, icon_button, modal};

const TYPES: &[&str] = &["png", "jpeg", "jpg", "gif", "webp"];
const MAX_BYTES: usize = 20 * 1024 * 1024;
const WAIT: &str = "Pictures are still loading. Wait for the previews before posting.";

#[derive(Clone, Copy)]
pub(super) enum Composer {
    Pin,
    Reply,
}

impl Composer {
    fn key(self) -> &'static str {
        match self {
            Self::Pin => "comment-pin-draft",
            Self::Reply => "comment-reply",
        }
    }

    fn draft(self, ed: &mut Editor) -> &mut Draft {
        let pictures = &mut ed.comment_ui.pictures;
        match self {
            Self::Pin => &mut pictures.pin,
            Self::Reply => &mut pictures.reply,
        }
    }
}

#[derive(Default)]
pub(super) struct Pictures {
    pub(super) pin: Draft,
    pub(super) reply: Draft,
    saved: HashMap<String, Pixels>,
    preview: Option<(Attachment, Pixels)>,
    /// The picture last asked for at full size, until it comes or is closed.
    #[cfg(target_arch = "wasm32")]
    opening: Option<String>,
}

#[derive(Default)]
pub(super) struct Draft {
    images: Vec<NewImage>,
    thumbs: Vec<Pixels>,
    loading: Option<Receiver<Loaded>>,
    /// Tells this draft from the one that takes its place.
    key: Arc<()>,
}

type Loaded = Result<Vec<NewImage>, Message>;

enum Source {
    Files(Vec<FileHandle>),
    Paste(rune::ClipboardImage),
}

fn encode(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    img.write_to(&mut bytes, ImageFormat::Png)
        .map_err(|e| format!("Could not prepare this picture ({e}). Try another image."))?;
    Ok(bytes.into_inner())
}

pub(crate) fn prepare(name: String, bytes: &[u8]) -> Result<NewImage, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("{name} is too large. Choose a picture under 20 MB."));
    }
    let invalid = |_| format!("Could not open {name}. Choose a PNG, JPEG, GIF or WebP picture.");
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| format!("Could not recognize {name}. Try a PNG or JPEG."))?
        .into_decoder()
        .map_err(invalid)?;
    let (w, h) = decoder.dimensions();
    if w.min(h) == 0 || u64::from(w) * u64::from(h) > 32_000_000 {
        return Err(format!("Resize {name} to at most 32 megapixels and try again."));
    }
    let orientation = decoder.orientation().map_err(invalid)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(invalid)?;
    image.apply_orientation(orientation);
    if w.max(h) > IMAGE_EDGE {
        image = image.thumbnail(IMAGE_EDGE, IMAGE_EDGE);
    }
    // Normalize high bit depth and discard EXIF and other embedded metadata.
    let image = DynamicImage::ImageRgba8(image.into_rgba8());
    let png = encode(&image)?;
    let thumbnail = if w.max(h) > 144 { encode(&image.thumbnail(144, 144))? } else { png.clone() };
    Ok(NewImage { name, png, thumbnail })
}

fn load(source: Source) -> Loaded {
    match source {
        Source::Paste(image) => Ok(vec![prepare("Pasted image.png".into(), image.png())?]),
        Source::Files(files) => files
            .into_iter()
            .map(|file| {
                let name = file.name().to_owned();
                let mut bytes = Vec::new();
                file.reader()
                    .and_then(|file| file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes))
                    .map_err(|e| notice!("Could not read {{0}} ({{1}}). Choose the file again.", name, e))?;
                prepare(name, &bytes).map_err(Message::from)
            })
            .collect(),
    }
}

pub(crate) fn pixels(bytes: &[u8]) -> Result<Pixels, String> {
    let img = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map_err(|e| format!("Could not preview the picture ({e}). Reattach the original."))?
        .into_rgba8();
    Ok(Pixels::from_rgba(img.width(), img.height(), img.into_raw()))
}

impl Draft {
    pub(super) fn ready(&self) -> Result<&[NewImage], &'static str> {
        if self.loading.is_some() { Err(WAIT) } else { Ok(&self.images) }
    }

    fn has_row(&self) -> bool {
        self.loading.is_some() || !self.images.is_empty()
    }

    /// Makes room for `count` pictures. They arrive through what this returns, and a message
    /// can't be posted until they do.
    fn reserve(&mut self, count: usize, tx: &mut Tx) -> Result<SyncSender<Loaded>, String> {
        if self.loading.is_some() {
            return Err(WAIT.into());
        }
        if count + self.images.len() > MAX_IMAGES {
            return Err(format!("Attach up to {MAX_IMAGES} pictures per message. Remove one or send a reply."));
        }
        // A dismissed composer drops its receiver. A late result can never
        // attach to the next comment, even if it has the same anchor.
        let (send, receive) = mpsc::sync_channel(1);
        self.loading = Some(receive);
        tx.wake_after(Duration::from_millis(16));
        Ok(send)
    }

    fn poll(&mut self, tx: &mut Tx) -> Result<bool, Message> {
        let Some(rx) = &self.loading else { return Ok(false) };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(32));
                return Ok(false);
            }
            Err(TryRecvError::Disconnected) => Err(notice!("Could not load the pictures. Try attaching them again.")),
        };
        self.loading = None;
        let images = result?;
        let thumbs = images.iter().map(|image| pixels(&image.thumbnail)).collect::<Result<Vec<_>, _>>()?;
        self.images.extend(images);
        self.thumbs.extend(thumbs);
        Ok(true)
    }
}

impl Editor {
    pub fn poll_comment_pictures(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        for slot in [Composer::Pin, Composer::Reply] {
            match slot.draft(self).poll(tx) {
                Ok(ready) => changed |= ready,
                Err(error) => {
                    self.set_notice(error);
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn refresh_comment_pictures(&mut self, db: &Db, comments: &[Comment]) {
        let pics = &mut self.comment_ui.pictures;
        let mut keep = HashSet::new();
        for c in comments {
            for pic in c.messages.iter().flat_map(|m| &m.attachments) {
                keep.insert(pic.id.as_str());
                if pics.saved.contains_key(&pic.id) {
                    continue;
                }
                match db
                    .comment_image(&self.design.id, &c.id, &pic.id, ImageSize::Thumbnail)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| pixels(&bytes))
                {
                    Ok(px) => {
                        pics.saved.insert(pic.id.clone(), px);
                    }
                    // A page asks the owner for it, and draws it when it comes.
                    Err(_) if crate::LINKED => {}
                    Err(e) => self.status = Some(e),
                }
            }
        }
        pics.saved.retain(|id, _| keep.contains(id.as_str()));
        if pics.preview.as_ref().is_some_and(|(pic, _)| !keep.contains(pic.id.as_str())) {
            pics.preview = None;
        }
    }

    /// Comment pictures this copy has no bytes for, with the thread each is in.
    #[cfg(target_arch = "wasm32")]
    pub fn missing_pictures(&self) -> Vec<(String, Attachment)> {
        let saved = &self.comment_ui.pictures.saved;
        self.comments.iter().flat_map(|c| c.messages.iter().flat_map(|m| &m.attachments).map(|pic| (c.id.clone(), pic.clone())))
            .filter(|(_, pic)| !saved.contains_key(&pic.id)).collect()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn show_picture(&mut self, thumbnail: bool, pic: Attachment, png: &[u8]) {
        match pixels(png) {
            Ok(px) if thumbnail => { self.comment_ui.pictures.saved.insert(pic.id, px); }
            // Another was opened since, or this one was closed.
            Ok(_) if self.comment_ui.pictures.opening.as_ref() != Some(&pic.id) => {}
            Ok(px) => {
                self.comment_ui.pictures.opening = None;
                self.comment_ui.pictures.preview = Some((pic, px));
            }
            Err(e) => self.status = Some(e),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn open_picture(&mut self, id: Option<&str>) {
        self.comment_ui.pictures.opening = id.map(str::to_owned);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn opening_picture(&self, id: &str) -> bool {
        self.comment_ui.pictures.opening.as_deref() == Some(id)
    }

    pub fn comment_picture_open(&self) -> bool {
        self.comment_ui.pictures.preview.is_some()
    }
}

fn reserve(s: &mut App, slot: Composer, count: usize, tx: &mut Tx) -> Option<SyncSender<Loaded>> {
    let ed = s.editor_mut()?;
    tx.focus(slot.key(), false);
    slot.draft(ed).reserve(count, tx).map_err(|e| ed.status = Some(e)).ok()
}

fn fill(s: &mut App, send: SyncSender<Loaded>, source: Source) {
    let started = sheet_render::workers::spawn_background(move || {
        let _ = send.send(load(source));
    });
    if let (Err(e), Some(ed)) = (started, s.editor_mut()) {
        ed.status = Some(format!("Could not start loading pictures ({e}). Try attaching them again."));
    }
}

fn attach(s: &mut App, slot: Composer, source: Source, tx: &mut Tx) {
    let count = match &source {
        Source::Files(files) => files.len(),
        Source::Paste(_) => 1,
    };
    if let Some(send) = reserve(s, slot, count, tx) { fill(s, send, source); }
}

fn choose(s: &mut App, slot: Composer, tx: &mut Tx) {
    let Some(ed) = s.editor_mut() else { return };
    let draft = Arc::downgrade(&slot.draft(ed).key);
    let design = ed.design.id.clone();
    let thread = ed.comment_ui.active.clone();
    let anchor = ed.comment_ui.pending.clone();
    let opts =
        rune::FileDialogOptions { title: tr!("Attach pictures").into(), ..Default::default() }.filter("Images", TYPES);
    crate::files::pick_into(tx, opts, move |s: &mut App, chosen, tx| {
        let ed = s.editor_mut()?;
        if ed.design.id != design || ed.comment_ui.active != thread || ed.comment_ui.pending != anchor
            || !Weak::ptr_eq(&draft, &Arc::downgrade(&slot.draft(ed).key))
        {
            return None;
        }
        match chosen {
            Ok(count) => reserve(s, slot, count, tx),
            Err(e) => {
                ed.status = Some(format!("Could not open the picker ({e}). Drop a picture on the comment instead."));
                None
            }
        }
    }, |s, send, files, _| fill(s, send, Source::Files(files)));
}

fn paste(s: &mut App, slot: Composer, content: &ClipboardContent, tx: &mut Tx) -> bool {
    if let Some(image) = content.image() {
        attach(s, slot, Source::Paste(image.clone()), tx);
    } else if !content.files().is_empty() {
        attach(s, slot, Source::Files(content.files().iter().map(FileHandle::from_path).collect()), tx);
    } else {
        return false;
    }
    true
}

fn tile(t: &Theme, key: String, image: &Pixels, help: String) -> El {
    el().key(key)
        .size(44., 44.)
        .radius(8.)
        .clip_rounded(8.)
        .fill(t.field)
        .pixels_fit(image, SurfaceFit::Fill)
        .border(1., t.field_edge)
        .focusable(true)
        .label(help.clone())
        .help(help)
        .press_scale(0.94)
        .hover_brightness(1.08)
        .motion(mo::HOVER)
}

pub(super) fn composer(t: &Theme, ed: &Editor, slot: Composer, input: El, send: El) -> El {
    let pics = &ed.comment_ui.pictures;
    let draft = match slot {
        Composer::Pin => &pics.pin,
        Composer::Reply => &pics.reply,
    };
    let key = slot.key();
    let mut form = col()
        .w_full()
        .gap(6.)
        .on_files(move |s: &mut App, count, _, tx| reserve(s, slot, count, tx), |s: &mut App, send, files, _| {
            if let Some(send) = send { fill(s, send, Source::Files(files)); }
        })
        .accepts_extensions(TYPES);
    if draft.has_row() {
        let mut strip = row().key(format!("{key}/pictures")).w_full().gap(6.).items_center();
        for (i, (img, px)) in draft.images.iter().zip(&draft.thumbs).enumerate() {
            strip = strip.child(
                tile(t, format!("{key}/remove/{i}"), px, tr!("Remove {{0}}", img.name))
                    .child(
                        el().absolute(25., 3.)
                            .size(16., 16.)
                            .radius(8.)
                            .center()
                            .fill(t.float)
                            .child(icon("x", 11., t.ink)),
                    )
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        if let Some(ed) = s.editor_mut() {
                            let draft = slot.draft(ed);
                            if i < draft.images.len() {
                                draft.images.remove(i);
                                draft.thumbs.remove(i);
                            }
                            tx.focus(key, false);
                        }
                    }),
            );
        }
        if draft.loading.is_some() {
            strip = strip.child(label(tr!("Loading…"), ty::XS, t.muted_fg));
        }
        form = form.child(strip);
    }
    let full = draft.images.len() >= MAX_IMAGES;
    let help = if full { tr!("Four pictures attached") } else { tr!("Attach pictures") };
    let input = input.key(key).w_full().color(t.ink).wrap_anywhere()
        .on_input_paste(move |s: &mut App, content, tx| paste(s, slot, content, tx));
    let field = field_well(t, key).min_h(28.).py(4.).child(rune::auto_grow(input, 1, 5));
    form.child(
        row()
            .w_full()
            .gap(4.)
            .items_end()
            .child(
                icon_button(t, &format!("{key}/attach"), "image", help)
                    .label(help)
                    .disabled(full || draft.loading.is_some())
                    .on_press(move |s: &mut App, tx: &mut Tx| choose(s, slot, tx)),
            )
            .child(field.grow(1.).min_w(0.))
            .child(send.disabled(draft.loading.is_some())),
    )
}

pub(super) fn attachments(t: &Theme, ed: &Editor, thread: &str, pics: &[Attachment]) -> El {
    let mut strip = row().w_full().gap(6.).items_center();
    for pic in pics {
        let id = thread.to_owned();
        let image = pic.clone();
        let key = format!("picture/{}", pic.id);
        let button = match ed.comment_ui.pictures.saved.get(&pic.id) {
            Some(px) => tile(t, key, px, tr!("Open picture {{0}}", pic.name)),
            None => icon_button(t, &key, "image", tr!("Try opening this picture")),
        };
        strip = strip.child(button.on_press(move |s: &mut App| {
            #[cfg(target_arch = "wasm32")]
            if crate::web::fetch_picture(s, &id, &image) { return; }
            s.with_editor(|ed, db| {
                match db
                    .comment_image(&ed.design.id, &id, &image.id, ImageSize::Full)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| pixels(&bytes))
                {
                    Ok(px) => ed.comment_ui.pictures.preview = Some((image.clone(), px)),
                    Err(e) => ed.status = Some(e),
                }
            })
        }));
    }
    strip
}

pub fn dismiss(s: &mut App) {
    if let Some(ed) = s.editor_mut() {
        ed.comment_ui.pictures.preview = None;
        #[cfg(target_arch = "wasm32")]
        ed.open_picture(None);
    }
}

pub fn preview(t: &Theme, ed: &Editor, (w, h): (f32, f32)) -> Option<El> {
    let (pic, image) = ed.comment_ui.pictures.preview.as_ref()?;
    let (iw, ih) = (pic.width as f32, pic.height as f32);
    let scale = ((w - 72.).max(1.) / iw).min((h - 110.).max(1.) / ih).min(1.);
    let panel = col()
        .key("comment-picture/content")
        .role("dialog")
        .label(pic.name.clone())
        .modal(true, dismiss)
        .w((iw * scale + 24.).max(240.).min((w - 16.).max(64.)))
        .padding(12.)
        .gap(8.)
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(label(pic.name.clone(), ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
                .child(icon_button(t, "comment-picture/close", "x", tr!("Close picture")).on_press(dismiss)),
        )
        .child(el().w_full().h((ih * scale).max(1.)).pixels_fit(image, SurfaceFit::Fit));
    Some(modal(t, "comment-picture", panel, dismiss))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Runtime;

    #[track_caller]
    fn finish(rt: &mut Runtime<App>, slot: Composer, time: f64) {
        rt.frame(time);
        let deadline = rune::time::Instant::now() + Duration::from_secs(3);
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            assert!(slot.draft(ed).loading.is_some(), "the input accepted the image");
            while !ed.poll_comment_pictures(tx) {
                assert!(rune::time::Instant::now() < deadline, "thumbnail took too long");
                std::thread::yield_now();
            }
            assert_eq!(slot.draft(ed).images.len(), 1, "{:?}", ed.status);
        });
        rt.frame(time + 0.01);
    }

    #[test]
    fn paste_remove_post_preview_and_drop_a_picture_reply() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|e, db| e.add_rect(db, [20., 60., 180., 120.]));
        let mut rt = Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        rt.update(|app, tx| app.with_editor(|ed, db| ed.comment_on_selection(db, tx)));
        rt.frame(0.01);
        let original = rt.state.editor().expect("editor").doc.clone();
        let png = encode(&DynamicImage::new_rgba8(18, 10)).expect("png");
        let image = rune::ClipboardImage::from_png(png.clone()).expect("clipboard");
        let content = ClipboardContent::new("").with_image(image);
        rt.click("comment-pin-draft");
        rt.paste("See this @codex");
        rt.paste_content(content.clone());
        finish(&mut rt, Composer::Pin, 0.05);
        rt.click("comment-pin-draft/remove/0");
        assert!(!rt.state.editor().expect("editor").comment_ui.pictures.pin.has_row());
        rt.paste_content(content);
        finish(&mut rt, Composer::Pin, 0.10);
        rt.click("comment/add");
        rt.frame(0.18);
        let ed = rt.state.editor().expect("editor");
        let note = ed.comments.first().expect("posted comment");
        assert_eq!(note.body, "See this @codex");
        let id = note.messages[0].attachments[0].id.clone();
        assert!(!ed.comment_ui.pictures.pin.has_row());
        rt.click(&format!("picture/{id}"));
        rt.frame(0.24);
        assert!(rt.state.editor().expect("editor").comment_picture_open());
        rt.click("comment-picture/close");
        rt.frame(0.4);
        assert!(!rt.state.editor().expect("editor").comment_picture_open());
        let temp = tempfile::tempdir().expect("folder");
        let path = temp.path().join("reference.png");
        std::fs::write(&path, png).expect("write");
        let at = rt.find("comment-reply").expect("reply field");
        rt.drop_files(vec![path], Some(at));
        finish(&mut rt, Composer::Reply, 0.45);
        rt.click("comment-reply/send");
        rt.frame(0.5);
        let ed = rt.state.editor().expect("editor");
        let reply = &ed.comments[0].messages[1];
        assert!(reply.body.is_empty());
        assert_eq!(reply.attachments[0].name, "reference.png");
        assert!(!ed.comment_ui.pictures.reply.has_row());
        assert_eq!(ed.doc, original, "references never add canvas layers");
    }

    #[test]
    fn invalid_files_are_rejected_and_screenshots_keep_their_aspect_ratio() {
        assert!(prepare("fake.png".into(), b"not an image").is_err());
        let bytes = encode(&DynamicImage::new_rgba8(3200, 800)).expect("PNG");
        let pic = prepare("Desktop.png".into(), &bytes).expect("normalized");
        let size = |bytes: &[u8]| image::load_from_memory(bytes).expect("image").into_rgba8().dimensions();
        assert_eq!(size(&pic.png), (1600, 400));
        assert_eq!(size(&pic.thumbnail), (144, 36));
    }
}
