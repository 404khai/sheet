//! A guest's stream: the whole design once, then each change as soon as it is on the owner's
//! screen. Every guest has a thread, so a slow connection only skips states of its own.
use std::io::Write;

use flate2::{Compression, write::GzEncoder};
use sheet_model::guest::{Change, Update};

use super::*;

const HEARTBEAT: Duration = Duration::from_secs(4);

/// What a guest was last told.
#[derive(Default)]
struct Sent {
    document: Option<Arc<Document>>,
    held: Held,
    assets: i64,
    git: Arc<Git>,
    guests: Vec<Guest>,
    accent: String,
    turn: u64,
    beside: Arc<Beside>,
}

pub(super) struct Stream {
    state: Arc<State>,
    design: Arc<Design>,
    key: String,
    you: String,
    /// Who their comments are from.
    author: String,
}

impl Drop for Stream {
    fn drop(&mut self) {
        lock(&self.design.room).leave(&self.key);
        *lock(&self.state.streams.0) -= 1;
        self.design.touch();
    }
}

/// Each flush leaves as one HTTP chunk.
struct Chunks {
    out: Box<dyn Write + Send>,
    held: Vec<u8>,
}

impl Write for Chunks {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.held.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.held.is_empty() { return Ok(()); }
        let mut chunk = format!("{:x}\r\n", self.held.len()).into_bytes();
        chunk.append(&mut self.held);
        chunk.extend_from_slice(b"\r\n");
        self.out.write_all(&chunk)?;
        self.out.flush()
    }
}

impl State {
    pub(super) fn open_stream(self: &Arc<Self>, db: &Db, req: &Request, id: &str) -> Result<Stream, u16> {
        let design = self.authorized(req, id).ok_or(403u16)?;
        let key = header(req, "X-Sheet-Guest").filter(|k| valid_guest(k)).ok_or(400u16)?;
        design.refresh(db)?;
        self.admit(design, key)
    }

    pub(super) fn admit(self: &Arc<Self>, design: Arc<Design>, key: &str) -> Result<Stream, u16> {
        let mut count = lock(&self.streams.0);
        if *count >= LISTENER_STREAMS { return Err(503); }
        let you = lock(&design.room).join(key, Instant::now()).ok_or(429u16)?.name;
        *count += 1;
        self.streams.1.notify_all();
        drop(count);
        design.touch();
        let author = sheet_db::comments::agent_author(&you, key);
        Ok(Stream { state: self.clone(), design, key: key.to_owned(), you, author })
    }
}

impl Stream {
    pub(super) fn run(self, req: Request) {
        let gzip = header(&req, "Accept-Encoding").is_some_and(|v| v.contains("gzip"));
        let thread = std::thread::Builder::new().name("sheet-viewer-guest".into());
        let _ = thread.spawn(move || {
            let mut out = req.into_writer();
            // Proxies pass an event stream on as it comes instead of collecting it.
            let mut head = String::from("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n");
            for (name, value) in headers("text/event-stream", PRIVATE) {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            if gzip { head.push_str("Content-Encoding: gzip\r\n"); }
            head.push_str("\r\n");
            if out.write_all(head.as_bytes()).is_err() { return; }
            let mut chunks = Chunks { out, held: Vec::new() };
            let _ = if gzip {
                let mut packed = GzEncoder::new(chunks, Compression::fast());
                self.send(&mut packed).and_then(|()| packed.finish()).and_then(|mut chunks| {
                    chunks.flush()?;
                    chunks.out.write_all(b"0\r\n\r\n")
                })
            } else {
                self.send(&mut chunks).and_then(|()| chunks.out.write_all(b"0\r\n\r\n"))
            };
        });
    }

    fn send(&self, out: &mut impl Write) -> std::io::Result<()> {
        let mut sent = Sent::default();
        let mut turn = 0;
        loop {
            let scene = lock(&self.design.scene);
            let over = || self.state.stopped.load(Ordering::Acquire) || self.design.revoked.load(Ordering::Acquire);
            let (scene, _) = self.design.changed.wait_timeout_while(scene, HEARTBEAT, |s| s.turn == turn && !over())
                .unwrap_or_else(|e| e.into_inner());
            turn = scene.turn;
            let Some((document, shown)) = scene.document().filter(|_| !over()) else { return Ok(()) };
            let (document, git, beside) = (document.clone(), scene.git.clone(), scene.beside.clone());
            let (mut held, assets) = (if shown { scene.held.clone() } else { Held::default() }, scene.assets);
            drop(scene);
            let guests = {
                let mut room = lock(&self.design.room);
                let now = Instant::now();
                room.visit(&self.key, now);
                room.active(now)
            };
            let editable = self.design.editable;
            let document = if editable { document } else { self.design.strip(&document) };
            held.layers.retain(|id| document.nodes.contains_key(id));
            if held.layers.is_empty() { held = Held::default(); }
            let accent = lock(&self.state.accent).clone();
            let mut change = None;
            let update = Update {
                document: sent.document.is_none().then(|| Box::new(Document::clone(&document))),
                change: None,
                held: (sent.document.is_none() || sent.held != held).then(|| held.clone()),
                page: self.design.target.page.clone().filter(|id| sent.document.is_none() && document.is_page_node(id)),
                assets: (sent.assets != assets).then_some(assets),
                git: (sent.document.is_none() || sent.git != git).then(|| Git::clone(&git)),
                guests: (sent.guests != guests).then(|| guests.clone()),
                you: sent.document.is_none().then(|| self.you.clone()),
                accent: (sent.accent != accent).then(|| accent.clone()),
                turn: (editable && sent.turn != turn).then_some(turn),
                beside: (editable && (sent.document.is_none() || sent.beside != beside))
                    .then(|| serde_json::to_value(beside.seen_by(&self.author)).map_err(std::io::Error::other)).transpose()?,
            };
            if let Some(before) = &sent.document && !Arc::ptr_eq(before, &document) {
                change = self.design.change(before, &document);
            }
            let quiet = change.is_none() && update == Update::default();
            if quiet {
                out.write_all(b":\n\n")?;
            } else {
                let mut text = serde_json::to_string(&update).map_err(std::io::Error::other)?;
                if let Some(change) = change {
                    // The change is written once for all the guests it goes to.
                    text.pop();
                    if text.len() > 1 { text.push(','); }
                    text.push_str("\"change\":");
                    text.push_str(&change);
                    text.push('}');
                }
                out.write_all(format!("data: {text}\n\n").as_bytes())?;
            }
            out.flush()?;
            sent = Sent { document: Some(document), held, assets, git, guests, accent, turn, beside };
        }
    }
}

impl Design {
    fn change(&self, before: &Arc<Document>, after: &Arc<Document>) -> Option<Arc<str>> {
        let mut last = lock(&self.wire);
        if let Some((from, to, text)) = &*last && Arc::ptr_eq(from, before) && Arc::ptr_eq(to, after) {
            return Some(text.clone());
        }
        let text: Arc<str> = serde_json::to_string(&Change::between(before, after)?).ok()?.into();
        *last = Some((before.clone(), after.clone(), text.clone()));
        Some(text)
    }
}
