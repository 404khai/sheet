//! What a page is sent as it happens: the whole of a design or of the list once, then each change.
//! Every stream has a thread, so a slow connection only skips states of its own.
use std::io::Write;

use flate2::{Compression, write::GzEncoder};
use sheet_model::guest::{Change, Update};

use super::*;

pub(super) const HEARTBEAT: Duration = Duration::from_secs(4);

/// One open connection, counted for the listener and for its browser.
struct Open {
    state: Arc<State>,
    browser: Arc<Browser>,
}

impl Open {
    fn new(state: &Arc<State>, browser: Arc<Browser>) -> Result<Self, u16> {
        let mut count = lock(&state.streams.0);
        if *count >= LISTENER_STREAMS { return Err(503); }
        *count += 1;
        browser.streams.fetch_add(1, Ordering::AcqRel);
        state.streams.1.notify_all();
        Ok(Self { state: state.clone(), browser })
    }

    fn over(&self) -> bool { self.state.stopped.load(Ordering::Acquire) || self.browser.ended() }

    fn wait(&self) -> Duration {
        let left = self.browser.expires_at().saturating_sub(sheet_db::now_ms()).max(0);
        HEARTBEAT.min(Duration::from_millis(left as u64))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        *lock(&self.state.streams.0) -= 1;
        self.browser.streams.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) enum Stream {
    Library(LibraryStream),
    Design(DesignStream),
    Public(public::View),
}

pub(super) struct LibraryStream(Open);

pub(super) struct DesignStream {
    open: Open,
    design: Arc<Design>,
    key: String,
}

impl Drop for DesignStream {
    fn drop(&mut self) {
        lock(&self.design.room).leave(&self.key);
        self.design.touch();
    }
}

/// What a page was last told of a design.
#[derive(Default)]
struct Sent {
    document: Option<Arc<Document>>,
    assets: i64,
    git: Arc<Git>,
    guests: Vec<Guest>,
    turn: u64,
    beside: Arc<Beside>,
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

pub(super) fn event(out: &mut impl Write, data: Option<&str>) -> std::io::Result<()> {
    match data {
        Some(data) => out.write_all(format!("data: {data}\n\n").as_bytes())?,
        None => out.write_all(b":\n\n")?,
    }
    out.flush()
}

impl State {
    pub(super) fn open_library(self: &Arc<Self>, db: &Db, browser: Arc<Browser>) -> Result<Stream, u16> {
        self.refresh_library(db)?;
        Ok(Stream::Library(LibraryStream(Open::new(self, browser)?)))
    }

    pub(super) fn open_stream(self: &Arc<Self>, db: &Db, browser: Arc<Browser>, req: &Request, id: &str) -> Result<Stream, u16> {
        let key = header(req, "X-Sheet-Guest").filter(|k| valid_guest(k)).ok_or(400u16)?;
        let design = self.design(db, id)?;
        design.refresh(db)?;
        self.admit(design, browser, key).map(Stream::Design)
    }

    pub(super) fn admit(self: &Arc<Self>, design: Arc<Design>, browser: Arc<Browser>, key: &str) -> Result<DesignStream, u16> {
        let open = Open::new(self, browser)?;
        lock(&design.room).join(key, &open.browser.name, Instant::now()).ok_or(429u16)?;
        design.touch();
        Ok(DesignStream { open, design, key: key.to_owned() })
    }
}

impl Stream {
    pub(super) fn run(self, req: Request) {
        let gzip = header(&req, "Accept-Encoding").is_some_and(|v| v.contains("gzip"));
        let thread = std::thread::Builder::new().name("sheet-web-stream".into());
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
            let complete = if gzip {
                let mut packed = GzEncoder::new(chunks, Compression::fast());
                self.send(&mut packed).and_then(|()| packed.finish()).and_then(|mut chunks| {
                    chunks.flush()?;
                    Ok(chunks)
                })
            } else {
                self.send(&mut chunks).map(|()| chunks)
            };
            if let Ok(mut chunks) = complete {
                let _ = chunks.out.write_all(b"0\r\n\r\n").and_then(|()| chunks.out.flush());
            }
        });
    }

    fn send(&self, out: &mut impl Write) -> std::io::Result<()> {
        match self {
            Self::Library(stream) => stream.send(out),
            Self::Design(stream) => stream.send(out),
            Self::Public(stream) => stream.send(out),
        }
    }
}

impl LibraryStream {
    fn send(&self, out: &mut impl Write) -> std::io::Result<()> {
        let mut sent: Option<Library> = None;
        let mut turn = 0;
        let (listed, changed) = &self.0.state.library;
        loop {
            let (now, _) = changed.wait_timeout_while(lock(listed), self.0.wait(), |l| l.turn == turn && !self.0.over()).unwrap_or_else(|e| e.into_inner());
            if self.0.over() { return Ok(()); }
            turn = now.turn;
            let library = now.library.clone();
            drop(now);
            if sent.as_ref() == Some(&library) {
                event(out, None)?;
            } else {
                event(out, Some(&serde_json::to_string(&library).map_err(std::io::Error::other)?))?;
                sent = Some(library);
            }
        }
    }
}

impl DesignStream {
    fn send(&self, out: &mut impl Write) -> std::io::Result<()> {
        let mut sent = Sent::default();
        let mut turn = 0;
        loop {
            let (scene, _) = self.design.changed.wait_timeout_while(lock(&self.design.scene), self.open.wait(), |s| s.turn == turn && !self.open.over())
                .unwrap_or_else(|e| e.into_inner());
            turn = scene.turn;
            let Some((_, document)) = scene.saved.clone().filter(|_| !self.open.over()) else { return Ok(()) };
            let (git, beside, assets) = (scene.git.clone(), scene.beside.clone(), scene.assets);
            drop(scene);
            let name = &self.open.browser.name;
            let guests = {
                let mut room = lock(&self.design.room);
                let now = Instant::now();
                room.visit(&self.key, name, now);
                room.active(now)
            };
            let first = sent.document.is_none();
            let update = Update {
                document: first.then(|| Box::new(Document::clone(&document))),
                change: None,
                assets: (sent.assets != assets).then_some(assets),
                git: (first || sent.git != git).then(|| Git::clone(&git)),
                guests: (sent.guests != guests).then(|| guests.clone()),
                you: first.then(|| name.clone()),
                turn: (sent.turn != turn).then_some(turn),
                beside: (first || sent.beside != beside).then(|| serde_json::to_value(&*beside).map_err(std::io::Error::other)).transpose()?,
            };
            let change = sent.document.as_ref().filter(|before| !Arc::ptr_eq(before, &document))
                .and_then(|before| self.design.change(before, &document));
            if change.is_none() && update == Update::default() {
                event(out, None)?;
            } else {
                let mut text = serde_json::to_string(&update).map_err(std::io::Error::other)?;
                if let Some(change) = change {
                    // The change is written once for all the pages it goes to.
                    text.pop();
                    if text.len() > 1 { text.push(','); }
                    text.push_str("\"change\":");
                    text.push_str(&change);
                    text.push('}');
                }
                if self.open.over() { return Ok(()); }
                event(out, Some(&text))?;
            }
            sent = Sent { document: Some(document), assets, git, guests, turn, beside };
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
