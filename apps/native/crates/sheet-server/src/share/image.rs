//! The pictures a shared design shows. A guest names one by the source its layers have, and gets
//! nothing the design doesn't use.
use super::*;

const MAX_REMOTE: usize = 64 * 1024 * 1024;

fn mime(bytes: &[u8]) -> Option<&'static str> {
    match ::image::guess_format(bytes) {
        Ok(format) => Some(format.to_mime_type()),
        Err(_) if sheet_render::images::is_svg(bytes) => Some("image/svg+xml"),
        Err(_) => None,
    }
}

/// Whether a layer or a rule names `src`, whole.
fn names(doc: &Document, src: &str) -> bool {
    let style = |v: &String| sheet_model::assets::urls(v).any(|(_, url)| url == src);
    doc.nodes.values().filter_map(sheet_model::Node::as_element).any(|e| {
        let attr = |name: &str| e.attributes.get(name).is_some_and(|v| v.trim() == src);
        match e.tag.as_str() {
            "img" if attr("src") => true,
            "image" if attr("href") || attr("xlink:href") => true,
            "video" if attr("poster") => true,
            _ => e.styles.values().any(style) || sheet_shaders::read(&e.attributes).is_some_and(|(_, params)| params.image() == Some(src)),
        }
    }) || doc.stylesheets.values().flat_map(|s| s.rules.values()).any(|r| r.declarations.values().any(style))
}

impl Design {
    pub(super) fn image(&self, db: &Db, src: &str) -> Reply {
        let src = String::from_utf8_lossy(&sheet_render::images::percent_decode(src)).into_owned();
        let Some(doc) = lock(&self.scene).document().map(|(doc, _)| doc.clone()) else { return error(410) };
        let doc = self.strip(&doc);
        let bytes: Option<Arc<[u8]>> = if let Some(id) = sheet_render::images::asset_id(&src) {
            sheet_render::asset_ids_in(&doc).iter().any(|a| a == id)
                .then(|| db.asset_bytes(id).ok().flatten().map(|(_, bytes)| bytes.into())).flatten()
        } else if (src.starts_with("https://") || src.starts_with("http://")) && names(&doc, &src) {
            self.remote(&src)
        } else {
            None
        };
        match bytes.and_then(|b| Some((mime(&b)?, b))) {
            Some((mime, bytes)) => reply(200, mime, bytes),
            None => error(404),
        }
    }

    fn remote(&self, src: &str) -> Option<Arc<[u8]>> {
        if let Some((_, bytes)) = lock(&self.remote).iter().find(|(s, _)| s == src) { return Some(bytes.clone()); }
        let bytes: Arc<[u8]> = sheet_render::images::download(src)?.into();
        let mut kept = lock(&self.remote);
        kept.push_back((src.to_owned(), bytes.clone()));
        while kept.len() > 1 && kept.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_REMOTE { kept.pop_front(); }
        Some(bytes)
    }
}
