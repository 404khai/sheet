use std::collections::HashSet;
use std::sync::mpsc::SyncSender;

use serde_json::json;
use tungstenite::Message;

use super::*;

const MAX_COPY: usize = 4 * 1024 * 1024;

#[derive(serde::Serialize)]
struct CopyFrame<'a, T> {
    copy: &'a str,
    data: T,
}

#[derive(serde::Serialize)]
struct Snapshot<'a> {
    document: &'a Document,
    beside: &'a Beside,
    turn: u64,
    assets: i64,
}

fn frame(path: &str, data: impl serde::Serialize) -> Message {
    match serde_json::to_string(&CopyFrame { copy: path, data }) {
        Ok(text) if text.len() <= MAX_COPY => Message::text(text),
        _ => Message::text(json!({"copy": path, "missing": true}).to_string()),
    }
}

impl State {
    pub(super) fn mirror(&self, send: SyncSender<Message>, cancelled: &AtomicBool) {
        let Ok(db) = Db::open_worker(&self.path) else { return };
        let mut previous = HashMap::new();
        let mut last_list = 0;
        let mut sent_assets = HashSet::new();
        let mut last_assets = None;
        let running = || !self.stopped.load(Ordering::Acquire) && !cancelled.load(Ordering::Acquire)
            && lock(&self.browsers).iter().any(|b| b.sync && !b.ended());
        while running() {
            let seen = db.edit_generation();
            if self.refresh_library(&db).is_ok() && let Ok(stamp) = db.asset_stamp() {
                let (turn, list) = {
                    let listed = lock(&self.library.0);
                    (listed.turn, listed.library.clone())
                };
                if turn != last_list {
                    if send.send(frame("/library", &list)).is_err() { return; }
                    last_list = turn;
                }
                if last_assets != Some(stamp) {
                    sent_assets.clear();
                    last_assets = Some(stamp);
                }
                let mut current = HashMap::new();
                for head in list.designs {
                    if !running() { return; }
                    let id = &head.id;
                    if previous.get(id).is_none_or(|(old, assets)| old != &head || *assets != stamp) {
                        let design = lock(&self.designs).get(id).cloned().unwrap_or_else(|| Arc::new(Design::new(id)));
                        let path = format!("/design/{id}/live");
                        if let Err(status) = design.refresh(&db) {
                            if status == 410 && send.send(Message::text(json!({"copy": path, "missing": true}).to_string())).is_err() { return; }
                            continue;
                        }
                        let (turn, document, beside) = {
                            let scene = lock(&design.scene);
                            let Some((_, document)) = &scene.saved else { continue };
                            (scene.turn, document.clone(), scene.beside.clone())
                        };
                        let update = Snapshot { document: &document, beside: &beside, turn, assets: stamp };
                        if send.send(frame(&path, update)).is_err() { return; }
                        let mut ids = sheet_render::images::asset_ids_in(&document);
                        ids.extend(beside.assets.iter().map(|asset| asset.id.clone()));
                        for asset in ids {
                            if !running() { return; }
                            if !sent_assets.insert(asset.clone()) { continue; }
                            let Ok(Some((mime, size, mut source))) = db.asset_reader(&asset) else { continue };
                            if size > MAX_COPY { continue; }
                            let mut frame = vec![0; 4];
                            frame.extend_from_slice(json!({"asset": asset, "type": mime}).to_string().as_bytes());
                            frame.push(b'\n');
                            if source.read_to_end(&mut frame).is_ok() && send.send(Message::binary(frame)).is_err() { return; }
                        }
                    }
                    current.insert(id.clone(), (head, stamp));
                }
                previous = current;
            }
            db.wait_for_edit(seen, Duration::from_secs(2));
        }
    }
}
