use std::io::Read;
use std::sync::mpsc;

use base64::{Engine, engine::general_purpose::STANDARD};
use rune::{ClipboardContent, FileHandle, Pixels, Tx};
use serde_json::{Value, json};

use super::{App, Chat};
use crate::comments::pictures;

pub(super) struct Attachment {
    pub name: String,
    pub preview: Option<Pixels>,
    pub block: Value,
}

enum Source {
    Files(Vec<FileHandle>),
    Image(rune::ClipboardImage),
}

fn prepare(name: String, data: &[u8], images: bool) -> Result<Attachment, String> {
    if image::guess_format(data).is_ok() {
        if !images {
            return Err(tr!("This agent accepts text files only.").into());
        }
        let picture = pictures::prepare(name.clone(), data)?;
        let preview = pictures::pixels(&picture.thumbnail)?;
        let block = json!({"type":"image","mimeType":"image/png","data":STANDARD.encode(picture.png)});
        Ok(Attachment { name, preview: Some(preview), block })
    } else {
        let text = std::str::from_utf8(data)
            .ok()
            .filter(|s| s.len() <= 256 * 1024 && !s.contains('\0'))
            .ok_or_else(|| tr!("Choose an image or a UTF-8 text file under 256 KB.").to_owned())?;
        let block = json!({"type":"text","text":format!("Attachment: {name}\n{text}")});
        Ok(Attachment { name, preview: None, block })
    }
}

fn document(name: &str, data: &[u8], resources: bool) -> Result<Option<Attachment>, String> {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let mime = match extension.as_str() {
        "pdf" if data.starts_with(b"%PDF-") => "application/pdf",
        "pptx" if data.starts_with(b"PK") => {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        }
        "docx" if data.starts_with(b"PK") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" if data.starts_with(b"PK") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => return Ok(None),
    };
    if !resources {
        return Err(tr!("This agent doesn’t accept document attachments.").to_owned());
    }
    if data.len() > 5 * 1024 * 1024 {
        return Err(tr!("Choose a document under 5 MB.").to_owned());
    }
    let mut uri = String::from("sheet-attachment://local/");
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    let block = json!({"type":"resource","resource":{"mimeType":mime,"uri":uri,"blob":STANDARD.encode(data)}});
    Ok(Some(Attachment { name: name.to_owned(), preview: None, block }))
}

fn load(source: Source, images: bool, resources: bool) -> Result<Vec<Attachment>, String> {
    match source {
        Source::Image(image) => Ok(vec![prepare("Clipboard.png".into(), image.png(), images)?]),
        Source::Files(files) => files
            .into_iter()
            .map(|file| {
                let mut data = Vec::new();
                file.reader()
                    .and_then(|r| r.take(20 * 1024 * 1024 + 1).read_to_end(&mut data))
                    .map_err(|e| e.to_string())?;
                if let Some(file) = document(file.name(), &data, resources)? {
                    return Ok(file);
                }
                prepare(file.name().to_owned(), &data, images)
            })
            .collect(),
    }
}

impl Chat {
    fn attach(&mut self, source: Source) {
        let count = match &source {
            Source::Files(files) => files.len(),
            Source::Image(_) => 1,
        };
        if self.loading.is_some() || !self.ready {
            return;
        }
        if self.attachments.len() + count > 4 {
            self.error = Some(tr!("Attach up to four files.").to_owned());
            return;
        }
        let (send, receive) = mpsc::channel();
        self.loading = Some(receive);
        self.error = None;
        let images = self.images;
        let resources = self.resources;
        let _ = sheet_render::workers::spawn_background(move || {
            let _ = send.send(load(source, images, resources));
        });
    }

    pub(super) fn poll_attachments(&mut self) -> bool {
        let Some(rx) = &self.loading else { return false };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => self.error = Some(tr!("Couldn’t load the attachments. Try again.").into()),
            Ok(Err(message)) => self.error = Some(message),
            Ok(Ok(files)) => self.attachments.extend(files),
        }
        self.loading = None;
        true
    }
}

pub(super) fn pick(s: &mut App, tx: &mut Tx) {
    let Some(ed) = s.editor() else { return };
    let id = ed.design.id.clone();
    let options = rune::FileDialogOptions { title: tr!("Attach files").into(), ..Default::default() };
    crate::files::pick(tx, options, move |s, result, tx| {
        let Some(ed) = s.editor_mut().filter(|ed| ed.design.id == id) else { return };
        match result {
            Ok(Some(files)) => ed.chat.attach(Source::Files(files)),
            Err(e) => ed.chat.error = Some(e.to_string()),
            _ => {}
        }
        tx.focus("chat/draft", false);
    });
}

pub(super) fn paste(s: &mut App, content: &ClipboardContent, _: &mut Tx) -> bool {
    let Some(ed) = s.editor_mut() else { return false };
    if let Some(image) = content.image() {
        ed.chat.attach(Source::Image(image.clone()));
    } else if !content.files().is_empty() {
        ed.chat.attach(Source::Files(content.files().iter().map(FileHandle::from_path).collect()));
    } else {
        return false;
    }
    true
}

pub(super) fn drop_files(s: &mut App, files: Vec<FileHandle>) {
    if let Some(ed) = s.editor_mut() {
        ed.chat.attach(Source::Files(files));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_need_embedded_context_and_keep_paths_local() {
        assert!(document("brief.pdf", b"%PDF-1.6", false).is_err());
        let file = document("Design brief.pdf", b"%PDF-1.6", true).expect("pdf").expect("supported");
        assert_eq!(file.block["resource"]["uri"], "sheet-attachment://local/Design%20brief.pdf");
        assert_eq!(file.block["resource"]["mimeType"], "application/pdf");
    }

    #[test]
    fn only_explicit_bounded_text_or_supported_images_go_on_the_wire() {
        let file = prepare("brief.md".into(), b"Use blue", false).expect("text file");
        assert_eq!(file.block["text"], "Attachment: brief.md\nUse blue");
        assert!(prepare("bad".into(), &[0, 255], true).is_err());
        assert!(prepare("huge".into(), &vec![b'x'; 256 * 1024 + 1], false).is_err());
        let img = include_bytes!("../../icons/icon.png");
        assert!(prepare("icon.png".into(), img, false).is_err());
        let file = prepare("icon.png".into(), img, true).expect("image");
        assert_eq!(file.block["type"], "image");
        assert!(file.preview.is_some());
    }
}
