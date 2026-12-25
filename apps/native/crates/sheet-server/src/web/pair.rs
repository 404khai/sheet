//! Pairing. The desktop shows a code, and the browser that sends it back gets a token of its own.
use sha2::{Digest, Sha256};
use sheet_db::PairedBrowser;

use super::*;

pub const CODE_TTL: Duration = Duration::from_secs(10 * 60);
/// Wrong codes before the one on screen stops working. There are 32^8 to guess from.
const TRIES: u8 = 10;
const PAIRINGS: usize = 4;
static PAIRING: AtomicUsize = AtomicUsize::new(0);
/// Without 0, 1, I and O, which are easy to misread.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub(super) struct Code {
    pub(super) text: String,
    made: Instant,
    wrong: u8,
    sync: bool,
}

/// A browser that may open and change this library.
pub struct Browser {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub sync: bool,
    pub(super) hash: Vec<u8>,
    removed: AtomicBool,
    pub(super) streams: AtomicUsize,
    /// Held while an edit is saved. Removing the browser waits for it, so none is saved afterwards.
    saving: Mutex<()>,
}

impl From<PairedBrowser> for Browser {
    fn from(b: PairedBrowser) -> Self {
        Self { id: b.id, name: b.name, created_at: b.created_at, sync: b.sync, hash: b.token_hash, removed: AtomicBool::new(false), streams: AtomicUsize::new(0), saving: Mutex::default() }
    }
}

impl Browser {
    /// Whether a page of it is open now.
    pub fn connected(&self) -> bool { self.streams.load(Ordering::Acquire) > 0 }

    pub(super) fn expires_at(&self) -> i64 { self.created_at.saturating_add(PairedBrowser::SESSION_MS) }

    pub(super) fn ended(&self) -> bool { self.removed.load(Ordering::Acquire) || sheet_db::now_ms() >= self.expires_at() }

    /// Permission to save, for as long as the guard is held.
    pub(super) fn allowed(&self) -> Option<MutexGuard<'_, ()>> {
        self.allowed_at(None)
    }

    pub(super) fn allowed_at(&self, accepted: Option<i64>) -> Option<MutexGuard<'_, ()>> {
        let saving = lock(&self.saving);
        if self.removed.load(Ordering::Acquire) { return None; }
        let now = sheet_db::now_ms();
        let valid = match accepted {
            None => now < self.expires_at(),
            Some(at) => self.sync && (self.created_at..self.expires_at()).contains(&at)
                && (now - PairedBrowser::REPLAY_MS..=now).contains(&at),
        };
        valid.then_some(saving)
    }
}

fn hash(token: &str) -> Vec<u8> { Sha256::digest(token.as_bytes()).to_vec() }

#[derive(serde::Deserialize)]
struct Asked {
    code: String,
    name: String,
}

impl Web {
    /// A new code for one browser. The one before it stops working.
    pub fn new_code(&self) -> Result<(), String> {
        self.new_code_with_sync(false)
    }

    pub fn code_sync(&self) -> bool { lock(&self.state.code).as_ref().is_some_and(|c| c.sync) }

    pub fn new_code_with_sync(&self, sync: bool) -> Result<(), String> {
        let mut bytes = [0; 8];
        getrandom::getrandom(&mut bytes).map_err(|_| "This computer gave no random numbers. Restart Sheet and try again.")?;
        let text = bytes.iter().map(|b| char::from(LETTERS[usize::from(b % 32)])).collect();
        *lock(&self.state.code) = Some(Code { text, made: Instant::now(), wrong: 0, sync });
        Ok(())
    }

    /// The code that works now, as "ABCD-EFGH", and how long it still does.
    pub fn code(&self) -> Option<(String, Duration)> {
        let code = lock(&self.state.code);
        let code = code.as_ref()?;
        let left = CODE_TTL.checked_sub(code.made.elapsed()).filter(|left| !left.is_zero())?;
        Some((format!("{}-{}", &code.text[..4], &code.text[4..]), left))
    }

    pub fn end_code(&self) { *lock(&self.state.code) = None; }

    /// The paired browsers, newest first.
    pub fn browsers(&self) -> Vec<Arc<Browser>> {
        lock(&self.state.browsers).iter().filter(|b| !b.ended()).cloned().collect()
    }

    /// Ends everything the browser `id` has open. It needs a new code to come back.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let db = Db::open_worker(&self.state.path).map_err(|e| e.to_string())?;
        db.unpair_browser(id).map_err(|e| e.to_string())?;
        let mut browsers = lock(&self.state.browsers);
        for browser in browsers.extract_if(.., |b| b.id == id) {
            browser.removed.store(true, Ordering::Release);
            drop(lock(&browser.saving));
        }
        drop(browsers);
        self.state.touch_all();
        Ok(())
    }
}

impl State {
    pub(super) fn authorized(&self, req: &Request) -> Option<Arc<Browser>> {
        let hash = hash(header(req, "Authorization")?.strip_prefix("Bearer ")?);
        lock(&self.browsers).iter().find(|b| b.hash == hash && !b.ended()).cloned()
    }

    pub(super) fn pair(self: &Arc<Self>, req: Request) {
        self.apart(Slot::take(&PAIRING, PAIRINGS), req, |state, req| {
            let asked: Asked = serde_json::from_slice(&body(req, 1024)?).map_err(|_| error(400))?;
            let sync = state.redeem(&asked.code).map_err(|why| refused(403, why))?;
            let name: String = asked.name.chars().filter(|c| !c.is_control()).take(60).collect();
            let name = if name.trim().is_empty() { "Browser" } else { name.trim() };
            let token = random_key().map_err(|e| refused(503, &e))?;
            let paired = Db::open_worker(&state.path).and_then(|db| db.pair_browser_with_sync(name, &hash(&token), sync))
                .map_err(|_| refused(503, "Sheet could not save this browser. Make a new code and try again."))?;
            let browser = Arc::new(Browser::from(paired));
            let credentials = serde_json::json!({ "token": token, "expiresAt": browser.expires_at(), "browserId": browser.id, "sync": sync });
            lock(&state.browsers).insert(0, browser);
            Ok(reply(200, "application/json", credentials.to_string().into_bytes()))
        });
    }

    /// Uses up the code when `typed` is it.
    fn redeem(&self, typed: &str) -> Result<bool, &'static str> {
        const OVER: &str = "That code has expired. Click Pair in Sheet on your computer for a new one.";
        let typed: String = typed.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
        let mut held = lock(&self.code);
        let Some(code) = held.as_mut() else { return Err(OVER) };
        if code.made.elapsed() >= CODE_TTL {
            *held = None;
            return Err(OVER);
        }
        if code.text != typed {
            code.wrong += 1;
            if code.wrong >= TRIES { *held = None; }
            return Err("That code doesn’t match. Check it in Sheet on your computer.");
        }
        let sync = code.sync;
        *held = None;
        Ok(sync)
    }

    #[cfg(test)]
    pub(super) fn age_code(&self) {
        if let Some(code) = lock(&self.code).as_mut() { code.made = Instant::now().checked_sub(CODE_TTL).expect("uptime"); }
    }
}
